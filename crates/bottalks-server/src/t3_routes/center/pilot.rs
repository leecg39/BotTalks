// A user's approval authorizes one immutable server-generated request. Never retry a launch.
use super::*;
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Proposal {
    id: String,
    title: String,
    prompt: String,
    operation: Operation,
    before_ms: Option<u64>,
    slow: bool,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Run {
    request: String,
    plan: Proposal,
    started: i64,
    checked: i64,
    thread: Option<Thread>,
    completed: Option<i64>,
    verified: Option<bool>,
    after_ms: Option<u64>,
    review: Review,
    attempts: u32,
}
pub(super) fn enabled() -> bool {
    env::var("BOTTALKS_T3_IMPROVE").as_deref() == Ok("1")
}

impl Run {
    pub(super) fn view(&self) -> Value {
        let status = self
            .thread
            .as_ref()
            .map_or(json!("starting"), |t| json!(t.status));
        json!({"request":self.request,"title":self.plan.title,"started":self.started,
            "checkedAt":self.thread.as_ref().map_or(0, |_| self.checked),"status":status,"decision":self.review.decision,
            "decidedAt":self.review.at,"revision":self.review.revision,"github":self.review.github,
            "beforeMs":self.plan.before_ms,"afterMs":self.after_ms,"verified":self.verified,
            "attempts":self.attempts,"url":self.thread.as_ref().and_then(|t|t.url.as_ref())})
    }
    // Evidence up to this time was already used for a decision.
    fn seen(&self) -> i64 {
        self.checked.max(self.review.at.unwrap_or(0))
    }
    fn finished(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|t| t.status == Status::Failed)
            || matches!(
                self.review.decision,
                Decision::Approved | Decision::Rejected
            )
    }
}

pub(super) fn proposal(key: &str, h: &History, previous: Option<&Run>) -> Option<Proposal> {
    if previous.is_some_and(|r| !r.finished()) {
        return None;
    }
    let stats = analyze(std::slice::from_ref(h), None);
    // A successful probe changes the history but is not fresh evidence of a fault.
    let fresh = previous.map_or(0, Run::seen);
    let events = h.report();
    let idea = stats["suggestions"].as_array()?.iter().find(|idea| {
        events["events"].as_array().is_some_and(|rows| {
            rows.iter().any(|e| {
                e["at"].as_i64().is_some_and(|at| at > fresh)
                    && e["action"] == idea["operation"]
                    && match idea["priority"].as_u64() {
                        Some(2) => e["durationMs"].as_u64().is_some_and(|ms| ms >= 1000),
                        Some(4) => {
                            e["outcome"] == "running" && e["count"].as_u64().is_some_and(|n| n > 1)
                        }
                        _ => e["outcome"] == idea["cause"],
                    }
            })
        })
    })?;
    let operation: Operation = serde_json::from_value(idea["operation"].clone()).ok()?;
    let title = idea["title"].as_str()?.to_owned();
    let slow = idea["priority"] == 2;
    let before_ms = stats["byAction"]
        .as_array()?
        .iter()
        .find(|a| a["action"] == idea["operation"])?["p95Ms"]
        .as_u64();
    let prompt = format!(
        "봇톡스 개선 요청 · {title}\n{}\n{}\n이 프로젝트에서 원인을 재현하고 회귀 테스트를 추가하세요. 재현 가능한 경우에만 최소 수정 후 같은 테스트로 전후 결과를 보고하세요. 관련 코드가 없거나 외부 설정 문제라면 변경하지 말고 근거를 보고하세요. 인증 정보 접근, 커밋, 푸시, 병합, 배포와 외부 발송은 금지합니다.",
        idea["reason"].as_str()?,
        idea["action"].as_str()?
    );
    let id = hex::encode(Sha256::digest(
        serde_json::to_vec(&(key, h, &prompt, previous.map(|r| &r.request))).ok()?,
    ));
    if previous.is_some_and(|r| r.plan.id == id) {
        return None;
    }
    Some(Proposal {
        id,
        title,
        prompt,
        operation,
        before_ms,
        slow,
    })
}
pub(super) fn thread_id(raw: &str) -> Option<String> {
    serde_json::from_str::<Run>(raw).ok()?.thread.map(|t| t.id)
}
fn load(state: &AppState, key: &str) -> Result<Option<Run>, ApiError> {
    state
        .store
        .load_kv(&format!("{key}:pilot"))?
        .map(serde_json::from_value)
        .transpose()
        .map_err(|_| ApiError::bad("개선 기록 오류"))
}
fn stale() -> ApiError {
    ApiError(CoreError::with_status(
        409,
        "변경된 작업 또는 중복 요청입니다. 다시 분석하세요.",
    ))
}
fn save(state: &AppState, key: &str, r: &Run) -> Result<(), ApiError> {
    state.store.save_kv(&format!("{key}:pilot"), &json!(r))?;
    Ok(())
}

