//! Rules about how the code is written, checked on the syntax tree of every source file. A rule the owner had to say twice is a test here.
//! Each rule fails with the file and the line, and says what to do instead.
use agent_monitor::cli::{ChainVerb, Command, DeliverableVerb};
use agent_monitor::deliverable::Kind;
use agent_monitor::event::{Arm, EventKind, State, ToolResult};
use agent_monitor::rows::DoVerb;
use agent_monitor::task::{Field, Who};
use std::path::{Path, PathBuf};
use syn::spanned::Spanned;
use syn::visit::Visit;

/// Names the owner rejected: they describe the input's layout or a test habit, not the job.
const BANNED_NAMES: [&str; 4] = ["fixture", "from_columns", "from_fields", "raw_new"];
const MAX_ARGUMENTS: usize = 7;

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Every `.rs` file under `src` and `tests`, parsed.
fn parsed_sources() -> Vec<(PathBuf, syn::File)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![];
    for dir in ["src", "tests"] {
        rust_files(&root.join(dir), &mut files);
    }
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let tree = syn::parse_file(&std::fs::read_to_string(&path).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            (path.strip_prefix(root).unwrap().to_path_buf(), tree)
        })
        .collect()
}

fn is_test_item(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("test") || (a.path().is_ident("cfg") && quote_free_string(&a.meta).contains("test")))
}

/// The text inside an attribute such as `cfg(test)` or `allow(...)`, read without the `quote` crate.
fn quote_free_string(meta: &syn::Meta) -> String {
    match meta {
        syn::Meta::List(list) => list.tokens.to_string(),
        syn::Meta::Path(path) => path.get_ident().map(|i| i.to_string()).unwrap_or_default(),
        syn::Meta::NameValue(_) => String::new(),
    }
}

/// What one walk over a file looks for. `skip_tests` leaves out test modules and test functions.
struct Rules<'a> {
    file: &'a Path,
    enum_words: &'a [&'static str],
    skip_tests: bool,
    found: Vec<String>,
}

impl Rules<'_> {
    fn report(&mut self, span: proc_macro2::Span, what: String) {
        self.found.push(format!("{}:{}: {what}", self.file.display(), span.start().line));
    }

    fn enum_word_in(&self, expr: &syn::Expr) -> Option<String> {
        match expr {
            syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(text), .. }) => Some(text.value()).filter(|w| self.enum_words.contains(&w.as_str())),
            _ => None,
        }
    }

    fn enum_words_in(&self, pat: &syn::Pat) -> Vec<String> {
        match pat {
            syn::Pat::Lit(syn::ExprLit { lit: syn::Lit::Str(text), .. }) => vec![text.value()].into_iter().filter(|w| self.enum_words.contains(&w.as_str())).collect(),
            syn::Pat::Or(or) => or.cases.iter().flat_map(|case| self.enum_words_in(case)).collect(),
            _ => vec![],
        }
    }

    fn check_signature(&mut self, sig: &syn::Signature, attrs: &[syn::Attribute]) {
        if sig.inputs.len() > MAX_ARGUMENTS {
            self.report(sig.span(), format!("fn {} takes {} arguments, at most {MAX_ARGUMENTS}", sig.ident, sig.inputs.len()));
        }
        if BANNED_NAMES.contains(&sig.ident.to_string().as_str()) {
            self.report(sig.span(), format!("fn {} is named after its input, not its job", sig.ident));
        }
        if sig.ident.to_string().chars().count() == 1 {
            self.report(sig.span(), format!("fn {} is a one-letter name; say what it makes", sig.ident));
        }
        for attr in attrs {
            if attr.path().is_ident("allow") && quote_free_string(&attr.meta).contains("too_many_arguments") {
                self.report(attr.span(), "allow(clippy::too_many_arguments) silences the argument rule".into());
            }
        }
    }
}

