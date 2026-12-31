use crate::auth::{ensure_file_600, set_dir_mode_700, set_file_mode_600, write_file_atomic_600};
use crate::error::{CoreError, CoreResult};
use crate::models::{ProfileEntry, Room, SelfChatNote, SelfChatState, now_ms, parse_room_json};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

fn tighten_sqlite_sidecars(db_path: &Path) {
    set_file_mode_600(db_path);
    let mut wal = db_path.as_os_str().to_os_string();
    wal.push("-wal");
    let wal_path = PathBuf::from(wal);
    if wal_path.exists() {
        set_file_mode_600(&wal_path);
    }
    let mut shm = db_path.as_os_str().to_os_string();
    shm.push("-shm");
    let shm_path = PathBuf::from(shm);
    if shm_path.exists() {
        set_file_mode_600(&shm_path);
    }
}

/// A project-scoped snapshot, including roots that have only history after unlink.
pub struct DevelopmentRecord {
    pub key: String,
    pub binding: Option<String>,
    pub history: Option<String>,
    pub pilot: Option<String>,
}

/// SQLite-backed persistence layer (WAL mode, 0600 permissions) that also stays compatible
/// with legacy `~/.bottalks` JSON files so existing data is preserved safely.
pub struct Store {
    home: PathBuf,
    db_path: PathBuf,
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(home: &Path) -> CoreResult<Self> {
        fs::create_dir_all(home)
            .map_err(|e| CoreError::internal(format!("홈 폴더 생성 실패: {e}")))?;
        set_dir_mode_700(home);
        fs::create_dir_all(home.join("media"))
            .map_err(|e| CoreError::internal(format!("미디어 폴더 생성 실패: {e}")))?;
        set_dir_mode_700(&home.join("media"));
        fs::create_dir_all(home.join("rooms"))
            .map_err(|e| CoreError::internal(format!("방 폴더 생성 실패: {e}")))?;
        set_dir_mode_700(&home.join("rooms"));

        let db_path = home.join("bottalks.db");
        ensure_file_600(&db_path)
            .map_err(|e| CoreError::internal(format!("SQLite 파일 생성 실패: {e}")))?;
        let conn = Connection::open(&db_path)
            .map_err(|e| CoreError::internal(format!("SQLite 열기 실패: {e}")))?;
        init_schema(&conn)?;
        tighten_sqlite_sidecars(&db_path);

        let store = Self {
            home: home.to_path_buf(),
            db_path,
            conn: Mutex::new(conn),
        };
        if store.is_empty().unwrap_or(false)
            && !store.has_legacy_import_marker()
            && let Err(e) = store.import_legacy_json_if_empty()
        {
            eprintln!("bottalks-core: 레거시 JSON 자동 이관 실패: {e}");
        }
        Ok(store)
    }

