//! Owner decisions are local annotations on one observed run. They grant no execution rights.
use super::*;
mod pilot;
use crate::t3_history::analyze;
use uuid::Uuid;

const MAX_ROOTS: usize = 200;

#[derive(Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Decision {
    #[default]
    Pending,
    Reviewed,
    Approved,
    Rejected,
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Transition {
    Reviewed,
    Approved,
    Rejected,
    Reset,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Review {
    revision: String,
    decision: Decision,
    at: Option<i64>,
    github: Option<github::Evidence>,
}

impl Review {
    pub(super) fn new() -> Self {
        Self {
            revision: Uuid::new_v4().to_string(),
            ..Self::default()
        }
    }

    fn change(&mut self, revision: &str, step: Transition) -> Result<(), ApiError> {
        if revision != self.revision || revision.is_empty() {
            return Err(ApiError(CoreError::with_status(
                409,
                "작업이나 검토 상태가 변경됐습니다. 다시 분석하세요.",
            )));
        }
        let decision = match (self.decision, step) {
            (Decision::Pending, Transition::Reviewed) => Decision::Reviewed,
            (Decision::Reviewed, Transition::Approved) => Decision::Approved,
            (Decision::Pending | Decision::Reviewed, Transition::Rejected) => Decision::Rejected,
            (Decision::Approved | Decision::Rejected | Decision::Reviewed, Transition::Reset) => {
                Decision::Pending
            }
            _ => {
                return Err(ApiError::bad(
                    "현재 단계에서 허용되지 않는 결정입니다. 완료된 작업을 먼저 검토하세요.",
                ));
            }
        };
        *self = Self {
            decision,
            github: if decision == Decision::Approved {
                self.github.take()
            } else {
                None
            },
            at: (decision != Decision::Pending).then(now_ms),
            ..Self::new()
        };
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(super) enum Request {
    Overview {
        unit_cost: Option<u32>,
    },
    Review {
        room: String,
        n: usize,
        revision: String,
        decision: Transition,
        github: Option<github::Evidence>,
        #[serde(default)]
        improvement: bool,
        unit_cost: Option<u32>,
    },
    Improve {
        room: String,
        n: usize,
        proposal: String,
        confirm: bool,
        unit_cost: Option<u32>,
    },
    Inspect {
        room: String,
        n: usize,
        request: String,
        unit_cost: Option<u32>,
    },
    Close {
        room: String,
        n: usize,
        request: String,
        unit_cost: Option<u32>,
    },
    Github {
        number: u32,
    },
    Audit {},
}

pub(super) async fn handle(
    _: ExtractOwner,
    State(state): State<Arc<AppState>>,
    Json(request): Json<Request>,
) -> Result<Response, ApiError> {
    let unit_cost = match &request {
        Request::Overview { unit_cost }
        | Request::Review { unit_cost, .. }
        | Request::Improve { unit_cost, .. }
        | Request::Inspect { unit_cost, .. }
        | Request::Close { unit_cost, .. } => *unit_cost,
        Request::Github { number } => {
            let policy = github::Policy::configured()?
                .ok_or_else(|| ApiError::bad("GitHub 연동이 꺼져 있습니다."))?;
            return Ok(json_no_store(json!(policy.inspect(*number).await?)));
        }
        Request::Audit {} => {
            let root = state
                .t3
                .audit_root
                .clone()
                .ok_or_else(|| ApiError::bad("코드 감사 폴더가 설정되지 않았습니다."))?;
            let guard = state
                .t3
                .audit_guard
                .clone()
                .try_lock_owned()
                .map_err(|_| ApiError::bad("코드 감사가 이미 진행 중입니다."))?;
            let result = tokio::task::spawn_blocking(move || {
                let _guard = guard;
                crate::t3_audit::audit(&root)
            })
            .await
            .map_err(|_| ApiError::bad("코드 감사에 실패했습니다."))?
            .map_err(ApiError::bad)?;
            return Ok(json_no_store(result));
        }
    };
    if unit_cost.is_some_and(|price| price > 100_000_000) {
        return Err(ApiError::bad("예산 단가는 0~100,000,000원으로 입력하세요."));
    }
    if let Request::Improve {
        room,
        n,
        proposal,
        confirm,
        ..
    } = &request
    {
        if !confirm {
            return Err(ApiError::bad("실행 승인이 필요합니다."));
        }
        pilot::run(&state, room, *n, proposal, true).await?;
    }
    if let Request::Inspect {
        room, n, request, ..
    } = &request
    {
        pilot::run(&state, room, *n, request, false).await?;
    }
    if let Request::Close {
        room, n, request, ..
    } = &request
    {
        pilot::close(&state, room, *n, request).await?;
    }
    if let Request::Review {
        room,
        n,
        revision,
        decision,
        github: proposed,
        improvement,
        ..
    } = request
    {
        let t = state.t3.connector()?;
        let key = binding_key(&room, n, t);
        let _lock = state.t3.lock_root(&key)?;
        validate(state.rooms.read().await.get(&room), n)?;
        if improvement {
            pilot::decide(&state, &key, &room, n, &revision, decision, proposed).await?;
        } else {
            let mut binding: Binding =
                serde_json::from_value(state.store.load_kv(&key)?.unwrap_or_default())
                    .map_err(|_| ApiError::bad("연결된 작업이 없습니다."))?;
            let Binding::Linked { thread, review, .. } = &mut binding else {
                return Err(ApiError::bad("작업이 시작되지 않았습니다."));
            };
            if thread.status != Status::Done {
                return Err(ApiError::bad("완료된 작업만 검토할 수 있습니다."));
            }
            decide(&state, &key, review, &revision, decision, proposed).await?;
            let rooms = state.rooms.read().await;
            validate(rooms.get(&room), n)?;
            state.store.save_kv(&key, &json!(binding))?;
        }
    }
    let mode = match &state.t3.target {
        Some(t) if t.connected().await => {
            if t.writable() {
                "write"
            } else {
                "read"
            }
        }
        _ => "offline",
    };
    // Keep the SQLite snapshot and JSON aggregation off the async executor.
    let report = tokio::task::spawn_blocking(move || report(&state, mode, unit_cost))
        .await
        .map_err(|_| ApiError::bad("개발센터 기록을 불러오지 못했습니다."))??;
    Ok(json_no_store(report))
}

async fn decide(
    state: &AppState,
    key: &str,
    review: &mut Review,
    revision: &str,
    decision: Transition,
    proposed: Option<github::Evidence>,
) -> Result<(), ApiError> {
    review.change(revision, decision)?;
    if matches!(decision, Transition::Approved) && history_for(state, key)?.blocked() {
        return Err(ApiError::bad(
            "미해결 반복 실패가 있습니다. 자동 평가에서 원인을 확인하세요.",
        ));
    }
    if matches!(decision, Transition::Reviewed | Transition::Approved) {
        let evidence = if matches!(decision, Transition::Reviewed) {
            proposed
        } else {
            review.github.take()
        };
        match (github::Policy::configured()?, evidence) {
            (None, None) => {}
            (Some(policy), Some(expected)) => {
                let live = policy.inspect(expected.number()).await?;
                if !live.accepted() || live != expected {
                    return Err(ApiError::bad(
                        "현재 커밋의 교차 검증 결과가 바뀌었거나 승인되지 않았습니다.",
                    ));
                }
                review.github = Some(live);
            }
            _ => {
                return Err(ApiError::bad(
                    "GitHub 설정과 검토 상태를 확인하고 다시 검토하세요.",
                ));
            }
        }
    }
    Ok(())
}

fn history_for(state: &AppState, key: &str) -> Result<History, ApiError> {
    state
        .store
        .load_kv(&format!("{key}:history"))?
        .map(serde_json::from_value)
        .transpose()
        .map(Option::unwrap_or_default)
        .map_err(|_| ApiError::bad("이력을 확인하지 못했습니다."))
}

fn report(state: &AppState, mode: &str, unit_cost: Option<u32>) -> Result<Value, ApiError> {
    let mut tasks = Vec::new();
    let mut histories = Vec::new();
    let mut truncated = false;
    let target = state.t3.target.as_ref();
    if let Some(t) = target {
        let suffix = format!(":{}:{}", t.origin(), t.project());
        let records = state
            .store
            .development_records(&suffix, MAX_ROOTS as u32 + 1)?;
        truncated = records.len() > MAX_ROOTS;
        for row in records.into_iter().take(MAX_ROOTS) {
            let Some((room, n)) = row
                .key
                .strip_prefix("t3:")
                .and_then(|k| k.strip_suffix(&suffix))
                .and_then(|k| k.split_once(':'))
            else {
                continue;
            };
            let (Some(room), Ok(n)) = (
                hex::decode(room)
                    .ok()
                    .and_then(|v| String::from_utf8(v).ok()),
                n.parse::<usize>(),
            ) else {
                continue;
            };
            let binding: Option<Binding> = row
                .binding
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(|_| ApiError::bad("작업 연결 기록을 읽지 못했습니다."))?;
            let history: History = row
                .history
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(|_| ApiError::bad("작업 이력을 읽지 못했습니다."))?
                .unwrap_or_default();
            let mut item = json!({"room":room,"n":n,"status":"unlinked","checkedAt":0,"shared":false,
                                "revision":"","decision":"pending","decidedAt":null,"checks":history.checks(),"history":history.report()});
            let pilot: Option<pilot::Run> = row
                .pilot
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(|_| ApiError::bad("개선 이력 오류"))?;
            item["pilot"] = pilot.as_ref().map_or(Value::Null, |r| r.view());
            item["proposal"] = json!(pilot::proposal(&row.key, &history, pilot.as_ref()));
            let rooms = state.rooms.blocking_read();
            let Ok(root) = validate(rooms.get(&room), n) else {
                continue;
            };
            item["roomTitle"] = json!(root.title.as_deref().unwrap_or(&room));
            match binding {
                Some(Binding::Linked {
                    thread,
                    checked,
                    review,
                    ..
                }) => {
                    item["status"] = json!(thread.status);
                    item["checkedAt"] = json!(checked);
                    item["shared"] = json!(shared(root, &format!("{n}:{}", thread.id)));
                    item["revision"] = json!(review.revision);
                    item["decision"] = json!(review.decision);
                    item["decidedAt"] = json!(review.at);
                    item["github"] = json!(review.github);
                }
                Some(Binding::Starting { .. }) => item["status"] = json!("starting"),
                None => {}
            }
            tasks.push(item);
            histories.push(history);
        }
    }
    Ok(
        json!({"improveEnabled":pilot::enabled(),"mode":mode,"project":target.map(Connector::project),
        "githubRequired":!matches!(github::Policy::configured(),Ok(None)),"auditEnabled":state.t3.audit_root.is_some(),"truncated":truncated,
        "tasks":tasks,"analysis":analyze(&histories,unit_cost)}),
    )
}
