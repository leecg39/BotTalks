// Read-only GitHub policy for supervised development. No repository, command or URL from the browser.
use super::*;
use std::{collections::BTreeMap, process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

pub struct Policy {
    repo: String,
    reviewers: [String; 2],
}
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    repo: String,
    number: u32,
    head: String,
    reviewers: [String; 2],
    votes: [bool; 2],
    blocked: bool,
}
impl Evidence {
    pub fn accepted(&self) -> bool {
        !self.blocked && self.votes == [true, true]
    }
    pub fn number(&self) -> u32 {
        self.number
    }
}
const CONFIG: &str = "GitHub 저장소와 서로 다른 두 검토 계정을 서버에서 설정하세요.";
const UNAVAILABLE: &str = "GitHub 확인 실패. gh 로그인과 저장소 권한, PR 번호를 확인하세요.";

impl Policy {
    pub fn configured() -> Result<Option<Self>, ApiError> {
        let (repo, names) = (
            env::var_os("BOTTALKS_GITHUB_REPO"),
            env::var_os("BOTTALKS_GITHUB_REVIEWERS"),
        );
        if repo.is_none() && names.is_none() {
            return Ok(None);
        }
        let raw = repo.and_then(|v| v.into_string().ok()).unwrap_or_default();
        let names = names.and_then(|v| v.into_string().ok()).unwrap_or_default();
        Self::parse(&raw, &names).map(Some)
    }
    fn parse(repo: &str, names: &str) -> Result<Self, ApiError> {
        let valid = |s: &str| {
            !s.is_empty()
                && s.len() <= 100
                && s != "."
                && s != ".."
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        let reviewers: [String; 2] = names
            .split(',')
            .map(|n| n.trim().to_ascii_lowercase())
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| ApiError::bad(CONFIG))?;
        if !repo
            .split_once('/')
            .is_some_and(|(org, name)| valid(org) && valid(name))
            || reviewers[0] == reviewers[1]
            || reviewers
                .iter()
                .any(|v| !valid(v.strip_suffix("[bot]").unwrap_or(v)))
        {
            return Err(ApiError::bad(CONFIG));
        }
        Ok(Self {
            repo: repo.to_ascii_lowercase(),
            reviewers,
        })
    }
    async fn get(&self, path: &str) -> Result<Value, ApiError> {
        let failure = || ApiError::bad(UNAVAILABLE);
        let mut child = Command::new(env::var_os("GH_BIN").unwrap_or_else(|| "gh".into()))
            .args([
                "api",
                "--method",
                "GET",
                "-H",
                "Accept: application/vnd.github+json",
                path,
            ])
            .env("GH_HOST", "github.com")
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| failure())?;
        let mut bytes = Vec::new();
        const CAP: u64 = 4 * 1024 * 1024;
        let count = child
            .stdout
            .take()
            .ok_or_else(failure)?
            .take(CAP + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| failure())?;
        if count > CAP as usize || !child.wait().await.map_err(|_| failure())?.success() {
            return Err(failure());
        }
        serde_json::from_slice(&bytes).map_err(|_| failure())
    }
    pub async fn inspect(&self, number: u32) -> Result<Evidence, ApiError> {
        if number == 0 {
            return Err(ApiError::bad("PR 번호를 확인하세요."));
        }
        timeout(Duration::from_secs(18), async {
            let path = format!("/repos/{}/pulls/{number}", self.repo);
            let before = self.get(&path).await?;
            let reviews = self.get(&format!("{path}/reviews?per_page=100")).await?;
            let pr = self.get(&path).await?;
            if before["head"]["sha"] != pr["head"]["sha"] {
                return Err(ApiError::bad("확인 중 PR 변경이 감지됐습니다."));
            }
            self.evaluate(number, &pr, &reviews)
        })
        .await
        .map_err(|_| ApiError::bad(UNAVAILABLE))?
    }
    fn evaluate(&self, number: u32, pr: &Value, reviews: &Value) -> Result<Evidence, ApiError> {
        let failure = || ApiError::bad(UNAVAILABLE);
        let head = pr["head"]["sha"].as_str().ok_or_else(failure)?;
        let author = pr["user"]["login"].as_str().ok_or_else(failure)?;
        if pr["number"] != number
            || pr["state"] != "open"
            || pr["draft"] != false
            || !pr["base"]["repo"]["full_name"]
                .as_str()
                .is_some_and(|v| v.eq_ignore_ascii_case(&self.repo))
            || head.len() != 40
            || !head.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(ApiError::bad(
                "설정한 저장소의 열린 정식 PR만 확인할 수 있습니다.",
            ));
        }
        let rows = reviews.as_array().ok_or_else(failure)?;
        if rows.len() >= 100 {
            return Err(ApiError::bad(
                "리뷰가 100건 이상입니다. GitHub에서 직접 확인하세요.",
            ));
        }
        let mut ordered: Vec<(usize, &Value)> = rows.iter().enumerate().collect();
        ordered.sort_by(|(ia, a), (ib, b)| {
            let ta = a["submitted_at"].as_str().unwrap_or("");
            let tb = b["submitted_at"].as_str().unwrap_or("");
            let ida = a["id"].as_u64().unwrap_or(0);
            let idb = b["id"].as_u64().unwrap_or(0);
            ta.cmp(tb)
                .then_with(|| ida.cmp(&idb))
                .then_with(|| ia.cmp(ib))
        });
        let mut latest = BTreeMap::new();
        for (idx, r) in ordered {
            let state = r["state"].as_str().ok_or_else(failure)?;
            match state {
                "COMMENTED" | "PENDING" => continue,
                "CHANGES_REQUESTED" | "APPROVED" | "DISMISSED" => {}
                _ => return Err(failure()),
            }
            let Some(login_raw) = r["user"]["login"].as_str() else {
                // Deleted GitHub users appear as `user: null`. Keep any outstanding
                // CHANGES_REQUESTED fail-closed, and skip other states cleanly.
                if r["user"].is_null() {
                    if state == "CHANGES_REQUESTED" {
                        let del_key =
                            format!("__deleted_{}_{}", r["id"].as_u64().unwrap_or(0), idx);
                        latest.insert(del_key, ("CHANGES_REQUESTED", false));
                    }
                    continue;
                }
                return Err(failure());
            };
            let login = login_raw.to_ascii_lowercase();
            if state == "DISMISSED" {
                // Fail-closed: in real GitHub API payloads (each review carries a unique `id`),
                // a DISMISSED review must never clear an earlier undismissed CHANGES_REQUESTED,
                // but MUST still invalidate an earlier APPROVED from the same reviewer.
                let has_id = r.get("id").and_then(Value::as_u64).is_some();
                if has_id && matches!(latest.get(&login), Some(&("CHANGES_REQUESTED", _))) {
                    continue;
                }
                latest.insert(login, ("DISMISSED", false));
                continue;
            }
            latest.insert(login, (state, r["commit_id"].as_str() == Some(head)));
        }
        let votes = self.reviewers.each_ref().map(|name| {
            !name.eq_ignore_ascii_case(author) && latest.get(name) == Some(&("APPROVED", true))
        });
        Ok(Evidence {
            repo: self.repo.clone(),
            number,
            head: head.to_string(),
            reviewers: self.reviewers.clone(),
            votes,
            blocked: latest
                .values()
                .any(|(state, _)| *state == "CHANGES_REQUESTED"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requires_two_distinct_current_reviews_and_no_outstanding_changes() {
        assert!(Policy::parse("o/r", "code,Code").is_err());
        assert!(Policy::parse("o/../r", "code,qa").is_err());
        let policy = Policy::parse("o/r", "code,qa").ok().unwrap();
        let sha = "a".repeat(40);
        let mut pr = json!({"number":2,"state":"open","draft":false,"base":{"repo":{"full_name":"o/r"}},"head":{"sha":sha},"user":{"login":"dev"}});
        let review = |login: &str, state: &str, head: &str| json!({"user":{"login":login},"state":state,"commit_id":head});
        let mut rows = vec![
            review("code", "APPROVED", &sha),
            review("QA", "APPROVED", "old"),
        ];
        let accepted = |pr: &Value, rows: &[Value]| {
            policy
                .evaluate(2, pr, &json!(rows))
                .is_ok_and(|r| r.accepted())
        };
        assert!(!accepted(&pr, &rows));
        rows.push(review("qa", "APPROVED", &sha));
        assert!(accepted(&pr, &rows));
        rows.push(review("other", "CHANGES_REQUESTED", &sha));
        assert!(!accepted(&pr, &rows));
        rows.push(review("other", "DISMISSED", &sha));
        assert!(accepted(&pr, &rows));
        pr["user"]["login"] = json!("qa");
        assert!(!accepted(&pr, &rows));
        pr["user"]["login"] = json!("dev");
        rows.push(review("qa", "DISMISSED", &sha));
        assert!(!accepted(&pr, &rows));
        pr["draft"] = json!(true);
        assert!(policy.evaluate(2, &pr, &json!([])).is_err());
    }

    #[test]
    fn respects_submitted_at_ordering_undismissed_changes_and_deleted_users() {
        let policy = Policy::parse("o/r", "code,qa").ok().unwrap();
        let sha = "a".repeat(40);
        let pr = json!({"number":2,"state":"open","draft":false,"base":{"repo":{"full_name":"o/r"}},"head":{"sha":sha},"user":{"login":"dev"}});
        // Earlier review id=100 submitted AFTER id=101 must override approval.
        let rows = vec![
            json!({"id":100,"submitted_at":"2026-12-31T02:00:00Z","user":{"login":"qa"},"state":"CHANGES_REQUESTED","commit_id":sha}),
            json!({"id":101,"submitted_at":"2026-12-31T01:00:00Z","user":{"login":"qa"},"state":"APPROVED","commit_id":sha}),
            json!({"id":102,"submitted_at":"2026-12-31T01:30:00Z","user":{"login":"code"},"state":"APPROVED","commit_id":sha}),
            json!({"id":103,"submitted_at":"2026-12-31T01:40:00Z","user":null,"state":"APPROVED","commit_id":sha}),
        ];
        let ev = policy.evaluate(2, &pr, &json!(rows)).ok().unwrap();
        assert!(ev.blocked);
        assert!(!ev.accepted());

        // Dismissing a second review id=202 must not clear an active CHANGES_REQUESTED id=201.
        let rows2 = vec![
            json!({"id":200,"submitted_at":"2026-12-31T01:00:00Z","user":{"login":"code"},"state":"APPROVED","commit_id":sha}),
            json!({"id":201,"submitted_at":"2026-12-31T01:10:00Z","user":{"login":"other"},"state":"CHANGES_REQUESTED","commit_id":sha}),
            json!({"id":202,"submitted_at":"2026-12-31T01:20:00Z","user":{"login":"other"},"state":"DISMISSED","commit_id":sha}),
            json!({"id":203,"submitted_at":"2026-12-31T01:30:00Z","user":{"login":"qa"},"state":"APPROVED","commit_id":sha}),
        ];
        let ev2 = policy.evaluate(2, &pr, &json!(rows2)).ok().unwrap();
        assert!(ev2.blocked);
        assert!(!ev2.accepted());

        // A later DISMISSED review (with an `id`) MUST invalidate an earlier APPROVED review.
        let rows3 = vec![
            json!({"id":300,"submitted_at":"2026-12-31T01:00:00Z","user":{"login":"code"},"state":"APPROVED","commit_id":sha}),
            json!({"id":301,"submitted_at":"2026-12-31T01:10:00Z","user":{"login":"qa"},"state":"APPROVED","commit_id":sha}),
            json!({"id":302,"submitted_at":"2026-12-31T01:20:00Z","user":{"login":"qa"},"state":"DISMISSED","commit_id":sha}),
        ];
        let ev3 = policy.evaluate(2, &pr, &json!(rows3)).ok().unwrap();
        assert!(!ev3.accepted(), "DISMISSED must invalidate prior APPROVED");

        // A deleted user (`user: null`) with CHANGES_REQUESTED must still block approval.
        let rows4 = vec![
            json!({"id":400,"submitted_at":"2026-12-31T01:00:00Z","user":{"login":"code"},"state":"APPROVED","commit_id":sha}),
            json!({"id":401,"submitted_at":"2026-12-31T01:10:00Z","user":{"login":"qa"},"state":"APPROVED","commit_id":sha}),
            json!({"id":402,"submitted_at":"2026-12-31T01:20:00Z","user":null,"state":"CHANGES_REQUESTED","commit_id":sha}),
        ];
        let ev4 = policy.evaluate(2, &pr, &json!(rows4)).ok().unwrap();
        assert!(ev4.blocked);
        assert!(!ev4.accepted());
    }
}