impl<'ast> Visit<'ast> for Rules<'_> {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if !(self.skip_tests && is_test_item(&module.attrs)) {
            syn::visit::visit_item_mod(self, module);
        }
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if self.skip_tests && is_test_item(&function.attrs) {
            return;
        }
        self.check_signature(&function.sig, &function.attrs);
        syn::visit::visit_item_fn(self, function);
    }

    fn visit_impl_item_fn(&mut self, function: &'ast syn::ImplItemFn) {
        if self.skip_tests && is_test_item(&function.attrs) {
            return;
        }
        self.check_signature(&function.sig, &function.attrs);
        syn::visit::visit_impl_item_fn(self, function);
    }

    fn visit_trait_item_fn(&mut self, function: &'ast syn::TraitItemFn) {
        self.check_signature(&function.sig, &function.attrs);
        syn::visit::visit_trait_item_fn(self, function);
    }

    fn visit_expr_binary(&mut self, binary: &'ast syn::ExprBinary) {
        if matches!(binary.op, syn::BinOp::Eq(_) | syn::BinOp::Ne(_)) {
            for side in [&binary.left, &binary.right] {
                if let Some(word) = self.enum_word_in(side) {
                    self.report(binary.span(), format!("compares the text \"{word}\"; compare the enum value"));
                }
            }
        }
        syn::visit::visit_expr_binary(self, binary);
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        for word in self.enum_words_in(&arm.pat) {
            self.report(arm.pat.span(), format!("match arm on the text \"{word}\"; match the enum value"));
        }
        syn::visit::visit_arm(self, arm);
    }

    /// A helper closure bound to a one-letter name (`let t = |..| ..`). Closure parameters and loop variables are not helpers and stay short.
    fn visit_local(&mut self, local: &'ast syn::Local) {
        if let (syn::Pat::Ident(name), Some(init)) = (&local.pat, &local.init) {
            if name.ident.to_string().chars().count() == 1 && matches!(*init.expr, syn::Expr::Closure(_)) {
                self.report(local.span(), format!("closure {} is a one-letter name; say what it makes", name.ident));
            }
        }
        syn::visit::visit_local(self, local);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = &*call.func {
            if let Some(last) = path.path.segments.last() {
                if BANNED_NAMES.contains(&last.ident.to_string().as_str()) {
                    self.report(call.span(), format!("calls {}, named after its input, not its job", last.ident));
                }
            }
        }
        syn::visit::visit_expr_call(self, call);
    }
}

/// Walk every file with the rules; `skip_tests` leaves test code out.
fn walk(enum_words: &[&'static str], skip_tests: bool) -> Vec<String> {
    let mut found = vec![];
    for (file, tree) in parsed_sources() {
        let mut rules = Rules { file: &file, enum_words, skip_tests, found: vec![] };
        rules.visit_file(&tree);
        found.extend(rules.found);
    }
    found
}

/// Every word of every enum, so a new enum or variant extends the rule by itself.
fn enum_words() -> Vec<&'static str> {
    let mut words: Vec<&'static str> = vec![];
    words.extend(agent_monitor::status::ALL.iter().map(|w| w.as_str()));
    words.extend(Who::ALL.iter().map(|w| w.as_str()));
    words.extend(EventKind::ALL.iter().map(|w| w.as_str()));
    words.extend(State::ALL.iter().map(|w| w.as_str()));
    words.extend(ToolResult::ALL.iter().map(|w| w.as_str()));
    words.extend(Arm::ALL.iter().map(|w| w.as_str()));
    words.extend(Kind::ALL.iter().map(|w| w.as_str()));
    words.extend(Command::ALL.iter().map(|w| w.as_str()));
    words.extend(Field::ALL.iter().map(|w| w.as_str()));
    words.extend(ChainVerb::ALL.iter().map(|w| w.as_str()));
    words.extend(DeliverableVerb::ALL.iter().map(|w| w.as_str()));
    words.extend(DoVerb::ALL.iter().map(|w| w.as_str()));
    words
}

#[test]
fn no_function_is_named_after_how_it_was_made_instead_of_what_it_does() {
    let found: Vec<String> = walk(&[], false).into_iter().filter(|f| f.contains("named after")).collect();
    assert!(found.is_empty(), "name a function for what it does (parse, new, ...), not how its input looks:\n{}", found.join("\n"));
}

#[test]
fn no_function_takes_more_than_seven_arguments_and_the_lint_is_never_silenced() {
    let found: Vec<String> = walk(&[], false).into_iter().filter(|f| f.contains("arguments")).collect();
    assert!(found.is_empty(), "group the arguments in a struct (NewTask, Launch) instead of silencing clippy:\n{}", found.join("\n"));
}

#[test]
fn no_helper_is_named_by_one_letter() {
    let found: Vec<String> = walk(&[], false).into_iter().filter(|f| f.contains("fn ") && f.contains("one-letter")).collect();
    assert!(found.is_empty(), "say what the function makes (task, event, node), not t, ev or n:\n{}", found.join("\n"));
}

#[test]
fn closures_named_by_one_letter_may_only_get_fewer() {
    // The allow-list of the proposal, as a ratchet: these local closures predate the rule. Lower the number as each is renamed; never raise it.
    const BASELINE: usize = 22;
    let found: Vec<String> = walk(&[], false).into_iter().filter(|f| f.contains("closure ") && f.contains("one-letter")).collect();
    assert!(found.len() <= BASELINE, "name the closure for what it makes ({} places, at most {BASELINE}):\n{}", found.len(), found.join("\n"));
}

#[test]
fn a_closed_set_of_words_is_an_enum_and_is_never_compared_as_a_string() {
    let found: Vec<String> = walk(&enum_words(), true).into_iter().filter(|f| f.contains("the text")).collect();
    assert!(found.is_empty(), "compare enum values, not their words ({} places):\n{}", found.len(), found.join("\n"));
}
