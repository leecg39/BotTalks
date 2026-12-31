// A user's approval authorizes one immutable server-generated request. Never retry a launch.
use super::ledger::{Ledger, Track};
use super::*;
use crate::t3_history::{SLOW_MS, problem_of};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Earlier attempts that stay readable. `Run::attempts` keeps the true count.
const MEMORY: usize = 10;
/// Stands for the request number of a record that cannot be read.
pub(super) const UNREADABLE: &str = "unreadable";
/// A fault that comes and goes can pass a single check.
const SAMPLES: u32 = 3;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Proposal {
    id: String,
    title: String,
    prompt: String,
    operation: Operation,
    before_ms: Option<u64>,
    slow: bool,
    /// Records before v2.3.0 do not name it.
    #[serde(default)]
    problem: String,
    /// Which attempt at this problem it is, from 1.
    #[serde(default)]
    attempt: usize,
}
impl Proposal {
    pub(super) fn problem(&self) -> &str {
        &self.problem
    }
}
/// What an attempt was good for. It is only known once the owner or T3 ended it.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Effect {
    Fixed,
    /// It was approved, and the same problem came back.
    Regressed,
    Unsolved,
    /// Given up before T3 finished. It says nothing about the fix.
    Closed,
}
/// What is left of an attempt when the next one starts. It has no prompt and no text from T3.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Past {
    request: String,
    title: String,
    pub problem: String,
    operation: Operation,
    effect: Option<Effect>,
    pub started: i64,
    decided: Option<i64>,
    #[serde(default)]
    applied: Option<i64>,
    decision: Decision,
    verified: Option<bool>,
    before_ms: Option<u64>,
    after_ms: Option<u64>,
    #[serde(default)]
    thread: Option<String>,
    #[serde(default)]
    url: Option<String>,
}
impl Past {
    pub(super) fn relapse(&mut self, seen: i64) {
        if self.effect == Some(Effect::Fixed)
            && self.applied.or(self.decided).is_some_and(|at| seen > at)
        {
            self.effect = Some(Effect::Regressed);
        }
    }
    pub(super) fn ended(&self) -> bool {
        !matches!(self.effect, None | Some(Effect::Closed))
    }
    /// For the next request. T3 finds the earlier task by its title.
    fn lesson(&self) -> String {
        let end = match self.effect {
            Some(Effect::Regressed) => "승인했지만 같은 문제가 재발함",
            _ if self.verified == Some(false) => "수정 후 동작 확인에 실패함",
            _ if self.decision == Decision::Rejected => "방 주인이 결과를 거절함",
            _ => "T3 작업이 실패함",
        };
        format!("{} · {end}", bottalks_t3::task_title(&self.request))
    }
}
#[derive(Serialize, Deserialize)]
pub(super) struct Run {
    request: String,
    plan: Proposal,
    started: i64,
    checked: i64,
    /// The last question to T3 about it, also one without an answer.
    #[serde(default)]
    asked: i64,
    thread: Option<Thread>,
    completed: Option<i64>,
    verified: Option<bool>,
    after_ms: Option<u64>,
    #[serde(default)]
    samples: Option<u32>,
    review: Review,
    /// When the owner put the approved change to use, if later than the approval. BotTalks never
    /// deploys, so only the owner knows.
    #[serde(default)]
    applied: Option<i64>,
    attempts: u32,
    /// The latest first.
    #[serde(default)]
    past: Vec<Past>,
    /// Per problem, what the attempts before this one left.
    #[serde(default)]
    tracks: BTreeMap<String, Track>,
}
pub(super) fn enabled() -> bool {
    env::var("BOTTALKS_T3_IMPROVE").as_deref() == Ok("1")
}

