//! Opt-in localhost-only HTTP/1.1 JSON control bridge for live AI agent & scripting workflows.
//!
//! Security & real-time guarantees:
//! - Disabled by default (`AppConfig::agent_bridge_enabled = false`).
//! - Binds strictly to `127.0.0.1:<port>` (never `0.0.0.0` / LAN).
//! - Requires a Bearer token (`Authorization: Bearer <token>` or `X-Agent-Token: <token>`).
//! - Zero audio-thread work: requests queue on an `mpsc` channel drained on the UI frame tick,
//!   so every edit runs through normal `TaktApp` logic with full Undo/Redo and live redraw.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_LINE_BYTES: u64 = 16 * 1024;
const MAX_HEADERS: usize = 100;
const MAX_CLIENTS: usize = 32;
const IO_TIMEOUT: Duration = Duration::from_secs(5);

pub struct AgentRequest {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub body: Value,
    pub reply: mpsc::Sender<(u16, Value)>,
}

pub struct AgentBridgeHandle {
    pub port: u16,
    pub token: String,
    pub rx: mpsc::Receiver<AgentRequest>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl AgentBridgeHandle {
    /// Start a loopback-only HTTP/1.1 JSON server on `127.0.0.1:<port>`.
    pub fn start(port: u16, token: String) -> Result<Self, String> {
        if token.trim().is_empty() {
            return Err("Agent bridge token must not be empty".into());
        }
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("Failed to bind 127.0.0.1:{port}: {e}"))?;
        let bound_port = listener
            .local_addr()
            .map_err(|e| format!("Failed to read bound port: {e}"))?
            .port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let token_bg = token.clone();
        let (tx, rx) = mpsc::channel::<AgentRequest>();

        let join = std::thread::Builder::new()
            .name("anti-logic-agent".into())
            .spawn(move || {
                let active = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                for incoming in listener.incoming() {
                    if stop_bg.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = incoming else {
                        continue;
                    };
                    if stop_bg.load(Ordering::Acquire) {
                        break;
                    }
                    let tx_c = tx.clone();
                    let tok_c = token_bg.clone();
                    if active.load(Ordering::Acquire) >= MAX_CLIENTS {
                        continue; // drops the connection
                    }
                    active.fetch_add(1, Ordering::AcqRel);
                    let active_c = active.clone();
                    std::thread::spawn(move || {
                        handle_client(stream, &tok_c, &tx_c);
                        active_c.fetch_sub(1, Ordering::AcqRel);
                    });
                }
            })
            .map_err(|e| format!("Failed to spawn agent bridge thread: {e}"))?;

        Ok(Self {
            port: bound_port,
            token,
            rx,
            stop,
            join: Some(join),
        })
    }
}

impl Drop for AgentBridgeHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Unblock listener.incoming() cleanly on loopback.
        let _ = TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], self.port)),
            Duration::from_millis(120),
        );
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn ct_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn parse_query(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(k.to_string(), percent_decode(v));
    }
    map
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn write_json(stream: &mut TcpStream, status: u16, payload: &Value) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        423 => "Locked",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{\"error\":\"serialize\"}".to_vec());
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
    let _ = stream.flush();
}

