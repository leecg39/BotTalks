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
        let mut latest = BTreeMap::new();
        for r in rows {
            let state = r["state"].as_str().ok_or_else(failure)?;
            match state {
                "COMMENTED" | "PENDING" => continue,
                "CHANGES_REQUESTED" | "APPROVED" | "DISMISSED" => {}
                _ => return Err(failure()),
            }
            let login = r["user"]["login"]
                .as_str()
                .ok_or_else(failure)?
                .to_ascii_lowercase();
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
}