impl Run {
    /// Versions before v2.3.0 did not name the problem. One that they started and that is still
    /// open gets its name here, so that it ends like any other.
    pub(super) fn read(raw: &str) -> serde_json::Result<Self> {
        let mut run: Self = serde_json::from_str(raw)?;
        if run.plan.problem.is_empty()
            && !run.finished()
            && let Some(name) = problem_of(run.plan.operation, run.plan.slow, &run.plan.prompt)
        {
            run.plan.problem = name;
        }
        Ok(run)
    }
    /// Whether an approved fix lasts is for the ledger to say. A record without the name of its
    /// problem, from before v2.3.0, claims nothing.
    fn effect(&self) -> Option<Effect> {
        match (self.review.decision, self.review.at) {
            _ if self.failed() => Some(Effect::Unsolved),
            (Decision::Approved, _) if self.plan.problem.is_empty() => None,
            (Decision::Approved, _) => Some(Effect::Fixed),
            (Decision::Rejected, None) => Some(Effect::Closed),
            (Decision::Rejected, _) => Some(Effect::Unsolved),
            _ => None,
        }
    }
    pub(super) fn problem(&self) -> &str {
        &self.plan.problem
    }
    /// Whether the last check is out of date: any message saw the same problem after it. Other
    /// problems, and what was seen before a good check, do not hold up an approval.
    fn outdated(&self, key: &str, ledger: &Ledger) -> bool {
        !self.decided() && ledger.seen(key, &self.plan.problem).last > self.checked
    }
    fn blocked(&self, key: &str, h: &History, ledger: &Ledger) -> bool {
        if self.plan.problem.is_empty() {
            h.blocked()
        } else {
            self.outdated(key, ledger)
        }
    }
    pub(super) fn view(&self, key: &str, h: &History, ledger: &Ledger) -> Value {
        let status = self
            .thread
            .as_ref()
            .map_or(json!("starting"), |t| json!(t.status));
        let mut past = self.all();
        past.iter_mut().for_each(|p| ledger.judge(key, p));
        json!({"request":self.request,"title":self.plan.title,"started":self.started,
            "checkedAt":self.thread.as_ref().map_or(0, |_| self.checked),"status":status,"decision":self.review.decision,
            "decidedAt":self.review.at,"applied":self.applied,"revision":self.review.revision,"github":self.review.github,
            "beforeMs":self.plan.before_ms,"afterMs":self.after_ms,"samples":self.samples,"verified":self.verified,
            "attempts":self.attempts,"blocked":self.blocked(key, h, ledger),"effect":past[0].effect,"past":past[1..],"url":self.thread.as_ref().and_then(|t|t.url.as_ref())})
    }
    /// What the next attempt can know about this one and those before it.
    pub(super) fn memory(&self) -> Vec<Past> {
        let mut past = self.all();
        past.truncate(MEMORY);
        past
    }
    /// This attempt and those before it, the latest first.
    fn all(&self) -> Vec<Past> {
        let last = Past {
            request: self.request.clone(),
            title: self.plan.title.clone(),
            problem: self.plan.problem.clone(),
            operation: self.plan.operation,
            effect: self.effect(),
            started: self.started,
            decided: self.review.at,
            applied: self.applied,
            decision: self.review.decision,
            verified: self.verified,
            before_ms: self.plan.before_ms,
            after_ms: self.after_ms,
            thread: self.thread.as_ref().map(|t| t.id.clone()),
            url: self.thread.as_ref().and_then(|t| t.url.clone()),
        };
        std::iter::once(last)
            .chain(self.past.iter().cloned())
            .collect()
    }
    /// Per problem, what this attempt and those before it left.
    pub(super) fn tracks(&self) -> BTreeMap<String, Track> {
        let mut tracks = self.tracks.clone();
        // An attempt that was given up decided nothing, so its evidence may be proposed again.
        if self.finished() && self.effect() != Some(Effect::Closed) {
            let track = tracks.entry(self.plan.problem.clone()).or_default();
            track.used = track.used.max(self.seen());
            track.tries += 1;
        }
        tracks
    }
    /// When this message was last decided on, and up to when an attempt that does not name its
    /// problem used all its evidence.
    pub(super) fn decisions(&self) -> (i64, i64) {
        let tracks = self.tracks();
        let last = tracks.values().map(|t| t.used).max().unwrap_or(0);
        (last, tracks.get("").map_or(0, |t| t.used))
    }
    // Evidence up to this time was already used for a decision. A failed attempt can be checked
    // again and again, which must not use up what was seen since it failed.
    fn seen(&self) -> i64 {
        match self.completed {
            Some(end) if self.failed() => end,
            _ => self
                .checked
                .max(self.review.at.max(self.applied).unwrap_or(0)),
        }
    }
    fn failed(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|t| t.status == Status::Failed)
    }
    fn decided(&self) -> bool {
        matches!(
            self.review.decision,
            Decision::Approved | Decision::Rejected
        )
    }
    pub(super) fn finished(&self) -> bool {
        self.failed() || self.decided()
    }
}

