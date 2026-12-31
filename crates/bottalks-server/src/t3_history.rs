//! One root message and T3 project. Only fixed categories, counters and times are retained.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const MAX_GROUPS: usize = 50;
pub(crate) const SLOW_MS: u64 = 1000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Operation {
    List,
    Link,
    Launch,
    Refresh,
    Share,
    Unlink,
    ClearPending,
    Send,
    ClearOutgoing,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Ok,
    Running,
    NeedsInput,
    Done,
    Failed,
    Network,
    Auth,
    Invalid,
    Rejected,
    Unknown,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    at: i64,
    action: Operation,
    outcome: Outcome,
    duration_ms: u64,
    count: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    elapsed_ms: Option<u64>,
}

/// One kind of trouble under one name, for example `list:network` or `list:slow`.
fn problem(op: Operation, cause: impl Serialize) -> String {
    let text = |v: Value| v.as_str().unwrap_or_default().to_owned();
    format!("{}:{}", text(json!(op)), text(json!(cause)))
}
/// The problem that a request without its name was about. Its text has the advice for the cause.
pub(crate) fn problem_of(op: Operation, slow: bool, prompt: &str) -> Option<String> {
    use Outcome::*;
    if slow {
        return Some(problem(op, "slow"));
    }
    [Network, Auth, Invalid, Rejected, Failed]
        .into_iter()
        .find(|cause| prompt.contains(advice(*cause).1))
        .map(|cause| problem(op, cause))
}
enum Verdict {
    Success,
    Failure(u32),
    Inconclusive,
}

#[derive(Serialize)]
struct Alert {
    action: Operation,
    outcome: Outcome,
    count: u32,
    recovered: bool,
}

#[derive(Serialize, Deserialize)]
enum Clock {
    Started(i64),
    Finished(u64),
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    action: Operation,
    outcome: Outcome,
    count: u32,
    recovered: bool,
    recurrences: u32,
    at: i64,
    /// `at` moves when the check recovers. This one does not.
    #[serde(default)]
    failed_at: i64,
}
/// The last two slow answers of one operation. Like a failure, one alone is no evidence.
#[derive(Default, Serialize, Deserialize)]
struct Slow {
    at: i64,
    before: i64,
}
#[derive(Clone, Copy, Default)]
pub(crate) struct Seen {
    pub last: i64,
    /// It is certain that the problem was there again after any time before this.
    pub sure: i64,
}

