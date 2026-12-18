use crate::auth::{set_dir_mode_700, set_file_mode_600, write_file_atomic_600};
use crate::error::{CoreError, CoreResult};
use crate::models::{now_ms, ProfileEntry, Room, SelfChatNote, SelfChatState};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// SQLite-backed persistence layer (WAL mode, 0600 permissions) that also stays compatible
/// with legacy `~/.bottalks` JSON files so existing data is preserved safely.
pub struct Store {
    home: PathBuf,
    db_path: PathBuf,
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(home: &Path) -> CoreResult<Self> {
        fs::create_dir_all(home).map_err(|e| CoreError::internal(format!("홈 폴더 생성 실패: {e}")))?;
        set_dir_mode_700(home);
        fs::create_dir_all(home.join("media"))
            .map_err(|e| CoreError::internal(format!("미디어 폴더 생성 실패: {e}")))?;
        set_dir_mode_700(&home.join("media"));
        fs::create_dir_all(home.join("rooms"))
            .map_err(|e| CoreError::internal(format!("방 폴더 생성 실패: {e}")))?;
        set_dir_mode_700(&home.join("rooms"));

        let db_path = home.join("bottalks.db");
        let existed = db_path.exists();
        let conn = Connection::open(&db_path)
            .map_err(|e| CoreError::internal(format!("SQLite 열기 실패: {e}")))?;
        set_file_mode_600(&db_path);
        init_schema(&conn)?;

        let store = Self {
            home: home.to_path_buf(),
            db_path,
            conn: Mutex::new(conn),
        };
        if !existed {
            // Non-destructive initial import of existing JSON files into SQLite
            let _ = store.import_legacy_json_if_empty();
        }
        Ok(store)
    }

