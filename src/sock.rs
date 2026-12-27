//! Post a message to a Claude Code session through the Unix socket the session itself exports in
//! CLAUDE_CODE_MESSAGING_SOCKET (cross-session messaging, Claude Code 2.1.224 and later). The socket path is learned from the
//! session's own hook. The token is never read, stored or sent: on Linux the auth line is optional and the owner's user owns the socket.
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// The text the session receives: the mode and its rule, the task id, the owner's words, and where to get the context.
pub fn block(mode: &str, task: u32, text: &str, exe: &str) -> String {
    let rule = match mode {
        "act" => "you may change this task's own work as asked",
        "discuss" => "propose child tasks only, change nothing else",
        _ => "answer only, change no file",
    };
    format!("[agentmon {mode}: {rule}] task {task}: {text}\ncontext if you need it: {exe} context {task}\nanswer with: {exe} reply {task} \"your answer\" --session <your session id>")
}

/// One line of JSON for the socket, the user message form Claude Code prints in its own startup log:
/// {"type":"user","message":{"role":"user","content":"hello"}}. The auth line before it is optional on Linux.
pub fn frame(text: &str) -> String {
    format!("{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":{}}}}}\n", crate::util::json_str(text))
}

/// Connect and write the frame. An error means the session was not reached and the caller must use the inbox.
pub fn send(socket: &str, text: &str) -> Result<(), String> {
    let mut s = UnixStream::connect(socket).map_err(|e| format!("cannot connect: {e}"))?;
    s.set_write_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
    s.write_all(frame(text).as_bytes()).map_err(|e| format!("cannot write: {e}"))?;
    s.flush().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixListener;

    #[test]
    fn the_block_names_mode_task_and_context_and_the_frame_is_one_json_line() {
        let b = block("act", 15, "fix \"it\"\nnow", "/bin/am");
        assert!(b.starts_with("[agentmon act: you may change") && b.contains("task 15: fix \"it\"\nnow") && b.contains("/bin/am context 15"), "{b}");
        let f = frame(&b);
        assert!(f.starts_with("{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"[agentmon act") && f.ends_with("\"}}\n") && f.matches('\n').count() == 1, "newlines inside the text are escaped: {f}");
    }

    #[test]
    fn send_writes_the_frame_to_a_listening_socket_and_fails_when_nobody_listens() {
        // a socket path must stay under 108 bytes, so it cannot live under a deep checkout path
        let dir = std::env::temp_dir().join(format!("agent-monitor-sock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.sock").to_string_lossy().to_string();
        let l = UnixListener::bind(&path).unwrap();
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut got = String::new();
            c.read_to_string(&mut got).unwrap();
            got
        });
        send(&path, "hello").unwrap();
        assert_eq!(t.join().unwrap(), frame("hello"));
        // no check on a closed listener: a git child forked by another test can still hold its descriptor for a moment
        let plain = dir.join("plain");
        std::fs::write(&plain, "x").unwrap();
        assert!(send(&plain.to_string_lossy(), "x").is_err(), "a file that is not a socket");
        assert!(send("/nonexistent/x.sock", "x").unwrap_err().contains("cannot connect"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