/// Whether improving helps, over the whole project. Only remembered attempts have an effect.
#[derive(Default, Serialize)]
pub(super) struct Tally {
    attempts: u32,
    fixed: usize,
    regressed: usize,
    unsolved: usize,
}
impl Tally {
    pub(super) fn add(&mut self, key: &str, run: &Run, ledger: &Ledger) {
        self.attempts = self.attempts.saturating_add(run.attempts);
        for mut p in run.memory() {
            ledger.judge(key, &mut p);
            match p.effect {
                Some(Effect::Fixed) => self.fixed += 1,
                Some(Effect::Regressed) => self.regressed += 1,
                Some(Effect::Unsolved) => self.unsolved += 1,
                Some(Effect::Closed) | None => {}
            }
        }
    }
}
pub(super) fn propose(
    key: &str,
    h: &History,
    previous: Option<&Run>,
    ledger: &Ledger,
) -> (Option<Proposal>, Vec<ledger::Held>) {
    let stats = analyze(std::slice::from_ref(h), None);
    let plan = ledger.plan(key, h, &stats, previous);
    let idea = plan
        .idea
        .and_then(|idea| proposal(key, h, previous, ledger, &stats, &idea));
    (idea, plan.held)
}

fn proposal(
    key: &str,
    h: &History,
    previous: Option<&Run>,
    ledger: &Ledger,
    stats: &Value,
    idea: &Value,
) -> Option<Proposal> {
    let operation: Operation = serde_json::from_value(idea["operation"].clone()).ok()?;
    let title = idea["title"].as_str()?.to_owned();
    let slow = idea["priority"] == 2;
    let before_ms = stats["byAction"]
        .as_array()?
        .iter()
        .find(|a| a["action"] == idea["operation"])?["p95Ms"]
        .as_u64();
    let problem = idea["problem"].as_str()?.to_owned();
    let tried = ledger.tried(key, &problem);
    let lessons = if tried.is_empty() {
        String::new()
    } else {
        let list: Vec<_> = tried.iter().map(Past::lesson).collect();
        format!(
            "지난 시도 {}회 (최근 순): {}\n같은 수정을 반복하지 말고, 지난 변경으로 왜 해결되지 않았는지 먼저 확인하세요.\n",
            tried.len(),
            list.join(", ")
        )
    };
    let prompt = format!(
        "봇톡스 개선 요청 · {title}\n{}\n{}\n{lessons}이 프로젝트에서 원인을 재현하고 회귀 테스트를 추가하세요. 재현 가능한 경우에만 최소 수정 후 같은 테스트로 전후 결과를 보고하세요. 관련 코드가 없거나 외부 설정 문제라면 변경하지 말고 근거를 보고하세요. 인증 정보 접근, 커밋, 푸시, 병합, 배포와 외부 발송은 금지합니다.",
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
        problem,
        attempt: tried.len() + 1,
    })
}
/// The tasks in T3 that this message's attempts started.
pub(super) fn thread_ids(raw: &str) -> Vec<String> {
    let run = Run::read(raw).ok();
    let all = run.iter().flat_map(Run::all);
    all.filter_map(|p| p.thread).collect()
}
/// Whether the owner has not ended it yet. One that cannot be read may still be running.
pub(super) fn undecided(raw: &str) -> bool {
    Run::read(raw).map_or(true, |run| !run.decided())
}
/// The last question and the request number of a run whose result is not known yet.
pub(super) fn unsettled(raw: &str) -> Option<(i64, String)> {
    let run = Run::read(raw).ok()?;
    (!run.decided() && run.verified.is_none()).then_some((run.checked.max(run.asked), run.request))
}
fn load(state: &AppState, key: &str) -> Result<Option<Run>, ApiError> {
    state
        .store
        .load_kv(&format!("{key}:pilot"))?
        .map(|v| Run::read(&v.to_string()))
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

/// Asks T3 the same question again and again. The first failure ends it, and the slowest answer
/// counts, because the time before the change is a P95 too.
async fn probe(t: &Connector, op: Operation, id: &str) -> (Outcome, u64, u32) {
    let mut slowest = 0;
    for asked in 1..=SAMPLES {
        let clock = Instant::now();
        // What became of that task is not the question, only whether T3 can tell.
        let answer = if op == Operation::List {
            t.list(None).await.map(|_| Outcome::Ok)
        } else {
            t.read(id).await.map(|_| Outcome::Done)
        };
        slowest = slowest.max(clock.elapsed().as_millis() as u64);
        let outcome = answer.unwrap_or_else(|e| failure(&e));
        if asked == SAMPLES || !matches!(outcome, Outcome::Ok | Outcome::Done) {
            return (outcome, slowest, asked);
        }
    }
    unreachable!("the last sample returns")
}

/// Starts one approved proposal.
pub(super) async fn start(
    state: &AppState,
    room: &str,
    n: usize,
    proposed: &str,
) -> Result<(), ApiError> {
    let t = state.t3.connector()?;
    let key = binding_key(room, n, t);
    let _lock = state.t3.lock_root(&key)?;
    online(t).await?;
    if !enabled() || !t.writable() {
        return Err(ApiError::forbidden("개선 실행 권한이 없습니다."));
    }
    validate(state.rooms.read().await.get(room), n)?;
    let history = history_for(state, &key)?;
    let previous = load(state, &key)?;
    let ledger = Ledger::read(state, t)?;
    let plan = propose(&key, &history, previous.as_ref(), &ledger)
        .0
        .filter(|p| p.id == proposed)
        .ok_or_else(stale)?;
    if let Some(before) = &previous
        && let Some(thread) = still_there(t, before).await?
    {
        let run = load(state, &key)?.ok_or_else(stale)?;
        absorb(state, room, n, &key, run, history, thread).await?;
        return Err(ApiError(CoreError::with_status(
            409,
            "이전 개선 작업이 T3에 있어 새로 시작하지 않았습니다. 그 작업을 이어서 확인하세요.",
        )));
    }
    let run = Run {
        request: Uuid::new_v4().to_string(),
        started: now_ms(),
        checked: 0,
        asked: 0,
        plan,
        thread: None,
        completed: None,
        verified: None,
        after_ms: None,
        samples: None,
        review: Review::new(),
        applied: None,
        tracks: previous.as_ref().map(Run::tracks).unwrap_or_default(),
        past: previous.as_ref().map(Run::memory).unwrap_or_default(),
        attempts: previous
            .as_ref()
            .map_or(1, |r| r.attempts.saturating_add(1)),
    };
    {
        let rooms = state.rooms.read().await;
        validate(rooms.get(room), n)?;
        save(state, &key, &run)?;
    }
    match t.launch(&run.plan.prompt, &run.request).await {
        Ok(thread) => absorb(state, room, n, &key, run, history, thread).await,
        // Nothing was started, so nothing stays. The message may be gone by now.
        Err(e) if e.refused => {
            let rooms = state.rooms.read().await;
            validate(rooms.get(room), n)?;
            match previous {
                Some(before) => save(state, &key, &before)?,
                None => state.store.delete_kv(&format!("{key}:pilot"))?,
            }
            Err(ApiError::bad(format!(
                "{e} 개선 작업은 시작되지 않았습니다."
            )))
        }
        Err(_) => Ok(()), // Persisted reservation is recoverable by clientRequestId.
    }
}

async fn online(t: &Connector) -> Result<(), ApiError> {
    if t.connected().await {
        Ok(())
    } else {
        Err(ApiError::bad("T3에 다시 연결하세요."))
    }
}

/// The task of an attempt that was given up without an answer, or that stopped in T3 and goes on.
/// A second one next to it would do the same work for the same money.
async fn still_there(t: &Connector, before: &Run) -> Result<Option<Thread>, ApiError> {
    match &before.thread {
        // One that T3 has twice, or that it only lists, is followed again too. The owner can
        // then stop following it for good. Refusing here would end all improvements.
        None => {
            let found = t.list(Some(&before.request)).await;
            let Some(one) = found.map_err(ApiError::bad)?.into_iter().next() else {
                return Ok(None);
            };
            Ok(Some(t.read(&one.id).await.unwrap_or(one)))
        }
        Some(old) if old.status == Status::Failed && !before.decided() => {
            match t.poll(&old.id).await {
                Ok(now) => Ok((now.status != Status::Failed).then_some(now)),
                // T3 answers, but it has no such task any more.
                Err(e) if failure(&e) == Outcome::Rejected => Ok(None),
                Err(e) => Err(ApiError::bad(e)),
            }
        }
        Some(_) => Ok(None),
    }
}

async fn find(t: &Connector, request: &str) -> Result<Option<Thread>, ApiError> {
    let matches = t.list(Some(request)).await.map_err(ApiError::bad)?;
    match matches.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(t.read(&one.id).await.map_err(ApiError::bad)?)),
        _ => Err(ApiError::bad(
            "기존 요청을 한 건으로 확인할 수 없습니다. T3에서 확인하세요.",
        )),
    }
}