    pub fn open_at(home: &Path, db_path: &Path) -> CoreResult<Self> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| CoreError::internal(format!("DB 폴더 생성 실패: {e}")))?;
        }
        let conn = Connection::open(db_path)
            .map_err(|e| CoreError::internal(format!("SQLite 열기 실패: {e}")))?;
        set_file_mode_600(db_path);
        init_schema(&conn)?;
        Ok(Self {
            home: home.to_path_buf(),
            db_path: db_path.to_path_buf(),
            conn: Mutex::new(conn),
        })
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn load_all_rooms(&self) -> CoreResult<Vec<Room>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT json FROM rooms")
            .map_err(|e| CoreError::internal(format!("방 조회 준비 실패: {e}")))?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| CoreError::internal(format!("방 조회 실패: {e}")))?;
        let mut out = Vec::new();
        for row in rows {
            if let Ok(raw) = row
                && let Ok(room) = serde_json::from_str::<Room>(&raw) {
                    out.push(room);
                }
        }
        Ok(out)
    }

    pub fn save_room(&self, room: &Room) -> CoreResult<()> {
        let raw = serde_json::to_string(room)
            .map_err(|e| CoreError::internal(format!("방 직렬화 실패: {e}")))?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO rooms (id, json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
            params![room.id, raw, now_ms()],
        )
        .map_err(|e| CoreError::internal(format!("방 저장 실패: {e}")))?;
        Ok(())
    }

    pub fn delete_room(&self, id: &str) -> CoreResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM rooms WHERE id = ?1", params![id])
            .map_err(|e| CoreError::internal(format!("방 삭제 실패: {e}")))?;
        Ok(())
    }

    pub fn load_self_chat(&self) -> CoreResult<SelfChatState> {
        let conn = self.conn.lock().unwrap();
        let version: u64 = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'self_chat_version'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| CoreError::internal(format!("메모 버전 조회 실패: {e}")))?
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let mut stmt = conn
            .prepare(
                "SELECT id, text, at_ms, drafts_json, attachments_json
                 FROM self_chat_notes ORDER BY at_ms ASC",
            )
            .map_err(|e| CoreError::internal(format!("메모 조회 준비 실패: {e}")))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .map_err(|e| CoreError::internal(format!("메모 조회 실패: {e}")))?;
        let mut notes = Vec::new();
        for (id, text, at, drafts_json, attachments_json) in rows.flatten() {
            let drafts = serde_json::from_str(&drafts_json).unwrap_or_default();
            let attachments = serde_json::from_str(&attachments_json).unwrap_or_default();
            notes.push(SelfChatNote {
                id,
                text,
                at,
                drafts,
                attachments,
            });
        }
        Ok(SelfChatState { version, notes })
    }

    pub fn save_self_chat(&self, state: &SelfChatState) -> CoreResult<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::internal(format!("트랜잭션 시작 실패: {e}")))?;
        tx.execute("DELETE FROM self_chat_notes", [])
            .map_err(|e| CoreError::internal(format!("메모 갱신 실패: {e}")))?;
        for note in &state.notes {
            let drafts_json = serde_json::to_string(&note.drafts).unwrap_or_else(|_| "{}".into());
            let attachments_json =
                serde_json::to_string(&note.attachments).unwrap_or_else(|_| "[]".into());
            tx.execute(
                "INSERT INTO self_chat_notes (id, text, at_ms, drafts_json, attachments_json)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![note.id, note.text, note.at, drafts_json, attachments_json],
            )
            .map_err(|e| CoreError::internal(format!("메모 저장 실패: {e}")))?;
        }
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('self_chat_version', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![state.version.to_string()],
        )
        .map_err(|e| CoreError::internal(format!("메모 버전 저장 실패: {e}")))?;
        tx.commit()
            .map_err(|e| CoreError::internal(format!("트랜잭션 커밋 실패: {e}")))?;
        Ok(())
    }

    pub fn load_profiles(&self) -> CoreResult<BTreeMap<String, ProfileEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT key, json FROM profiles")
            .map_err(|e| CoreError::internal(format!("프로필 조회 실패: {e}")))?;
        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .map_err(|e| CoreError::internal(format!("프로필 읽기 실패: {e}")))?;
        let mut out = BTreeMap::new();
        for row in rows {
            if let Ok((k, raw)) = row
                && let Ok(entry) = serde_json::from_str::<ProfileEntry>(&raw) {
                    out.insert(k, entry);
                }
        }
        Ok(out)
    }

    pub fn save_profile(&self, key: &str, entry: &ProfileEntry) -> CoreResult<()> {
        let raw = serde_json::to_string(entry)
            .map_err(|e| CoreError::internal(format!("프로필 직렬화 실패: {e}")))?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO profiles (key, json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
            params![key, raw, now_ms()],
        )
        .map_err(|e| CoreError::internal(format!("프로필 저장 실패: {e}")))?;
        Ok(())
    }

    pub fn load_kv(&self, key: &str) -> CoreResult<Option<Value>> {
        let conn = self.conn.lock().unwrap();
        let raw = conn
            .query_row("SELECT json FROM kv_store WHERE key = ?1", params![key], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map_err(|e| CoreError::internal(format!("KV 조회 실패: {e}")))?;
        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn save_kv(&self, key: &str, value: &Value) -> CoreResult<()> {
        let raw = serde_json::to_string(value)
            .map_err(|e| CoreError::internal(format!("KV 직렬화 실패: {e}")))?;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO kv_store (key, json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
            params![key, raw, now_ms()],
        )
        .map_err(|e| CoreError::internal(format!("KV 저장 실패: {e}")))?;
        Ok(())
    }

    pub fn delete_kv(&self, key: &str) -> CoreResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM kv_store WHERE key = ?1", params![key])
            .map_err(|e| CoreError::internal(format!("KV 삭제 실패: {e}")))?;
        Ok(())
    }

    pub fn load_order(&self) -> Vec<String> {
        if let Ok(Some(v)) = self.load_kv("order")
            && let Some(arr) = v.get("ids").and_then(|x| x.as_array()) {
                return arr
                    .iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect();
            }
        Vec::new()
    }

    pub fn save_order(&self, ids: &[String]) -> CoreResult<()> {
        let val = serde_json::json!({ "ids": ids });
        self.save_kv("order", &val)?;
        let _ = write_file_atomic_600(
            &self.home.join("order.json"),
            serde_json::to_string(&val).unwrap_or_default().as_bytes(),
        );
        Ok(())
    }

    /// Reads legacy JSON files from `self.home` into SQLite without modifying the originals.
    pub fn import_legacy_json_if_empty(&self) -> CoreResult<()> {
        let rooms_dir = self.home.join("rooms");
        if rooms_dir.is_dir()
            && let Ok(entries) = fs::read_dir(&rooms_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("json")
                        && let Ok(raw) = fs::read_to_string(&path)
                            && let Ok(room) = serde_json::from_str::<Room>(&raw) {
                                let _ = self.save_room(&room);
                            }
                }
            }
        if let Ok(raw) = fs::read_to_string(self.home.join("self-chat.json"))
            && let Ok(sc) = serde_json::from_str::<SelfChatState>(&raw) {
                let _ = self.save_self_chat(&sc);
            }
        if let Ok(raw) = fs::read_to_string(self.home.join("profiles.json"))
            && let Ok(map) = serde_json::from_str::<BTreeMap<String, ProfileEntry>>(&raw) {
                for (k, v) in map {
                    let _ = self.save_profile(&k, &v);
                }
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
            if let Ok(raw) = fs::read_to_string(self.home.join(file))
                && let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    let _ = self.save_kv(key, &val);
                }
        }
        Ok(())
    }
}

fn init_schema(conn: &Connection) -> CoreResult<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         CREATE TABLE IF NOT EXISTS rooms (
             id TEXT PRIMARY KEY,
             json TEXT NOT NULL,
             updated_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS self_chat_notes (
             id TEXT PRIMARY KEY,
             text TEXT NOT NULL,
             at_ms INTEGER NOT NULL,
             drafts_json TEXT NOT NULL,
             attachments_json TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS profiles (
             key TEXT PRIMARY KEY,
             json TEXT NOT NULL,
             updated_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS kv_store (
             key TEXT PRIMARY KEY,
             json TEXT NOT NULL,
             updated_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS meta (
             key TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );",
    )
    .map_err(|e| CoreError::internal(format!("SQLite 스키마 초기화 실패: {e}")))?;
    Ok(())
}
