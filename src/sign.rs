//! Made-by and seen-by signatures and the lineage record of a deliverable.
//! A signature is `ssh-keygen -Y sign` over a JSON statement that names the deliverable hash. Private keys stay in `data/keys`
//! (git-ignored); the public keys are the committed `tasks/allowed_signers`, so a clone can verify.
//! shortcut: the statement is plain JSON in the shape of an in-toto statement, not a DSSE envelope, and the digest is the
//! store's own hash; wrap and switch to sha256 when an outside tool must verify.
use crate::deliverable::Deliverable;
use crate::event;
use crate::git::{run_git, R};
use crate::json::{parse, J};
use crate::util::{fnv, json_str};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const MADE: &str = "made-by";
pub const SEEN: &str = "seen-by";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SigState {
    Missing,
    Valid(String),
    /// Signed once, but the file is no longer what was signed.
    Changed,
    Invalid(String),
}

/// The provenance of one deliverable as written into its made-by statement.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Record {
    pub hash: String,
    pub value: String,
    pub signer: String,
    pub time: String,
    pub session: String,
    pub harness: String,
    pub provider: String,
    pub model: String,
    /// What the session said about itself; a difference from `model` is flagged.
    pub claimed_model: String,
    pub context_hash: String,
    pub inputs: Vec<(String, String)>,
}

impl Record {
    pub fn mismatch(&self) -> Option<String> {
        (!self.claimed_model.is_empty() && self.claimed_model != self.model).then(|| format!("launched model {}, the session reported {}", self.model, self.claimed_model))
    }

    fn statement(&self) -> String {
        let inputs: Vec<String> = self.inputs.iter().map(|(p, h)| format!("{{\"path\":{},\"hash\":{}}}", json_str(p), json_str(h))).collect();
        let f = |k: &str, v: &str| format!("{}:{}", json_str(k), json_str(v));
        format!(
            "{{\"subject\":{},\"value\":{},\"signer\":{},\"time\":{},\"predicate\":{{{},{},{},{},{},{},\"inputs\":[{}]}}}}",
            json_str(&self.hash), json_str(&self.value), json_str(&self.signer), json_str(&self.time),
            f("session", &self.session), f("harness", &self.harness), f("provider", &self.provider), f("model", &self.model),
            f("claimed_model", &self.claimed_model), f("context_hash", &self.context_hash), inputs.join(",")
        )
    }

    fn from_statement(text: &str) -> Option<Record> {
        let j = parse(text).ok()?;
        let s = |v: Option<&J>| match v {
            Some(J::Str(s)) => s.clone(),
            _ => String::new(),
        };
        let p = j.get("predicate")?;
        let inputs = match p.get("inputs") {
            Some(J::Arr(a)) => a.iter().map(|i| (s(i.get("path")), s(i.get("hash")))).collect(),
            _ => vec![],
        };
        Some(Record {
            hash: s(j.get("subject")), value: s(j.get("value")), signer: s(j.get("signer")), time: s(j.get("time")),
            session: s(p.get("session")), harness: s(p.get("harness")), provider: s(p.get("provider")), model: s(p.get("model")),
            claimed_model: s(p.get("claimed_model")), context_hash: s(p.get("context_hash")), inputs,
        })
    }
}

fn sigs(root: &Path) -> PathBuf {
    root.join("tasks/sigs")
}

fn ns(label: &str) -> String {
    format!("agentmon-{label}")
}

fn run(cmd: &mut Command) -> R<String> {
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("ssh-keygen: {e}"))?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).to_string()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// The identity's private key, made on first use with its public half added to the committed allowed signers.
fn key_for(root: &Path, who: &str) -> R<PathBuf> {
    if who.is_empty() || !who.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(format!("signer name must be letters, digits, - _ or .: {who:?}"));
    }
    let dir = root.join("data/keys");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(".gitignore"), "*\n").map_err(|e| e.to_string())?;
    let key = dir.join(who);
    if !key.exists() {
        run(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", who, "-f"]).arg(&key))?;
        let pubkey = std::fs::read_to_string(dir.join(format!("{who}.pub"))).map_err(|e| e.to_string())?;
        let k: Vec<&str> = pubkey.split_whitespace().take(2).collect();
        let line = format!("{who} namespaces=\"{},{}\" {} {}\n", ns(MADE), ns(SEEN), k[0], k[1]);
        std::fs::create_dir_all(root.join("tasks")).map_err(|e| e.to_string())?;
        let path = root.join("tasks/allowed_signers");
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        std::fs::write(path, old + &line).map_err(|e| e.to_string())?;
    }
    Ok(key)
}