// One bounded counter per operation and failure type, independent of the event window.
fn observe(checks: &mut Vec<Check>, e: &Event, verdict: Verdict) {
    match verdict {
        Verdict::Success => {
            checks.retain(|c| c.action != e.action || c.count >= 2 || c.recurrences > 0);
            for c in checks
                .iter_mut()
                .filter(|c| c.action == e.action && !c.recovered)
            {
                c.recovered = true;
                c.at = e.at;
            }
        }
        Verdict::Failure(n) => {
            if let Some(c) = checks
                .iter_mut()
                .find(|c| c.action == e.action && c.outcome == e.outcome)
            {
                if c.recovered {
                    c.recurrences = c.recurrences.saturating_add(1);
                    c.count = 0;
                }
                c.recovered = false;
                c.count = c.count.saturating_add(n);
                c.at = e.at;
                c.failed_at = e.at;
            } else {
                checks.push(Check {
                    action: e.action,
                    outcome: e.outcome,
                    count: n,
                    recovered: false,
                    recurrences: 0,
                    at: e.at,
                    failed_at: e.at,
                });
            }
        }
        Verdict::Inconclusive => {}
    }
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct History {
    #[serde(default)]
    checks: Option<Vec<Check>>,
    events: Vec<Event>,
    clock: Option<Clock>,
    #[serde(default)]
    task_failed: bool,
    #[serde(default)]
    slow: BTreeMap<Operation, Slow>,
}

impl History {
    pub(crate) fn record(
        &mut self,
        at: i64,
        action: Operation,
        outcome: Outcome,
        duration_ms: u64,
    ) {
        use Operation::*;
        use Outcome::*;
        match (action, outcome) {
            (Launch | Link, Running | NeedsInput | Unknown | Done | Failed) => {
                self.clock = Some(Clock::Started(at));
            }
            (Refresh, Running | NeedsInput) if matches!(self.clock, Some(Clock::Finished(_))) => {
                self.clock = Some(Clock::Started(at));
            }
            // T3 works on the thread again.
            (Send, Ok) if matches!(self.clock, Some(Clock::Finished(_))) => {
                self.clock = Some(Clock::Started(at));
            }
            (Unlink | ClearPending, Ok) => self.clock = None,
            _ => {}
        }
        let elapsed_ms = match (&self.clock, outcome) {
            (Some(Clock::Started(start)), Done | Failed) => {
                let elapsed = at.saturating_sub(*start).max(0) as u64;
                self.clock = Some(Clock::Finished(elapsed));
                Some(elapsed)
            }
            (Some(Clock::Finished(elapsed)), Done | Failed) => Some(*elapsed),
            _ => None,
        };

        let mut checks = self.all_checks();
        let event = Event {
            at,
            action,
            outcome,
            duration_ms,
            count: 1,
            elapsed_ms,
        };
        let verdict = match outcome {
            Outcome::Failed if action == Refresh && self.task_failed => Verdict::Inconclusive,
            _ => self.verdicts(std::iter::once(&event)).last().unwrap().1,
        };
        match outcome {
            Outcome::Failed => self.task_failed = true,
            Outcome::Ok | Outcome::Running | Outcome::NeedsInput | Outcome::Done
                if matches!(
                    action,
                    Launch | Link | Refresh | Unlink | ClearPending | Send
                ) =>
            {
                self.task_failed = false;
            }
            Outcome::Unknown if matches!(action, Launch | Link) => {
                self.task_failed = false;
            }
            _ => {}
        }
        observe(&mut checks, &event, verdict);
        self.checks = Some(checks);
        if duration_ms >= SLOW_MS {
            let slow = self.slow.entry(action).or_default();
            slow.before = std::mem::replace(&mut slow.at, at);
        }
        if action == Refresh
            && let Some(last) = self.events.first_mut()
            && last.action == action
            && last.outcome == outcome
        {
            last.count = last.count.saturating_add(1);
            last.at = at;
            last.duration_ms = duration_ms;
            return;
        }
        self.events.insert(0, event);
        self.events.truncate(MAX_GROUPS);
    }

    // Replaying each root separately prevents a successful query in another room
    // from closing an incident. Only the first observation counts a failed task.
    fn replay(&self) -> impl Iterator<Item = (&Event, Verdict)> {
        self.verdicts(std::iter::empty())
    }

    fn verdicts<'a>(
        &'a self,
        extra: impl Iterator<Item = &'a Event>,
    ) -> impl Iterator<Item = (&'a Event, Verdict)> {
        use Operation::*;
        use Outcome::*;
        let mut task_failed = false;
        self.events.iter().rev().chain(extra).map(move |e| {
            let verdict = match e.outcome {
                Unknown => {
                    if matches!(e.action, Launch | Link) {
                        task_failed = false;
                    }
                    Verdict::Inconclusive
                }
                Ok | Running | NeedsInput | Done => {
                    if matches!(
                        e.action,
                        Launch | Link | Refresh | Unlink | ClearPending | Send
                    ) {
                        task_failed = false;
                    }
                    Verdict::Success
                }
                Failed if e.action == Refresh && task_failed => Verdict::Inconclusive,
                Failed => {
                    task_failed = true;
                    Verdict::Failure(1)
                }
                Auth | Network | Invalid | Rejected => Verdict::Failure(e.count),
            };
            (e, verdict)
        })
    }

    fn all_checks(&self) -> Vec<Check> {
        self.checks.clone().unwrap_or_else(|| {
            let mut checks = Vec::new();
            for (event, verdict) in self.replay() {
                observe(&mut checks, event, verdict);
            }
            checks
        })
    }

    fn registered(&self) -> impl Iterator<Item = Check> {
        self.all_checks()
            .into_iter()
            .filter(|c| c.count >= 2 || c.recurrences > 0)
    }

    pub(crate) fn last_observation(&self, op: Operation, after: i64) -> Option<(bool, u64)> {
        self.events
            .iter()
            .find(|e| e.action == op && e.at > after)
            .map(|e| {
                (
                    matches!(
                        e.outcome,
                        Outcome::Ok | Outcome::Done | Outcome::Running | Outcome::NeedsInput
                    ),
                    e.duration_ms,
                )
            })
    }

    /// When each problem was last seen, if it was seen more than once. It outlives the events.
    pub(crate) fn evidence(&self) -> BTreeMap<String, Seen> {
        let mut found: BTreeMap<String, Seen> = self
            .registered()
            .map(|c| {
                // Older records only have the events, or the time of a check that is still open.
                let shown = self
                    .events
                    .iter()
                    .find(|e| e.action == c.action && e.outcome == c.outcome);
                let at = match (c.failed_at, shown) {
                    (0, Some(e)) => e.at,
                    (0, None) if !c.recovered => c.at,
                    (at, _) => at,
                };
                (problem(c.action, c.outcome), Seen { last: at, sure: at })
            })
            .collect();
        for (&op, slow) in self.slow.iter().filter(|(_, s)| s.before > 0) {
            let seen = Seen {
                last: slow.at,
                sure: slow.before,
            };
            found.insert(problem(op, "slow"), seen);
        }
        found
    }

    /// Whether a repeated failure still waits for a success of its operation.
    pub(crate) fn open(&self, name: &str) -> bool {
        self.registered()
            .any(|c| !c.recovered && problem(c.action, c.outcome) == name)
    }

    pub(crate) fn recover_action(&mut self, at: i64, action: Operation) {
        let mut checks = self.all_checks();
        checks.retain(|c| c.action != action || c.count >= 2 || c.recurrences > 0);
        for c in checks
            .iter_mut()
            .filter(|c| c.action == action && !c.recovered)
        {
            c.recovered = true;
            c.at = at;
        }
        self.checks = Some(checks);
    }

    pub(crate) fn blocked(&self) -> bool {
        // Send refusals and local housekeeping validation errors do not invalidate a finished task.
        self.registered().any(|c| {
            !c.recovered
                && !matches!(
                    c.action,
                    Operation::Send
                        | Operation::ClearPending
                        | Operation::ClearOutgoing
                        | Operation::Unlink
                )
        })
    }

    pub(crate) fn checks(&self) -> Value {
        json!(self.registered().collect::<Vec<_>>())
    }

    fn alerts(&self) -> Vec<Alert> {
        let mut alerts: Vec<Alert> = vec![];
        for (e, verdict) in self.replay() {
            let count = match verdict {
                Verdict::Failure(count) => count,
                Verdict::Inconclusive => continue,
                Verdict::Success => {
                    for alert in alerts.iter_mut().filter(|a| a.action == e.action) {
                        alert.recovered = true;
                    }
                    continue;
                }
            };
            let previous = alerts
                .iter()
                .position(|a| !a.recovered && a.action == e.action && a.outcome == e.outcome)
                .map_or(0, |i| alerts.remove(i).count);
            alerts.push(Alert {
                action: e.action,
                outcome: e.outcome,
                count: count.saturating_add(previous),
                recovered: false,
            });
        }
        alerts.retain(|a| a.count >= 2);
        alerts.reverse();
        alerts
    }

    pub(crate) fn report(&self) -> Value {
        json!({"events": self.events, "alerts": self.alerts()})
    }
}