pub(super) async fn run(
    state: &AppState,
    room: &str,
    n: usize,
    token: &str,
    start: bool,
) -> Result<(), ApiError> {
    let t = state.t3.connector()?;
    let key = binding_key(room, n, t);
    let _lock = state.t3.lock_root(&key)?;
    if !t.connected().await {
        return Err(ApiError::bad("T3에 다시 연결하세요."));
    }
    let (mut run, mut history) = {
        let rooms = state.rooms.read().await;
        validate(rooms.get(room), n)?;
        let h = history_for(state, &key)?;
        let previous = load(state, &key)?;
        let r = if start {
            if !enabled() || !t.writable() {
                return Err(ApiError::forbidden("개선 실행 권한이 없습니다."));
            }
            let plan = proposal(&key, &h, previous.as_ref())
                .filter(|p| p.id == token)
                .ok_or_else(stale)?;
            let run = Run {
                request: Uuid::new_v4().to_string(),
                started: now_ms(),
                checked: previous.as_ref().map_or(0, Run::seen),
                plan,
                thread: None,
                completed: None,
                verified: None,
                after_ms: None,
                review: Review::new(),
                attempts: previous.map_or(1, |r| r.attempts.saturating_add(1)),
            };
            save(state, &key, &run)?;
            run
        } else {
            previous
                .filter(|r| r.request == token && !r.finished())
                .ok_or_else(stale)?
        };
        (r, h)
    };
    let mut thread = if start {
        match t.launch(&run.plan.prompt, &run.request).await {
            Ok(row) => row,
            Err(_) => return Ok(()), // Persisted reservation is recoverable by clientRequestId.
        }
    } else if let Some(old) = &run.thread {
        t.poll(&old.id).await.map_err(ApiError::bad)?
    } else {
        let matches = t.list(Some(&run.request)).await.map_err(ApiError::bad)?;
        let [one] = matches.as_slice() else {
            return Err(ApiError::bad(
                "기존 요청을 한 건으로 확인할 수 없습니다. T3에서 확인하세요.",
            ));
        };
        t.read(&one.id).await.map_err(ApiError::bad)?
    };
    thread.summary = None;
    if run
        .thread
        .as_ref()
        .is_some_and(|old| old.run_id != thread.run_id || old.status != thread.status)
    {
        run.completed = None;
        run.review = Review::new();
        run.verified = None;
        run.after_ms = None;
    }
    let prior_verdict = run.verified;
    let mut observed = false;
    if thread.status == Status::Done {
        let end = *run.completed.get_or_insert_with(now_ms);
        let op = run.plan.operation;
        let clock = Instant::now();
        let probe = match op {
            Operation::List => Some(t.list(None).await.map(|_| Outcome::Ok)),
            Operation::Refresh => {
                // Probe the original linked task thread when present instead of only the pilot thread itself.
                let target_id = state
                    .store
                    .load_kv(&key)?
                    .and_then(|v| serde_json::from_value::<Binding>(v).ok())
                    .and_then(|b| match b {
                        Binding::Linked { thread: orig, .. } => Some((orig.id, orig.run_id)),
                        Binding::Starting { .. } => None,
                    });
                let (probe_id, expected_run) =
                    target_id.unwrap_or_else(|| (thread.id.clone(), thread.run_id.clone()));
                Some(t.read(&probe_id).await.map(|r| {
                    if matches!(
                        r.status,
                        Status::Done | Status::Running | Status::NeedsInput
                    ) && (expected_run.is_none()
                        || r.run_id == expected_run
                        || r.status == Status::Done)
                    {
                        Outcome::Done
                    } else {
                        Outcome::Unknown
                    }
                }))
            }
            _ => None,
        };
        let sample = if let Some(result) = probe {
            let ms = clock.elapsed().as_millis() as u64;
            let outcome = result.unwrap_or_else(|e| failure(&e));
            // A read of another thread must not resolve the original thread's failed check.
            if op == Operation::List {
                history.record(now_ms(), op, outcome, ms);
                observed = true;
            }
            Some((matches!(outcome, Outcome::Ok | Outcome::Done), ms))
        } else {
            history.last_observation(op, end)
        };
        run.after_ms = sample.map(|(_, ms)| ms);
        run.verified = sample.map(|(ok, ms)| ok && (!run.plan.slow || ms < 1000));
    }
    if prior_verdict != run.verified {
        run.review = Review::new();
    }
    run.checked = now_ms();
    run.thread = Some(thread);
    let rooms = state.rooms.read().await;
    validate_root(rooms.get(room), n, true)?;
    if observed {
        state
            .store
            .save_kv(&format!("{key}:history"), &json!(history))?;
    }
    save(state, &key, &run)
}