fn commit(root: &Path, msg: &str) -> R<()> {
    run_git(root, &["add", "tasks"])?;
    if run_git(root, &["diff", "--cached", "--quiet"]).is_ok() {
        return Ok(());
    }
    run_git(root, &["commit", "-q", "-m", msg]).map(|_| ())
}

fn sign(root: &Path, label: &str, d: &Deliverable, body: &str, who: &str) -> R<()> {
    d.check(root)?;
    let key = key_for(root, who)?;
    std::fs::create_dir_all(sigs(root)).map_err(|e| e.to_string())?;
    let stmt = sigs(root).join(format!("{}.{label}.stmt", d.hash));
    let _ = std::fs::remove_file(format!("{}.sig", stmt.display()));
    std::fs::write(&stmt, body).map_err(|e| e.to_string())?;
    run(Command::new("ssh-keygen").args(["-Y", "sign", "-n", &ns(label), "-f"]).arg(&key).arg(&stmt))?;
    commit(root, &format!("sign: {label} {} by {who}", d.value))
}

/// The producing identity signs what it made, with the session it ran in and its inputs. The inputs are paths under the store.
pub fn made_by(root: &Path, who: &str, d: &Deliverable, mut r: Record, now: &str) -> R<()> {
    r.hash = d.hash.clone();
    r.value = d.value.clone();
    r.signer = who.into();
    r.time = now.into();
    r.inputs = r.inputs.iter().map(|(p, _)| Ok((p.clone(), fnv(&std::fs::read(root.join(p)).map_err(|e| format!("{p}: {e}"))?)))).collect::<R<_>>()?;
    sign(root, MADE, d, &r.statement(), who)
}

/// The owner's seen-by signature, refused until the owner opened this deliverable of this task.
pub fn seen_by(root: &Path, task: u32, d: &Deliverable, now: &str) -> R<()> {
    let opened = event::load(root).0.iter().any(|e| matches!(&e.payload, event::Payload::Open { value, .. } if *value == d.value) && e.task == Some(task));
    if !opened {
        return Err(format!("{}: the owner has not opened it yet; open it first, then sign seen-by", d.value));
    }
    let body = format!("{{\"subject\":{},\"value\":{},\"signer\":\"owner\",\"time\":{}}}", json_str(&d.hash), json_str(&d.value), json_str(now));
    sign(root, SEEN, d, &body, "owner")
}

/// Check one signature in a fresh read of the files: signature and allowed signers, then that the file is still what was signed.
pub fn verify(root: &Path, d: &Deliverable, label: &str) -> SigState {
    let stmt = sigs(root).join(format!("{}.{label}.stmt", d.hash));
    let sig = PathBuf::from(format!("{}.sig", stmt.display()));
    if !stmt.exists() || !sig.exists() {
        return SigState::Missing;
    }
    if d.check(root).is_err() {
        return SigState::Changed;
    }
    let allowed = root.join("tasks/allowed_signers");
    let found = run(Command::new("ssh-keygen").args(["-Y", "find-principals", "-f"]).arg(&allowed).arg("-s").arg(&sig));
    let Some(who) = found.ok().and_then(|o| o.lines().next().map(String::from)) else { return SigState::Invalid("key is not in the allowed signers".into()) };
    let ok = std::fs::File::open(&stmt)
        .ok()
        .and_then(|f| Command::new("ssh-keygen").args(["-Y", "verify", "-I", &who, "-n", &ns(label), "-f"]).arg(&allowed).arg("-s").arg(&sig).stdin(f).stdout(Stdio::null()).stderr(Stdio::null()).status().ok())
        .is_some_and(|s| s.success());
    if ok { SigState::Valid(who) } else { SigState::Invalid("signature does not match".into()) }
}

/// Every made-by record in the store.
pub fn records(root: &Path) -> Vec<Record> {
    let Ok(rd) = std::fs::read_dir(sigs(root)) else { return vec![] };
    let mut v: Vec<Record> = rd.flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".made-by.stmt")).filter_map(|e| Record::from_statement(&std::fs::read_to_string(e.path()).ok()?)).collect();
    v.sort_by(|a, b| a.time.cmp(&b.time).then(a.value.cmp(&b.value)));
    v
}

/// Deliverables made by a session, model or provider, and everything derived from them through recorded inputs, to any depth.
pub fn lineage<'a>(all: &'a [Record], query: &str) -> Vec<&'a Record> {
    let mut hit: Vec<&Record> = all.iter().filter(|r| [&r.session, &r.model, &r.provider].iter().any(|x| x.as_str() == query)).collect();
    loop {
        let more: Vec<&Record> = all.iter().filter(|r| !hit.contains(r) && r.inputs.iter().any(|(_, h)| hit.iter().any(|x| &x.hash == h))).collect();
        if more.is_empty() {
            return hit;
        }
        hit.extend(more);
    }
}

