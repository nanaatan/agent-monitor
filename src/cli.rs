use crate::context::{context, BUDGET_TOKENS, DEPTH};
use crate::event::{self, Event};
use crate::queue;
use crate::sign;
use crate::spike;
use crate::json::{list_json, task_json};
use crate::status::Status;
use crate::store::{Actor, Store};
use crate::task::{Field, Task};
use crate::tree;
use std::path::Path;

const USAGE: &str = "usage: task [--json] search WORDS [--status S] [--who W] [--tags T] [--parent N] [--dir D] [--rank] [--limit N] [--after N] [--all] | rows [--limit N] [--after K] | next [--parent N] | list | tree | show ID | where TITLE | add TITLE --who ai|human (--parent N | --root) --brief TEXT [--after A,B] [--tags a,b] [--effort h:mm] [--deadline D] | update ID KEY VALUE | status ID STATUS [--reason TEXT] | chain add TITLE [--parent CHAIN] | chain list | chain show ID | log ID TEXT | deliverable add ID KIND VALUE --title 'Role: what' --explain 'what|why|look at|does not show|status' | deliverable title ID N 'Role: what' | deliverable explain ID N WHAT WHY LOOK NOT STATUS | deliverable record ID N | deliverable approve ID N | deliverable snapshot ID REPO | proof-run ID REPO COMMAND | context ID [--depth N] [--budget TOKENS] | graph ID | schedule [NOW] | baseline | sign ID N made-by|seen-by [--inputs a,b] | verify ID N | versions FILE | changes FILE N | lineage SESSION|MODEL|PROVIDER | describe ID TEXT | summary ID GOAL DID RESULT CAVEAT SURPRISE DECIDE | undo | history ID | deliverable edit ID N VALUE | deliverable remove ID N | sync | check | emit --agent A --session S [--task N] KIND ARG1 [ARG2] [--detail T] | emit --claude-hook | queue | sessions | spike TRANSCRIPT | hook-config | work ID | do ID VERB ... --expect SEQ | ask ID ask|act|discuss TEXT [--session S] | reply ID TEXT [--session S] | inbox ID | tokens | web [--port N] | stores | export ID --to STORE|FOLDER [--base FOLDER] [--move] | (any command after --store NAME runs on that store) | (no arguments: the screen)";

crate::word_enum!(
    /// A subcommand of `mon`. The order is the order the screen's command line completes them in: the first 27 complete, the rest are typed in full.
    Command {
        Search => "search", Next => "next", Ask => "ask", Inbox => "inbox", Reply => "reply", Work => "work", List => "list", Tree => "tree", Show => "show", Add => "add", Update => "update",
        Status => "status", Log => "log", Deliverable => "deliverable", ProofRun => "proof-run", Context => "context", Describe => "describe", Summary => "summary", Undo => "undo",
        History => "history", Sync => "sync", Check => "check", Emit => "emit", Queue => "queue", Sessions => "sessions", Spike => "spike", HookConfig => "hook-config",
        Rows => "rows", Web => "web", Do => "do", Where => "where", Chain => "chain", Tokens => "tokens", Sign => "sign", Verify => "verify", Versions => "versions",
        Changes => "changes", Lineage => "lineage", Schedule => "schedule", Baseline => "baseline", Graph => "graph", Stores => "stores", Export => "export",
    }
);

impl Command {
    /// The subcommands that change the store; each runs under the store lock.
    fn writes(self) -> bool {
        matches!(
            self,
            Command::Chain | Command::Add | Command::Update | Command::Status | Command::Log | Command::Deliverable | Command::ProofRun | Command::Sign | Command::Baseline | Command::Describe | Command::Summary | Command::Undo | Command::Sync | Command::Do | Command::Ask | Command::Reply | Command::Export
        )
    }

    /// Offered by completion on the screen's command line.
    pub fn completes(self) -> bool {
        !matches!(
            self,
            Command::Rows | Command::Web | Command::Do | Command::Where | Command::Chain | Command::Tokens | Command::Sign | Command::Verify | Command::Versions | Command::Changes | Command::Lineage | Command::Schedule | Command::Baseline | Command::Graph | Command::Stores | Command::Export
        )
    }
}

crate::word_enum!(
    /// The second word of `mon chain`.
    ChainVerb { Add => "add", List => "list", Show => "show" }
);

crate::word_enum!(
    /// The second word of `mon deliverable`.
    DeliverableVerb { Add => "add", Title => "title", Explain => "explain", Remove => "remove", Edit => "edit", Record => "record", Approve => "approve", Snapshot => "snapshot" }
);

