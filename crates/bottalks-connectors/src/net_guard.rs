use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use url::Url;

/// Returns `true` only when `AGENTTALK_TEST_WEBHOOK_HTTP=1` (matching Node.js `=== '1'`).
pub fn test_webhook_http_enabled() -> bool {
    std::env::var("AGENTTALK_TEST_WEBHOOK_HTTP").as_deref() == Ok("1")
}

const BLOCKED_REDIRECT_SCHEMES: &[&str] = &[
    "javascript",
    "data",
    "vbscript",
    "file",
    "blob",
    "about",
    "ftp",
];

pub fn is_loopback_host(host: &str) -> bool {
    let h = host
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    matches!(h.as_str(), "127.0.0.1" | "localhost" | "::1")
}

pub fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(a == 0
        || a == 10
        || a == 127
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && (b == 168 || (b == 0 && (c == 0 || c == 2))))
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        || (a == 100 && (64..=127).contains(&b))
        || a >= 224)
}

pub fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if ip.to_ipv4().is_some() || ip.is_loopback() || ip.is_unspecified() {
        return false;
    }
    let segs = ip.segments();
    let first = segs[0];
    let second = segs[1];
    let third = segs[2];
    if !(0x2000..=0x3fff).contains(&first) {
        return false;
    }
    if first == 0x2002
        || (first == 0x2001
            && (second == 0 || second == 1 || (second == 2 && third == 0) || second == 0x0db8))
    {
        return false;
    }
    true
}

pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_local_domain(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    h == "localhost"
        || h.ends_with(".localhost")
        || h.ends_with(".local")
        || h.ends_with(".internal")
        || h.ends_with(".ts.net")
}

/// Strict SSRF filter for outbound webhooks (HTTPS + public host/IP only).
pub fn validate_webhook_url(raw: &str, allow_test_http: bool) -> Option<Url> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let u = Url::parse(s).ok()?;
    if !u.username().is_empty() || u.password().is_some() {
        return None;
    }
    let host = u.host_str()?.trim_matches(|c| c == '[' || c == ']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        let test_ok = allow_test_http && host == "127.0.0.1";
        if !test_ok && !is_public_ip(ip) {
            return None;
        }
    }
    if is_local_domain(host) && !(allow_test_http && host == "127.0.0.1") {
        return None;
    }
    if u.scheme() == "https" {
        return Some(u);
    }
    if allow_test_http && u.scheme() == "http" && host == "127.0.0.1" {
        return Some(u);
    }
    None
}

/// OAuth 2.1 / RFC 8252 redirect URI validator (separated from webhook SSRF filter).
/// Permits: `https://`, native loopback `http://(127.0.0.1|localhost|[::1])`, and safe custom schemes (`openbot://`).
/// Rejects: userinfo, fragment (`#`), control chars/spaces, non-loopback `http://`, dangerous schemes.
pub fn ok_redirect_url(raw: &str) -> Option<Url> {
    if raw.is_empty()
        || raw.len() > 500
        || raw
            .bytes()
            .any(|b| b <= 0x1f || b == 0x7f || b.is_ascii_whitespace())
    {
        return None;
    }
    let u = Url::parse(raw).ok()?;
    if !u.username().is_empty() || u.password().is_some() || u.fragment().is_some() {
        return None;
    }
    let scheme = u.scheme().to_ascii_lowercase();
    if BLOCKED_REDIRECT_SCHEMES.contains(&scheme.as_str()) {
        return None;
    }
    if scheme == "https" {
        let has_host = u.host_str().is_some_and(|h| !h.is_empty());
        return has_host.then_some(u);
    }
    if scheme == "http" {
        let host = u.host_str()?;
        return is_loopback_host(host).then_some(u);
    }
    let valid_custom = scheme.bytes().enumerate().all(|(i, b)| {
        if i == 0 {
            b.is_ascii_lowercase()
        } else {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'.' | b'-')
        }
    });
    if valid_custom { Some(u) } else { None }
}

/// RFC 8252 §7.3 loopback redirect matching (ignores ephemeral port on loopback http).
pub fn redirect_matches(registered_uris: &[String], request_uri: &str) -> bool {
    if registered_uris.iter().any(|r| r == request_uri) {
        return true;
    }
    let Some(req_u) = ok_redirect_url(request_uri) else {
        return false;
    };
    if req_u.scheme() != "http" || !req_u.host_str().map(is_loopback_host).unwrap_or(false) {
        return false;
    }
    registered_uris.iter().any(|reg| {
        let Some(reg_u) = ok_redirect_url(reg) else {
            return false;
        };
        reg_u.scheme() == "http"
            && reg_u.host_str().map(is_loopback_host).unwrap_or(false)
            && reg_u.host_str().map(|s| s.to_ascii_lowercase())
                == req_u.host_str().map(|s| s.to_ascii_lowercase())
            && reg_u.path() == req_u.path()
            && reg_u.query() == req_u.query()
    })
}

