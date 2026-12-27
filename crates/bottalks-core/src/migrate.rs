use crate::auth::{set_dir_mode_700, write_file_atomic_600};
use crate::error::{CoreError, CoreResult};
use crate::models::{ProfileEntry, SelfChatState, parse_room_json};
use crate::store::Store;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Verification report emitted by `bottalks migrate`. Contains counts & booleans ONLY;
/// never includes tokens, passwords, or secrets.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationReport {
    pub dry_run: bool,
    pub source_dir: String,
    pub backup_dir: Option<String>,
    pub target_db: String,
    pub rooms_source: usize,
    pub rooms_migrated: usize,
    pub messages_source: usize,
    pub messages_migrated: usize,
    pub self_chat_notes_source: usize,
    pub self_chat_notes_migrated: usize,
    pub self_chat_drafts_source: usize,
    pub self_chat_drafts_migrated: usize,
    pub profiles_source: usize,
    pub profiles_migrated: usize,
    pub media_files: usize,
    pub has_config: bool,
    pub has_owner_token: bool,
    pub has_plugin_token: bool,
    pub has_web_config: bool,
    pub has_openbot_config: bool,
    pub has_push_config: bool,
    pub verified: bool,
    pub warnings: Vec<String>,
}

pub fn migrate_home(
    source_dir: &Path,
    target_db: Option<&Path>,
    dry_run: bool,
) -> CoreResult<MigrationReport> {
    if !source_dir.is_dir() {
        return Err(CoreError::not_found(format!(
            "원본 데이터 폴더를 찾을 수 없습니다: {}",
            source_dir.display()
        )));
    }
    let db_path = target_db
        .map(PathBuf::from)
        .unwrap_or_else(|| source_dir.join("bottalks.db"));

    let mut warnings = Vec::new();
    let mut rooms = Vec::new();
    let rooms_dir = source_dir.join("rooms");
    if rooms_dir.is_dir() {
        for entry in fs::read_dir(&rooms_dir)
            .map_err(|e| CoreError::internal(format!("rooms 폴더 읽기 실패: {e}")))?
            .flatten()
        {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            match fs::read_to_string(&p)
                .ok()
                .and_then(|s| parse_room_json(&s).ok())
            {
                Some(r) => rooms.push(r),
                None => warnings.push(format!(
                    "방 파일 파싱 건너뜀: {}",
                    p.file_name().unwrap_or_default().to_string_lossy()
                )),
            }
        }
    }

    let messages_source: usize = rooms.iter().map(|r| r.messages.len()).sum();

    let mut parse_errors = !warnings.is_empty();
    let self_chat_path = source_dir.join("self-chat.json");
    let self_chat: Option<SelfChatState> = if self_chat_path.is_file() {
        match fs::read_to_string(&self_chat_path)
            .ok()
            .and_then(|s| serde_json::from_str::<SelfChatState>(&s).ok())
        {
            Some(sc) => Some(sc),
            None => {
                parse_errors = true;
                warnings.push("self-chat.json 파싱 실패".to_string());
                None
            }
        }
    } else {
        None
    };
    let self_chat_notes_source = self_chat.as_ref().map(|s| s.notes.len()).unwrap_or(0);
    let self_chat_drafts_source: usize = self_chat
        .as_ref()
        .map(|s| s.notes.iter().map(|n| n.drafts.len()).sum())
        .unwrap_or(0);

    let profiles_path = source_dir.join("profiles.json");
    let profiles: BTreeMap<String, ProfileEntry> = if profiles_path.is_file() {
        match fs::read_to_string(&profiles_path)
            .ok()
            .and_then(|s| serde_json::from_str::<BTreeMap<String, ProfileEntry>>(&s).ok())
        {
            Some(p) => p,
            None => {
                parse_errors = true;
                warnings.push("profiles.json 파싱 실패".to_string());
                BTreeMap::new()
            }
        }
    } else {
        BTreeMap::new()
    };

    let media_dir = source_dir.join("media");
    let media_files = if media_dir.is_dir() {
        fs::read_dir(&media_dir)
            .map(|it| it.flatten().filter(|e| e.path().is_file()).count())
            .unwrap_or(0)
    } else {
        0
    };

    let has_config = source_dir.join("config.json").is_file();
    let has_owner_token = source_dir.join("owner.token").is_file();
    let has_plugin_token = source_dir.join("plugin.token").is_file();
    let has_web_config = source_dir.join("web.json").is_file();
    let has_openbot_config = source_dir.join("openbot.json").is_file();
    let has_push_config = source_dir.join("self-chat-push.json").is_file();

    if dry_run {
        return Ok(MigrationReport {
            dry_run: true,
            source_dir: source_dir.display().to_string(),
            backup_dir: None,
            target_db: db_path.display().to_string(),
            rooms_source: rooms.len(),
            rooms_migrated: 0,
            messages_source,
            messages_migrated: 0,
            self_chat_notes_source,
            self_chat_notes_migrated: 0,
            self_chat_drafts_source,
            self_chat_drafts_migrated: 0,
            profiles_source: profiles.len(),
            profiles_migrated: 0,
            media_files,
            has_config,
            has_owner_token,
            has_plugin_token,
            has_web_config,
            has_openbot_config,
            has_push_config,
            verified: !parse_errors,
            warnings,
        });
    }

    // Never overwrite a populated SQLite database with stale legacy JSON snapshots.
    if db_path.exists() {
        let existing = Store::open_at(source_dir, &db_path)?;
        if !existing.is_empty()? {
            return Err(CoreError::bad(format!(
                "대상 SQLite 데이터베이스({})에 이미 데이터가 있습니다. 최신 대화와 메모 유실을 막기 위해 덮어쓰기를 중단했습니다.",
                db_path.display()
            )));
        }
    }

    // Step 1: Full backup before writing SQLite (skip existing `backups/` and `app/` to avoid recursion)
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let backups_root = source_dir.join("backups");
    fs::create_dir_all(&backups_root)
        .map_err(|e| CoreError::internal(format!("백업 상위 폴더 생성 실패: {e}")))?;
    set_dir_mode_700(&backups_root);
    let backup_dir = backups_root.join(format!("pre-rust-{stamp}"));
    copy_data_backup(source_dir, &backup_dir)?;

    // Step 2: Write into SQLite
    let store = Store::open_at(source_dir, &db_path)?;
    for room in &rooms {
        store.save_room(room)?;
    }
    if let Some(ref sc) = self_chat {
        store.save_self_chat(sc)?;
    }
    for (k, v) in &profiles {
        store.save_profile(k, v)?;
    }
    for (file, key) in [
        ("order.json", "order"),
        ("config.json", "config"),
        ("web.json", "web"),
        ("guest-mcp.json", "guest_mcp"),
        ("openbot.json", "openbot"),
        ("openbot-state.json", "openbot_state"),
        ("tailscale.json", "tailscale"),
        ("self-chat-push.json", "self_chat_push"),
    ] {
        if let Ok(raw) = fs::read_to_string(source_dir.join(file))
            && let Ok(val) = serde_json::from_str::<Value>(&raw)
        {
            store.save_kv(key, &val)?;
        }
    }

    // Step 3: Read back from SQLite and cross-check every metric
    let loaded_rooms = store.load_all_rooms()?;
    let messages_migrated: usize = loaded_rooms.iter().map(|r| r.messages.len()).sum();
    let loaded_sc = store.load_self_chat()?;
    let self_chat_drafts_migrated: usize = loaded_sc.notes.iter().map(|n| n.drafts.len()).sum();
    let loaded_profiles = store.load_profiles()?;

    let verified = !parse_errors
        && loaded_rooms.len() == rooms.len()
        && messages_migrated == messages_source
        && loaded_sc.notes.len() == self_chat_notes_source
        && self_chat_drafts_migrated == self_chat_drafts_source
        && loaded_profiles.len() == profiles.len();

    Ok(MigrationReport {
        dry_run: false,
        source_dir: source_dir.display().to_string(),
        backup_dir: Some(backup_dir.display().to_string()),
        target_db: db_path.display().to_string(),
        rooms_source: rooms.len(),
        rooms_migrated: loaded_rooms.len(),
        messages_source,
        messages_migrated,
        self_chat_notes_source,
        self_chat_notes_migrated: loaded_sc.notes.len(),
        self_chat_drafts_source,
        self_chat_drafts_migrated,
        profiles_source: profiles.len(),
        profiles_migrated: loaded_profiles.len(),
        media_files,
        has_config,
        has_owner_token,
        has_plugin_token,
        has_web_config,
        has_openbot_config,
        has_push_config,
        verified,
        warnings,
    })
}