#[derive(Default)]
struct Totals {
    attempts: u64,
    failures: BTreeMap<Outcome, u64>,
    durations: Vec<u64>,
}

// Nearest rank in sorted samples. Each group retains just its latest duration.
fn p95(sorted: &[u64]) -> Option<u64> {
    sorted
        .get((sorted.len() * 95).div_ceil(100).checked_sub(1)?)
        .copied()
}

fn median(sorted: &[u64]) -> Option<f64> {
    let end = sorted.len().checked_sub(1)?;
    Some((sorted[end / 2] as f64 + sorted[sorted.len() / 2] as f64) / 2.0)
}

fn operation_name(op: Operation) -> &'static str {
    match op {
        Operation::List => "목록 조회",
        Operation::Link => "기존 작업 연결",
        Operation::Launch => "작업 시작",
        Operation::Refresh => "상태 조회",
        Operation::Share => "결과 공유",
        Operation::Unlink => "연결 해제",
        Operation::ClearPending => "시작 대기 해제",
        Operation::Send => "답 보내기",
        Operation::ClearOutgoing => "전송 확인",
    }
}

fn advice(outcome: Outcome) -> (&'static str, &'static str) {
    match outcome {
        Outcome::Network => (
            "통신 오류",
            "T3 서버가 실행 중인지, 연결 포트가 맞는지 확인하세요.",
        ),
        Outcome::Auth => (
            "인증 오류",
            "개발 탭에서 T3에 다시 연결하고 권한을 확인하세요.",
        ),
        Outcome::Invalid => ("응답 오류", "T3 버전과 연결 모듈의 호환성을 점검하세요."),
        Outcome::Rejected => ("요청 거절", "선택한 작업과 실행 권한을 확인하세요."),
        Outcome::Failed => (
            "작업 실패",
            "T3에서 실패한 작업의 마지막 실행 기록을 검토하세요.",
        ),
        _ => unreachable!("only failure verdicts have a cause"),
    }
}