    pub fn open_at(home: &Path, db_path: &Path) -> CoreResult<Self> {
        if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            let parent_existed = parent.exists();
            fs::create_dir_all(parent)
                .map_err(|e| CoreError::internal(format!("DB 폴더 생성 실패: {e}")))?;
            if !parent_existed || parent == home {
                set_dir_mode_700(parent);
            }
        }
        ensure_file_600(db_path)
            .map_err(|e| CoreError::internal(format!("SQLite 파일 생성 실패: {e}")))?;
        let conn = Connection::open(db_path)
            .map_err(|e| CoreError::internal(format!("SQLite 열기 실패: {e}")))?;
        init_schema(&conn)?;
        tighten_sqlite_sidecars(db_path);
        Ok(Self {
            home: home.to_path_buf(),
            db_path: db_path.to_path_buf(),
            conn: Mutex::new(conn),
        })
    }

    pub fn is_empty(&self) -> CoreResult<bool> {
        let conn = self.conn.lock().unwrap();
        let total: i64 = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM rooms)
                      + (SELECT COUNT(*) FROM self_chat_notes)
                      + (SELECT COUNT(*) FROM profiles)
                      + (SELECT COUNT(*) FROM kv_store)
                      + (SELECT COUNT(*) FROM meta)",
                [],
                |r| r.get(0),
            )
            .map_err(|e| CoreError::internal(format!("DB 상태 조회 실패: {e}")))?;
        Ok(total == 0)
    }

    fn has_legacy_import_marker(&self) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT value FROM meta WHERE key = 'legacy_imported'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
        .as_deref()
            == Some("1")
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
        for raw in rows.flatten() {
            match parse_room_json(&raw) {
                Ok(room) => out.push(room),
                Err(e) => eprintln!("bottalks-core: 손상된 방 레코드 건너뜀: {e}"),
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
        tighten_sqlite_sidecars(&self.db_path);
        Ok(())
    }

    pub fn delete_room(&self, id: &str) -> CoreResult<()> {
        let mut conn = self.conn.lock().unwrap();
        let failure = |e| CoreError::internal(format!("방 삭제 실패: {e}"));
        let tx = conn.transaction().map_err(failure)?;
        tx.execute("DELETE FROM rooms WHERE id = ?1", params![id])
            .map_err(failure)?;
        // Remove this room's T3 metadata in the same transaction, across all projects.
        tx.execute(
            "DELETE FROM kv_store WHERE instr(key, ?1) = 1",
            params![format!("t3:{}:", hex::encode(id))],
        )
        .map_err(failure)?;
        tx.commit().map_err(failure)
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
        for row in rows {
            let (id, text, at, drafts_json, attachments_json) =
                row.map_err(|e| CoreError::internal(format!("메모 행 읽기 실패: {e}")))?;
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
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| CoreError::internal(format!("프로필 읽기 실패: {e}")))?;
        let mut out = BTreeMap::new();
        for (k, raw) in rows.flatten() {
            match serde_json::from_str::<ProfileEntry>(&raw) {
                Ok(entry) => {
                    out.insert(k, entry);
                }
                Err(e) => eprintln!("bottalks-core: 손상된 프로필({k}) 건너뜀: {e}"),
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

    pub fn development_records(
        &self,
        suffix: &str,
        limit: u32,
    ) -> CoreResult<Vec<DevelopmentRecord>> {
        let conn = self.conn.lock().unwrap();
        let query = || -> rusqlite::Result<Vec<DevelopmentRecord>> {
            // Join both values in one SQLite snapshot, without reading any chat messages.
            let mut stmt = conn.prepare(
                "WITH roots AS (
                    SELECT CASE WHEN substr(key,-length(?1)-8)=?1||':history' THEN substr(key,1,length(key)-8)
                                WHEN substr(key,-length(?1)-6)=?1||':pilot' THEN substr(key,1,length(key)-6)
                                ELSE key END AS root, updated_at
                    FROM kv_store WHERE key GLOB 't3:*'
                ), recent AS (
                    SELECT root, MAX(updated_at) AS last FROM roots
                    WHERE substr(root,-length(?1))=?1 GROUP BY root
                    ORDER BY last DESC, root LIMIT ?2
                )
                SELECT r.root, b.json, h.json, p.json FROM recent r
                LEFT JOIN kv_store b ON b.key=r.root
                LEFT JOIN kv_store h ON h.key=r.root||':history'
                LEFT JOIN kv_store p ON p.key=r.root||':pilot'
                ORDER BY r.last DESC, r.root",
            )?;
            stmt.query_map(params![suffix, limit], |row| {
                Ok(DevelopmentRecord {
                    key: row.get(0)?,
                    binding: row.get(1)?,
                    history: row.get(2)?,
                    pilot: row.get(3)?,
                })
            })?
            .collect()
        };
        query().map_err(|_| CoreError::internal("개발센터 기록을 읽지 못했습니다."))
    }

    pub fn load_kv(&self, key: &str) -> CoreResult<Option<Value>> {
        let conn = self.conn.lock().unwrap();
        let raw = conn
            .query_row(
                "SELECT json FROM kv_store WHERE key = ?1",
                params![key],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(|e| CoreError::internal(format!("KV 조회 실패: {e}")))?;
        raw.map(|s| {
            serde_json::from_str(&s)
                .map_err(|e| CoreError::internal(format!("KV JSON 파싱 실패({key}): {e}")))
        })
        .transpose()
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
            && let Some(arr) = v.get("ids").and_then(|x| x.as_array())
        {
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

    /// Reads legacy JSON files from `self.home` into SQLite atomically without modifying the originals.
    pub fn import_legacy_json_if_empty(&self) -> CoreResult<()> {
        let mut rooms_to_import = Vec::new();
        let rooms_dir = self.home.join("rooms");
        if rooms_dir.is_dir()
            && let Ok(entries) = fs::read_dir(&rooms_dir)
        {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("json")
                    && let Ok(raw) = fs::read_to_string(&path)
                {
                    match parse_room_json(&raw) {
                        Ok(room) => {
                            let serialized = serde_json::to_string(&room).map_err(|e| {
                                CoreError::internal(format!("레거시 방 직렬화 실패: {e}"))
                            })?;
                            rooms_to_import.push((room.id, serialized));
                        }
                        Err(e) => eprintln!(
                            "bottalks-core: 레거시 방 파일({}) 파싱 실패: {e}",
                            path.display()
                        ),
                    }
                }
            }
        }
        let self_chat = fs::read_to_string(self.home.join("self-chat.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<SelfChatState>(&raw).ok());
        let profiles = fs::read_to_string(self.home.join("profiles.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<BTreeMap<String, ProfileEntry>>(&raw).ok())
            .unwrap_or_default();
        let mut kvs = Vec::new();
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
                && let Ok(val) = serde_json::from_str::<Value>(&raw)
                && let Ok(json_str) = serde_json::to_string(&val)
            {
                kvs.push((key, json_str));
            }
        }

        let now = now_ms();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn
            .transaction()
            .map_err(|e| CoreError::internal(format!("레거시 이관 트랜잭션 시작 실패: {e}")))?;
        for (id, raw) in rooms_to_import {
            tx.execute(
                "INSERT INTO rooms (id, json, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
                params![id, raw, now],
            )
            .map_err(|e| CoreError::internal(format!("레거시 방 이관 실패: {e}")))?;
        }
        if let Some(sc) = self_chat {
            tx.execute("DELETE FROM self_chat_notes", [])
                .map_err(|e| CoreError::internal(format!("레거시 메모 초기화 실패: {e}")))?;
            for note in &sc.notes {
                let drafts_json =
                    serde_json::to_string(&note.drafts).unwrap_or_else(|_| "{}".into());
                let attachments_json =
                    serde_json::to_string(&note.attachments).unwrap_or_else(|_| "[]".into());
                tx.execute(
                    "INSERT INTO self_chat_notes (id, text, at_ms, drafts_json, attachments_json)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![note.id, note.text, note.at, drafts_json, attachments_json],
                )
                .map_err(|e| CoreError::internal(format!("레거시 메모 이관 실패: {e}")))?;
            }
            tx.execute(
                "INSERT INTO meta (key, value) VALUES ('self_chat_version', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![sc.version.to_string()],
            )
            .map_err(|e| CoreError::internal(format!("레거시 메모 버전 이관 실패: {e}")))?;
        }
        for (k, v) in profiles {
            if let Ok(raw) = serde_json::to_string(&v) {
                tx.execute(
                    "INSERT INTO profiles (key, json, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
                    params![k, raw, now],
                )
                .map_err(|e| CoreError::internal(format!("레거시 프로필 이관 실패: {e}")))?;
            }
        }
        for (key, raw) in kvs {
            tx.execute(
                "INSERT INTO kv_store (key, json, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
                params![key, raw, now],
            )
            .map_err(|e| CoreError::internal(format!("레거시 KV 이관 실패: {e}")))?;
        }
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('legacy_imported', '1')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [],
        )
        .map_err(|e| CoreError::internal(format!("레거시 이관 마커 저장 실패: {e}")))?;
        tx.commit()
            .map_err(|e| CoreError::internal(format!("레거시 이관 커밋 실패: {e}")))?;
        tighten_sqlite_sidecars(&self.db_path);
        Ok(())
    }

    /// Flushes WAL pages into the main database before an in-place `exec()` self-update.
    pub fn checkpoint_wal(&self) {
        if let Ok(conn) = self.conn.lock() {
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        }
    }
}

fn init_schema(conn: &Connection) -> CoreResult<()> {
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA journal_mode = WAL;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_imports_legacy_json_with_null_fields_and_sets_600_perms() {
        let dir = std::env::temp_dir().join(format!("bt-store-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("rooms")).unwrap();
        let legacy_room = r#"{
            "id": "r1",
            "kind": "chat",
            "topic": null,
            "goal": null,
            "status": "talking",
            "turnAt": null,
            "round": null,
            "hops": null,
            "queue": null,
            "had": null,
            "tried": null,
            "calls": null,
            "people": [{
                "id": "p1",
                "name": "클로드",
                "machine": "local",
                "state": "joined",
                "seen": 5,
                "given": null,
                "strikes": null
            }],
            "messages": [{
                "n": 1,
                "from": "주최자",
                "text": null,
                "kind": "owner",
                "at": 1700000000000
            }]
        }"#;
        fs::write(dir.join("rooms/r1.json"), legacy_room).unwrap();
        fs::write(
            dir.join("self-chat.json"),
            r#"{"version": 1, "notes": [{"id":"11111111-2222-3333-4444-555555555555","text":"hi","at":1,"drafts":null,"attachments":null}]}"#,
        )
        .unwrap();

        let store = Store::open(&dir).unwrap();
        let rooms = store.load_all_rooms().unwrap();
        assert_eq!(rooms.len(), 1);
        assert_eq!(
            rooms[0].people[0].given, 5,
            "legacy null given must migrate from seen"
        );
        assert_eq!(rooms[0].people[0].strikes, 0);
        let sc = store.load_self_chat().unwrap();
        assert_eq!(sc.notes.len(), 1);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(store.db_path()).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            for suffix in ["-wal", "-shm"] {
                let mut p = store.db_path().as_os_str().to_os_string();
                p.push(suffix);
                let pb = PathBuf::from(p);
                if pb.exists() {
                    let sm = fs::metadata(&pb).unwrap().permissions().mode() & 0o777;
                    assert_eq!(sm, 0o600);
                }
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn development_records_group_history_by_project_and_server_before_limiting() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let store = Store {
            home: PathBuf::new(),
            db_path: PathBuf::new(),
            conn: Mutex::new(conn),
        };
        let scope = ":http://127.0.0.1:1234:history";
        let key = format!("t3:aa:1{scope}");
        let unlinked = format!("t3:aa:2{scope}");
        for (key, value) in [
            (key.clone(), 1),
            (format!("{key}:history"), 2),
            (format!("{unlinked}:history"), 3),
            ("t3:aa:1:http://127.0.0.1:1234:other:history".into(), 4),
            ("t3:aa:1:http://127.0.0.1:4567:history".into(), 5),
        ] {
            store.save_kv(&key, &serde_json::json!(value)).unwrap();
        }
        let rows = store.development_records(scope, 200).unwrap();
        assert_eq!(rows.len(), 2);
        let linked = rows.iter().find(|r| r.key == key).unwrap();
        assert_eq!(linked.binding.as_deref(), Some("1"));
        assert_eq!(linked.history.as_deref(), Some("2"));
        let other = rows.iter().find(|r| r.key == unlinked).unwrap();
        assert!(other.binding.is_none());
        assert_eq!(other.history.as_deref(), Some("3"));
        let first = store.development_records(scope, 1).unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].key, rows[0].key);
    }

    #[test]
    fn store_does_not_resurrect_deleted_legacy_rooms_on_restart() {
        let dir = std::env::temp_dir().join(format!("bt-store-res-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("rooms")).unwrap();
        fs::write(
            dir.join("rooms/r1.json"),
            r#"{"id":"r1","kind":"chat","topic":"t","status":"talking","messages":[],"people":[]}"#,
        )
        .unwrap();

        {
            let store = Store::open(&dir).unwrap();
            assert_eq!(store.load_all_rooms().unwrap().len(), 1);
            let own = format!("t3:{}:1:server:one", hex::encode("r1"));
            let other = format!("t3:{}:1:server:one", hex::encode("r12"));
            let history = format!("{own}:history");
            for key in [&own, &other, &history] {
                store
                    .save_kv(key, &serde_json::json!({"phase":"Starting"}))
                    .unwrap();
            }
            store.delete_room("r1").unwrap();
            assert!(store.load_kv(&own).unwrap().is_none());
            assert!(store.load_kv(&history).unwrap().is_none());
            assert!(store.load_kv(&other).unwrap().is_some());
            assert_eq!(store.load_all_rooms().unwrap().len(), 0);
        }
        // Re-open with legacy rooms/r1.json still on disk: must stay deleted!
        let store2 = Store::open(&dir).unwrap();
        assert_eq!(store2.load_all_rooms().unwrap().len(), 0);
        store2
            .conn
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO kv_store (key, json, updated_at) VALUES ('corrupt_k', '{broken', 1)",
                [],
            )
            .unwrap();
        assert!(store2.load_kv("corrupt_k").is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
