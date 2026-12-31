use crate::error::{CoreError, CoreResult};
use crate::models::deserialize_null_default;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn deserialize_null_service_prefix<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?
        .filter(|s| !s.is_empty())
        .unwrap_or_else(default_service_prefix))
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MachineConfig {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[derive(Default)]
pub struct OfficeConfig {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub enabled: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub owner: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub machines: Vec<MachineConfig>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub office: OfficeConfig,
    #[serde(
        default = "default_service_prefix",
        deserialize_with = "deserialize_null_service_prefix"
    )]
    pub service_prefix: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<bool>,
    /// How long a question waits for a computer that is off. 0 turns that off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_hours: Option<u32>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

pub const DEFAULT_HOLD_HOURS: u32 = 24;
const HOLD_HOURS: [u32; 5] = [0, 1, 8, 24, 72];

fn default_service_prefix() -> String {
    "com.bottalks.".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            owner: String::new(),
            machines: Vec::new(),
            office: OfficeConfig::default(),
            service_prefix: default_service_prefix(),
            app: None,
            auto_update: None,
            hold_hours: None,
            extra: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseBrand {
    pub name: String,
    pub artifact: String,
    pub display_name: String,
    pub display_name_en: String,
    pub version: String,
}

impl Default for ReleaseBrand {
    fn default() -> Self {
        Self {
            name: "bottalks".to_string(),
            artifact: "bottalks".to_string(),
            display_name: "봇톡스(BotTalkS)".to_string(),
            display_name_en: "BotTalks".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub home: PathBuf,
    pub port: u16,
    pub rport: u16,
    pub web_port: u16,
}

impl AppPaths {
    pub fn resolve(home_override: Option<PathBuf>, port_override: Option<u16>) -> Self {
        let home = home_override
            .or_else(|| std::env::var_os("AGENTTALK_HOME").map(PathBuf::from))
            .unwrap_or_else(|| default_home_dir().join(".bottalks"));
        let port = port_override
            .or_else(|| {
                std::env::var("AGENTTALK_PORT")
                    .ok()
                    .and_then(|v| v.parse::<u16>().ok())
                    .filter(|&p| (1..=65500).contains(&p))
            })
            .unwrap_or(49610);
        Self {
            home,
            port,
            rport: port.saturating_add(1),
            web_port: port.saturating_add(20),
        }
    }

    pub fn db_path(&self) -> PathBuf {
        self.home.join("bottalks.db")
    }

    pub fn media_dir(&self) -> PathBuf {
        self.home.join("media")
    }

    pub fn rooms_dir(&self) -> PathBuf {
        self.home.join("rooms")
    }

    pub fn config_path(&self) -> PathBuf {
        self.home.join("config.json")
    }
}

pub fn default_home_dir() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }
}

pub fn load_config(home: &Path) -> AppConfig {
    let path = home.join("config.json");
    match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => AppConfig::default(),
    }
}

pub fn save_config(home: &Path, cfg: &AppConfig) -> std::io::Result<()> {
    let raw = serde_json::to_string_pretty(cfg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    crate::auth::write_file_atomic_600(&home.join("config.json"), raw.as_bytes())
}

/// Saves the hold time. A config file that cannot be read stays as it is.
pub fn save_hold_hours(home: &Path, hours: u32) -> CoreResult<()> {
    if !HOLD_HOURS.contains(&hours) {
        return Err(CoreError::bad("고를 수 없는 보관 시간입니다"));
    }
    let unread = || CoreError::bad("설정 파일을 읽지 못해 건드리지 않았습니다");
    let mut cfg = match fs::read_to_string(home.join("config.json")) {
        Ok(raw) => serde_json::from_str(&raw).map_err(|_| unread())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => AppConfig::default(),
        Err(_) => return Err(unread()),
    };
    cfg.hold_hours = Some(hours);
    save_config(home, &cfg).map_err(|e| CoreError::internal(e.to_string()))
}

pub fn owner_name(cfg: &AppConfig, lang: &str) -> String {
    let trimmed = cfg.owner.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    if lang == "en" {
        "the room owner".to_string()
    } else {
        "방 주인".to_string()
    }
}

/// Non-secret SHA-256 prefix identifying a BotTalkS data home directory so local CLI clients can
/// verify they are talking to the instance for their own `--home` without leaking filesystem paths.
pub fn home_fingerprint(home: &Path) -> String {
    use sha2::{Digest, Sha256};
    let canonical = fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    hex::encode(&digest[..8])
}
