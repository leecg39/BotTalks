//! On-demand local review. Never return patch contents, stderr or untracked names.
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const INVALID: &str = "HEAD가 있는 로컬 Git 작업 폴더의 절대 경로를 지정하세요.";
const ERROR: &str = "Git 검사를 마치지 못했습니다. 저장소 상태와 Git 설치를 확인하세요.";
const LIMIT: &str = "검사 한도를 넘었습니다. 변경 범위를 줄인 뒤 다시 시도하세요.";
const MAX_OUTPUT: u64 = 512 * 1024;

struct Git<'a> {
    root: &'a Path,
    deadline: Instant,
}

impl Git<'_> {
    // Only --numstat, the revision and untracked paths are read. --check can
    // print source lines, so both its output streams go directly to null.
    fn run(
        &self,
        args: &[&str],
        capture: bool,
        allowed: &[i32],
    ) -> Result<(i32, Vec<u8>), &'static str> {
        if Instant::now() >= self.deadline {
            return Err(LIMIT);
        }
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let hooks = format!("core.hooksPath={null}");
        let attrs = format!("core.attributesFile={null}");
        let excludes = format!("core.excludesFile={null}");
        let mut cmd = Command::new("git");
        cmd.env_clear();
        for key in ["PATH", "SystemRoot", "SYSTEMDRIVE", "COMSPEC"] {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
        cmd.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", null)
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .arg("--no-pager")
            .arg("-C")
            .arg(self.root)
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                &hooks,
                "-c",
                &attrs,
                "-c",
                &excludes,
                "-c",
                "credential.helper=",
            ])
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(if capture {
                Stdio::piped()
            } else {
                Stdio::null()
            });
        let mut child = cmd.spawn().map_err(|_| ERROR)?;
        let (tx, rx) = mpsc::channel();
        if let Some(stdout) = child.stdout.take() {
            thread::spawn(move || {
                let mut data = Vec::new();
                let result = stdout
                    .take(MAX_OUTPUT + 1)
                    .read_to_end(&mut data)
                    .map(|_| data);
                let _ = tx.send(result);
            });
        }
        let result = (|| {
            let data = if capture {
                rx.recv_timeout(self.deadline.saturating_duration_since(Instant::now()))
                    .map_err(|_| LIMIT)?
                    .map_err(|_| ERROR)?
            } else {
                Vec::new()
            };
            if data.len() as u64 > MAX_OUTPUT {
                return Err(LIMIT);
            }
            while Instant::now() < self.deadline {
                if let Some(status) = child.try_wait().map_err(|_| ERROR)? {
                    let code = status.code().ok_or(ERROR)?;
                    return if allowed.contains(&code) {
                        Ok((code, data))
                    } else {
                        Err(ERROR)
                    };
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(LIMIT)
        })();
        if result.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    }

    fn output(&self, args: &[&str]) -> Result<Vec<u8>, &'static str> {
        self.run(args, true, &[0]).map(|(_, data)| data)
    }
}

#[derive(Serialize)]
struct File {
    path: String,
    added: u64,
    removed: u64,
}

