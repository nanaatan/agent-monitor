//! Document versions and the changes view: a character diff of one version against the one before it,
//! drawn inside the built document. Versions are the commits that touched the file; built files stay in git-ignored `data/versions`.
use crate::git::{run_git, R};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    Same(String),
    Ins(String),
    Del(String),
}

/// Character diff by longest common subsequence, after trimming the shared start and end.
/// shortcut: the middle is compared in full only up to four million cell pairs; a larger rewrite becomes one deletion and one insertion.
pub fn char_diff(old: &str, new: &str) -> Vec<Op> {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..].iter().rev().zip(b[pre..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (am, bm) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let mut ops = vec![Op::Same(a[..pre].iter().collect())];
    if am.len() * bm.len() > 4_000_000 {
        ops.extend([Op::Del(am.iter().collect()), Op::Ins(bm.iter().collect())]);
    } else {
        let w = bm.len() + 1;
        let mut t = vec![0u32; (am.len() + 1) * w];
        for i in (0..am.len()).rev() {
            for j in (0..bm.len()).rev() {
                t[i * w + j] = if am[i] == bm[j] { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < am.len() || j < bm.len() {
            let (op, c) = if i < am.len() && j < bm.len() && am[i] == bm[j] {
                (0, am[i])
            } else if j < bm.len() && (i == am.len() || t[i * w + j + 1] >= t[(i + 1) * w + j]) {
                (1, bm[j])
            } else {
                (2, am[i])
            };
            i += (op != 1) as usize;
            j += (op != 2) as usize;
            let s = c.to_string();
            match (op, ops.last_mut()) {
                (0, Some(Op::Same(x))) | (1, Some(Op::Ins(x))) | (2, Some(Op::Del(x))) => x.push_str(&s),
                (0, _) => ops.push(Op::Same(s)),
                (1, _) => ops.push(Op::Ins(s)),
                _ => ops.push(Op::Del(s)),
            }
        }
    }
    ops.push(Op::Same(a[a.len() - suf..].iter().collect()));
    ops.retain(|o| !matches!(o, Op::Same(s) | Op::Ins(s) | Op::Del(s) if s.is_empty()));
    ops
}

/// Text that stays valid typst when wrapped in a bracket: no markup that opens or closes a construct.
fn plain(s: &str) -> bool {
    !s.contains(['#', '[', ']', '{', '}', '$', '`', '\\', '<', '>', '@', '*', '_', '=', '/', '~'])
}

/// The new version's typst source with inserted text on a green background and deleted text struck on a red one.
/// Returns the marked source and how many changes could not be drawn because their text is markup (those stay unmarked).
/// shortcut: a change that carries typst markup is not drawn; mark it from the compiled page when the page comparison exists.
pub fn typst_marked(old: &str, new: &str) -> (String, usize) {
    let (mut out, mut skipped) = (String::new(), 0);
    for op in char_diff(old, new) {
        match op {
            Op::Same(s) => out.push_str(&s),
            Op::Ins(s) if plain(&s) => out.push_str(&format!("#highlight(fill: green.lighten(60%))[{s}]")),
            Op::Del(s) if plain(&s) => out.push_str(&format!("#highlight(fill: red.lighten(60%))[#strike[{s}]]")),
            Op::Ins(s) => {
                skipped += 1;
                out.push_str(&s);
            }
            Op::Del(_) => skipped += 1,
        }
    }
    (out, skipped)
}

/// The commits that changed a file, oldest first.
pub fn versions(root: &Path, file: &str) -> R<Vec<String>> {
    Ok(run_git(root, &["log", "--reverse", "--format=%h", "--", file])?.lines().map(String::from).collect())
}

pub fn text_at(root: &Path, version: &str, file: &str) -> R<String> {
    run_git(root, &["show", &format!("{version}:{file}")])
}

/// The deliverable kinds table: the build command per source extension, with {src}, {out} and {dir} filled in.
/// The built file is always `{dir}/NAME.pdf` and is opened with the config's `open.pdf`. Edit a row with `kind.EXT = command` in the config.
pub const KINDS: [(&str, &str); 2] = [
    ("typ", "typst compile {src} {out}"),
    ("tex", "latexmk -pdf -interaction=nonstopmode -output-directory={dir} {src}"),
];

fn build_command(file: &str, over: &[(String, String)]) -> R<String> {
    let ext = file.rsplit_once('.').map_or("", |e| e.1);
    over.iter().map(|(e, c)| (e.as_str(), c.as_str())).chain(KINDS).find(|(e, _)| *e == ext).map(|(_, c)| c.to_string()).ok_or(format!("no document kind for .{ext}: add `kind.{ext} = build command` to the config"))
}

/// Text that stays valid LaTeX inside a box.
fn latex_plain(s: &str) -> bool {
    !s.contains(['\\', '{', '}', '$', '%', '&', '#', '_', '^', '~', '\n'])
}

/// The new version's LaTeX source with inserted text on a green box and deleted text struck on a red one; the packages are added after the class line.
/// shortcut: only changes inside one line of plain text are drawn, the rest stay as written and are counted; no LaTeX tool exists here, so the result is not built.
pub fn latex_marked(old: &str, new: &str) -> (String, usize) {
    let (mut out, mut skipped) = (String::new(), 0);
    for op in char_diff(old, new) {
        match op {
            Op::Same(s) => out.push_str(&s),
            Op::Ins(s) if latex_plain(&s) => out.push_str(&format!("\\colorbox{{green!30}}{{{s}}}")),
            Op::Del(s) if latex_plain(&s) => out.push_str(&format!("\\colorbox{{red!30}}{{\\sout{{{s}}}}}")),
            Op::Ins(s) => {
                skipped += 1;
                out.push_str(&s);
            }
            Op::Del(_) => skipped += 1,
        }
    }
    let marked = match out.find('\n') {
        Some(i) if out.starts_with("\\documentclass") => format!("{}\n\\usepackage{{xcolor,ulem}}{}", &out[..i], &out[i..]),
        _ => out,
    };
    (marked, skipped)
}

/// Write the version view and, from the second version on, the changes view, and build both with the kind's command.
/// Returns the built files. Nothing built is ever added to git.
pub fn build(root: &Path, file: &str, n: usize, over: &[(String, String)]) -> R<Vec<PathBuf>> {
    let cmd = build_command(file, over)?;
    let ext = file.rsplit_once('.').map_or("", |e| e.1);
    let vs = versions(root, file)?;
    let this = vs.get(n).ok_or(format!("{file} has {} versions, no version {n}", vs.len()))?;
    let dir = root.join("data/versions");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(".gitignore"), "*\n").map_err(|e| e.to_string())?;
    let new = text_at(root, this, file)?;
    let mut srcs = vec![(format!("v{n}.{ext}"), new.clone())];
    if n > 0 {
        let old = text_at(root, &vs[n - 1], file)?;
        let marked = if ext == "tex" { latex_marked(&old, &new).0 } else if ext == "typ" { typst_marked(&old, &new).0 } else { return Err(format!("no changes view for .{ext}: only typst and LaTeX sources are marked")) };
        srcs.push((format!("v{n}-changes.{ext}"), marked));
    }
    let mut out = vec![];
    for (name, text) in srcs {
        let src = dir.join(&name);
        std::fs::write(&src, text).map_err(|e| e.to_string())?;
        let pdf = src.with_extension("pdf");
        let q = |p: &Path| format!("'{}'", p.display());
        let line = cmd.replace("{src}", &q(&src)).replace("{out}", &q(&pdf)).replace("{dir}", &q(&dir));
        let r = Command::new("sh").arg("-c").arg(&line).current_dir(&dir).output().map_err(|e| e.to_string())?;
        if !r.status.success() || !pdf.exists() {
            let msg = String::from_utf8_lossy(if r.stderr.is_empty() { &r.stdout } else { &r.stderr }).lines().next().unwrap_or("").to_string();
            return Err(format!("`{line}` could not build {name}: {msg}"));
        }
        out.push(pdf);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(name: &str) -> PathBuf {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.devenv/state/tmp")).join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        run_git(&root, &["init", "-q", "-b", "main"]).unwrap();
        root
    }

    fn commit(root: &Path, text: &str, msg: &str) {
        std::fs::write(root.join("doc.typ"), text).unwrap();
        run_git(root, &["add", "doc.typ"]).unwrap();
        run_git(root, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", msg]).unwrap();
    }

    #[test]
    fn character_diff_marks_the_exact_characters() {
        let ops = char_diff("the cat sat", "the red cat sat down");
        assert_eq!(ops, vec![Op::Same("the ".into()), Op::Ins("red ".into()), Op::Same("cat sat".into()), Op::Ins(" down".into())]);
        assert_eq!(char_diff("abc", "abc"), vec![Op::Same("abc".into())]);
        let (src, skipped) = typst_marked("a cat", "a #strong[cat]");
        assert_eq!((skipped, src.contains("#strong[cat]")), (2, true), "both inserted pieces are markup: kept as written and counted as not drawn");
    }

    #[test]
    fn kinds_table_picks_the_build_by_extension_and_the_config_overrides_a_row() {
        assert!(build_command("a.typ", &[]).unwrap().starts_with("typst compile"));
        assert!(build_command("dir/a.tex", &[]).unwrap().starts_with("latexmk"));
        assert!(build_command("a.md", &[]).unwrap_err().contains("kind.md"));
        assert_eq!(build_command("a.md", &[("md".into(), "pandoc {src} -o {out}".into())]).unwrap(), "pandoc {src} -o {out}");
        assert_eq!(build_command("a.typ", &[("typ".into(), "my-typst {src}".into())]).unwrap(), "my-typst {src}", "a config row wins over the default");
        // a kind with a build but no marker still builds its version view and says why it has no changes view
        let root = repo("kinds");
        std::fs::write(root.join("n.md"), "one").unwrap();
        run_git(&root, &["add", "n.md"]).unwrap();
        run_git(&root, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "a"]).unwrap();
        std::fs::write(root.join("n.md"), "two").unwrap();
        run_git(&root, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-am", "b"]).unwrap();
        let over = [("md".to_string(), "cp {src} {out}".to_string())];
        assert_eq!(build(&root, "n.md", 0, &over).unwrap().len(), 1);
        assert!(build(&root, "n.md", 1, &over).unwrap_err().contains("only typst and LaTeX"));
    }

    #[test]
    fn latex_versions_and_their_changes_view_build_with_latexmk() {
        let root = repo("latexbuild");
        for (word, msg) in [("cat", "one"), ("dog", "two")] {
            std::fs::write(root.join("doc.tex"), format!("\\documentclass{{article}}\n\\begin{{document}}\nThe {word} sat on the mat.\n\\end{{document}}\n")).unwrap();
            run_git(&root, &["add", "doc.tex"]).unwrap();
            run_git(&root, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", msg]).unwrap();
        }
        let built = build(&root, "doc.tex", 1, &[]).unwrap();
        assert_eq!(built.len(), 2, "the version view and the changes view");
        assert!(built.iter().all(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 1000)), "{built:?}");
        let marked = std::fs::read_to_string(root.join("data/versions/v1-changes.tex")).unwrap();
        assert!(marked.contains("\\colorbox{green!30}{dog}") && marked.contains("\\usepackage{xcolor,ulem}"), "{marked}");
        assert!(!run_git(&root, &["ls-files"]).unwrap().contains("data/"));
    }

    #[test]
    fn latex_marking_boxes_plain_text_and_adds_the_packages() {
        let (m, skipped) = latex_marked("\\documentclass{article}\nthe cat\n", "\\documentclass{article}\nthe dog\n");
        assert_eq!(skipped, 0);
        assert!(m.starts_with("\\documentclass{article}\n\\usepackage{xcolor,ulem}\n"), "{m}");
        assert!(m.contains("\\colorbox{green!30}{dog}") && m.contains("\\colorbox{red!30}{\\sout{cat}}"), "{m}");
        let (m, skipped) = latex_marked("a b", "a \\textbf{b}");
        assert_eq!(skipped, 2);
        assert!(m.contains("\\textbf{b}"), "markup stays as written and is counted as not drawn");
    }

    #[test]
    fn document_versions_changes_view_against_previous_version_and_no_built_file_in_git() {
        let root = repo("versions");
        commit(&root, "= Report\nThe cat sat on the mat.\n", "one");
        commit(&root, "= Report\nThe cat sat on the red mat.\n", "two");
        commit(&root, "= Report\nThe dog sat on the red mat.\n", "three");
        assert_eq!(versions(&root, "doc.typ").unwrap().len(), 3);
        // opening the second version shows it against the first, not against the newest
        let (marked, _) = typst_marked(&text_at(&root, &versions(&root, "doc.typ").unwrap()[0], "doc.typ").unwrap(), &text_at(&root, &versions(&root, "doc.typ").unwrap()[1], "doc.typ").unwrap());
        assert!(marked.contains("green.lighten(60%))[red ]") && !marked.contains("dog"), "{marked}");
        // the first version has only its version view; later ones have both, built with typst
        assert_eq!(build(&root, "doc.typ", 0, &[]).unwrap().len(), 1);
        let built = build(&root, "doc.typ", 2, &[]).unwrap();
        assert_eq!(built.len(), 2);
        assert!(built.iter().all(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 1000)));
        assert!(build(&root, "doc.typ", 9, &[]).is_err());
        // built files and sources of the views are not tracked
        let tracked = run_git(&root, &["ls-files"]).unwrap();
        run_git(&root, &["add", "-A"]).unwrap();
        assert!(!run_git(&root, &["ls-files"]).unwrap().contains("data/") && tracked.trim() == "doc.typ");
    }
}
