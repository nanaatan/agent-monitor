use std::path::Path;
use std::process::Command;

pub type R<T> = Result<T, String>;

/// Run the real git in `dir`; returns trimmed stdout, or stderr as the error.
pub fn git(dir: &Path, env: &[(&str, &str)], args: &[&str]) -> R<String> {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=agent-monitor", "-c", "user.email=agent-monitor@localhost"])
        .args(args)
        .envs(env.iter().copied())
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()))
    }
}

pub fn run_git(dir: &Path, args: &[&str]) -> R<String> {
    git(dir, &[], args)
}

/// Snapshot the working tree of `repo` (tracked, changed and untracked files) as a commit on top of HEAD
/// without moving any branch or touching the real index.
pub fn snapshot(repo: &Path) -> R<String> {
    let idx = run_git(repo, &["rev-parse", "--git-path", "agentmon-index"])?;
    let idx = repo.join(idx);
    let idx_s = idx.to_string_lossy().to_string();
    let env = [("GIT_INDEX_FILE", idx_s.as_str())];
    git(repo, &env, &["read-tree", "HEAD"])?;
    git(repo, &env, &["add", "-A"])?;
    let tree = git(repo, &env, &["write-tree"])?;
    let _ = std::fs::remove_file(&idx);
    run_git(repo, &["commit-tree", &tree, "-p", "HEAD", "-m", "agent-monitor snapshot"])
}

/// Total changed lines (added plus deleted) and the number of files between two commits.
pub fn diff_size(repo: &Path, base: &str, result: &str) -> R<(usize, usize)> {
    let out = run_git(repo, &["diff", "--numstat", base, result])?;
    let (mut lines, mut files) = (0, 0);
    for l in out.lines() {
        let mut p = l.split('\t');
        // binary files show "-"; they count as a file with no lines
        let add = p.next().and_then(|x| x.parse::<usize>().ok()).unwrap_or(0);
        let del = p.next().and_then(|x| x.parse::<usize>().ok()).unwrap_or(0);
        lines += add + del;
        files += 1;
    }
    Ok((lines, files))
}
