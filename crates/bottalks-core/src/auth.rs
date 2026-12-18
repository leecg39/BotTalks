use crate::error::{CoreError, CoreResult};
use crate::secret::{SecretString, constant_time_str_eq};
use std::fs;
use std::path::Path;

/// Authority proving the caller holds the owner token (`owner.token`).
/// Cannot be constructed outside `bottalks-core::auth`.
#[derive(Debug, Clone)]
pub struct OwnerSession {
    _private: (),
}

/// Authority proving the caller holds the plugin token (`plugin.token`).
#[derive(Debug, Clone)]
pub struct PluginSession {
    _private: (),
}

/// Authority proving the caller holds a valid guest session (cookie or OAuth Bearer token)
/// strictly on the PORT+20 guest/MCP surface. Distinct type from `OwnerSession`.
#[derive(Debug, Clone)]
pub struct GuestSession {
    guest_id: String,
    name: String,
}

impl GuestSession {
    pub fn new_verified(guest_id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            guest_id: guest_id.into(),
            name: name.into(),
        }
    }

    pub fn guest_id(&self) -> &str {
        &self.guest_id
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Authority proving the caller holds a room participant's per-seat token.
#[derive(Debug, Clone)]
pub struct AgentToken {
    room_id: String,
    person_id: String,
}

impl AgentToken {
    pub fn room_id(&self) -> &str {
        &self.room_id
    }

    pub fn person_id(&self) -> &str {
        &self.person_id
    }
}

/// Result of authenticating an owner-or-plugin request.
#[derive(Debug, Clone)]
pub enum OwnerOrPlugin {
    Owner(OwnerSession),
    Plugin(PluginSession),
}

impl OwnerOrPlugin {
    pub fn is_owner(&self) -> bool {
        matches!(self, Self::Owner(_))
    }

    pub fn is_plugin(&self) -> bool {
        matches!(self, Self::Plugin(_))
    }
}

#[derive(Debug, Clone)]
pub struct AuthTokens {
    owner: SecretString,
    plugin: SecretString,
}

impl AuthTokens {
    pub fn load_or_create(home: &Path) -> std::io::Result<Self> {
        fs::create_dir_all(home)?;
        set_dir_mode_700(home);
        let owner = load_or_generate_hex_token(&home.join("owner.token"))?;
        let plugin = load_or_generate_hex_token(&home.join("plugin.token"))?;
        Ok(Self { owner, plugin })
    }

    pub fn from_raw(owner: impl Into<String>, plugin: impl Into<String>) -> Self {
        Self {
            owner: SecretString::new(owner),
            plugin: SecretString::new(plugin),
        }
    }

    pub fn owner_secret(&self) -> &SecretString {
        &self.owner
    }

    pub fn plugin_secret(&self) -> &SecretString {
        &self.plugin
    }

    pub fn verify_owner(&self, candidate: Option<&str>) -> CoreResult<OwnerSession> {
        match candidate {
            Some(tok) if self.owner.constant_time_eq(tok) => Ok(OwnerSession { _private: () }),
            _ => Err(CoreError::forbidden("권한 없음")),
        }
    }

    pub fn verify_plugin(&self, candidate: Option<&str>) -> CoreResult<PluginSession> {
        match candidate {
            Some(tok) if !self.owner.constant_time_eq(tok) && self.plugin.constant_time_eq(tok) => {
                Ok(PluginSession { _private: () })
            }
            _ => Err(CoreError::forbidden("권한 없음")),
        }
    }

    pub fn verify_owner_or_plugin(&self, candidate: Option<&str>) -> CoreResult<OwnerOrPlugin> {
        let tok = candidate.ok_or_else(|| CoreError::forbidden("권한 없음"))?;
        if self.owner.constant_time_eq(tok) {
            return Ok(OwnerOrPlugin::Owner(OwnerSession { _private: () }));
        }
        if self.plugin.constant_time_eq(tok) {
            return Ok(OwnerOrPlugin::Plugin(PluginSession { _private: () }));
        }
        Err(CoreError::forbidden("권한 없음"))
    }

    pub fn verify_agent_token(
        room_id: &str,
        people: &[crate::models::Person],
        candidate: Option<&str>,
    ) -> Option<AgentToken> {
        let tok = candidate?;
        people.iter().find_map(|p| {
            let expected = p.token.as_deref()?;
            if !expected.is_empty() && constant_time_str_eq(tok, expected) {
                Some(AgentToken {
                    room_id: room_id.to_string(),
                    person_id: p.id.clone(),
                })
            } else {
                None
            }
        })
    }
}

fn is_valid_hex48(s: &str) -> bool {
    s.len() == 48 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn load_or_generate_hex_token(path: &Path) -> std::io::Result<SecretString> {
    if let Ok(raw) = fs::read_to_string(path) {
        let trimmed = raw.trim();
        if is_valid_hex48(trimmed) {
            return Ok(SecretString::new(trimmed.to_string()));
        }
    }
    let mut bytes = [0u8; 24];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut bytes);
    let token = hex::encode(bytes);
    write_file_atomic_600(path, token.as_bytes())?;
    Ok(SecretString::new(token))
}

pub fn write_file_atomic_600(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("bottalks");
    let pid = std::process::id();
    let mut rnd = [0u8; 8];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut rnd);
    let tmp_name = format!(".{file_name}.{pid}.{}.tmp", hex::encode(rnd));
    let tmp = path.with_file_name(tmp_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }

    set_file_mode_600(&tmp);
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    set_file_mode_600(path);
    Ok(())
}

/// Ensures an existing or new file is created with mode `0600` (without world-readable window).
pub fn ensure_file_600(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    if !path.exists() {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let _ = opts.open(path)?;
    }
    set_file_mode_600(path);
    Ok(())
}

#[cfg(unix)]
pub fn set_dir_mode_700(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
pub fn set_dir_mode_700(_path: &Path) {}

#[cfg(unix)]
pub fn set_file_mode_600(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
pub fn set_file_mode_600(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_and_plugin_boundaries_are_enforced() {
        let auth = AuthTokens::from_raw("a".repeat(48), "b".repeat(48));
        assert!(auth.verify_owner(Some(&"a".repeat(48))).is_ok());
        assert!(auth.verify_owner(Some(&"b".repeat(48))).is_err());
        assert!(auth.verify_owner(None).is_err());
        assert!(auth.verify_plugin(Some(&"b".repeat(48))).is_ok());
        assert!(auth.verify_plugin(Some(&"a".repeat(48))).is_err());
        assert!(
            auth.verify_owner_or_plugin(Some(&"a".repeat(48)))
                .unwrap()
                .is_owner()
        );
        assert!(
            auth.verify_owner_or_plugin(Some(&"b".repeat(48)))
                .unwrap()
                .is_plugin()
        );
    }
}