/// The recorded inputs that changed since the deliverable was made, which makes it stale.
pub fn stale_inputs(root: &Path, r: &Record) -> Vec<String> {
    r.inputs.iter().filter(|(p, h)| std::fs::read(root.join(p)).map(|b| fnv(&b)) .ok().as_deref() != Some(h.as_str())).map(|(p, _)| p.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;

    fn store(name: &str) -> (PathBuf, Deliverable) {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.devenv/state/tmp")).join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tasks")).unwrap();
        run_git(&root, &["init", "-q", "-b", "main"]).unwrap();
        std::fs::write(root.join("report.md"), "first draft").unwrap();
        let mut d = Deliverable::new(crate::deliverable::Kind::Document, "report.md").unwrap();
        d.record(&root).unwrap();
        (root, d)
    }

    fn rec(session: &str, model: &str, claimed: &str, inputs: &[&str]) -> Record {
        Record { session: session.into(), harness: "claude".into(), provider: "anthropic".into(), model: model.into(), claimed_model: claimed.into(), inputs: inputs.iter().map(|p| (p.to_string(), String::new())).collect(), ..Default::default() }
    }

    #[test]
    fn two_signatures_verify_later_and_break_on_change() {
        let (root, d) = store("sign");
        // the seen-by key is refused until the owner opened it
        assert!(seen_by(&root, 7, &d, "2026-12-24 10:05").unwrap_err().contains("not opened"));
        made_by(&root, "claude", &d, rec("s1", "opus", "", &[]), "2026-12-24 10:00").unwrap();
        event::append(&root, &Event::new("2026-12-24 10:04", "h", "owner", "owner", Some(7), crate::event::Payload::parse("open", ["document", "", "report.md"]).unwrap())).unwrap();
        seen_by(&root, 7, &d, "2026-12-24 10:05").unwrap();
        // a later session reads the files again: both verify, each against its own identity
        assert_eq!((verify(&root, &d, MADE), verify(&root, &d, SEEN)), (SigState::Valid("claude".into()), SigState::Valid("owner".into())));
        // the private keys are never tracked and the public keys are committed
        assert!(!run_git(&root, &["ls-files"]).unwrap().contains("data/keys") && run_git(&root, &["ls-files"]).unwrap().contains("allowed_signers"));
        // a statement edited after signing is invalid
        let stmt = sigs(&root).join(format!("{}.made-by.stmt", d.hash));
        let good = std::fs::read_to_string(&stmt).unwrap();
        std::fs::write(&stmt, good.replace("opus", "haiku")).unwrap();
        assert!(matches!(verify(&root, &d, MADE), SigState::Invalid(_)));
        std::fs::write(&stmt, good).unwrap();
        // editing the file turns both to changed
        std::fs::write(root.join("report.md"), "second draft").unwrap();
        assert_eq!((verify(&root, &d, MADE), verify(&root, &d, SEEN)), (SigState::Changed, SigState::Changed));
    }

    #[test]
    fn lineage_names_session_model_and_flags_mismatch() {
        let (root, d) = store("lineage");
        made_by(&root, "claude", &d, rec("s1", "opus", "haiku", &[]), "2026-12-24 10:00").unwrap();
        std::fs::write(root.join("summary.md"), "uses the report").unwrap();
        let mut s = Deliverable::new(crate::deliverable::Kind::Document, "summary.md").unwrap();
        s.record(&root).unwrap();
        // the summary names the report as an input by path; its hash is read when the summary is signed
        made_by(&root, "codex", &s, rec("s2", "other", "", &["report.md"]), "2026-12-24 11:00").unwrap();
        let all = records(&root);
        let first = all.iter().find(|r| r.value == "report.md").unwrap();
        assert_eq!((first.session.as_str(), first.model.as_str(), first.provider.as_str(), first.time.as_str()), ("s1", "opus", "anthropic", "2026-12-24 10:00"));
        assert!(first.mismatch().unwrap().contains("launched model opus, the session reported haiku"));
        // asking for one model lists its deliverable and what was derived from it, and nothing else
        let q: Vec<&str> = lineage(&all, "opus").iter().map(|r| r.value.as_str()).collect();
        assert_eq!(q, vec!["report.md", "summary.md"]);
        assert_eq!(lineage(&all, "other").len(), 1);
        // the stale rule: a changed input makes the derived deliverable stale and names it
        let second = all.iter().find(|r| r.value == "summary.md").unwrap();
        assert!(stale_inputs(&root, second).is_empty());
        std::fs::write(root.join("report.md"), "changed").unwrap();
        assert_eq!(stale_inputs(&root, second), vec!["report.md".to_string()]);
    }
}
