//! The local API (docs/API.md): the same answers as the C++ firmware's.

use alloc::{format, string::String, vec, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

use door_logic::{board::Command, status::About};
use embassy_net::{
    Stack,
    tcp::{State, TcpSocket},
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use sha2::{Digest, Sha256};

use crate::shared::{self, count, now_ms, shared};

const HEAD_MAX: usize = 2048;
/// The longest body it takes, as in the C++ firmware.
const BODY_MAX: usize = 399;

const JSON: &str = "application/json";
const HOME: &str = include_str!("home.html");
const CLAIMED: &str = "claimed: hold the door's button 5 s to claim it again";

pub const VERSION: &str = match option_env!("WAYZN_VERSION") {
    Some(v) => v,
    None => "",
};

/// Only the key's hash is stored. `None` = the door isn't claimed.
pub type KeyHash = Option<[u8; 32]>;

struct Response {
    code: u16,
    kind: &'static str,
    body: String,
    preflight: bool,
}

impl Response {
    fn json(code: u16, body: impl Into<String>) -> Self {
        Self { code, kind: JSON, body: body.into(), preflight: false }
    }

    fn refused(code: u16, reason: &str) -> Self {
        Self::json(code, format!("{{\"ok\":false,\"reason\":\"{}\"}}", escaped(reason)))
    }
}

fn escaped(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if matches!(c, '"' | '\\') {
            o.push('\\');
        }
        if c >= ' ' {
            o.push(c);
        }
    }
    o
}

struct Request<'a> {
    method: &'a str,
    path: &'a str,
    key: Option<&'a str>,
}

/// The first line and the headers, and how long the body is.
fn parse(head: &str) -> Option<(Request<'_>, usize)> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?, first.next()?);
    let mut request = Request { method, path: target.split('?').next()?, key: None };
    let mut length = 0;
    for (name, value) in lines.filter_map(|l| l.split_once(':')) {
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            length = value.parse().ok()?;
        } else if name.eq_ignore_ascii_case("authorization") {
            request.key = value.strip_prefix("Bearer ");
        }
    }
    Some((request, length))
}