pub(crate) fn audit(root: &Path) -> Result<Value, &'static str> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(root.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return Err(INVALID);
        }
    }
    let git_meta = std::fs::symlink_metadata(root.join(".git")).map_err(|_| INVALID)?;
    if !root.is_absolute() || git_meta.file_type().is_symlink() {
        return Err(INVALID);
    }
    let canon_root = std::fs::canonicalize(root).map_err(|_| INVALID)?;
    let git = Git {
        root,
        deadline: Instant::now() + Duration::from_secs(8),
    };
    let revision = git.output(&[
        "rev-parse",
        "--show-prefix",
        "--is-inside-work-tree",
        "--show-toplevel",
        "--verify",
        "HEAD^{commit}",
    ])?;
    let rev_text = std::str::from_utf8(&revision).map_err(|_| INVALID)?;
    let mut lines = rev_text.lines();
    let prefix = lines.next().ok_or(INVALID)?;
    let inside = lines.next().ok_or(INVALID)?;
    let toplevel = lines.next().ok_or(INVALID)?;
    let head = lines.next().ok_or(INVALID)?.trim_end();
    if !prefix.is_empty()
        || inside != "true"
        || lines.next().is_some()
        || std::fs::canonicalize(toplevel).map_err(|_| INVALID)? != canon_root
    {
        return Err(INVALID);
    }
    if !matches!(head.len(), 40 | 64) || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(INVALID);
    }

    // A custom clean/process filter can run even on a read-only worktree diff.
    let (filters, _) = git.run(
        &[
            "config",
            "--includes",
            "--name-only",
            "--get-regexp",
            r"^filter\..*\.(clean|process)$",
        ],
        false,
        &[0, 1],
    )?;
    if filters == 0 {
        return Err("외부 파일 변환 필터가 설정된 저장소는 검사하지 않습니다.");
    }
    let diff = |mode| {
        [
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--ignore-submodules=all",
            "--no-renames",
            mode,
            "-z",
            head,
            "--",
        ]
    };
    let stats = git.output(&diff("--numstat"))?;
    let mut files = Vec::new();
    let (mut added, mut removed) = (0u64, 0u64);
    let (mut source, mut tests, mut sensitive, mut binary) = (false, false, false, false);
    for row in stats.split(|&b| b == 0).filter(|r| !r.is_empty()) {
        if files.len() >= 500 {
            return Err(LIMIT);
        }
        let mut fields = row.splitn(3, |&b| b == b'\t');
        let (Some(a), Some(d), Some(name)) = (fields.next(), fields.next(), fields.next()) else {
            return Err(ERROR);
        };
        let count = |n: &[u8]| {
            std::str::from_utf8(n)
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or(ERROR)
        };
        let (a, d) = if a == b"-" && d == b"-" {
            binary = true;
            (0, 0)
        } else {
            (count(a)?, count(d)?)
        };
        let path = String::from_utf8_lossy(name).into_owned();
        let lower = path.to_lowercase();
        let is_test = lower
            .split('/')
            .any(|s| matches!(s, "tests" | "test" | "__tests__"))
            || [".test.", ".spec.", "_test.", "test_"]
                .iter()
                .any(|tag| lower.contains(tag));
        tests |= is_test;
        source |= !is_test
            && matches!(
                lower.rsplit('.').next(),
                Some("rs" | "js" | "mjs" | "ts" | "tsx" | "jsx" | "py" | "go" | "java" | "swift")
            );
        sensitive |= lower.starts_with(".github/workflows/")
            || [
                ".env",
                "auth",
                "credential",
                "secret",
                "passkey",
                "migration",
                ".pem",
                ".key",
            ]
            .iter()
            .any(|tag| lower.contains(tag));
        added = added.saturating_add(a);
        removed = removed.saturating_add(d);
        files.push(File {
            path,
            added: a,
            removed: d,
        });
    }
    let untracked = git
        .output(&["ls-files", "--others", "--exclude-standard", "-z", "--"])?
        .iter()
        .filter(|&&b| b == 0)
        .count();
    let mut findings = Vec::new();
    if !files.is_empty() {
        let (status, _) = git.run(&diff("--check"), false, &[0, 2])?;
        if status == 2 {
            findings.push(json!({"level":"warn","message":"추가된 줄에 공백 오류 또는 충돌 표시가 있습니다. git diff --check HEAD로 위치를 확인하세요."}));
        }
    }
    if sensitive {
        findings.push(json!({"level":"warn","message":"인증·비밀 설정·마이그레이션 또는 자동화 관련 경로가 바뀌었습니다. 반영 전에 직접 검토하세요."}));
    }
    if source && !tests {
        findings.push(json!({"level":"info","message":"소스가 바뀌었지만 변경 목록에 별도 테스트 파일이 없습니다. 내부 테스트나 기존 검증 범위를 확인하세요."}));
    }
    if added.saturating_add(removed) >= 500 || files.len() >= 20 {
        findings.push(
            json!({"level":"info","message":"변경 범위가 큽니다. 기능별로 나누어 검토하세요."}),
        );
    }
    if binary {
        findings.push(
            json!({"level":"info","message":"바이너리 파일의 추가·삭제 줄 수는 0으로 표시합니다."}),
        );
    }
    if untracked > 0 {
        findings.push(json!({"level":"info","message":"미추적 파일은 개수만 집계했습니다. 새 파일의 포함 여부를 확인하세요."}));
    }
    Ok(
        json!({ "head":head,"files":files,"added":added,"removed":removed,"untracked":untracked,"findings":findings }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    struct Repo(PathBuf);
    impl Repo {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("bt-audit-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let repo = Repo(root);
            repo.git(&["init", "--quiet"]);
            fs::write(repo.0.join("auth.rs"), "initial\n").unwrap();
            repo.git(&["add", "auth.rs"]);
            repo.git(&[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "--quiet",
                "--no-gpg-sign",
                "-m",
                "fixture",
            ]);
            repo
        }

        fn git(&self, args: &[&str]) {
            Git {
                root: &self.0,
                deadline: Instant::now() + Duration::from_secs(8),
            }
            .output(args)
            .unwrap();
        }
    }
    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn local_only_and_no_filters() {
        assert!(audit(Path::new(".")).is_err());
        let repo = Repo::new();
        let root = &repo.0;
        let clean = audit(root).unwrap();
        assert_eq!(clean["files"], json!([]));
        assert_eq!(clean["findings"], json!([]));
        repo.git(&["config", "filter.audit.clean", "touch side-effect"]);
        fs::write(root.join(".gitattributes"), "*.rs filter=audit\n").unwrap();
        fs::write(root.join("auth.rs"), "edited\n").unwrap();
        assert!(audit(root).is_err());
        assert!(!root.join("side-effect").exists());
    }

    #[test]
    fn binary_changes_and_test_files_are_distinguished() {
        let repo = Repo::new();
        let root = &repo.0;
        fs::write(root.join("asset.dat"), b"\0fixture").unwrap();
        fs::write(root.join("auth.test.js"), "test()\n").unwrap();
        repo.git(&["add", "asset.dat", "auth.test.js"]);
        fs::write(root.join("auth.rs"), "updated\n").unwrap();
        let report = audit(root).unwrap();
        assert_eq!(report["added"], 2);
        assert_eq!(report["removed"], 1);
        let text = report["findings"].to_string();
        assert!(text.contains("바이너리") && !text.contains("별도 테스트"));
    }

    #[test]
    fn staged_and_worktree_changes_do_not_expose_contents_or_run_external_tools() {
        let repo = Repo::new();
        let root = &repo.0;
        fs::write(root.join("added file.rs"), "staged\n").unwrap();
        repo.git(&["add", "added file.rs"]);
        fs::write(root.join("auth.rs"), "private line  \n").unwrap();
        fs::write(root.join("untracked_private.txt"), "ignored text").unwrap();
        repo.git(&["config", "diff.external", "touch side-effect"]);
        repo.git(&["config", "core.fsmonitor", "touch side-effect"]);
        let index = fs::read(root.join(".git/index")).unwrap();
        let report = audit(root).unwrap();
        assert_eq!(report["files"].as_array().unwrap().len(), 2);
        assert_eq!(report["added"], 2);
        assert_eq!(report["removed"], 1);
        assert_eq!(report["untracked"], 1);
        let text = report.to_string();
        assert!(text.contains("공백") && text.contains("인증") && text.contains("테스트"));
        assert!(!text.contains("private") && !text.contains("staged"));
        assert!(!root.join("side-effect").exists());
        assert_eq!(fs::read(root.join(".git/index")).unwrap(), index);
    }

    #[test]
    fn rejects_worktree_escape_outside_audit_root() {
        let repo = Repo::new();
        let outside = std::env::temp_dir().join(format!("bt-outside-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "outside\n").unwrap();
        repo.git(&["config", "core.worktree", outside.to_str().unwrap()]);
        let result = audit(&repo.0);
        let _ = fs::remove_dir_all(&outside);
        assert!(result.is_err(), "core.worktree escape must be rejected");
    }
}