fn copy_data_backup(src: &Path, dst: &Path) -> CoreResult<()> {
    fs::create_dir_all(dst)
        .map_err(|e| CoreError::internal(format!("백업 폴더 생성 실패: {e}")))?;
    set_dir_mode_700(dst);
    for entry in fs::read_dir(src)
        .map_err(|e| CoreError::internal(format!("백업 원본 읽기 실패: {e}")))?
        .flatten()
    {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if matches!(
            name_str.as_ref(),
            "backups" | "app" | "bin" | "bottalks.db" | "bottalks.db-wal" | "bottalks.db-shm"
        ) || name_str.ends_with(".log")
            || name_str.ends_with(".out")
            || name_str.ends_with(".pid")
        {
            continue;
        }
        let from = entry.path();
        let to = dst.join(&name);
        if from.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if from.is_file() {
            copy_file_600(&from, &to)
                .map_err(|e| CoreError::internal(format!("파일 백업 실패({name_str}): {e}")))?;
        }
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> CoreResult<()> {
    fs::create_dir_all(dst)
        .map_err(|e| CoreError::internal(format!("하위 백업 폴더 생성 실패: {e}")))?;
    set_dir_mode_700(dst);
    for entry in fs::read_dir(src)
        .map_err(|e| CoreError::internal(format!("하위 폴더 읽기 실패: {e}")))?
        .flatten()
    {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else if from.is_file() {
            copy_file_600(&from, &to)
                .map_err(|e| CoreError::internal(format!("하위 파일 백업 실패: {e}")))?;
        }
    }
    Ok(())
}

fn copy_file_600(from: &Path, to: &Path) -> std::io::Result<()> {
    let bytes = fs::read(from)?;
    write_file_atomic_600(to, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::room_logic::{NewChatMember, chat_tell, new_chat};

    #[test]
    fn migrate_creates_backup_converts_sqlite_and_masks_secrets() {
        let dir = std::env::temp_dir().join(format!("bottalks-mig-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("rooms")).unwrap();
        fs::create_dir_all(dir.join("media")).unwrap();
        fs::write(dir.join("owner.token"), "a".repeat(48)).unwrap();
        fs::write(dir.join("plugin.token"), "b".repeat(48)).unwrap();
        fs::write(
            dir.join("config.json"),
            r#"{"owner":"지수님","machines":[]}"#,
        )
        .unwrap();

        let mut room = new_chat(vec![NewChatMember {
            name: "안나".into(),
            machine: "tool".into(),
            session_id: Some("g1".into()),
            app_id: None,
            bridge: None,
            orca: None,
            remote: None,
            harness: Some("grok".into()),
            mux: Some("웹 연결".into()),
        }]);
        chat_tell(&mut room, "안녕하세요", None, None).unwrap();
        fs::write(
            dir.join("rooms").join(format!("{}.json", room.id)),
            serde_json::to_string(&room).unwrap(),
        )
        .unwrap();
        fs::write(
            dir.join("self-chat.json"),
            r#"{"version":2,"notes":[{"id":"11111111-2222-3333-4444-555555555555","text":"메모1","at":1700000000000,"drafts":{"blog":{"text":"초안","revision":1}}}]}"#,
        )
        .unwrap();
        fs::write(
            dir.join("profiles.json"),
            r#"{"grok":{"name":"안나","avatar":"abc.png"}}"#,
        )
        .unwrap();
        fs::write(dir.join("media").join("abc.png"), b"fakepng").unwrap();

        let report = migrate_home(&dir, None, false).unwrap();
        assert!(report.verified);
        assert_eq!(report.rooms_migrated, 1);
        assert_eq!(report.messages_migrated, 1);
        assert_eq!(report.self_chat_notes_migrated, 1);
        assert_eq!(report.self_chat_drafts_migrated, 1);
        assert_eq!(report.profiles_migrated, 1);
        assert_eq!(report.media_files, 1);
        assert!(report.has_owner_token);
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains(&"a".repeat(48)));
        assert!(!json.contains(&"b".repeat(48)));
        assert!(
            PathBuf::from(report.backup_dir.unwrap())
                .join("owner.token")
                .is_file()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrate_dry_run_makes_no_writes_and_corrupt_json_fails_verification() {
        let dir = std::env::temp_dir().join(format!("bottalks-mig-edge-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("self-chat.json"), "{ broken json").unwrap();

        let dry = migrate_home(&dir, None, true).unwrap();
        assert!(dry.dry_run);
        assert!(!dry.verified);
        assert!(!dry.warnings.is_empty());
        assert!(!dir.join("bottalks.db").exists());
        assert!(!dir.join("backups").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrate_refuses_to_overwrite_populated_sqlite_database() {
        let dir = std::env::temp_dir().join(format!("bottalks-mig-guard-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("rooms")).unwrap();
        fs::write(
            dir.join("self-chat.json"),
            r#"{"version":1,"notes":[{"id":"11111111-2222-3333-4444-555555555555","text":"구버전 메모","at":1700000000000,"drafts":{}}]}"#,
        )
        .unwrap();

        let store = Store::open(&dir).unwrap();
        store
            .save_self_chat(&SelfChatState {
                version: 5,
                notes: vec![crate::models::SelfChatNote {
                    id: "22222222-3333-4444-5555-666666666666".into(),
                    text: "최신 SQLite 메모".into(),
                    at: 1800000000000,
                    drafts: BTreeMap::new(),
                    attachments: Vec::new(),
                }],
            })
            .unwrap();
        drop(store);

        assert!(migrate_home(&dir, None, true).is_ok());
        let err = migrate_home(&dir, None, false).unwrap_err();
        assert_eq!(err.status, 400);
        let preserved = Store::open(&dir).unwrap().load_self_chat().unwrap();
        assert_eq!(preserved.version, 5);
        assert_eq!(preserved.notes.len(), 1);
        assert_eq!(preserved.notes[0].text, "최신 SQLite 메모");
        let _ = fs::remove_dir_all(&dir);
    }
}