fn handle_client(mut stream: TcpStream, expected_token: &str, tx: &mpsc::Sender<AgentRequest>) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let mut reader = match stream.try_clone() {
        Ok(c) => BufReader::new(c),
        Err(_) => return,
    };

    let mut request_line = String::new();
    if reader.by_ref().take(MAX_LINE_BYTES).read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = request_line.trim().split_whitespace().collect();
    if parts.len() < 2 {
        write_json(&mut stream, 400, &json!({ "error": "Malformed HTTP request line" }));
        return;
    }
    let method = parts[0].to_ascii_uppercase();
    let target = parts[1];
    let (path, query_raw) = target.split_once('?').unwrap_or((target, ""));
    let query = parse_query(query_raw);

    let mut content_len = 0usize;
    let mut provided_token: Option<String> = None;
    for header_no in 0.. {
        let mut line = String::new();
        let n = reader.by_ref().take(MAX_LINE_BYTES).read_line(&mut line).unwrap_or(0);
        if header_no > MAX_HEADERS || n as u64 == MAX_LINE_BYTES {
            write_json(&mut stream, 400, &json!({ "error": "Request headers too large" }));
            return;
        }
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let vt = v.trim();
            if kl == "content-length" {
                content_len = vt.parse::<usize>().unwrap_or(0);
            } else if kl == "authorization" {
                if let Some(rest) = vt.strip_prefix("Bearer ").or_else(|| vt.strip_prefix("bearer ")) {
                    provided_token = Some(rest.trim().to_string());
                }
            } else if kl == "x-agent-token" {
                provided_token = Some(vt.to_string());
            }
        }
    }

    if content_len > MAX_BODY_BYTES {
        write_json(&mut stream, 413, &json!({ "error": "Request body exceeds 2 MiB limit" }));
        return;
    }

    let ok_auth = provided_token
        .as_deref()
        .is_some_and(|tok| ct_eq(tok, expected_token));
    if !ok_auth {
        write_json(&mut stream, 401, &json!({ "error": "Missing or invalid bearer token" }));
        return;
    }

    let body = if content_len > 0 {
        let mut buf = vec![0u8; content_len];
        if reader.read_exact(&mut buf).is_err() {
            write_json(&mut stream, 400, &json!({ "error": "Truncated HTTP request body" }));
            return;
        }
        match serde_json::from_slice::<Value>(&buf) {
            Ok(v) => v,
            Err(e) => {
                write_json(&mut stream, 400, &json!({ "error": format!("Invalid JSON: {e}") }));
                return;
            }
        }
    } else {
        Value::Null
    };

    let (rtx, rrx) = mpsc::channel();
    let req = AgentRequest {
        method,
        path: path.to_string(),
        query,
        body,
        reply: rtx,
    };
    if tx.send(req).is_err() {
        write_json(&mut stream, 503, &json!({ "error": "UI event loop shutting down" }));
        return;
    }
    // An export answers when it is finished; everything else answers within a frame.
    let wait = if path == "/v1/bounce" { 3600 } else { 60 };
    match rrx.recv_timeout(Duration::from_secs(wait)) {
        Ok((status, payload)) => write_json(&mut stream, status, &payload),
        Err(_) => write_json(&mut stream, 503, &json!({ "error": "Timed out waiting for UI thread" })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send_http(port: u16, req: &str) -> (u16, Value) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        let status = resp
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let body = resp.split_once("\r\n\r\n").unwrap().1;
        (status, serde_json::from_str(body).unwrap())
    }

    #[test]
    fn bridge_enforces_token_and_rejects_bad_json() {
        let h = AgentBridgeHandle::start(0, "secret-token-123".into()).unwrap();
        let port = h.port;

        let (st_no_auth, _) = send_http(port, "GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(st_no_auth, 401);

        let (st_bad_auth, _) = send_http(
            port,
            "GET /v1/health HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer wrong\r\n\r\n",
        );
        assert_eq!(st_bad_auth, 401);

        let (st_bad_json, _) = send_http(
            port,
            "POST /v1/transport HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret-token-123\r\nContent-Length: 4\r\n\r\n{bad",
        );
        assert_eq!(st_bad_json, 400);

        let responder = std::thread::spawn(move || {
            let req = h.rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(req.path, "/v1/health");
            req.reply.send((200, json!({ "ok": true }))).unwrap();
            drop(h);
        });
        let (st_ok, body) = send_http(
            port,
            "GET /v1/health HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer secret-token-123\r\n\r\n",
        );
        assert_eq!(st_ok, 200);
        assert_eq!(body["ok"], true);
        responder.join().unwrap();
    }
}