fn comparison(mut samples: Vec<(&Event, u32)>, unit_cost: Option<u32>) -> Value {
    let size = (samples.len() / 2).min(20);
    if size < 5 {
        return Value::Null;
    }
    samples.sort_by_key(|(e, _)| std::cmp::Reverse(e.at));
    let window = |rows: &[(&Event, u32)]| {
        let mut durations: Vec<_> = rows.iter().map(|(e, _)| e.duration_ms).collect();
        durations.sort_unstable();
        let launches = rows
            .iter()
            .filter(|(e, _)| e.action == Operation::Launch)
            .count() as u64;
        let failures: u64 = rows.iter().map(|(_, n)| u64::from(*n)).sum();
        let attempts: u64 = rows.iter().map(|(e, _)| u64::from(e.count)).sum();
        json!({"attempts":attempts,"failures":failures,"launches":launches,"p95Ms":p95(&durations),
            "estimatedKrw":unit_cost.map(|c|u64::from(c)*launches)})
    };
    json!({"size":size,"recent":window(&samples[..size]),"prior":window(&samples[size..size*2])})
}

pub(crate) fn analyze(histories: &[History], unit_cost: Option<u32>) -> Value {
    let mut samples_timed = Vec::new();
    let mut unresolved = BTreeMap::new();
    let mut groups: BTreeMap<Operation, Totals> = BTreeMap::new();
    let (mut active, mut recovered, mut repeats) = (0_u64, 0_u64, 0_u64);
    for history in histories {
        for alert in history.registered() {
            if alert.recovered {
                recovered += 1;
            } else {
                active += 1;
                *unresolved
                    .entry((alert.action, alert.outcome))
                    .or_insert(0_u64) += 1;
            }
        }
        for (event, verdict) in history.replay() {
            samples_timed.push((
                event,
                match verdict {
                    Verdict::Failure(n) => n,
                    _ => 0,
                },
            ));
            let totals = groups.entry(event.action).or_default();
            totals.attempts += u64::from(event.count);
            totals.durations.push(event.duration_ms);
            if let Verdict::Failure(n) = verdict {
                *totals.failures.entry(event.outcome).or_default() += u64::from(n);
            }
            if event.action == Operation::Refresh && event.outcome == Outcome::Running {
                repeats += u64::from(event.count.saturating_sub(1));
            }
        }
    }

    let launches = groups.get(&Operation::Launch).map_or(0, |g| g.attempts);
    let mut attempts = 0_u64;
    let mut failures = 0_u64;
    let mut durations = Vec::new();
    let mut by_action = Vec::new();
    let mut suggestions = Vec::new();
    let mut failed_launches = 0;
    for (op, mut totals) in groups {
        let name = operation_name(op);
        let errors: u64 = totals.failures.values().sum();
        attempts += totals.attempts;
        failures += errors;
        if op == Operation::Launch {
            failed_launches = errors;
        }
        durations.extend_from_slice(&totals.durations);
        totals.durations.sort_unstable();
        let tail = p95(&totals.durations);
        let samples = totals.durations.len();
        by_action.push(json!({
            "action": op, "attempts": totals.attempts, "failures": errors,
            "samples": samples, "medianMs": median(&totals.durations), "p95Ms": tail,
        }));
        // The worst cause, and every other one that is still open: one must not hide another.
        let mut causes: Vec<_> = totals
            .failures
            .iter()
            .map(|(&cause, &count)| (unresolved.contains_key(&(op, cause)), count, cause))
            .collect();
        causes.sort_unstable_by(|a, b| b.cmp(a));
        let worst = causes.first().map(|c| c.2);
        for (open, count, outcome) in causes {
            if !open && Some(outcome) != worst {
                continue;
            }
            let (cause, mut tip) = advice(outcome);
            if op == Operation::Launch && matches!(outcome, Outcome::Network | Outcome::Invalid) {
                tip = "다시 시작하기 전에 T3 작업 목록에서 이미 생성된 작업이 있는지 확인하세요.";
            }
            suggestions.push(json!({
                "operation":op, "cause":outcome, "problem":problem(op,outcome), "priority": if open {1} else {3},
                "title":format!("{name} 오류 점검"),
                "reason": format!("시도 {}회 중 {cause} {count}건", totals.attempts),
                "action": tip,
            }));
        }
        if let Some(ms) = tail.filter(|&ms| ms >= SLOW_MS) {
            suggestions.push(json!({
                "operation":op,"problem":problem(op,"slow"),"priority":2, "title": format!("{name} 지연 점검"),
                "reason": format!("최근 묶음 {samples}개에서 마지막 응답 시간의 P95가 {ms}ms입니다."),
                "action": "작업 이력에서 오류가 발생한 시점과 정상 처리된 시점의 응답 시간을 비교하세요.",
            }));
        }
    }
    if repeats >= 3 {
        suggestions.push(json!({
            "operation":Operation::Refresh,"problem":problem(Operation::Refresh,"polling"),"priority":4, "title": "상태 조회 간격 점검",
            "reason": format!("실행 중 상태가 이어진 묶음에서 첫 조회 이후 추가로 {repeats}회 조회했습니다."),
            "action": "진행 상황을 볼 필요가 없으면 채팅 탭으로 전환해 자동 조회를 멈추세요.",
        }));
    }
    suggestions.sort_by_key(|idea| idea["priority"].as_u64());
    durations.sort_unstable();
    json!({
        "comparison": comparison(samples_timed,unit_cost),
        "failedLaunches":failed_launches,
        "failedLaunchEstimate":unit_cost.and_then(|cost|failed_launches.checked_mul(u64::from(cost))),
        "attempts": attempts, "failures": failures, "launches": launches,
        "estimatedKrw": unit_cost.and_then(|cost| launches.checked_mul(u64::from(cost))),
        "samples": durations.len(), "medianMs": median(&durations), "p95Ms": p95(&durations),
        "byAction": by_action, "suggestions": suggestions,
        "evaluation": {"active": active, "recovered": recovered},
    })
}

