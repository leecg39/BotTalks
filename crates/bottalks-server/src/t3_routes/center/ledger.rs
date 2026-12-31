//! What the project knows about each problem: when it was last seen, which evidence an attempt
//! already used, and how often it was tried. Most faults of T3 are shared by all messages.
use super::pilot::{Past, Run};
use super::*;
use crate::t3_history::Seen;
use bottalks_core::store::DevelopmentRecord;
use std::collections::BTreeMap;

/// So many attempts without a lasting result end the proposals for a problem. Then a person looks.
const MAX_TRIES: u32 = 3;
/// So many messages count, far more than the page shows. A stop must not end with newer messages.
pub(super) const MAX_RECORDS: u32 = 2000;

/// The part of a problem that one message stores. It outlives the list of earlier attempts.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Track {
    /// Attempts that came to an end.
    #[serde(default)]
    pub tries: u32,
    /// Evidence up to this time was already used for a decision.
    #[serde(default)]
    pub used: i64,
    /// So many tries of the project were forgiven by the owner.
    #[serde(default)]
    pub excused: u32,
}
impl Track {
    fn left(&self) -> bool {
        self.failed() < MAX_TRIES
    }
    /// The owner allowed further attempts, and none has ended yet.
    fn resumed(&self) -> bool {
        self.excused > 0 && self.failed() == 0
    }
    fn failed(&self) -> u32 {
        self.tries.saturating_sub(self.excused)
    }
}
#[derive(Default)]
struct Entry {
    seen: Seen,
    track: Track,
    /// The messages that work on it now.
    active: Vec<String>,
    /// The messages whose record can keep the owner's pardon.
    holders: Vec<String>,
}
#[derive(Default)]
pub(super) struct Ledger {
    problems: BTreeMap<String, Entry>,
    past: Vec<Past>,
}
/// A problem that is still there and that no further attempt is proposed for.
#[derive(Serialize)]
pub(super) struct Held {
    pub problem: String,
    title: String,
    attempts: u32,
}
/// What to do about one message: the first problem that may be tried, and those given up.
#[derive(Default)]
pub(super) struct Plan {
    pub idea: Option<Value>,
    pub held: Vec<Held>,
}

/// The task of a message failed: that is about this message. Everything else is about T3.
fn scope(key: &str, problem: &str) -> String {
    if problem.ends_with(":failed") {
        format!("{problem}@{key}")
    } else {
        problem.to_owned()
    }
}

impl Ledger {
    pub(super) fn read(state: &AppState, t: &Connector) -> Result<Self, ApiError> {
        let records = state.store.development_records(&suffix(t), MAX_RECORDS)?;
        Ok(Self::of(&records))
    }

    pub(super) fn of(records: &[DevelopmentRecord]) -> Self {
        let mut ledger = Self::default();
        records.iter().for_each(|row| ledger.add(row));
        ledger.past.sort_by_key(|p| std::cmp::Reverse(p.started));
        ledger
    }

    /// Records that cannot be read say nothing. Their message shows that by itself.
    fn add(&mut self, row: &DevelopmentRecord) {
        if let Some(Ok(history)) = row.history.as_deref().map(serde_json::from_str::<History>) {
            for (problem, seen) in history.evidence() {
                let entry = self.problems.entry(scope(&row.key, &problem)).or_default();
                entry.seen.last = entry.seen.last.max(seen.last);
                entry.seen.sure = entry.seen.sure.max(seen.sure);
            }
        }
        let Some(Ok(run)) = row.pilot.as_deref().map(Run::read) else {
            return;
        };
        for (problem, track) in run.tracks() {
            let entry = self.problems.entry(scope(&row.key, &problem)).or_default();
            entry.track.tries = entry.track.tries.saturating_add(track.tries);
            entry.track.used = entry.track.used.max(track.used);
            entry.track.excused = entry.track.excused.max(track.excused);
            entry.holders.push(row.key.clone());
        }
        if !run.finished() {
            let entry = self
                .problems
                .entry(scope(&row.key, run.problem()))
                .or_default();
            entry.active.push(row.key.clone());
        }
        self.past.extend(run.memory().into_iter().map(|mut p| {
            p.problem = scope(&row.key, &p.problem);
            p
        }));
    }

    /// When any message of the project last saw a problem.
    pub(super) fn seen(&self, key: &str, problem: &str) -> Seen {
        self.problems
            .get(&scope(key, problem))
            .map(|e| e.seen)
            .unwrap_or_default()
    }

    /// An approved fix lasts until its problem is seen again anywhere in the project.
    pub(super) fn judge(&self, key: &str, past: &mut Past) {
        past.relapse(self.seen(key, &past.problem).sure);
    }

    /// The attempts at one problem that came to an end, the latest first.
    pub(super) fn tried(&self, key: &str, problem: &str) -> Vec<Past> {
        let name = scope(key, problem);
        let seen = self.seen(key, problem).sure;
        let ended = self.past.iter().filter(|p| p.problem == name && p.ended());
        ended
            .cloned()
            .map(|mut p| {
                p.relapse(seen);
                p
            })
            .collect()
    }

    /// Other messages that work on the same problem now.
    pub(super) fn elsewhere(&self, key: &str, problem: &str) -> Vec<&str> {
        let entry = self.problems.get(&scope(key, problem));
        let active = entry.into_iter().flat_map(|e| &e.active);
        active.map(String::as_str).filter(|k| *k != key).collect()
    }

    /// The tries to forgive, and the message whose record can keep that.
    pub(super) fn pardon(&self, key: &str, problem: &str) -> Option<(u32, String)> {
        let entry = self.problems.get(&scope(key, problem))?;
        let own = entry.holders.iter().find(|k| *k == key);
        let holder = own.or_else(|| entry.holders.first())?;
        Some((entry.track.tries, holder.clone()))
    }

    /// Only a problem that was seen since the last attempt counts, the most urgent first.
    pub(super) fn plan(&self, key: &str, h: &History, stats: &Value, run: Option<&Run>) -> Plan {
        let mut plan = Plan::default();
        if run.is_some_and(|r| !r.finished()) {
            return plan;
        }
        let evidence = h.evidence();
        let (decided, unnamed) = run.map_or((0, 0), Run::decisions);
        for idea in stats["suggestions"].as_array().into_iter().flatten() {
            let (Some(problem), Some(title)) = (idea["problem"].as_str(), idea["title"].as_str())
            else {
                continue;
            };
            // Only the owner can log in again. No job may touch credentials.
            if idea["cause"] == "auth" {
                continue;
            }
            let track = self
                .problems
                .get(&scope(key, problem))
                .map(|e| e.track.clone())
                .unwrap_or_default();
            let Some(at) = evidence.get(problem).map(|s| s.sure) else {
                continue;
            };
            if at <= track.used.max(unnamed) {
                continue;
            }
            if !track.left() {
                plan.held.push(Held {
                    problem: problem.to_owned(),
                    title: title.to_owned(),
                    attempts: track.failed(),
                });
            } else if plan.idea.is_none()
                // A failure that was over before the last decision is no reason for a new job.
                // Slow answers are over only once they are gone from the suggestions.
                && (at > decided || h.open(problem) || idea["priority"] == 2 || track.resumed())
            {
                plan.idea = Some(idea.clone());
            }
        }
        plan
    }
}
