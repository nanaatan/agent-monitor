use agent_monitor::{cli, store::Store, stores, util::now_utc};
use std::io::Write;
use std::path::Path;

/// The store is the git repository in AGENT_MONITOR_STORE, or the current folder; `--store NAME` picks another one listed in its configuration.
fn main() {
    let mut root = std::env::var("AGENT_MONITOR_STORE").unwrap_or_else(|_| ".".into());
    let actor = match cli::actor_from(std::env::var("AGENT_MONITOR_AGENT").ok().as_deref()) {
        Ok(a) => a,
        Err(e) => return fail(&e),
    };
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(at) = args.iter().position(|a| a == "--store") {
        let Some(name) = args.get(at + 1).cloned() else { return fail("--store needs the name of a store; `mon stores` lists them") };
        args.drain(at..=at + 1);
        let home = stores::home(Path::new(&root));
        match stores::find(&home, &name) {
            Ok(found) => root = found.to_string_lossy().into(),
            Err(e) => return fail(&e),
        }
        // the selected store still lists the others, and programs started from here work on the same store
        std::env::set_var("AGENT_MONITOR_HOME", &home);
        std::env::set_var("AGENT_MONITOR_STORE", &root);
    }
    if args.is_empty() {
        if let Err(e) = agent_monitor::term::run(root.into()) {
            fail(&e);
        }
        return;
    }
    match cli::run(args, &Store::open(root), &actor, &now_utc()) {
        // println! panics when the reader has gone (`mon rows | head`); a closed pipe is not an error
        Ok(out) => {
            let _ = writeln!(std::io::stdout(), "{out}");
        }
        Err(e) => fail(&e),
    }
}

fn fail(e: &str) {
    eprintln!("error: {e}");
    std::process::exit(1);
}