/// Validates a set of resolved socket addresses: rejects if empty or if ANY address is non-public,
/// returning all verified public addresses for DNS-pinning via `reqwest::ClientBuilder::resolve_to_addrs`.
pub fn validate_resolved_addrs(addrs: &[SocketAddr]) -> Result<Vec<SocketAddr>, String> {
    if addrs.is_empty() {
        return Err("공개 주소가 아닙니다".to_string());
    }
    if addrs.iter().any(|sa| !is_public_ip(sa.ip())) {
        return Err("공개 주소가 아닙니다".to_string());
    }
    Ok(addrs.to_vec())
}

pub async fn resolve_and_check_public(
    url: &Url,
    allow_test_http: bool,
) -> Result<Vec<SocketAddr>, String> {
    let port = url.port_or_known_default().unwrap_or(443);
    match url.host() {
        Some(url::Host::Ipv4(v4)) => {
            let sa = SocketAddr::new(IpAddr::V4(v4), port);
            if allow_test_http && v4 == Ipv4Addr::LOCALHOST {
                return Ok(vec![sa]);
            }
            validate_resolved_addrs(&[sa])
        }
        Some(url::Host::Ipv6(v6)) => {
            let sa = SocketAddr::new(IpAddr::V6(v6), port);
            validate_resolved_addrs(&[sa])
        }
        Some(url::Host::Domain(host)) => {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
                .await
                .map_err(|e| format!("DNS 조회 실패: {e}"))?
                .collect();
            validate_resolved_addrs(&addrs)
        }
        None => Err("호스트가 없습니다".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oauth_redirect_allows_rfc8252_and_blocks_dangerous_schemes() {
        assert!(ok_redirect_url("https://app.example.com/cb").is_some());
        assert!(ok_redirect_url("http://127.0.0.1:28417/mcp-auth").is_some());
        assert!(ok_redirect_url("http://localhost:8080/cb").is_some());
        assert!(ok_redirect_url("openbot://oauth/callback").is_some());

        assert!(ok_redirect_url("http://192.168.1.5/cb").is_none());
        assert!(ok_redirect_url("http://example.com/cb").is_none());
        assert!(ok_redirect_url("javascript:alert(1)").is_none());
        assert!(ok_redirect_url("file:///etc/passwd").is_none());
        assert!(ok_redirect_url("https://user:pass@example.com/cb").is_none());
        assert!(ok_redirect_url("https://example.com/cb#frag").is_none());

        assert!(redirect_matches(
            &["http://127.0.0.1:12345/mcp-auth".to_string()],
            "http://127.0.0.1:54321/mcp-auth"
        ));
    }

    #[test]
    fn webhook_blocks_private_and_loopback_ips() {
        assert!(
            validate_webhook_url("https://signal.openbot.run/v1/webhooks/abc", false).is_some()
        );
        assert!(validate_webhook_url("http://127.0.0.1:8080/hook", false).is_none());
        assert!(validate_webhook_url("https://10.0.0.1/hook", false).is_none());
        assert!(validate_webhook_url("https://192.168.0.1/hook", false).is_none());
        assert!(validate_webhook_url("https://198.51.100.1/hook", false).is_none());
        assert!(validate_webhook_url("https://203.0.113.1/hook", false).is_none());
        assert!(validate_webhook_url("https://foo.ts.net/hook", false).is_none());
        assert!(validate_webhook_url("http://127.0.0.1:8080/hook", true).is_some());
        assert!(!is_public_ipv4(Ipv4Addr::new(192, 88, 99, 1)));
        assert!(!is_public_ipv4(Ipv4Addr::new(198, 51, 100, 10)));
        assert!(!is_public_ipv4(Ipv4Addr::new(203, 0, 113, 5)));
    }

    #[test]
    fn mixed_private_and_public_dns_answers_are_rejected() {
        let mixed = [
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 443),
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 443),
        ];
        assert!(validate_resolved_addrs(&mixed).is_err());

        let public_only = [
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1)), 443),
            SocketAddr::new(IpAddr::V6("2606:4700:4700::1111".parse().unwrap()), 443),
        ];
        assert_eq!(
            validate_resolved_addrs(&public_only).unwrap(),
            public_only.to_vec()
        );
    }

    #[tokio::test]
    async fn resolve_and_check_public_pins_addr_or_blocks_loopback() {
        let local = Url::parse("http://127.0.0.1:9999/hook").unwrap();
        assert!(resolve_and_check_public(&local, false).await.is_err());
        let pinned = resolve_and_check_public(&local, true).await.unwrap();
        assert_eq!(pinned[0].to_string(), "127.0.0.1:9999");

        let testnet2 = Url::parse("https://198.51.100.5/hook").unwrap();
        assert!(resolve_and_check_public(&testnet2, true).await.is_err());
    }
}