/// The words the command line completes at its first position.
pub fn command_words() -> Vec<&'static str> {
    Command::ALL.iter().filter(|c| c.completes()).map(|c| c.as_str()).collect()
}

/// Split a command line into words; single or double quotes keep spaces inside one word.
pub fn split_args(line: &str) -> Result<Vec<String>, String> {
    let (mut out, mut cur, mut quote, mut started) = (Vec::new(), String::new(), None, false);
    for c in line.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if quote.is_some() {
        return Err("a quote is not closed".into());
    }
    if started || !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

/// The agent identity comes from AGENT_MONITOR_AGENT=name:assigned_task_id; without it the actor is the owner.
pub fn actor_from(env: Option<&str>) -> Result<Actor, String> {
    match env {
        None | Some("") => Ok(Actor::Owner),
        Some(v) => {
            let (name, id) = v.split_once(':').ok_or("AGENT_MONITOR_AGENT must be name:task_id")?;
            Ok(Actor::Agent { name: name.into(), assigned: id.parse().map_err(|_| "bad task id in AGENT_MONITOR_AGENT")? })
        }
    }
}

fn flag(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}

pub(crate) fn num(s: &str) -> Result<u32, String> {
    s.parse().map_err(|_| format!("not a number: {s}"))
}

fn line(t: &Task, indent: usize) -> String {
    format!("{}{} {} {}", "  ".repeat(indent), t.id(), t.status().map(|s| s.display()).unwrap_or("?"), t.title())
}

fn print_tree(all: &[Task], t: &Task, depth: usize, out: &mut Vec<String>) {
    let (d, n) = tree::progress(all, t.id());
    let kids = tree::children(all, t.id());
    let bar = if kids.is_empty() { String::new() } else { format!("  [{d}/{n}]") };
    out.push(format!("{}{bar}", line(t, depth)));
    for k in kids {
        print_tree(all, k, depth + 1, out);
    }
}

fn show(all: &[Task], t: &Task) -> String {
    let mut o = format!("{}\n", line(t, 0));
    for (k, v) in t.fields.iter().filter(|(k, _)| !matches!(Field::parse(k), Some(Field::Deliverable | Field::Title))) {
        if !v.is_empty() {
            o.push_str(&format!("{k}: {v}\n"));
        }
    }
    let (d, n) = tree::progress(all, t.id());
    o.push_str(&format!("progress: {d}/{n}\n"));
    for x in Store::deliverables(t).unwrap_or_default() {
        o.push_str(&format!("deliverable: {}{} {}\n", x.label(), if x.title.is_empty() { String::new() } else { format!(" [{} {}]", x.kind, x.value) }, if x.is_approved() { "approved" } else { "not approved" }));
    }
    for b in tree::blockers(all, t) {
        o.push_str(&format!("blocked by: {} {}\n", b.id(), b.title()));
    }
    o.push_str(t.description());
    o.push('\n');
    for l in t.log_lines() {
        o.push_str(&format!("{l}\n"));
    }
    o
}

/// Read-only: the neighbours of one node, so a launched session can look further than its context text.
fn graph(all: &[Task], id: u32) -> Result<String, String> {
    let t = tree::find(all, id).ok_or("no such task")?;
    let mut o = vec![format!("graph of {}", line(t, 0))];
    let mut rel = |name: &str, ts: Vec<&Task>| {
        for x in ts {
            o.push(format!("{name}: {}", line(x, 0)));
        }
    };
    rel("ancestor", tree::ancestors(all, id));
    rel("child", tree::children(all, id));
    rel("blocked by", tree::blockers(all, t));
    rel("blocks", all.iter().filter(|x| x.after().contains(&id)).collect());
    Ok(o.join("\n"))
}

/// The task a hook's session belongs to: the one named, else the one `work` linked to its folder, else the open task whose
/// `dir` is the deepest match for it (never a guess between equals).
pub fn hook_task(store: &Store, payload: &str, named: Option<u32>) -> Option<u32> {
    if named.is_some() {
        return named;
    }
    let cwd = crate::json::parse(payload).ok()?.get("cwd")?.str()?.to_string();
    if let Some(id) = crate::inbox::linked(&store.root, &cwd) {
        return Some(id);
    }
    match crate::collect::link(None, &cwd, &store.load_all().ok()?) {
        crate::collect::Link::Event(t) | crate::collect::Link::Cwd(t) => Some(t),
        crate::collect::Link::Unlinked(_) => None,
    }
}

/// The hook answer that shows the agent the owner's waiting messages, or None when there is nothing to show.
/// Only the events whose hook may add context to the agent's turn carry it. The task is the one the session is linked to.
pub fn deliver_inbox(store: &Store, payload: &str, events: &[Event], task: Option<u32>) -> Option<String> {
    let name = crate::json::parse(payload).ok()?.get("hook_event_name")?.str()?.to_string();
    if !["UserPromptSubmit", "PreToolUse", "PostToolUse"].contains(&name.as_str()) {
        return None;
    }
    let session = events.first().map(|e| e.session.clone())?;
    // what the owner picked this session for, then what waits for the task the session works on
    let mut msgs = crate::inbox::take(&store.root, &crate::inbox::session_key(&session)).unwrap_or_default();
    if let Some(id) = task.or_else(|| queue::sessions(&event::load(&store.root).0).iter().find(|s| s.id == session).and_then(|s| s.task)) {
        msgs.extend(crate::inbox::take(&store.root, &id.to_string()).unwrap_or_default());
    }
    if msgs.is_empty() {
        return None;
    }
    let text = format!("{}Your session id is {session}; add --session {session} to reply so the answer names it.\n", crate::inbox::for_agent(&msgs));
    Some(format!("{{\"hookSpecificOutput\":{{\"hookEventName\":{},\"additionalContext\":{}}}}}", crate::util::json_str(&name), crate::util::json_str(&text)))
}

/// Run one subcommand and return what it prints.
pub fn run(mut args: Vec<String>, store: &Store, actor: &Actor, now: &str) -> Result<String, String> {
    let json = args.iter().any(|a| a == "--json");
    args.retain(|a| a != "--json");
    let cmd = Command::parse(args.first().ok_or(USAGE)?).ok_or(USAGE)?;
    args.remove(0);
    let hook = args.iter().any(|a| a == "--claude-hook");
    args.retain(|a| a != "--claude-hook");
    let every = args.iter().any(|a| a == "--all");
    args.retain(|a| a != "--all");
    let rank = args.iter().any(|a| a == "--rank");
    args.retain(|a| a != "--rank");
    let root = args.iter().any(|a| a == "--root");
    args.retain(|a| a != "--root");
    let no_brief = args.iter().any(|a| a == "--no-brief");
    args.retain(|a| a != "--no-brief");
    let no_title = args.iter().any(|a| a == "--no-title");
    args.retain(|a| a != "--no-title");
    let [who, parent, tags, effort, deadline, reason, depth, agent, session, host, task, detail, inputs, expect, status, limit, after, budget, dir, brief, title, explain] =
        ["--who", "--parent", "--tags", "--effort", "--deadline", "--reason", "--depth", "--agent", "--session", "--host", "--task", "--detail", "--inputs", "--expect", "--status", "--limit", "--after", "--budget", "--dir", "--brief", "--title", "--explain"].map(|f| flag(&mut args, f));
    let (to, base) = (flag(&mut args, "--to"), flag(&mut args, "--base"));
    let moving = args.iter().any(|a| a == "--move");
    args.retain(|a| a != "--move");
    let a = |i: usize| args.get(i).cloned().ok_or(USAGE.to_string());
    let _lock = if cmd.writes() { Some(store.lock()?) } else { None };
    match cmd {
        Command::Rows => crate::rows::rows_page(store, now, limit.map(|l| num(&l)).transpose()?.map(|l| l as usize), after.map(|a| num(&a)).transpose()?.unwrap_or(0) as usize),
        Command::Web => crate::web::run(store, &args),
        Command::Do => crate::rows::write(store, actor, expect, &args, now),
        Command::Search => crate::rows::search(
            store,
            &crate::rows::SearchOpts {
                words: args.clone(),
                status,
                who: who.map(|w| crate::task::Who::parse(&w).ok_or("--who is ai or human")).transpose()?,
                tag: tags,
                parent: parent.map(|p| num(&p)).transpose()?,
                limit: limit.map(|l| num(&l)).transpose()?.map_or(20, |l| l as usize),
                after: after.map(|a| num(&a)).transpose()?.unwrap_or(0),
                all: every,
                dir,
                rank,
            },
        ),
        Command::Next => crate::rows::next(store, parent.map(|p| num(&p)).transpose()?),
        Command::List => {
            let all = store.load_all()?;
            Ok(if json { list_json(&all) } else { all.iter().map(|t| line(t, 0)).collect::<Vec<_>>().join("\n") })
        }
        Command::Tree => {
            let all = store.load_all()?;
            if json {
                return Ok(list_json(&all));
            }
            let mut out = vec![];
            for t in all.iter().filter(|t| t.parent().is_none_or(|p| tree::find(&all, p).is_none())) {
                print_tree(&all, t, 0, &mut out);
            }
            Ok(out.join("\n"))
        }
        Command::Show => {
            let all = store.load_all()?;
            let t = tree::find(&all, num(&a(0)?)?).ok_or("no such task")?;
            Ok(if json { task_json(&all, t) } else { show(&all, t) })
        }
        // add TITLE --who W (--parent ID | --root) [--after A,B]: every task is placed on purpose, in the chain of a parent or in none
        Command::Add => {
            let who = crate::task::Who::parse(&who.ok_or("add needs --who ai|human")?).ok_or("who must be ai or human")?;
            if parent.is_none() && !root {
                return Err("add needs --parent ID (the chain it joins; `mon where TITLE` suggests one) or --root (a task in no chain)".into());
            }
            if parent.is_some() && root {
                return Err("--parent and --root exclude each other".into());
            }
            let parent = parent.map(|p| num(&p)).transpose()?;
            // check the links before anything is written, so a bad id leaves no half-placed task
            let links: Vec<u32> = after.as_deref().map(|s| s.split(',').map(|x| num(x.trim())).collect::<Result<_, _>>()).transpose()?.unwrap_or_default();
            let all = store.load_all()?;
            if let Some(missing) = links.iter().find(|l| tree::find(&all, **l).is_none()) {
                return Err(format!("--after: no task {missing}"));
            }
            // every task gets its brief when it is added: what is wanted and why, so the one who picks it up needs no other context
            let text = brief.as_deref().map(str::trim).filter(|b| !b.is_empty());
            if text.is_none() && !no_brief {
                return Err("add needs --brief TEXT: what the task is and why, in a few lines (the screen's own keys pass --no-brief)".into());
            }
            if let Some(b) = text {
                let size = crate::context::tokens(b);
                if size > crate::context::BRIEF_MAX_TOKENS {
                    return Err(format!("the brief is about {size} tokens, the limit is {}: shorten it", crate::context::BRIEF_MAX_TOKENS));
                }
            }
            let id = store.add(actor, crate::store::NewTask { title: &a(0)?, parent: parent, who: who, tags: tags.as_deref().unwrap_or(""), effort: effort.as_deref().unwrap_or(""), deadline: deadline.as_deref().unwrap_or(""), ..Default::default() }, now)?;
            if let Some(b) = text {
                store.set_description(actor, id, b, now).map_err(|e| format!("added {id} but could not write its brief: {e}"))?;
            }
            if links.is_empty() {
                return Ok(format!("added {id}"));
            }
            let value = links.iter().map(|l| l.to_string()).collect::<Vec<_>>().join(",");
            store.update(actor, id, "after", &value).map_err(|e| format!("added {id} but could not link it: {e}"))?;
            Ok(format!("added {id}, after {value}"))
        }
        // where TITLE: the chains a new task may belong to, best first, with the tail of each
        Command::Where => {
            let lines = tree::where_chains(&store.load_all()?, &args[..].join(" "), 5);
            Ok(if lines.is_empty() { "no chain matches: add it with --root, or pick a parent yourself".into() } else { lines.join("\n") })
        }
        // chain add TITLE [--parent CHAIN] | chain list: chains are their own records; a task joins one with `update ID chain CHAIN`
        Command::Chain => match ChainVerb::parse(&a(0)?).ok_or(USAGE)? {
            ChainVerb::Add => store.add_chain(actor, &a(1)?, parent.map(|p| num(&p)).transpose()?, now).map(|id| format!("added chain {id}")),
            ChainVerb::List => {
                let (chains, tasks) = (store.load_chains()?, store.load_all()?);
                Ok(chains.iter().map(|c| {
                    let mine: Vec<_> = tasks.iter().filter(|t| t.get("chain").and_then(|v| v.trim().parse().ok()) == Some(c.id())).collect();
                    let done = mine.iter().filter(|t| t.status() == Ok(Status::Done)).count();
                    format!("{} {}{}  {done}/{} done", c.id(), c.title(), c.parent().map(|p| format!(" (in chain {p})")).unwrap_or_default(), mine.len())
                }).collect::<Vec<_>>().join("\n"))
            }
            // chain show ID: the chain page of a task as text (its subtasks, what each follows, the ones not linked yet)
            ChainVerb::Show => {
                let app = crate::ui::App::from_parts(store.root.clone(), store.load_all()?, vec![], now, false);
                app.chain_text(num(&a(1)?)?)
            }
        },
        // tokens: input and output per accepted deliverable and the re-query rate, from the agent's session logs
        Command::Tokens => {
            let dir = std::env::var("AGENT_MONITOR_TRANSCRIPTS").unwrap_or_else(|_| format!("{}/.claude/projects", std::env::var("HOME").unwrap_or_default()));
            Ok(crate::tokens::report(&store.load_all()?, &crate::event::load(&store.root).0, std::path::Path::new(&dir), &store.root))
        }
        Command::Update => store.update(actor, num(&a(0)?)?, &a(1)?, &a(2)?).map(|_| "updated".into()),
        Command::Status => {
            let reason = reason.unwrap_or_default();
            // "removed" is the shown word for cancelled, so it is accepted as input too
            let word = if a(1)? == "removed" { "cancelled".to_string() } else { a(1)? };
            let (id, to) = (num(&a(0)?)?, Status::parse(&word)?);
            store.set_status(actor, id, to, &reason, now)?;
            // an agent that starts a task is working on it from this folder: link the folder, so its session reports on the task
            if to == Status::Doing && matches!(actor, Actor::Agent { .. }) {
                if let Ok(cwd) = std::env::current_dir() {
                    let _ = crate::inbox::link(&store.root, &cwd.to_string_lossy(), Some(id));
                }
            }
            Ok("status set".into())
        }
        Command::Log => store.log(actor, num(&a(0)?)?, &a(1)?, now).map(|_| "logged".into()),
        Command::Deliverable => match DeliverableVerb::parse(&a(0)?).ok_or(USAGE)? {
            // add ID KIND VALUE --title "Role: what it is" (or --no-title from the screen's keys): the title is checked before anything is written
            DeliverableVerb::Add => {
                let (id, kind) = (num(&a(1)?)?, crate::deliverable::Kind::parse(&a(2)?)?);
                if let Some(t) = title.as_deref() {
                    crate::deliverable::check_title(kind, t.trim())?;
                } else if !no_title {
                    return Err(format!("deliverable add needs --title \"Role: what it is\", the role one of: {}", kind.roles().join(", ")));
                }
                // the explanation is required too: --explain 'what|why|look at|it does not show|status', checked before anything is written
                let parts: Vec<String> = explain.as_deref().map(|e| e.split('|').map(String::from).collect()).unwrap_or_default();
                crate::deliverable::check_explanation(&parts).map_err(|e| format!("deliverable add needs --explain 'what it is|why|look at|it does not show|status': {e}"))?;
                store.add_deliverable(actor, id, kind, &a(3)?, now)?;
                let n = Store::deliverables(&store.get(id)?)?.len();
                // explain first: the input guard refuses a title on a deliverable that has no explanation
                store.set_deliverable_explanation(actor, id, n - 1, &parts, now).map_err(|e| format!("deliverable added but not explained: {e}"))?;
                if let Some(t) = title {
                    store.set_deliverable_title(actor, id, n - 1, &t, now).map_err(|e| format!("deliverable added but not titled: {e}"))?;
                }
                Ok("deliverable added".into())
            }
            // title ID N "Role: what it is": name or rename one
            DeliverableVerb::Title => store.set_deliverable_title(actor, num(&a(1)?)?, num(&a(2)?)? as usize, &args[3..].join(" "), now).map(|_| "titled".into()),
            // explain ID N WHAT WHY LOOK NOT STATUS: the five parts, one argument each (see deliverable::check_explanation)
            DeliverableVerb::Explain => store.set_deliverable_explanation(actor, num(&a(1)?)?, num(&a(2)?)? as usize, args.get(3..).unwrap_or(&[]), now).map(|_| "explained".into()),
            DeliverableVerb::Remove => store.remove_deliverable(actor, num(&a(1)?)?, num(&a(2)?)? as usize, now).map(|_| "removed".into()),
            DeliverableVerb::Edit => store.edit_deliverable(actor, num(&a(1)?)?, num(&a(2)?)? as usize, &args[3..].join(" "), now).map(|_| "edited".into()),
            DeliverableVerb::Record => store.record_deliverable(actor, num(&a(1)?)?, num(&a(2)?)? as usize, now).map(|_| "recorded".into()),
            DeliverableVerb::Approve => store.approve(actor, num(&a(1)?)?, num(&a(2)?)? as usize, now).map(|_| "approved".into()),
            DeliverableVerb::Snapshot => {
                let (files, lines, warn) = store.snapshot_code(actor, num(&a(1)?)?, Path::new(&a(2)?), now)?;
                Ok(format!("{files} files, {lines} changed lines{}", warn.map(|w| format!("\n{w}")).unwrap_or_default()))
            }
        },
        Command::ProofRun => {
            let code = store.proof_run(actor, num(&a(0)?)?, Path::new(&a(1)?), &args[2..].join(" "), now)?;
            Ok(format!("ran, exit {code}"))
        }
        // sign ID N made-by [--inputs a,b] | sign ID N seen-by (owner only, after opening it)
        Command::Sign => {
            let (id, n) = (num(&a(0)?)?, num(&a(1)?)? as usize);
            let t = store.get(id)?;
            let d = Store::deliverables(&t)?.get(n).cloned().ok_or("no such deliverable")?;
            let env = |k: &str| std::env::var(k).unwrap_or_default();
            match a(2)?.as_str() {
                sign::MADE if Store::touches(actor, &t) => {
                    let (provider, model) = env("AGENT_MONITOR_MODEL").split_once(':').map(|(p, m)| (p.to_string(), m.to_string())).unwrap_or_default();
                    let r = sign::Record { session: env("AGENT_MONITOR_SESSION"), harness: env("AGENT_MONITOR_HARNESS"), provider, model, claimed_model: env("AGENT_MONITOR_CLAIMED"), context_hash: env("AGENT_MONITOR_CONTEXT"), inputs: inputs.unwrap_or_default().split(',').filter(|p| !p.is_empty()).map(|p| (p.to_string(), String::new())).collect(), ..Default::default() };
                    sign::made_by(&store.root, actor.name(), &d, r, now).map(|_| "signed made-by".into())
                }
                sign::MADE => Err(Store::deny(actor, "sign a deliverable of a task that is not its own")),
                sign::SEEN if *actor == Actor::Owner => sign::seen_by(&store.root, id, &d, now).map(|_| "signed seen-by".into()),
                sign::SEEN => Err(Store::deny(actor, "sign seen-by")),
                _ => Err(USAGE.into()),
            }
        }
        Command::Verify => {
            let (id, n) = (num(&a(0)?)?, num(&a(1)?)? as usize);
            let d = Store::deliverables(&store.get(id)?)?.get(n).cloned().ok_or("no such deliverable")?;
            let mut o = vec![format!("made-by: {:?}", sign::verify(&store.root, &d, sign::MADE)), format!("seen-by: {:?}", sign::verify(&store.root, &d, sign::SEEN))];
            for r in sign::records(&store.root).iter().filter(|r| r.hash == d.hash) {
                o.extend(r.mismatch().map(|m| format!("MISMATCH {m}")));
                o.extend(sign::stale_inputs(&store.root, r).into_iter().map(|p| format!("STALE input {p} changed")));
            }
            Ok(o.join("\n"))
        }
        // versions FILE lists the commits of a typst file; changes FILE N builds version N and, from the second on, its changes view
        Command::Versions => Ok(crate::changes::versions(&store.root, &a(0)?)?.join("\n")),
        Command::Changes => Ok(crate::changes::build(&store.root, &a(0)?, num(&a(1)?)? as usize, &crate::config::Config::load(&store.root).kinds)?.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")),
        Command::Lineage => {
            let all = sign::records(&store.root);
            Ok(sign::lineage(&all, &a(0)?).iter().map(|r| format!("{} session {} {}:{} {}", r.value, r.session, r.provider, r.model, r.time)).collect::<Vec<_>>().join("\n"))
        }
        // schedule [NOW]: every open leaf with earliest and latest times in working hours from NOW, slack and the critical mark
        Command::Schedule => {
            let at = args.first().cloned().unwrap_or_else(|| now.to_string());
            let h = |v: Option<f64>| v.map_or("?".into(), |x| format!("{x:.3}"));
            Ok(crate::schedule::plan(&store.load_all()?, &at)?.iter().map(|n| format!("{} es {} ef {} ls {} lf {} slack {}{}", n.id, h(n.es), h(n.ef), h(n.ls), h(n.lf), h(n.slack), if n.critical { " critical" } else { "" })).collect::<Vec<_>>().join("\n"))
        }
        // baseline: stamp the forecast finish once on every scheduled leaf that has none
        Command::Baseline => {
            let all = store.load_all()?;
            let mut n = 0;
            for node in crate::schedule::plan(&all, now)? {
                let Some(f) = crate::schedule::forecast_finish(&node, now) else { continue };
                if tree::find(&all, node.id).is_some_and(|t| t.get("baseline").is_none_or(|b| b.is_empty())) {
                    store.update(actor, node.id, "baseline", &f)?;
                    n += 1;
                }
            }
            Ok(format!("{n} baselines written"))
        }
        Command::Graph => {
            let (all, id) = (store.load_all()?, num(&a(0)?)?);
            graph(&all, id)
        }
        Command::Export => {
            let to = to.ok_or("export needs --to STORE: a name from `mon stores`, or a folder")?;
            crate::export::run(store, num(&a(0)?)?, &crate::export::Options { to, base, moving }, actor, now)
        }
        Command::Stores => {
            let known = crate::stores::list(&crate::stores::home(&store.root));
            let lines = known.iter().map(|s| match Store::open(&s.root).load_all() {
                Ok(tasks) => format!("{} {} {} tasks", s.name, s.root.display(), tasks.len()),
                Err(e) => format!("{} {} unreadable: {e}", s.name, s.root.display()),
            });
            Ok(lines.collect::<Vec<_>>().join("\n"))
        }
        Command::Context => {
            let depth = depth.map(|d| num(&d)).transpose()?.map_or(DEPTH, |d| d as usize);
            let (all, id) = (store.load_all()?, num(&a(0)?)?);
            // --budget TOKENS caps the bundle for a small prompt; the default is the one a launched session gets
            let tokens = budget.map(|b| num(&b)).transpose()?.map_or(BUDGET_TOKENS, |b| (b as usize).clamp(200, BUDGET_TOKENS * 4));
            let base = context(&all, id, depth, now, tokens)?;
            Ok(crate::context::with_signatures(base, &all, id, &store.root, tokens))
        }
        // ask ID ask|act|discuss TEXT: the owner's message waits in the task's inbox for the active session (no session is started)
        Command::Ask => {
            let (id, mode) = (num(&a(0)?)?, a(1)?);
            if !["ask", "act", "discuss"].contains(&mode.as_str()) {
                return Err("ask needs a mode: ask, act or discuss".into());
            }
            let text = args[2..].join(" ");
            if text.trim().is_empty() {
                return Err("ask needs a text".into());
            }
            store.get(id)?;
            // --session S picks one session; without it the message waits for whichever session works on the task
            // a picked session with a known socket gets the message at once, like a typed one; anything else waits in the inbox
            let mut why = String::new();
            if let Some(s) = &session {
                match crate::inbox::socket_of(&store.root, s) {
                    Some(sock) => {
                        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "agent-monitor".into());
                        match crate::sock::send(&sock, &crate::sock::block(&mode, id, &text, &exe)) {
                            Ok(()) => {
                                store.log(actor, id, &format!("owner asked [{mode}] (session {s}, socket): {text}"), now)?;
                                return Ok(format!("sent to session {s} through its socket"));
                            }
                            Err(e) => why = format!(" (its socket failed: {e})"),
                        }
                    }
                    None => why = " (no socket known for it)".into(),
                }
            }
            let (key, to) = match &session {
                Some(s) => (crate::inbox::session_key(s), format!("session {s}")),
                None => (id.to_string(), format!("the active session of task {id}")),
            };
            crate::inbox::send(&store.root, &key, id, &mode, &text, now)?;
            store.log(actor, id, &format!("owner asked [{mode}]: {text}"), now)?;
            Ok(format!("queued in the inbox for {to}{why}; it sees it at its next prompt or tool call"))
        }
        // inbox ID: print and clear the messages waiting for task ID
        Command::Inbox => {
            let id = num(&a(0)?)?;
            let m = crate::inbox::take(&store.root, &id.to_string())?;
            Ok(if m.is_empty() { "no messages".into() } else { crate::inbox::for_agent(&m) })
        }
        // reply ID TEXT: the agent's answer, written to the task's log where the screen shows it
        Command::Reply => {
            let id = num(&a(0)?)?;
            let text = args[1..].join(" ");
            if text.trim().is_empty() {
                return Err("reply needs a text".into());
            }
            let from = session.map(|s| format!(" (session {s})")).unwrap_or_default();
            // the answer is the agent's, so it is logged as claude even when the process has no AGENT_MONITOR_AGENT (then the actor would read "owner")
            let who = if *actor == Actor::Owner { Actor::Agent { name: "claude".into(), assigned: id } } else { actor.clone() };
            store.log(&who, id, &format!("reply{from}: {text}"), now).map(|_| "replied".into())
        }
        // work ID | work none | work: the folder this command runs in belongs to task ID, so every session started there reports on it
        Command::Work => {
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?.to_string_lossy().to_string();
            match args.first().map(String::as_str) {
                None => Ok(match crate::inbox::linked(&store.root, &cwd) {
                    Some(id) => format!("{cwd} works on task {id}"),
                    None => format!("{cwd} is linked to no task"),
                }),
                Some("none") => crate::inbox::link(&store.root, &cwd, None).map(|_| format!("{cwd} is linked to no task")),
                Some(_) => {
                    let id = num(&a(0)?)?;
                    store.get(id)?;
                    crate::inbox::link(&store.root, &cwd, Some(id)).map(|_| format!("{cwd} works on task {id}"))
                }
            }
        }
        Command::Emit => {
            let (host, task) = (host.unwrap_or_else(event::hostname), task.map(|t| num(&t)).transpose()?.or_else(|| std::env::var("AGENT_MONITOR_TASK").ok().and_then(|t| t.parse().ok())));
            let mut payload = String::new();
            let events = if hook {
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut payload).map_err(|e| e.to_string())?;
                // the task comes from the environment, from `work` in that folder, or from a task whose dir holds the folder
                let task = hook_task(store, &payload, task);
                event::from_claude_hook(&payload, now, &host, task)?
            } else {
                let payload = crate::event::Payload::parse(&a(0)?, [&a(1).unwrap_or_default(), &a(2).unwrap_or_default(), &detail.unwrap_or_default()])?;
                let e = Event::new(now, &host, &agent.ok_or("emit needs --agent")?, &session.ok_or("emit needs --session")?, task, payload);
                vec![e]
            };
            for e in &events {
                event::append(&store.root, e)?;
            }
            // the session's own hook knows its socket; keep the path (never the token) so the screen can send to it
            if let (true, Ok(sock), Some(e)) = (hook, std::env::var("CLAUDE_CODE_MESSAGING_SOCKET"), events.first()) {
                let _ = crate::inbox::set_socket(&store.root, &e.session, &sock);
            }
            // the same hook delivers the owner's waiting messages to the session's task
            if hook {
                if let Some(out) = deliver_inbox(store, &payload, &events, task) {
                    return Ok(out);
                }
            }
            Ok(format!("{} event(s) written", events.len()))
        }
        Command::Queue => {
            let (all, (ev, _)) = (store.load_all()?, event::load(&store.root));
            let items = queue::derive(&all, &store.root, &ev, now);
            if json {
                let rows: Vec<String> = items.iter().map(|i| format!("{{\"kind\":{},\"severity\":{},\"title\":{},\"evidence\":{},\"age_min\":{},\"task\":{}}}", crate::util::json_str(i.kind), i.sev, crate::util::json_str(&i.title), crate::util::json_str(&i.evidence), i.age_min, i.task.map(|t| t.to_string()).unwrap_or("null".into()))).collect();
                return Ok(format!("[{}]", rows.join(",")));
            }
            Ok(if items.is_empty() { "ALL CLEAR".into() } else { items.iter().map(|i| format!("{} {:<8} {} | {} | {}m", ["", "note", "WARN", "ACT"][i.sev as usize], i.kind, i.title, i.evidence, i.age_min)).collect::<Vec<_>>().join("\n") })
        }
        Command::Sessions => {
            let ss = queue::sessions(&event::load(&store.root).0);
            Ok(ss.iter().map(|s| format!("{} {} {} {} ctx {}", s.id, s.agent, s.state, s.task.map(|t| t.to_string()).unwrap_or("-".into()), s.ctx.map(|c| c.to_string()).unwrap_or("-".into()))).collect::<Vec<_>>().join("\n"))
        }
        Command::Spike => Ok(spike::replay(&std::fs::read_to_string(a(0)?).map_err(|e| e.to_string())?, 30)),
        Command::HookConfig => {
            let root = std::fs::canonicalize(&store.root).unwrap_or(store.root.clone());
            // the hook runs outside any devenv shell, so it names this program by its full path
            let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "agent-monitor".into());
            let cmd = format!("AGENT_MONITOR_STORE={} {exe} emit --claude-hook", root.display());
            let one = |ev: &str| format!("\"{ev}\":[{{\"hooks\":[{{\"type\":\"command\",\"command\":{}}}]}}]", crate::util::json_str(&cmd));
            let evs = ["SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "PostToolUseFailure", "Notification", "Stop", "SessionEnd"];
            Ok(format!("{{\"hooks\":{{{}}}}}", evs.iter().map(|e| one(e)).collect::<Vec<_>>().join(",")))
        }
        // summary ID GOAL DID RESULT CAVEAT SURPRISE DECIDE: the six lines the owner reads first (see deliverable::check_summary)
        Command::Summary => store.set_summary(actor, num(&a(0)?)?, args.get(1..).unwrap_or(&[]), now).map(|_| "summary saved".into()),
        Command::Describe => store.set_description(actor, num(&a(0)?)?, &args[1..].join(" ").replace("\\n", "\n"), now).map(|_| "brief saved".into()),
        Command::Undo => store.undo(),
        Command::History => store.history(num(&a(0)?)?),
        Command::Sync => store.sync(),
        Command::Check => {
            let w = store.check()?;
            Ok(if w.is_empty() { "no warnings".into() } else { w.join("\n") })
        }
    }
}
