//! The local API (docs/API.md): the same answers as the C++ firmware's.

use alloc::{collections::VecDeque, format, string::String, vec, vec::Vec};
use core::{cell::RefCell, sync::atomic::Ordering::Relaxed};

use crate::{
    claim, setup,
    shared::{self, count, net, now_ms, shared},
};
use critical_section::Mutex;
use door_logic::{
    board::Command,
    setup::{ADDRESS, chosen, joining},
    status::About,
};
use embassy_net::{
    Ipv4Address, Stack,
    tcp::{State, TcpSocket},
};
use embassy_time::{Duration, Instant, Timer, with_timeout};

const HEAD_MAX: usize = 2048;
/// The longest body it takes, as in the C++ firmware.
const BODY_MAX: usize = 399;

const JSON: &str = "application/json";
const HOME: &str = include_str!("home.html");

pub const VERSION: &str = match option_env!("WAYZN_VERSION") {
    Some(v) => v,
    None => "",
};

struct Response {
    code: u16,
    kind: &'static str,
    body: String,
    preflight: bool,
    /// Look there instead.
    location: Option<String>,
}

impl Response {
    fn json(code: u16, body: impl Into<String>) -> Self {
        Self { code, kind: JSON, body: body.into(), preflight: false, location: None }
    }

    fn page(body: impl Into<String>) -> Self {
        Self { kind: "text/html", ..Self::json(200, body) }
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

/// The setup page's forms: on the setup network, or a new network with the door's key.
fn set_up(asker: usize, request: &Request<'_>, body: &str) -> Response {
    let there = asker >= shared::HOME_ASKERS;
    let text = |code, text: &str| Response { kind: "text/plain", ..Response::json(code, text) };
    let look = request.path == "/setup/scan";
    if !there && (look || !claim::right(request.key)) {
        return text(403, "only on the setup network");
    }
    setup::used();
    if look {
        setup::ASK.signal(setup::Ask::Look);
        return Response::page(setup::looking());
    }
    let Some((name, password)) = chosen(body) else { return text(400, "network name or password not valid") };
    // Storing it stops everything for a moment.
    if shared(|s| s.panel.is_some_and(|p| p.moving.is_some())) {
        return text(409, "the door is moving: try again");
    }
    let page = Response::page(joining(&name));
    setup::ASK.signal(setup::Ask::Join(name, password));
    page
}

async fn respond(asker: usize, request: &Request<'_>, body: &str) -> Response {
    match (request.method, request.path) {
        ("OPTIONS", _) => {
            return Response { code: 204, preflight: true, ..Response::page("") };
        }
        ("GET", "/") if asker >= shared::HOME_ASKERS => {
            setup::used();
            return Response::page(setup::home());
        }
        ("GET", "/") => return Response::page(HOME),
        ("POST", "/setup/scan" | "/setup/wifi") => return set_up(asker, request, body),
        (_, path) if asker >= shared::HOME_ASKERS && !path.starts_with("/api/") => {
            // Every address leads to the setup page: that is how phones find it.
            let location = Some(format!("http://{}/", Ipv4Address::from(ADDRESS)));
            return Response { code: 302, location, ..Response::page("") };
        }
        ("POST", "/api/claim") => {
            return match claim::claim() {
                Ok(key) => Response::json(200, format!("{{\"ok\":true,\"token\":\"{key}\"}}")),
                Err(why) => Response::refused(403, why),
            };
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
            } else if claim::right(request.key) {
                return Response::refused(400, "body must be {\"on\":true|false}");
            } else {
                None
            }
        }
        _ => return Response::refused(404, "not found"),
    };
    if !claim::right(request.key) {
        return Response::refused(401, if net::CLAIMED.load(Relaxed) { "unauthorized" } else { "not claimed" });
    }
    let Some(command) = command else {
        if request.path == "/api/matter" {
            return match shared(|s| s.matter.clone()) {
                None => Response::refused(503, "the Thread radio hasn't given its pairing code yet"),
                Some(m) => Response::json(
                    200,
                    format!(
                        "{{\"ok\":true,\"qr\":\"{}\",\"manual\":\"{}\",\"window_open\":{},\"fabrics\":{}}}",
                        escaped(&m.qr),
                        escaped(&m.manual),
                        m.open,
                        m.fabrics
                    ),
                ),
            };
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
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        _ => "Service Unavailable",
    };
    let mut head = format!("HTTP/1.1 {} {reason}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n", r.code);
    if let Some(to) = &r.location {
        head += &format!("Location: {to}\r\n");
    }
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
async fn exchange(asker: usize, socket: &mut TcpSocket<'_>) -> Option<()> {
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
        if claim::right(request.key) { hint } else { respond(asker, &request, "").await }
    } else {
        while got.len() < end + 4 + length {
            match socket.read(&mut part).await.ok()? {
                0 => return None,
                n => got.extend_from_slice(&part[..n]),
            }
        }
        let body = String::from_utf8_lossy(&got[end + 4..end + 4 + length]).into_owned();
        respond(asker, &request, &body).await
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

/// The last connections: the other side's port, how it went, and the socket's state then.
static LAST: Mutex<RefCell<VecDeque<String>>> = Mutex::new(RefCell::new(VecDeque::new()));

pub fn last() -> String {
    let lines: Vec<String> = critical_section::with(|cs| LAST.borrow_ref(cs).iter().cloned().collect());
    lines.join("\n") + "\n"
}

fn remember(line: String) {
    critical_section::with(|cs| {
        let mut last = LAST.borrow_ref_mut(cs);
        if last.len() >= 24 {
            last.pop_front();
        }
        last.push_back(line);
    });
}

/// One connection at a time, each in a task of its own.
#[embassy_executor::task(pool_size = shared::WEB_ASKERS)]
pub async fn web(stack: Stack<'static>, asker: usize) {
    if asker >= shared::HOME_ASKERS {
        setup::wait_on().await;
    }
    let (mut rx, mut tx) = (vec![0; 1460], vec![0; 2 * 1460]);
    loop {
        let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
        socket.set_timeout(Some(Duration::from_secs(5)));
        if socket.accept(80).await.is_err() {
            continue;
        }
        let (port, before) = (socket.remote_endpoint().map(|e| e.port), socket.state());
        let start = Instant::now();
        let ok = with_timeout(Duration::from_secs(10), exchange(asker, &mut socket)).await;
        let (ms, after) = (start.elapsed().as_millis(), socket.state());
        let counter = if matches!(ok, Ok(Some(()))) { &count::REQUESTS } else { &count::BROKEN };
        counter.fetch_add(1, Relaxed);
        close(&mut socket).await;
        let end = socket.state();
        remember(format!("{asker} port {port:?} {before:?}, {ms} ms {ok:?} {after:?}, {end:?}"));
    }
}
