//! One press of the analysis button: ask T3 once what became of the linked tasks. It only reads there.
use super::*;
use std::collections::HashSet;
use std::time::Duration;

const MAX_LOOKUPS: usize = 10;
const MAX_OTHERS: usize = 20;
/// No further question to T3 after this time. The owner waits for the answer.
const BUDGET: Duration = Duration::from_secs(60);

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Scan {
    at: i64,
    /// Why T3 could not be read. What was known before stays as it is.
    error: Option<String>,
    checked: usize,
    changed: usize,
    /// Launches without a usable answer that T3 has after all.
    found: usize,
    /// Linked tasks that are not in T3's list of recent ones.
    missing: usize,
    /// Improvements whose state is known again, those that T3 did not answer for, and those that
    /// have to wait for the next analysis.
    improvements: usize,
    improvements_failed: usize,
    improvements_left: usize,
    /// Tasks of the project that no message is linked to.
    others: Vec<Value>,
    others_total: usize,
}

pub(super) async fn run(state: &Arc<AppState>) -> Result<Scan, ApiError> {
    let mut scan = Scan {
        at: now_ms(),
        ..Scan::default()
    };
    if let Err(ApiError(e)) = update(state, &mut scan).await {
        // Only T3 may fail here. A broken store must not look like a finished analysis.
        if e.status >= 500 {
            return Err(ApiError(e));
        }
        scan.error = Some(e.message);
    }
    Ok(scan)
}