/// Asks T3 what became of an attempt. It never starts one.
pub(super) async fn inspect(
    state: &AppState,
    room: &str,
    n: usize,
    token: &str,
) -> Result<(), ApiError> {
    let t = state.t3.connector()?;
    let key = binding_key(room, n, t);
    let _lock = state.t3.lock_root(&key)?;
    online(t).await?;
    let history = history_for(state, &key)?;
    let mut run = load(state, &key)?
        .filter(|r| r.request == token && !r.decided())
        .ok_or_else(stale)?;
    // Before the answer, so that one that never answers has had its turn as well.
    run.asked = now_ms();
    {
        let rooms = state.rooms.read().await;
        validate(rooms.get(room), n)?;
        save(state, &key, &run)?;
    }
    let thread = match &run.thread {
        Some(old) => t.poll(&old.id).await.map_err(ApiError::bad)?,
        None => find(t, token).await?.ok_or_else(|| {
            ApiError::bad("T3에서 이 요청의 작업을 찾지 못했습니다. T3에서 확인하세요.")
        })?,
    };
    absorb(state, room, n, &key, run, history, thread).await
}

/// Stores what T3 says about an attempt, and checks the result of a finished one.
async fn absorb(
    state: &AppState,
    room: &str,
    n: usize,
    key: &str,
    mut run: Run,
    mut history: History,
    mut thread: Thread,
) -> Result<(), ApiError> {
    let t = state.t3.connector()?;
    if run.thread.is_none() {
        run.review = Review::new();
    }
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
        run.samples = None;
    }
    let prior_verdict = run.verified;
    let mut observed = false;
    if matches!(thread.status, Status::Done | Status::Failed) {
        // Versions before v2.3.0 kept no time for a failure. It was over at the last check.
        let same = run.thread.as_ref().map(|t| t.status) == Some(thread.status);
        let end = if same { run.checked } else { now_ms() };
        run.completed.get_or_insert(end);
    }
    if thread.status == Status::Done {
        let end = run.completed.unwrap_or(0);
        let op = run.plan.operation;
        let sample = match op {
            Operation::List | Operation::Refresh => {
                // Probe the original linked task when present instead of only the improvement itself.
                let target = match state.store.load_kv(key)?.map(serde_json::from_value) {
                    Some(Ok(Binding::Linked { thread: orig, .. })) => orig.id,
                    _ => thread.id.clone(),
                };
                let (outcome, ms, asked) = probe(t, op, &target).await;
                // A read of another thread must not resolve the original thread's failed check.
                if op == Operation::List {
                    history.record(now_ms(), op, outcome, ms);
                    observed = true;
                }
                Some((matches!(outcome, Outcome::Ok | Outcome::Done), ms, asked))
            }
            _ => history
                .last_observation(op, end)
                .map(|(ok, ms)| (ok, ms, 1)),
        };
        run.after_ms = sample.map(|s| s.1);
        run.samples = sample.map(|s| s.2);
        run.verified = sample.map(|(ok, ms, _)| ok && (!run.plan.slow || ms < SLOW_MS));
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
    save(state, key, &run)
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
    let saved = load(state, &key);
    if token == UNREADABLE && saved.is_err() {
        let rooms = state.rooms.read().await;
        validate(rooms.get(room), n)?;
        state.store.delete_kv(&format!("{key}:pilot"))?;
        return Ok(());
    }
    let mut run = saved?
        .filter(|r| r.request == token && !r.decided())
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
    // No decision time: giving up says nothing about the problem.
    run.review.decision = Decision::Rejected;
    let rooms = state.rooms.read().await;
    validate(rooms.get(room), n)?;
    save(state, &key, &run)
}

