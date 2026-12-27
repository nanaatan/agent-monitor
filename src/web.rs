//! Read-only web view for the phone. Off until `agent-monitor web` is started. It serves the same rows as the editor
//! API and a page that draws them; there is no route that writes, closes, reopens, approves or launches, and only GET is answered.
use crate::store::Store;
use crate::util::now_utc;
use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream};
use std::time::Duration;

const PAGE: &str = include_str!("web_page.html");
const MAX_HEAD: usize = 8 * 1024;

/// The path of a GET request line and its token query value; None for any other method or a head that is too long.
fn parse(head: &str) -> Result<(String, Option<String>), (u16, &'static str)> {
    let line = head.lines().next().unwrap_or("");
    let mut w = line.split(' ');
    match (w.next(), w.next(), w.next()) {
        (Some("GET"), Some(target), Some(v)) if v.starts_with("HTTP/1.") => {
            let (path, q) = target.split_once('?').unwrap_or((target, ""));
            let token = q.split('&').find_map(|kv| kv.strip_prefix("token=")).map(String::from);
            Ok((path.to_string(), token))
        }
        (Some(_), Some(_), Some(_)) => Err((405, "only GET is answered; this view is read-only")),
        _ => Err((400, "bad request")),
    }
}

/// Status, content type and body of the answer; `token` is the one the server was started with.
pub fn answer(store: &Store, token: Option<&str>, head: &str) -> (u16, &'static str, String) {
    let (path, given) = match parse(head) {
        Ok(p) => p,
        Err((c, m)) => return (c, "text/plain", m.into()),
    };
    if token.is_some() && given.as_deref() != token {
        return (401, "text/plain", "a token is needed: add ?token=... to the address".into());
    }
    match path.as_str() {
        "/" => (200, "text/html; charset=utf-8", PAGE.into()),
        "/rows" => match crate::rows::rows(store, &now_utc()) {
            Ok(r) => (200, "application/x-ndjson", format!("{r}\n")),
            Err(e) => (500, "text/plain", e),
        },
        _ => (404, "text/plain", "not found".into()),
    }
}

fn serve_one(mut s: TcpStream, store: &Store, token: Option<&str>) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < MAX_HEAD {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let (code, kind, body) = if buf.len() >= MAX_HEAD { (431, "text/plain", "request head too large".to_string()) } else { answer(store, token, &String::from_utf8_lossy(&buf)) };
    let reason = match code { 200 => "OK", 400 => "Bad Request", 401 => "Unauthorized", 404 => "Not Found", 405 => "Method Not Allowed", 431 => "Request Header Fields Too Large", _ => "Error" };
    let _ = write!(s, "HTTP/1.1 {code} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n", body.len());
    let _ = s.write_all(body.as_bytes());
    let _ = s.shutdown(Shutdown::Both);
}

/// Serve until the listener is dropped. One thread per connection; a connection that sends nothing is closed after five seconds.
pub fn serve(listener: TcpListener, store: Store, token: Option<String>) {
    let (store, token) = (std::sync::Arc::new(store), std::sync::Arc::new(token));
    for s in listener.incoming().flatten() {
        let (store, token) = (store.clone(), token.clone());
        std::thread::spawn(move || serve_one(s, &store, token.as_deref()));
    }
}