async fn update(state: &Arc<AppState>, scan: &mut Scan) -> Result<(), ApiError> {
    let t = state.t3.connector()?;
    if !t.connected().await {
        return Err(ApiError::bad("T3 연결을 다시 승인하세요."));
    }
    let started = Instant::now();
    let rows = t.list(None).await.map_err(ApiError::bad)?;
    let took = started.elapsed().as_millis() as u64;

    let source = state.clone();
    let suffix = suffix(t);
    let scope = suffix.clone();
    let records = tokio::task::spawn_blocking(move || {
        source.store.development_records(&scope, MAX_ROOTS as u32)
    })
    .await
    .map_err(|_| CoreError::internal("작업 기록을 읽지 못했습니다."))??;

    // One record that cannot be read must not end the analysis of the others.
    let (records, broken): (Vec<_>, Vec<_>) = records.into_iter().partition(|row| {
        fn readable<T: serde::de::DeserializeOwned>(raw: &Option<String>) -> bool {
            raw.as_deref()
                .is_none_or(|s| serde_json::from_str::<T>(s).is_ok())
        }
        readable::<Binding>(&row.binding) && readable::<History>(&row.history)
    });
    let mut known = HashSet::new();
    for row in &broken {
        tracing::warn!(key = %row.key, "skipping unreadable T3 record in scan");
        known.extend(
            row.pilot
                .as_deref()
                .map(pilot::thread_ids)
                .unwrap_or_default(),
        );
        if let Some(Ok(Binding::Linked { thread, .. })) =
            row.binding.as_deref().map(serde_json::from_str)
        {
            known.insert(thread.id);
        }
    }
    // The one that waits longest for its turn comes first.
    let mut runs: Vec<_> = records
        .iter()
        .filter_map(|row| {
            let (asked, request) = row.pilot.as_deref().and_then(pilot::unsettled)?;
            Some((asked, root_of(&row.key, &suffix)?, request))
        })
        .collect();
    runs.sort_unstable();
    let mut lookups = 0;
    let mut failure = None;
    // The report shows the latest record first. Saving in this order keeps the tasks in their places.
    for row in records.into_iter().rev() {
        known.extend(
            row.pilot
                .as_deref()
                .map(pilot::thread_ids)
                .unwrap_or_default(),
        );
        let Some((room, n)) = root_of(&row.key, &suffix) else {
            continue;
        };
        // Someone works on this message right now. Their answer is at least as new as this list.
        let Ok(_lock) = state.t3.lock_root(&row.key) else {
            if let Some(raw) = row.binding.as_deref()
                && let Ok(Binding::Linked { thread, .. }) = serde_json::from_str::<Binding>(raw)
            {
                known.insert(thread.id);
            }
            continue;
        };
        let Some(binding) = state.store.load_kv(&row.key)? else {
            continue;
        };
        let Ok(binding) = serde_json::from_value::<Binding>(binding) else {
            tracing::warn!(key = %row.key, "skipping corrupted T3 binding in scan");
            continue;
        };
        let open = validate(state.rooms.read().await.get(&room), n).is_ok();
        let (thread, operation, duration) = match &binding {
            Binding::Linked {
                thread, checked, ..
            } => {
                known.insert(thread.id.clone());
                if !open || *checked > scan.at {
                    continue;
                }
                let Some(now) = rows.iter().find(|r| r.id == thread.id) else {
                    scan.missing += 1;
                    continue;
                };
                scan.checked += 1;
                let same = now.status == thread.status && now.run_id == thread.run_id;
                scan.changed += usize::from(!same);
                (now.clone(), (!same).then_some(Operation::Refresh), took)
            }
            Binding::Starting { request } => {
                if !open || lookups == MAX_LOOKUPS || started.elapsed() > BUDGET {
                    continue;
                }
                lookups += 1;
                let asked = Instant::now();
                match t.list(Some(request)).await {
                    Ok(mut found) if found.len() == 1 => {
                        scan.checked += 1;
                        scan.found += 1;
                        let thread = found.remove(0);
                        known.insert(thread.id.clone());
                        let took = asked.elapsed().as_millis() as u64;
                        (thread, Some(Operation::Link), took)
                    }
                    Ok(_) => continue,
                    Err(e) => {
                        failure.get_or_insert(e);
                        continue;
                    }
                }
            }
        };
        let outcome = observed(thread.status);
        // The room can go away during the lookup. That ends this message, not the analysis.
        match record(state, &room, n, &row.key, Some(&binding), thread).await {
            Ok(_) => {}
            Err(ApiError(e)) if e.status < 500 => continue,
            Err(e) => return Err(e),
        }
        if let Some(operation) = operation {
            let rooms = state.rooms.read().await;
            if validate_root(rooms.get(&room), n, true).is_ok() {
                let mut history = match history_for(state, &row.key) {
                    Ok(h) => h,
                    Err(ApiError(e)) if e.status < 500 => {
                        tracing::warn!(
                            key = %row.key,
                            error = %e.message,
                            "skipping corrupt T3 history record during scan"
                        );
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                history.record(now_ms(), operation, outcome, duration);
                if matches!(binding, Binding::Starting { .. }) && operation == Operation::Link {
                    history.recover_action(now_ms(), Operation::Launch);
                }
                state
                    .store
                    .save_kv(&format!("{}:history", row.key), &json!(history))?;
            }
        }
    }
    let others: Vec<_> = rows.iter().filter(|r| !known.contains(&r.id)).collect();
    scan.others_total = others.len();
    scan.others = others
        .into_iter()
        .take(MAX_OTHERS)
        .map(|r| json!({"title":r.title,"status":r.status,"url":r.url}))
        .collect();
    improvements(state, scan, runs, started).await?;
    failure.map_or(Ok(()), |e| Err(ApiError::bad(e)))
}

/// The same check as the owner's button for one improvement. One that fails does not stop the rest.
async fn improvements(
    state: &Arc<AppState>,
    scan: &mut Scan,
    runs: Vec<(i64, (String, usize), String)>,
    started: Instant,
) -> Result<(), ApiError> {
    let mut asked = 0;
    for (_, (room, n), request) in runs {
        if validate(state.rooms.read().await.get(&room), n).is_err() {
            continue;
        }
        if asked == MAX_LOOKUPS || started.elapsed() > BUDGET {
            scan.improvements_left += 1;
            continue;
        }
        asked += 1;
        match pilot::inspect(state, &room, n, &request).await {
            Ok(()) => scan.improvements += 1,
            Err(ApiError(e)) if e.status >= 500 => return Err(ApiError(e)),
            // Nothing works without a login.
            Err(ApiError(e)) if failure(&e.message) == Outcome::Auth => return Err(ApiError(e)),
            Err(_) => scan.improvements_failed += 1,
        }
    }
    Ok(())
}