// Stops tracking only, so one unreachable task cannot block this message. T3 keeps its own tasks.
pub(super) async fn close(
    state: &AppState,
    room: &str,
    n: usize,
    token: &str,
) -> Result<(), ApiError> {
    let t = state.t3.connector()?;
    let key = binding_key(room, n, t);
    let _lock = state.t3.lock_root(&key)?;
    let mut run = load(state, &key)?
        .filter(|r| r.request == token && !r.finished())
        .ok_or_else(stale)?;
    match &run.thread {
        Some(thread) if thread.status == Status::Done => {
            return Err(ApiError::bad("완료된 작업은 승인 관리에서 결정하세요."));
        }
        Some(_) => {}
        None => {
            // Only refuse closing when T3 unambiguously confirms a single matching task exists.
            // Both 0 matches (never created) and >1 matches (ambiguous) must be closable to avoid deadlock.
            if let Ok(matches) = t.list(Some(token)).await
                && matches.len() == 1
            {
                return Err(ApiError::bad(
                    "T3에 이미 만들어진 작업이 있습니다. 결과 확인을 누르세요.",
                ));
            }
        }
    }
    // No decision time: evidence that never led to a task may be proposed again.
    run.review.decision = Decision::Rejected;
    let rooms = state.rooms.read().await;
    validate(rooms.get(room), n)?;
    save(state, &key, &run)
}

pub(super) async fn decide(
    state: &AppState,
    key: &str,
    room: &str,
    n: usize,
    revision: &str,
    step: Transition,
    proposed: Option<github::Evidence>,
) -> Result<(), ApiError> {
    let mut run = load(state, key)?.ok_or_else(stale)?;
    let thread = run
        .thread
        .as_ref()
        .filter(|t| t.status == Status::Done)
        .ok_or_else(stale)?;
    if matches!(step, Transition::Reviewed | Transition::Approved) {
        if run.verified != Some(true) || thread.run_id.is_none() {
            return Err(ApiError::bad("완료된 실행과 검증 결과를 먼저 확인하세요."));
        }
        let live = state
            .t3
            .connector()?
            .read(&thread.id)
            .await
            .map_err(ApiError::bad)?;
        if live.status != Status::Done || live.run_id != thread.run_id {
            return Err(stale());
        }
    }
    super::decide(state, key, &mut run.review, revision, step, proposed).await?;
    let rooms = state.rooms.read().await;
    validate(rooms.get(room), n)?;
    save(state, key, &run)
}
