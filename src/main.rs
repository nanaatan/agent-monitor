use agent_monitor::{cli, store::Store, util::now_utc};
use std::io::Write;

/// The store is the git repository in AGENT_MONITOR_STORE, or the current folder.
fn main() {
    let root = std::env::var("AGENT_MONITOR_STORE").unwrap_or_else(|_| ".".into());
    let actor = match cli::actor_from(std::env::var("AGENT_MONITOR_AGENT").ok().as_deref()) {
        Ok(a) => a,
        Err(e) => return fail(&e),
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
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