#[cfg(test)]
mod tests {
    use super::{History, Operation::*, Outcome::*, analyze};
    use serde_json::json;

    #[test]
    fn repeated_errors_survive_restart_and_recover_only_on_success_of_same_operation() {
        let mut h = History::default();
        h.record(1, Refresh, Network, 40);
        h.record(2, Refresh, Network, 60);
        h.record(3, List, Ok, 10);
        h.record(4, Refresh, Unknown, 1);
        let mut h: History = serde_json::from_value(json!(h)).unwrap();
        let report = h.report();
        assert_eq!(
            report["events"][2],
            json!({
                "at":2,"action":"refresh","outcome":"network","durationMs":60,"count":2
            })
        );
        assert_eq!(
            report["alerts"],
            json!([
                {"action":"refresh","outcome":"network","count":2,"recovered":false}
            ])
        );
        h.record(5, Refresh, NeedsInput, 9);
        h.record(6, Refresh, Network, 4);
        assert_eq!(
            h.report()["alerts"],
            json!([
                {"action":"refresh","outcome":"network","count":2,"recovered":true}
            ])
        );
    }

    #[test]
    fn regression_survives_rollover_migration_and_restart() {
        let mut h = History::default();
        h.record(1, Refresh, Network, 1);
        assert!(!h.blocked());
        h.record(2, Refresh, Network, 2);
        h.checks = None;
        assert!(h.blocked());
        h.record(3, Refresh, Done, 3);
        assert!(!h.blocked());
        for i in 4..80 {
            h.record(i, List, Ok, 1);
        }
        let mut h: History = serde_json::from_value(json!(h)).unwrap();
        h.record(81, Refresh, Network, 1);
        h.record(82, List, Ok, 1);
        assert!(h.blocked());
        assert_eq!(h.checks()[0]["recurrences"], 1);
        h.record(83, Refresh, Done, 2);
        assert!(!h.blocked());
        h.record(84, Refresh, Network, 2);
        assert_eq!(h.checks()[0]["recurrences"], 2);
    }

