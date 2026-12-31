use crate::asks::Ask;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub const WEB_MUX: &str = "웹 연결";
pub const HOST_NAME: &str = "주최자";

/// Deserializes JSON `null` as `T::default()` so legacy Node.js JSON files with explicit `null`
/// fields never silently fail deserialization.
pub fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_null_default_state<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?
        .filter(|s| !s.is_empty())
        .unwrap_or_else(default_state))
}

fn deserialize_null_default_room_status<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?
        .filter(|s| !s.is_empty())
        .unwrap_or_else(default_room_status))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRef {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    pub name: String,
    #[serde(default)]
    pub session_id: Option<String>,
    pub machine: String,
    #[serde(default)]
    pub bridge: Option<String>,
    #[serde(default)]
    pub orca: Option<String>,
    #[serde(default)]
    pub remote: Option<RemoteRef>,
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub mux: Option<String>,
    #[serde(
        default = "default_state",
        deserialize_with = "deserialize_null_default_state"
    )]
    pub state: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub seen: usize,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub given: usize,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub strikes: u32,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leased: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_req: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_read: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_read: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pushed_at: Option<i64>,
    /// A program that reported progress keeps its turn until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy_until: Option<i64>,
    /// The note that says the last turn ended at a time limit. A late answer can still settle it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost_note: Option<usize>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

fn default_state() -> String {
    "invited".to_string()
}

impl Person {
    pub fn sanitized_view(&self) -> Self {
        let mut copy = self.clone();
        copy.token = None;
        copy
    }

    pub fn is_live(&self) -> bool {
        self.state == "joined" || self.state == "invited"
    }

    /// What the call list of an outside bot can name this agent by.
    pub fn wake_keys(&self) -> Vec<String> {
        let harness = self.harness.as_deref().unwrap_or_default();
        wake_keys(
            [&self.app_id, &self.session_id],
            &self.machine,
            self.remote.as_ref(),
            harness,
        )
    }

    pub fn is_web_guest(&self) -> Option<&str> {
        if self.machine == "tool" && self.mux.as_deref() == Some(WEB_MUX) {
            Some(self.harness.as_deref().unwrap_or("pickle"))
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub n: usize,
    pub from: String,
    #[serde(default)]
    pub by: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub text: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at2: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctx: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_for: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<Ask>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSchedule {
    pub id: String,
    pub time: String,
    pub target_id: String,
    pub task: String,
    pub enabled: bool,
    #[serde(default)]
    pub next_run_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_scheduled_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_dispatched_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Room {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub topic: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub goal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rounds: Option<u32>,
    #[serde(
        default = "default_room_status",
        deserialize_with = "deserialize_null_default_room_status"
    )]
    pub status: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at2: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub round: u32,
    #[serde(default)]
    pub turn: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub turn_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<HashMap<String, i64>>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub queue: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub hops: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub had: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub tried: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub calls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoke: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub others: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#mod: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub messages: Vec<Message>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub people: Vec<Person>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_n: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugins: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedules: Option<Vec<RoomSchedule>>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

fn default_room_status() -> String {
    "talking".to_string()
}

impl Room {
    pub fn is_chat(&self) -> bool {
        self.kind.as_deref() == Some("chat")
    }

    pub fn plug_ok(&self) -> bool {
        self.is_chat()
            && (self.plugins == Some(true)
                || (self.via.as_deref() == Some("plugin") && self.plugins != Some(false)))
    }

    pub fn last_at(&self) -> i64 {
        self.messages
            .iter()
            .rev()
            .find(|m| m.kind != "note")
            .map(|m| m.at)
            .unwrap_or(self.created_at)
    }

    pub fn unread_count(&self) -> usize {
        let read_n = self.read_n.unwrap_or(self.messages.len());
        self.messages
            .get(read_n..)
            .unwrap_or(&[])
            .iter()
            .filter(|m| m.kind != "note" && m.kind != "owner")
            .count()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerSession {
    pub key: String,
    pub name: String,
    pub status: String,
    pub mux: String,
    pub harness: String,
    pub machine: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orca: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<RemoteRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_sig: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub need_web: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<i64>,
}

impl PeerSession {
    /// The same as [`Person::wake_keys`] for the agent before it is in a room.
    pub fn wake_keys(&self) -> Vec<String> {
        // Only local sessions keep `app_id` when invited into a room, so ignore remote
        // `app_id` here so `PeerSession::wake_keys()` matches `Person::wake_keys()`.
        let no_app_id = None;
        let app_id = if self.machine == "local" {
            &self.app_id
        } else {
            &no_app_id
        };
        wake_keys(
            [app_id, &self.session_id],
            &self.machine,
            self.remote.as_ref(),
            &self.harness,
        )
    }
}

/// The ids of a session. An agent without one is the only one of its kind on its computer, so
/// `muse:muse`, `toolrun:codex` or `server:<agent id>` stays the same in every room.
fn wake_keys(
    ids: [&Option<String>; 2],
    machine: &str,
    remote: Option<&RemoteRef>,
    harness: &str,
) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    if let Some(a) = ids[0].as_deref().filter(|s| !s.is_empty()) {
        keys.push(a.to_string());
    }
    if let Some(s) = ids[1].as_deref().filter(|s| !s.is_empty()) {
        if matches!(machine, "openbot" | "aside") {
            // Scope openbot/aside session ids to their machine so an OpenBot agent named "new"
            // cannot collide with Aside's "new" browser session.
            keys.push(format!("{machine}:{s}"));
        } else {
            keys.push(s.to_string());
        }
    }
    if !keys.is_empty() {
        return keys;
    }
    let agent = remote
        .and_then(|r| r.agent_id.as_deref().or(r.tool.as_deref()))
        .filter(|s| !s.is_empty());
    vec![format!("{machine}:{}", agent.unwrap_or(harness))]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerMachine {
    pub id: String,
    pub label: String,
    pub error: Option<String>,
    pub sessions: Vec<PeerSession>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProfileEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sig: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SelfChatAttachment {
    pub name: String,
    pub media: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SelfChatDraft {
    pub text: String,
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfChatNote {
    pub id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub text: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub at: i64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub drafts: BTreeMap<String, SelfChatDraft>,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub attachments: Vec<SelfChatAttachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SelfChatState {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub version: u64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub notes: Vec<SelfChatNote>,
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Parses a room JSON string (including legacy Node.js rooms where `person.given` may be
/// absent or `null`, migrating `given = seen` to match `server.mjs`).
pub fn parse_room_json(raw: &str) -> Result<Room, serde_json::Error> {
    let val: Value = serde_json::from_str(raw)?;
    let mut room: Room = serde_json::from_value(val.clone())?;
    if let Some(arr) = val.get("people").and_then(|v| v.as_array()) {
        for (p, raw_p) in room.people.iter_mut().zip(arr.iter()) {
            let given_missing_or_null = raw_p.get("given").is_none_or(|g| g.is_null());
            if given_missing_or_null && p.seen > 0 {
                p.given = p.seen;
            }
        }
    }
    Ok(room)
}