/// The approved change of this attempt or an earlier one is in use from now on. What was seen
/// before says nothing about it.
pub(super) async fn apply(
    state: &AppState,
    room: &str,
    n: usize,
    token: &str,
) -> Result<(), ApiError> {
    let key = binding_key(room, n, state.t3.connector()?);
    let _lock = state.t3.lock_root(&key)?;
    let mut run = load(state, &key)?.ok_or_else(stale)?;
    let now = now_ms();
    if run.request == token && run.effect() == Some(Effect::Fixed) {
        run.applied = Some(now);
    } else {
        let old = run
            .past
            .iter_mut()
            .find(|p| p.request == token && p.effect == Some(Effect::Fixed))
            .ok_or_else(stale)?;
        old.applied = Some(now);
        let track = run.tracks.entry(old.problem.clone()).or_default();
        track.used = track.used.max(now);
    }
    let rooms = state.rooms.read().await;
    validate(rooms.get(room), n)?;
    save(state, &key, &run)
}

/// The owner looked at a problem that several attempts did not solve and allows as many more.
pub(super) async fn resume(
    state: &AppState,
    room: &str,
    n: usize,
    problem: &str,
) -> Result<(), ApiError> {
    let t = state.t3.connector()?;
    let key = binding_key(room, n, t);
    validate(state.rooms.read().await.get(room), n)?;
    let ledger = Ledger::read(state, t)?;
    let (_, held) = propose(
        &key,
        &history_for(state, &key)?,
        load(state, &key)?.as_ref(),
        &ledger,
    );
    let (tries, holder) = held
        .iter()
        .any(|h| h.problem == problem)
        .then(|| ledger.pardon(&key, problem))
        .flatten()
        .ok_or_else(stale)?;
    let _lock = state.t3.lock_root(&holder)?;
    let mut run = load(state, &holder)?.ok_or_else(stale)?;
    run.tracks.entry(problem.to_owned()).or_default().excused = tries;
    save(state, &holder, &run)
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
    let history = history_for(state, key)?;
    let ledger = Ledger::read(state, state.t3.connector()?)?;
    let thread = run
        .thread
        .as_ref()
        .filter(|t| t.status == Status::Done)
        .ok_or_else(stale)?;
    if matches!(step, Transition::Reviewed | Transition::Approved) {
        if run.verified != Some(true) || thread.run_id.is_none() {
            return Err(ApiError::bad("완료된 실행과 검증 결과를 먼저 확인하세요."));
        }
        if run.outdated(key, &ledger) {
            return Err(ApiError::bad(
                "마지막 확인 뒤에 같은 문제가 다시 나타났습니다. 자율 개선에서 결과 확인을 다시 누르세요.",
            ));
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
    let blocked = run.blocked(key, &history, &ledger);
    super::decide(blocked, &mut run.review, revision, step, proposed).await?;
    run.applied = None;
    let rooms = state.rooms.read().await;
    validate(rooms.get(room), n)?;
    save(state, key, &run)
}