    #[test]
    fn compares_equal_windows_and_prioritizes_open_checks() {
        let mut h = History::default();
        for i in 1..=8 {
            h.record(i, List, Ok, 1100);
        }
        assert!(analyze(std::slice::from_ref(&h), None)["comparison"].is_null());
        h.record(9, Launch, Network, 20);
        h.record(10, Launch, Network, 30);
        let report = analyze(&[h], Some(450));
        assert_eq!(report["comparison"]["recent"]["estimatedKrw"], 900);
        assert_eq!(report["comparison"]["prior"]["estimatedKrw"], 0);
        assert_eq!(report["comparison"]["size"], 5);
        assert_eq!(report["failedLaunchEstimate"], 900);
        assert_eq!(report["suggestions"][0]["priority"], 1);
        assert_eq!(report["suggestions"][0]["operation"], "launch");
    }

    #[test]
    fn separate_causes_and_operations_do_not_combine() {
        let mut h = History::default();
        h.record(1, List, Network, 1);
        h.record(2, Launch, Network, 1);
        h.record(3, List, Auth, 1);
        assert_eq!(h.report()["alerts"], json!([]));
        h.record(4, List, Network, 1);
        h.record(5, List, Auth, 1);
        assert_eq!(
            h.report()["alerts"],
            json!([
                {"action":"list","outcome":"auth","count":2,"recovered":false},
                {"action":"list","outcome":"network","count":2,"recovered":false}
            ])
        );
    }

    #[test]
    fn repeated_observations_of_one_failed_task_count_once_and_preserve_finish_time() {
        let mut h = History::default();
        h.record(10, Launch, Running, 4);
        h.record(30, Refresh, Failed, 1);
        h.record(40, Refresh, Failed, 1);
        h.record(50, List, Ok, 1);
        h.record(60, Refresh, Failed, 1);
        assert_eq!(h.report()["alerts"], json!([]));
        assert_eq!(h.report()["events"][0]["elapsedMs"], 20);
        h.record(70, Unlink, Ok, 1);
        h.record(80, Link, Running, 3);
        h.record(90, Refresh, Failed, 1);
        assert_eq!(h.report()["events"][0]["elapsedMs"], 10);
        assert_eq!(h.report()["alerts"][0]["count"], 2);
    }

    #[test]
    fn resumed_thread_uses_time_since_observed_restart() {
        let mut h = History::default();
        h.record(10, Link, Done, 2);
        h.record(80, Refresh, Running, 2);
        h.record(90, Refresh, Running, 2);
        h.record(100, Refresh, Done, 2);
        assert_eq!(h.report()["events"][0]["elapsedMs"], 20);
    }

    #[test]
    fn a_message_starts_the_task_again_and_its_refusals_do_not_block_a_review() {
        let mut h = History::default();
        h.record(10, Link, Running, 2);
        h.record(20, Refresh, Failed, 2);
        h.record(50, Send, Ok, 2);
        h.record(60, Refresh, Failed, 2);
        assert_eq!(h.report()["events"][0]["elapsedMs"], 10);
        assert_eq!(h.report()["alerts"][0]["count"], 2, "two failed runs");
        h.record(70, Refresh, Done, 2);
        h.record(80, Send, Rejected, 2);
        h.record(90, Send, Rejected, 2);
        assert_eq!(h.checks()[1]["action"], "send");
        assert!(!h.blocked());
    }

    #[test]
    fn bounded_evidence_expires_while_the_active_task_clock_survives() {
        let mut h = History::default();
        h.record(10, Link, Running, 1);
        h.record(11, Refresh, Network, 1);
        h.record(12, Refresh, Network, 1);
        for at in 13..65 {
            h.record(at, List, Ok, 1);
        }
        assert_eq!(h.report()["events"].as_array().unwrap().len(), 50);
        assert_eq!(h.report()["alerts"], json!([]));
        h.record(70, Refresh, Done, 2);
        assert_eq!(h.report()["events"][0]["elapsedMs"], 60);
    }

