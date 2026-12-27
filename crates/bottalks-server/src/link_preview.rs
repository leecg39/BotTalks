use bottalks_connectors::net_guard::resolve_and_check_public;
use bottalks_core::models::now_ms;
use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{Mutex, Semaphore, watch};
use url::Url;

const HTML_LIMIT: usize = 256 * 1024;
const IMAGE_LIMIT: usize = 2 * 1024 * 1024;
const CACHE_LIMIT: usize = 128;
const LIVE_FOR_MS: i64 = 15 * 60 * 1000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkPreview {
    pub title: String,
    pub description: String,
    pub site: String,
    pub image_key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CachedImage {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

struct Timed<T> {
    expires: i64,
    value: T,
}

struct CacheMap<T> {
    map: HashMap<String, Timed<T>>,
    order: VecDeque<String>,
}

impl<T> Default for CacheMap<T> {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }
}

impl<T: Clone> CacheMap<T> {
    fn get(&mut self, key: &str) -> Option<T> {
        let now = now_ms();
        if let Some(entry) = self.map.get(key)
            && entry.expires > now
        {
            return Some(entry.value.clone());
        }
        if self.map.remove(key).is_some() {
            self.order.retain(|k| k != key);
        }
        None
    }

    fn insert(&mut self, key: String, value: T) {
        let now = now_ms();
        // Prune expired entries first
        let expired: Vec<String> = self
            .map
            .iter()
            .filter(|(_, v)| v.expires <= now)
            .map(|(k, _)| k.clone())
            .collect();
        for ek in expired {
            self.map.remove(&ek);
            self.order.retain(|k| k != &ek);
        }
        if self.map.contains_key(&key) {
            self.order.retain(|k| k != &key);
        }
        while self.map.len() >= CACHE_LIMIT {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.map.insert(
            key,
            Timed {
                expires: now + LIVE_FOR_MS,
                value,
            },
        );
    }
}

type InFlightSender = Arc<watch::Sender<Option<Option<LinkPreview>>>>;

#[derive(Clone)]
pub struct SelfChatLinks {
    previews: Arc<Mutex<CacheMap<Option<LinkPreview>>>>,
    image_urls: Arc<Mutex<CacheMap<Url>>>,
    in_flight: Arc<Mutex<HashMap<String, InFlightSender>>>,
    permits: Arc<Semaphore>,
}

impl Default for SelfChatLinks {
    fn default() -> Self {
        Self::new()
    }
}

impl SelfChatLinks {
    pub fn new() -> Self {
        Self {
            previews: Arc::new(Mutex::new(CacheMap::default())),
            image_urls: Arc::new(Mutex::new(CacheMap::default())),
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            permits: Arc::new(Semaphore::new(6)),
        }
    }

    pub async fn preview(&self, value: &str) -> Option<LinkPreview> {
        let url = web_address(value, None)?;
        let key = url.as_str().to_string();
        if let Some(cached) = self.previews.lock().await.get(&key) {
            return cached;
        }

        // Coalesce concurrent requests using watch channel subscribed under lock (zero lost wakeups)
        enum Role {
            Leader(InFlightSender),
            Follower(watch::Receiver<Option<Option<LinkPreview>>>),
        }
        let role = {
            let mut inflight = self.in_flight.lock().await;
            if let Some(tx) = inflight.get(&key) {
                Role::Follower(tx.subscribe())
            } else {
                let (tx, _rx) = watch::channel(None);
                let tx = Arc::new(tx);
                inflight.insert(key.clone(), tx.clone());
                Role::Leader(tx)
            }
        };

        let leader_tx = match role {
            Role::Follower(mut rx) => {
                let res_opt = {
                    let waited =
                        tokio::time::timeout(Duration::from_secs(7), rx.wait_for(|v| v.is_some()))
                            .await;
                    match waited {
                        Ok(Ok(guard)) => guard.as_ref().cloned(),
                        _ => None,
                    }
                };
                if let Some(res) = res_opt {
                    return res;
                }
                return self.previews.lock().await.get(&key).flatten();
            }
            Role::Leader(tx) => tx,
        };

        struct InFlightGuard {
            map: Arc<Mutex<HashMap<String, InFlightSender>>>,
            key: String,
            tx: InFlightSender,
        }
        impl Drop for InFlightGuard {
            fn drop(&mut self) {
                let _ = self.tx.send_if_modified(|v| {
                    if v.is_none() {
                        *v = Some(None);
                        true
                    } else {
                        false
                    }
                });
                let map = self.map.clone();
                let key = self.key.clone();
                let tx = self.tx.clone();
                if let Ok(mut g) = map.try_lock() {
                    if g.get(&key).is_some_and(|cur| Arc::ptr_eq(cur, &tx)) {
                        g.remove(&key);
                    }
                } else {
                    tokio::spawn(async move {
                        let mut g = map.lock().await;
                        if g.get(&key).is_some_and(|cur| Arc::ptr_eq(cur, &tx)) {
                            g.remove(&key);
                        }
                    });
                }
            }
        }
        let _guard = InFlightGuard {
            map: self.in_flight.clone(),
            key: key.clone(),
            tx: leader_tx.clone(),
        };

        let _permit = self.permits.try_acquire().ok()?;
        let fetched = fetch_public_bytes(
            &url,
            &["text/html", "application/xhtml+xml"],
            HTML_LIMIT,
            true,
        )
        .await;
        let result = match fetched {
            Some((final_url, _ct, bytes)) => {
                let html = String::from_utf8_lossy(&bytes);
                let fields = parse_open_graph(&html);
                let title = clean_entity_text(
                    fields.get("og:title").map(|s| s.as_str()).unwrap_or(""),
                    180,
                );
                let description = clean_entity_text(
                    fields
                        .get("og:description")
                        .map(|s| s.as_str())
                        .unwrap_or(""),
                    360,
                );
                let raw_img = fields
                    .get("og:image:secure_url")
                    .or_else(|| fields.get("og:image"))
                    .map(|s| clean_entity_text(s, 4096))
                    .unwrap_or_default();
                let image_url = web_address(&raw_img, Some(&final_url));
                if title.is_empty() && description.is_empty() && image_url.is_none() {
                    None
                } else {
                    let image_key = if let Some(iu) = image_url {
                        let k =
                            hex::encode(Sha256::digest(iu.as_str().as_bytes()))[..32].to_string();
                        self.image_urls.lock().await.insert(k.clone(), iu);
                        Some(k)
                    } else {
                        None
                    };
                    let site_raw = clean_entity_text(
                        fields.get("og:site_name").map(|s| s.as_str()).unwrap_or(""),
                        100,
                    );
                    let site = if site_raw.is_empty() {
                        final_url.host_str().unwrap_or("").to_string()
                    } else {
                        site_raw
                    };
                    Some(LinkPreview {
                        title,
                        description,
                        site,
                        image_key,
                    })
                }
            }
            None => None,
        };
        self.previews.lock().await.insert(key, result.clone());
        let _ = leader_tx.send(Some(result.clone()));
        result
    }

    pub async fn image(&self, key: &str) -> Option<CachedImage> {
        let url = self.image_urls.lock().await.get(key)?;
        let _permit = self.permits.try_acquire().ok()?;
        let (_, content_type, bytes) = fetch_public_bytes(
            &url,
            &[
                "image/jpeg",
                "image/png",
                "image/gif",
                "image/webp",
                "image/avif",
            ],
            IMAGE_LIMIT,
            false,
        )
        .await?;
        Some(CachedImage {
            content_type,
            bytes,
        })
    }
}

pub fn web_address(value: &str, base: Option<&Url>) -> Option<Url> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 {
        return None;
    }
    let mut url = match base {
        Some(b) => b.join(trimmed).ok()?,
        None => Url::parse(trimmed).ok()?,
    };
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if url.port().is_some() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?;
    let low = host.trim_end_matches('.').to_ascii_lowercase();
    if !host.contains('.')
        || host.parse::<IpAddr>().is_ok()
        || low == "localhost"
        || low.ends_with(".localhost")
        || low.ends_with(".local")
        || low.ends_with(".internal")
        || low.ends_with(".ts.net")
    {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

async fn fetch_public_bytes(
    initial: &Url,
    allowed_types: &[&str],
    limit: usize,
    truncate: bool,
) -> Option<(Url, String, Vec<u8>)> {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(6500);
    let mut current = initial.clone();
    for _ in 0..4 {
        let rem = deadline
            .checked_duration_since(tokio::time::Instant::now())
            .filter(|d| !d.is_zero())?;
        let addrs = tokio::time::timeout(rem, resolve_and_check_public(&current, false))
            .await
            .ok()?
            .ok()?;
        let host = current.host_str()?.to_string();
        let rem2 = deadline
            .checked_duration_since(tokio::time::Instant::now())
            .filter(|d| !d.is_zero())?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(rem2)
            .resolve_to_addrs(&host, &addrs)
            .user_agent("BotTalks-Link-Preview/1.0")
            .build()
            .ok()?;

        let mut resp = tokio::time::timeout(
            rem2,
            client
                .get(current.as_str())
                .header("accept", allowed_types.join(", "))
                .header("accept-encoding", "identity")
                .send(),
        )
        .await
        .ok()?
        .ok()?;

        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = resp.headers().get("location")?.to_str().ok()?;
            current = web_address(loc, Some(&current))?;
            continue;
        }
        if status != 200 {
            return None;
        }
        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_lowercase();
        if !allowed_types.iter().any(|t| *t == ct) {
            return None;
        }
        if !truncate
            && let Some(cl) = resp.content_length()
            && cl as usize > limit
        {
            return None;
        }
        let mut buf = Vec::new();
        loop {
            let rem_chunk = deadline
                .checked_duration_since(tokio::time::Instant::now())
                .filter(|d| !d.is_zero())?;
            let chunk = tokio::time::timeout(rem_chunk, resp.chunk())
                .await
                .ok()?
                .ok()?;
            let Some(bytes) = chunk else {
                break;
            };
            let avail = limit.saturating_sub(buf.len());
            if bytes.len() > avail && !truncate {
                return None;
            }
            let take = bytes.len().min(avail);
            buf.extend_from_slice(&bytes[..take]);
            if truncate && (buf.len() >= limit || contains_head_end(&buf)) {
                break;
            }
        }
        return Some((current, ct, buf));
    }
    None
}

fn contains_head_end(bytes: &[u8]) -> bool {
    let s = String::from_utf8_lossy(bytes);
    s.to_ascii_lowercase().contains("</head")
}

fn clean_entity_text(value: &str, limit: usize) -> String {
    static ENT_RE: OnceLock<Regex> = OnceLock::new();
    let re = ENT_RE
        .get_or_init(|| Regex::new(r"(?i)&(#x[0-9a-f]+|#\d+|amp|quot|apos|lt|gt|nbsp);").unwrap());
    let replaced = re.replace_all(value, |caps: &regex::Captures| {
        let name = &caps[1];
        if let Some(hex_part) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            if let Ok(cp) = u32::from_str_radix(hex_part, 16)
                && let Some(ch) = char::from_u32(cp)
            {
                return ch.to_string();
            }
            return caps[0].to_string();
        }
        if let Some(dec_part) = name.strip_prefix('#') {
            if let Ok(cp) = dec_part.parse::<u32>()
                && let Some(ch) = char::from_u32(cp)
            {
                return ch.to_string();
            }
            return caps[0].to_string();
        }
        match name.to_ascii_lowercase().as_str() {
            "amp" => "&".to_string(),
            "quot" => "\"".to_string(),
            "apos" => "'".to_string(),
            "lt" => "<".to_string(),
            "gt" => ">".to_string(),
            "nbsp" => " ".to_string(),
            _ => caps[0].to_string(),
        }
    });
    replaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}

pub fn parse_open_graph(html: &str) -> HashMap<String, String> {
    static COMMENT_RE: OnceLock<Regex> = OnceLock::new();
    static META_RE: OnceLock<Regex> = OnceLock::new();
    static ATTR_RE: OnceLock<Regex> = OnceLock::new();

    let comment_re = COMMENT_RE.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
    let meta_re = META_RE
        .get_or_init(|| Regex::new(r#"(?i)<meta[\s/](?:[^"'<>]|"[^"]*"|'[^']*')*>"#).unwrap());
    let attr_re = ATTR_RE.get_or_init(|| {
        Regex::new(r#"([^\s=/>]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>]+))"#).unwrap()
    });

    let lower = html.to_ascii_lowercase();
    let head_slice = match lower.find("</head") {
        Some(idx) => &html[..idx],
        None => html,
    };
    let head = comment_re.replace_all(head_slice, "");
    let mut fields = HashMap::new();

    for m in meta_re.find_iter(&head) {
        let tag = m.as_str();
        let mut attrs = HashMap::new();
        for cap in attr_re.captures_iter(&tag[5..]) {
            let name = cap[1].to_ascii_lowercase();
            let val = cap
                .get(2)
                .or_else(|| cap.get(3))
                .or_else(|| cap.get(4))
                .map(|x| x.as_str().to_string())
                .unwrap_or_default();
            attrs.insert(name, val);
        }
        let key = attrs
            .get("property")
            .or_else(|| attrs.get("name"))
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(
            key.as_str(),
            "og:title" | "og:description" | "og:image" | "og:image:secure_url" | "og:site_name"
        ) && !fields.contains_key(&key)
            && let Some(content) = attrs.get("content")
            && !content.is_empty()
        {
            fields.insert(key, content.clone());
        }
    }
    fields
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_graph_head_tags() {
        let html = r#"<html><head>
            <meta property="og:title" content="BotTalkS &amp; Rust">
            <meta name="og:description" content="Fast &#x1F680;">
            <meta property="og:site_name" content="BotTalkS">
        </head><body></body></html>"#;
        let og = parse_open_graph(html);
        assert_eq!(clean_entity_text(&og["og:title"], 100), "BotTalkS & Rust");
        assert_eq!(og["og:site_name"], "BotTalkS");
    }

    #[test]
    fn blocks_ip_literals_and_ports() {
        assert!(web_address("http://127.0.0.1/a", None).is_none());
        assert!(web_address("https://example.com:8443/a", None).is_none());
        assert!(web_address("https://example.com/a", None).is_some());
    }
}
