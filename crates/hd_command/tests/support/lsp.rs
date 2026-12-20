//! LSP session cases (`spec/conformance/README.md`, "LSP Session Cases"):
//! a file of client messages framed into standard input, and the server's
//! framed output read back as one JSON line per message. Written apart
//! from `hd_lsp`, so the runner judges the framing instead of sharing it.
//! As a client does, the runner sends a request's successors only after
//! its response.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// One step's messages and the root URI they name.
#[derive(Clone)]
pub struct Session {
    /// Each message framed, with the id of its response when it is a
    /// request, or `Null` for a body that is not a message, which is
    /// answered too.
    messages: Vec<(Vec<u8>, Option<serde_json::Value>)>,
    root: String,
}

/// The server's standard output as it arrives, and whether it ended.
#[derive(Default)]
pub struct Output {
    state: Mutex<(Vec<u8>, bool)>,
    grew: Condvar,
}

impl Output {
    /// Adds bytes the server wrote, or notes the end with none.
    pub fn push(&self, bytes: &[u8]) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if bytes.is_empty() {
            state.1 = true;
        }
        state.0.extend_from_slice(bytes);
        self.grew.notify_all();
    }

    /// Everything the server wrote.
    pub fn take(&self) -> Vec<u8> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0,
        )
    }

    /// Waits until a response with `id` arrived or the output ended, at
    /// most `limit`.
    fn wait_for(&self, id: &serde_json::Value, limit: Duration) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let deadline = std::time::Instant::now() + limit;
        while !state.1 && !bodies(&state.0).iter().any(|b| answers(b, id)) {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return;
            }
            state = self
                .grew
                .wait_timeout(state, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }
}

/// Whether `body` is a response with `id`.
fn answers(body: &str, id: &serde_json::Value) -> bool {
    serde_json::from_str::<serde_json::Value>(body)
        .is_ok_and(|m| m.get("method").is_none() && m.get("id") == Some(id))
}

/// The whole framed bodies at the start of `out`.
fn bodies(mut out: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    while let Some(end) = out.windows(4).position(|w| w == b"\r\n\r\n") {
        let header = String::from_utf8_lossy(&out[..end]);
        let Some(length) = header.split("\r\n").find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        }) else {
            break;
        };
        let Some(body) = out.get(end + 4..end + 4 + length) else {
            break;
        };
        found.push(String::from_utf8_lossy(body).into_owned());
        out = &out[end + 4 + length..];
    }
    found
}

/// The `file` URI of a canonical directory, as the README spells it.
/// On Windows the path has no `\\?\` prefix: an editor never sends one,
/// and the server's own paths go through the same `canonicalize`.
fn root_uri(dir: &Path) -> Result<String, String> {
    let real = hd_base::path::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = real.to_string_lossy().replace('\\', "/");
    let mut uri = String::from("file://");
    if !path.starts_with('/') {
        uri.push('/');
    }
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            uri.push(char::from(b));
        } else if b == b':' && uri.len() == "file:///".len() + 1 {
            uri.push(':');
        } else {
            let _ = write!(uri, "%{b:02X}");
        }
    }
    Ok(uri)
}

/// Reads `path`'s messages, one per line, for a session in `dir`.
pub fn session(dir: &Path, path: &str) -> Result<Session, String> {
    let text = std::fs::read_to_string(dir.join(path)).map_err(|e| format!("{path}: {e}"))?;
    let root = root_uri(dir)?;
    let mut messages = Vec::new();
    for line in text.lines().map(str::trim_end).filter(|l| !l.is_empty()) {
        let body = line.replace("${ROOT}", &root);
        let waits = match serde_json::from_str::<serde_json::Value>(&body) {
            Ok(m) if m.get("method").is_some() => m.get("id").cloned(),
            Ok(_) => None,
            // A body that is not JSON is answered with id `null`.
            Err(_) => Some(serde_json::Value::Null),
        };
        let mut framed = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        framed.extend(body.into_bytes());
        messages.push((framed, waits));
    }
    Ok(Session { messages, root })
}

impl Session {
    /// Writes the messages to `stdin` in order, after each request
    /// waiting for its response in `out`, at most `limit` each; then
    /// closes `stdin`.
    pub fn feed(&self, mut stdin: std::process::ChildStdin, out: &Output, limit: Duration) {
        for (framed, waits) in &self.messages {
            if stdin
                .write_all(framed)
                .and_then(|()| stdin.flush())
                .is_err()
            {
                return;
            }
            if let Some(id) = waits {
                out.wait_for(id, limit);
            }
        }
    }

    /// The server's messages as JSON lines, the root URI written
    /// `${ROOT}`.
    pub fn unframe(&self, mut out: &[u8]) -> Result<Vec<u8>, String> {
        let mut lines = String::new();
        while !out.is_empty() {
            let end = out
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .ok_or("output ends inside a header")?;
            let header = String::from_utf8_lossy(&out[..end]);
            let length = header
                .split("\r\n")
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.trim()
                        .eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())?
                })
                .ok_or_else(|| format!("a header has no Content-Length: {header:?}"))?;
            let body = out
                .get(end + 4..end + 4 + length)
                .ok_or("output ends inside a body")?;
            let body =
                std::str::from_utf8(body).map_err(|e| format!("a body is not UTF-8: {e}"))?;
            lines.push_str(&body.replace(&self.root, "${ROOT}"));
            lines.push('\n');
            out = &out[end + 4 + length..];
        }
        Ok(lines.into_bytes())
    }
}