/// The same time for every wrong key.
fn right(key: Option<&str>, hash: &KeyHash) -> bool {
    let (Some(key), Some(hash)) = (key, hash) else { return false };
    let given = Sha256::digest(key.as_bytes());
    !key.is_empty() && given.iter().zip(hash).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

async fn respond(asker: usize, request: &Request<'_>, body: &str, hash: &KeyHash) -> Response {
    match (request.method, request.path) {
        ("OPTIONS", _) => {
            return Response { code: 204, kind: "text/html", body: String::new(), preflight: true };
        }
        ("GET", "/") => return Response { code: 200, kind: "text/html", body: HOME.into(), preflight: false },
        ("POST", "/api/claim") => {
            // An unclaimed door is claimed with the C++ firmware for now: nothing is stored here yet.
            let why = if hash.is_some() { CLAIMED } else { "this firmware can't be claimed yet" };
            return Response::refused(403, why);
        }
        _ => {}
    }
    let command = match (request.method, request.path) {
        ("GET", "/api/status" | "/api/matter") => None,
        ("POST", "/api/open") => Some(Command::Open),
        ("POST", "/api/close") => Some(Command::Close),
        ("POST", "/api/stop") => Some(Command::Stop),
        ("POST", "/api/clear_fault") => Some(Command::ClearFault),
        ("POST", "/api/calibrate") => Some(Command::Calibrate),
        ("POST", "/api/relearn") => Some(Command::Relearn),
        ("POST", "/api/matter/open") => Some(Command::MatterOpen),
        ("POST", "/api/settings") => Some(Command::Settings(body.into())),
        ("POST", "/api/auto") => {
            let packed: String = body.chars().filter(|c| *c != ' ').collect();
            if packed.contains("\"on\":true") {
                Some(Command::Auto(true))
            } else if packed.contains("\"on\":false") {
                Some(Command::Auto(false))
            } else if right(request.key, hash) {
                return Response::refused(400, "body must be {\"on\":true|false}");
            } else {
                None
            }
        }
        _ => return Response::refused(404, "not found"),
    };
    if !right(request.key, hash) {
        return Response::refused(401, if hash.is_some() { "unauthorized" } else { "not claimed" });
    }
    let Some(command) = command else {
        if request.path == "/api/matter" {
            return Response::refused(503, "the Thread radio hasn't given its pairing code yet");
        }
        let uptime_s = Instant::now().as_secs() as u32;
        let about = About { version: VERSION, built: env!("BUILT"), uptime_s };
        return match shared(|s| s.status.clone()) {
            Some(status) => Response::json(200, status.json(about, now_ms())),
            None => Response::refused(503, "starting"),
        };
    };
    let failed = if matches!(command, Command::Settings(_)) { 400 } else { 409 };
    match shared::ask(asker, command).await {
        Some(reply) if reply.ok && reply.reason.is_empty() => Response::json(200, "{\"ok\":true}"),
        Some(reply) if reply.ok => {
            Response::json(200, format!("{{\"ok\":true,\"reason\":\"{}\"}}", escaped(&reply.reason)))
        }
        Some(reply) => Response::refused(failed, &reply.reason),
        None => Response::refused(503, "busy"),
    }
}

async fn send(socket: &mut TcpSocket<'_>, r: &Response) -> Option<()> {
    let reason = match r.code {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        _ => "Service Unavailable",
    };
    let mut head = format!("HTTP/1.1 {} {reason}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n", r.code);
    if r.preflight {
        head += "Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
                 Access-Control-Allow-Headers: Authorization, Content-Type\r\n\
                 Access-Control-Allow-Private-Network: true\r\nAccess-Control-Max-Age: 600\r\n";
    } else {
        head += &format!("Content-Type: {}\r\nContent-Length: {}\r\n", r.kind, r.body.len());
    }
    head += "\r\n";
    head += &r.body;
    let mut rest = head.as_bytes();
    while !rest.is_empty() {
        rest = &rest[socket.write(rest).await.ok()?..];
    }
    socket.flush().await.ok()
}

/// One request and its answer. `None` = the connection broke, or it wasn't HTTP.
async fn exchange(asker: usize, socket: &mut TcpSocket<'_>, hash: &KeyHash) -> Option<()> {
    let mut got: Vec<u8> = Vec::with_capacity(512);
    let mut part = [0; 512];
    let end = loop {
        match socket.read(&mut part).await.ok()? {
            0 if got.is_empty() => return Some(()), // opened and closed again
            0 => return None,
            n => got.extend_from_slice(&part[..n]),
        }
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        if got.len() > HEAD_MAX {
            return None;
        }
    };
    let head = String::from_utf8(got[..end].into()).ok()?;
    let (request, length) = parse(&head)?;
    let response = if length > BODY_MAX {
        // Read and drop it, so the answer gets through.
        let mut left = length.saturating_sub(got.len() - end - 4).min(8192);
        while left > 0 {
            left = left.saturating_sub(socket.read(&mut part).await.ok().filter(|n| *n > 0)?);
        }
        let hint = Response::refused(413, "body too long");
        if right(request.key, hash) { hint } else { respond(asker, &request, "", hash).await }
    } else {
        while got.len() < end + 4 + length {
            match socket.read(&mut part).await.ok()? {
                0 => return None,
                n => got.extend_from_slice(&part[..n]),
            }
        }
        let body = String::from_utf8_lossy(&got[end + 4..end + 4 + length]).into_owned();
        respond(asker, &request, &body, hash).await
    };
    send(socket, &response).await
}

/// Says goodbye, and gives the other side a moment to hear it. About every other time its answer to that doesn't come
/// for much longer; the whole response has been confirmed by then, so the next connection doesn't wait for it. Not with
/// `flush`: nothing wakes that up when the answer comes.
async fn close(socket: &mut TcpSocket<'_>) {
    socket.close();
    for _ in 0..10 {
        if !matches!(socket.state(), State::FinWait1 | State::Closing | State::LastAck) {
            break;
        }
        Timer::after_millis(3).await;
    }
}

/// One connection at a time, each in a task of its own.
#[embassy_executor::task(pool_size = shared::ASKERS)]
pub async fn web(stack: Stack<'static>, asker: usize, hash: KeyHash) {
    let (mut rx, mut tx) = (vec![0; 1460], vec![0; 2 * 1460]);
    loop {
        let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
        socket.set_timeout(Some(Duration::from_secs(5)));
        if socket.accept(80).await.is_err() {
            continue;
        }
        let ok = with_timeout(Duration::from_secs(10), exchange(asker, &mut socket, &hash)).await;
        let counter = if ok.ok().flatten().is_some() { &count::REQUESTS } else { &count::BROKEN };
        counter.fetch_add(1, Relaxed);
        close(&mut socket).await;
    }
}
