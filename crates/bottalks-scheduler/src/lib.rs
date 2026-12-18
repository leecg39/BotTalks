use bottalks_core::error::{CoreError, CoreResult};
use bottalks_core::models::{now_ms, Person, Room, RoomSchedule};
use bottalks_core::room_logic::{chat_tell, MAX_MSG_LEN};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use uuid::Uuid;

pub const MINUTE_MS: i64 = 60_000;
pub const DAY_MS: i64 = 24 * 60 * MINUTE_MS;
pub const SEOUL_OFFSET_MS: i64 = 9 * 60 * MINUTE_MS;
pub const MAX_SCHEDULES: usize = 20;
pub const MAX_TASK_LEN: usize = 4000;

fn time_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:[01]\d|2[0-3]):[0-5]\d$").unwrap())
}

fn usable(person: Option<&Person>) -> bool {
    person
        .map(|p| p.machine != "tool" && p.is_live())
        .unwrap_or(false)
}

fn ready(person: Option<&Person>) -> bool {
    person
        .map(|p| p.machine != "tool" && p.state == "joined")
        .unwrap_or(false)
}

fn runnable(room: &Room) -> bool {
    room.is_chat() && room.archived != Some(true) && room.status != "done"
}

fn busy(room: &Room, id: &str) -> bool {
    room.active
        .as_ref()
        .map(|a| a.contains_key(id))
        .unwrap_or(false)
        || room.turn.as_deref() == Some(id)
        || room.queue.iter().any(|x| x == id)
}