    #[test]
    fn empty_history_has_no_measurements_or_improvement_claims() {
        let report = analyze(&[], None);
        assert_eq!(report["samples"], 0);
        for name in ["medianMs", "p95Ms", "estimatedKrw"] {
            assert!(report[name].is_null());
        }
        assert_eq!(report["suggestions"], json!([]));
        assert_eq!(report["byAction"], json!([]));
    }

    #[test]
    fn coalesced_polls_count_as_attempts_but_supply_one_duration_sample() {
        let mut h = History::default();
        h.record(1, Launch, Running, 5);
        for n in 2..=11 {
            h.record(n, Refresh, Running, 55);
        }
        h.record(12, Refresh, Network, 9999);
        h.record(13, Refresh, Network, 1200);
        h.record(14, Refresh, Running, 45);
        let report = analyze(&[h], Some(25));
        assert_eq!(report["attempts"], 14);
        assert_eq!(report["failures"], 2);
        assert_eq!(report["samples"], 4);
        assert_eq!(report["medianMs"], 50.0);
        assert_eq!(report["p95Ms"], 1200);
        assert_eq!(report["evaluation"], json!({"active":0,"recovered":1}));
        assert_eq!(
            report["byAction"][1],
            json!({
                "action":"refresh", "attempts":13, "failures":2, "samples":3, "medianMs":55.0, "p95Ms":1200
            })
        );
        let suggestions = report["suggestions"].as_array().unwrap();
        for evidence in ["통신 오류 2건", "1200ms", "9회"] {
            assert!(
                suggestions
                    .iter()
                    .any(|s| s["reason"].as_str().unwrap().contains(evidence))
            );
        }
    }

    #[test]
    fn distinct_roots_keep_separate_incidents_and_all_launch_attempts_count() {
        let mut a = History::default();
        a.record(1, Launch, Rejected, 5);
        a.record(2, Launch, Rejected, 6);
        a.record(3, Launch, Network, 9);
        let mut b = History::default();
        b.record(4, Launch, Running, 9);
        b.record(5, Refresh, Failed, 7);
        b.record(6, Refresh, Failed, 9);
        b.record(7, List, Ok, 9);
        b.record(8, Refresh, Failed, 12);
        let histories = [a, b];
        let report = analyze(&histories, Some(2_000_000_000));
        assert_eq!(report["launches"], 4);
        assert_eq!(report["estimatedKrw"], 8_000_000_000_u64);
        assert!(analyze(&histories, None)["estimatedKrw"].is_null());
        assert_eq!(report["evaluation"], json!({"active":1,"recovered":0}));
        assert_eq!(report["attempts"], 8);
        assert_eq!(report["failures"], 4);
    }

    #[test]
    fn percentile_uses_nearest_rank_across_all_groups() {
        let mut h = History::default();
        for i in 1..=20 {
            h.record(i, List, Ok, i as u64);
        }
        let report = analyze(&[h], Some(20));
        assert_eq!(report["p95Ms"], 19);
        assert_eq!(report["medianMs"], 10.5);
        assert_eq!(report["estimatedKrw"], 0);
        assert_eq!(report["suggestions"], json!([]));
    }

    #[test]
    fn failed_task_does_not_double_count_after_window_rollover_and_launch_recovery_unblocks() {
        let mut h = History::default();
        h.record(1, Launch, Network, 10);
        h.record(2, Launch, Network, 10);
        assert!(h.blocked());
        h.recover_action(3, Launch);
        assert!(!h.blocked());

        h.record(10, Link, Running, 5);
        h.record(20, Refresh, Failed, 5);
        for t in 21..80 {
            h.record(t, List, Ok, 1);
        }
        // Refreshing the same failed task after 50+ list events must not count as a second failure.
        h.record(90, Refresh, Failed, 5);
        assert!(!h.blocked());

        // Local housekeeping errors (ClearPending/Unlink/ClearOutgoing) must not deadlock approval.
        h.record(91, Unlink, Rejected, 1);
        h.record(92, Unlink, Rejected, 1);
        assert!(!h.blocked());
    }
}