fn opt(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// `web [--port N] [--bind ADDR] [--token T]`: loopback and port 8787 by default. Any other address needs a token, since
/// how the phone reaches it (a private tunnel or a token over the network) is the owner's choice.
pub fn run(store: &Store, args: &[String]) -> Result<String, String> {
    let port: u16 = opt(args, "--port").map(|p| p.parse().map_err(|_| "--port is a number")).transpose()?.unwrap_or(8787);
    let bind: IpAddr = opt(args, "--bind").map(|b| b.parse().map_err(|_| "--bind is an address")).transpose()?.unwrap_or_else(|| [127, 0, 0, 1].into());
    let token = opt(args, "--token").filter(|t| !t.is_empty());
    if !bind.is_loopback() && token.is_none() {
        return Err("a bind address other than loopback needs --token".into());
    }
    let listener = TcpListener::bind((bind, port)).map_err(|e| format!("cannot listen on {bind}:{port}: {e}"))?;
    eprintln!("agent-monitor web view (read-only) on http://{bind}:{port}/{}", if token.is_some() { "?token=..." } else { "" });
    serve(listener, Store::open(store.root.clone()), token);
    Ok(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Actor;

    fn get(addr: std::net::SocketAddr, req: &str) -> (u16, String) {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let code = out.split(' ').nth(1).unwrap().parse().unwrap();
        (code, out.split_once("\r\n\r\n").map(|x| x.1.to_string()).unwrap_or_default())
    }

    #[test]
    fn web_view_rows_match_editor_rows_and_refuse_done_reopen_and_launch() {
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.devenv/state/tmp/web_view"));
        let _ = std::fs::remove_dir_all(root);
        std::fs::create_dir_all(root).unwrap();
        crate::git::run_git(root, &["init", "-q", "-b", "main"]).unwrap();
        let s = Store::open(root);
        let id = s.add(&Actor::Owner, crate::store::NewTask { title: "phone <b>task</b>", parent: None, who: crate::task::Who::Ai, ..Default::default() }, "2026-12-24 10:00").unwrap();
        std::fs::write(root.join("p.md"), "x").unwrap();
        s.add_explained(&Actor::Owner, id, crate::deliverable::Kind::Document, "p.md", "2026-12-24 10:00").unwrap();
        s.set_status(&Actor::Owner, id, crate::status::Status::Review, "", "2026-12-24 10:01").unwrap();
        let (l, l2) = (TcpListener::bind("127.0.0.1:0").unwrap(), TcpListener::bind("127.0.0.1:0").unwrap());
        let (a, a2) = (l.local_addr().unwrap(), l2.local_addr().unwrap());
        std::thread::spawn({ let r = root.to_path_buf(); move || serve(l, Store::open(r), None) });
        std::thread::spawn({ let r = root.to_path_buf(); move || serve(l2, Store::open(r), Some("s3cret".into())) });

        // the rows are the editor rows
        let (code, body) = get(a, "GET /rows HTTP/1.1\r\nHost: x\r\n\r\n");
        let own = crate::rows::rows(&s, &now_utc()).unwrap();
        assert_eq!((code, body.trim_end().lines().next()), (200, own.lines().next()), "same first row, same seq");
        assert!(body.contains("\"t\":\"task\"") && body.contains("\"t\":\"queue\"") && body.contains("VERIFY"));
        // the page draws text with textContent only, so a title with markup cannot run
        let (code, page) = get(a, "GET / HTTP/1.1\r\n\r\n");
        assert!(code == 200 && page.contains("viewport") && page.contains("textContent") && !page.contains("innerHTML"));
        // nothing writes, closes, reopens, approves or launches
        let before = crate::rows::seq(&s);
        for req in ["POST /rows HTTP/1.1", "PUT /do HTTP/1.1", "DELETE /rows HTTP/1.1", "POST /status HTTP/1.1"] {
            assert_eq!(get(a, &format!("{req}\r\n\r\n")).0, 405, "{req}");
        }
        for path in ["/do", "/done", "/reopen", "/approve", "/launch", "/status", "/rows/1/done", "/../../etc/passwd"] {
            assert_eq!(get(a, &format!("GET {path} HTTP/1.1\r\n\r\n")).0, 404, "{path}");
        }
        assert_eq!(s.get(id).unwrap().status(), Ok(crate::status::Status::Review), "no request changed a task");
        assert_eq!(crate::rows::seq(&s), before, "no request made a commit");
        // a token is checked when one is set
        assert_eq!(get(a2, "GET /rows HTTP/1.1\r\n\r\n").0, 401);
        assert_eq!(get(a2, "GET /rows?token=wrong HTTP/1.1\r\n\r\n").0, 401);
        assert_eq!(get(a2, "GET /rows?token=s3cret HTTP/1.1\r\n\r\n").0, 200);
        // an oversized head is refused and a bad line is a bad request
        assert_eq!(get(a, &format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(20_000))).0, 431);
        assert_eq!(get(a, "nonsense\r\n\r\n").0, 400);
    }

    #[test]
    fn a_public_address_needs_a_token() {
        let s = Store::open(".");
        let a = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(run(&s, &a(&["--bind", "0.0.0.0"])).unwrap_err().contains("--token"));
        assert!(run(&s, &a(&["--port", "x"])).unwrap_err().contains("number"));
    }
}