/// Computes the latest KST (Asia/Seoul, UTC+9) slot timestamp <= `now`.
pub fn latest_slot(time: &str, now: i64) -> CoreResult<i64> {
    if !time_re().is_match(time) {
        return Err(CoreError::bad("실행 시간을 입력해 주세요."));
    }
    let (h, m) = time.split_once(':').unwrap();
    let hour: i64 = h.parse().unwrap_or(0);
    let minute: i64 = m.parse().unwrap_or(0);
    let local_day = (now + SEOUL_OFFSET_MS).div_euclid(DAY_MS);
    let local_midnight = local_day * DAY_MS - SEOUL_OFFSET_MS;
    let today = local_midnight + (hour * 60 + minute) * MINUTE_MS;
    Ok(if today <= now { today } else { today - DAY_MS })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleTarget {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleView {
    #[serde(flatten)]
    pub schedule: RoomSchedule,
    pub target_name: String,
    pub waiting: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleSnapshot {
    pub time_zone: String,
    pub editable: bool,
    pub targets: Vec<ScheduleTarget>,
    pub schedules: Vec<ScheduleView>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleActionInput {
    pub action: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub time: Option<String>,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

pub fn snapshot(room: &Room, now: i64) -> ScheduleSnapshot {
    let targets = room
        .people
        .iter()
        .filter(|p| usable(Some(p)))
        .map(|p| ScheduleTarget {
            id: p.id.clone(),
            name: p.name.clone(),
        })
        .collect();
    let schedules = room
        .schedules
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|s| {
            let target = room.people.iter().find(|p| p.id == s.target_id);
            let target_name = target.map(|p| p.name.clone()).unwrap_or_default();
            let due = s.enabled && s.next_run_at.map(|n| n <= now).unwrap_or(false);
            let waiting = due
                && (!runnable(room)
                    || room.ready != Some(true)
                    || !ready(target)
                    || busy(room, &s.target_id));
            ScheduleView {
                schedule: s.clone(),
                target_name,
                waiting,
            }
        })
        .collect();
    ScheduleSnapshot {
        time_zone: "Asia/Seoul".to_string(),
        editable: runnable(room),
        targets,
        schedules,
    }
}

pub fn apply_schedule_action(
    room: &mut Room,
    input: ScheduleActionInput,
    now: i64,
) -> CoreResult<(bool, ScheduleSnapshot)> {
    if !room.is_chat() {
        return Err(CoreError::bad("톡방에서만 업무를 예약할 수 있습니다."));
    }
    let mut schedules = room.schedules.clone().unwrap_or_default();
    let existing_idx = match input.id.as_deref() {
        Some(id) => match schedules.iter().position(|s| s.id == id) {
            Some(i) => Some(i),
            None => return Err(CoreError::not_found("예약을 찾을 수 없습니다.")),
        },
        None => None,
    };

    match input.action.as_str() {
        "remove" => {
            let idx = existing_idx.ok_or_else(|| CoreError::not_found("예약을 찾을 수 없습니다."))?;
            schedules.remove(idx);
        }
        "toggle" => {
            let idx = existing_idx.ok_or_else(|| CoreError::bad("예약 상태를 확인해 주세요."))?;
            let enabled = input
                .enabled
                .ok_or_else(|| CoreError::bad("예약 상태를 확인해 주세요."))?;
            let prev = schedules[idx].clone();
            if enabled
                && (!runnable(room)
                    || !usable(room.people.iter().find(|p| p.id == prev.target_id)))
            {
                return Err(CoreError::bad(
                    "톡방과 담당 봇이 연결된 상태에서 예약을 다시 켜 주세요.",
                ));
            }
            if prev.enabled == enabled {
                return Ok((false, snapshot(room, now)));
            }
            let next_run_at = if enabled {
                Some(latest_slot(&prev.time, now)? + DAY_MS)
            } else {
                None
            };
            schedules[idx] = RoomSchedule {
                enabled,
                next_run_at,
                ..prev
            };
        }
        "save" => {
            if !runnable(room) {
                return Err(CoreError::bad("진행 중인 톡방에서 업무를 예약해 주세요."));
            }
            let time = input
                .time
                .as_deref()
                .filter(|t| time_re().is_match(t))
                .ok_or_else(|| CoreError::bad("실행 시간을 입력해 주세요."))?
                .to_string();
            let target_id = input
                .target_id
                .as_deref()
                .filter(|tid| usable(room.people.iter().find(|p| p.id == *tid)))
                .ok_or_else(|| CoreError::bad("이 톡방에서 실행할 수 있는 봇을 골라 주세요."))?
                .to_string();
            let task = input.task.as_deref().unwrap_or("").trim().to_string();
            if task.is_empty() || task.chars().count() > MAX_TASK_LEN {
                return Err(CoreError::bad(format!(
                    "업무 내용을 1~{MAX_TASK_LEN}자로 입력해 주세요."
                )));
            }
            if existing_idx.is_none()
                && schedules
                    .iter()
                    .any(|s| s.time == time && s.target_id == target_id && s.task == task)
            {
                return Ok((false, snapshot(room, now)));
            }
            if existing_idx.is_none() && schedules.len() >= MAX_SCHEDULES {
                return Err(CoreError::bad(format!(
                    "한 톡방에 예약을 {MAX_SCHEDULES}개까지 만들 수 있습니다."
                )));
            }
            if let Some(idx) = existing_idx {
                let prev = &schedules[idx];
                if prev.time == time && prev.target_id == target_id && prev.task == task {
                    return Ok((false, snapshot(room, now)));
                }
                let enabled = prev.enabled;
                let next_run_at = if enabled {
                    Some(latest_slot(&time, now)? + DAY_MS)
                } else {
                    None
                };
                schedules[idx] = RoomSchedule {
                    id: prev.id.clone(),
                    time,
                    target_id,
                    task,
                    enabled,
                    next_run_at,
                    last_scheduled_at: prev.last_scheduled_at,
                    last_dispatched_at: prev.last_dispatched_at,
                };
            } else {
                let next_run_at = Some(latest_slot(&time, now)? + DAY_MS);
                schedules.push(RoomSchedule {
                    id: Uuid::new_v4().to_string(),
                    time,
                    target_id,
                    task,
                    enabled: true,
                    next_run_at,
                    last_scheduled_at: None,
                    last_dispatched_at: None,
                });
            }
        }
        _ => return Err(CoreError::not_found("없는 예약 동작입니다.")),
    }

    room.schedules = Some(schedules);
    let snap = snapshot(room, now);
    Ok((true, snap))
}

/// Dispatches due schedules for a room (missed runs coalesce into only the latest 1 slot).
/// Returns true if the room was mutated and must be persisted + pushed.
pub fn dispatch_room_schedules(room: &mut Room, now: i64) -> bool {
    if !runnable(room) || room.ready != Some(true) {
        return false;
    }
    let count = room.schedules.as_ref().map(|s| s.len()).unwrap_or(0);
    if count == 0 {
        return false;
    }
    let mut changed = false;
    for idx in 0..count {
        let sched = room.schedules.as_ref().unwrap()[idx].clone();
        if !sched.enabled {
            continue;
        }
        let Some(next_at) = sched.next_run_at else {
            continue;
        };
        if next_at > now {
            continue;
        }
        let target_opt = room.people.iter().find(|p| p.id == sched.target_id);
        if !ready(target_opt) || busy(room, &sched.target_id) {
            continue;
        }
        let target_name: String = target_opt
            .unwrap()
            .name
            .chars()
            .take(120)
            .collect();
        let Ok(scheduled_at) = latest_slot(&sched.time, now) else {
            continue;
        };
        let instruction = format!(
            "매일 예약 업무 · {} (한국 시간) · {}\n\n{}\n\n결과나 진행하지 못한 이유를 이 톡방에 남겨 주세요.",
            sched.time, target_name, sched.task
        );
        let clipped: String = instruction.chars().take(MAX_MSG_LEN).collect();
        if chat_tell(room, &clipped, None, Some(sched.target_id.clone())).is_ok() {
            if let Some(list) = room.schedules.as_mut() {
                list[idx].next_run_at = Some(scheduled_at + DAY_MS);
                list[idx].last_scheduled_at = Some(scheduled_at);
                list[idx].last_dispatched_at = Some(now);
            }
            changed = true;
        }
    }
    changed
}

pub fn dispatch_now(room: &mut Room) -> bool {
    dispatch_room_schedules(room, now_ms())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bottalks_core::room_logic::{new_chat, NewChatMember};

    #[test]
    fn kst_missed_runs_execute_only_latest_slot() {
        let mut r = new_chat(vec![NewChatMember {
            name: "안나(Main)".into(),
            machine: "openbot".into(),
            session_id: Some("ag1".into()),
            app_id: None,
            bridge: None,
            orca: None,
            remote: None,
            harness: Some("openbot".into()),
            mux: Some("OpenBot".into()),
        }]);
        r.people[0].state = "joined".into();
        let pid = r.people[0].id.clone();

        // 2026-12-18 08:00 KST = 2026-12-17 23:00 UTC
        let base_utc_ms = 1_797_548_400_000_i64; // 2026-12-17T23:00:00Z = 08:00 KST
        let (changed, snap) = apply_schedule_action(
            &mut r,
            ScheduleActionInput {
                action: "save".into(),
                id: None,
                time: Some("09:00".into()),
                target_id: Some(pid.clone()),
                task: Some("아침 브리핑 작성".into()),
                enabled: None,
            },
            base_utc_ms,
        )
        .unwrap();
        assert!(changed);
        assert_eq!(snap.schedules.len(), 1);
        let first_next = snap.schedules[0].schedule.next_run_at.unwrap();
        assert_eq!(first_next, base_utc_ms + 60 * MINUTE_MS); // 09:00 KST same day

        // Simulate Mac asleep for 3 days + 2 hours -> wakes at 11:00 KST 3 days later
        let wake_ms = base_utc_ms + 3 * DAY_MS + 3 * 60 * MINUTE_MS;
        assert!(dispatch_room_schedules(&mut r, wake_ms));
        // Only ONE message dispatched (latest missed run), next_run_at jumps to tomorrow 09:00 KST
        assert_eq!(r.messages.len(), 1);
        let next_after = r.schedules.as_ref().unwrap()[0].next_run_at.unwrap();
        assert_eq!(next_after, latest_slot("09:00", wake_ms).unwrap() + DAY_MS);
        assert!(next_after > wake_ms);
    }
}
