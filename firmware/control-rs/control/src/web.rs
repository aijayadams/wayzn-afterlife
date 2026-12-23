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
    http::{Request, Wanted, escaped, parse, refusal, wanted},
    key,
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
/// The setup page's encryption (`setup-page`).
const NOISE: &[u8] = include_bytes!(env!("NOISE_WASM"));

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
    /// This instead of `body`.
    file: Option<&'static [u8]>,
}

impl Response {
    fn json(code: u16, body: impl Into<String>) -> Self {
        Self { code, kind: JSON, body: body.into(), preflight: false, location: None, file: None }
    }

    fn page(body: impl Into<String>) -> Self {
        Self { kind: "text/html", ..Self::json(200, body) }
    }

    fn refused(code: u16, reason: &str) -> Self {
        Self::json(code, refusal(reason))
    }
}

/// Or, to try the setup page without leaving the home network, a trial that takes that for it.
fn on_the_setup_network(asker: usize) -> bool {
    asker >= shared::HOME_ASKERS || (crate::TRIAL_S.is_some() && option_env!("SETUP_AT_HOME").is_some())
}

fn text(code: u16, text: &str) -> Response {
    Response { kind: "text/plain", ..Response::json(code, text) }
}

/// Storing a network stops everything for a moment.
fn moving() -> bool {
    shared(|s| s.panel.is_some_and(|p| p.moving.is_some()))
}

/// What the setup page asks for, on the setup network only.
fn from_the_page(request: &Request<'_>, body: &str) -> Response {
    setup::used();
    match request.path {
        "/setup/scan" => {
            setup::ASK.signal(setup::Ask::Look);
            Response::page(setup::looking())
        }
        "/setup/hello" => match setup::hello(body) {
            Some(answer) => text(200, &answer),
            None => text(400, "The encryption failed. Reload the page and try again."),
        },
        "/setup/join" => {
            let Some((mut talk, network)) = setup::opened(body) else {
                return text(400, "The encryption failed. Reload the page and try again.");
            };
            let reply = match &network {
                None => "This network name or password can't be right: a password has 8 to 63 characters.",
                Some(_) if moving() => "The door is moving: try again.",
                Some(_) => "ok",
            };
            if let (Some((name, password)), "ok") = (network, reply) {
                shared::log("setup: a network came encrypted".into());
                setup::ASK.signal(setup::Ask::Join(name, password));
            }
            text(200, &talk.seal(reply.as_bytes()).map(|b| key::hex(&b)).unwrap_or_default())
        }
        // How the page gets on in this phone.
        "/setup/says" => {
            let said: String = body.chars().filter(|c| (' '..='~').contains(c)).take(220).collect();
            shared::log(format!("setup: page: {said}"));
            text(200, "")
        }
        _ => text(403, "a network is only taken encrypted here: use the page"),
    }
}

/// A new network with the door's key, from the home network.
fn with_the_key(request: &Request<'_>, body: &str) -> Response {
    if request.path != "/setup/wifi" || !claim::right(request.key) {
        return text(403, "only on the setup network");
    }
    let Some((name, password)) = chosen(body) else { return text(400, "network name or password not valid") };
    if moving() {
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
        ("GET", "/") if on_the_setup_network(asker) => {
            setup::used();
            return Response::page(setup::home());
        }
        ("GET", "/") => return Response::page(HOME),
        ("GET", "/setup/noise.wasm") if on_the_setup_network(asker) => {
            setup::used();
            return Response { file: Some(NOISE), kind: "application/wasm", ..Response::page("") };
        }
        ("POST", path) if on_the_setup_network(asker) && path.starts_with("/setup/") => {
            return from_the_page(request, body);
        }
        ("POST", "/setup/scan" | "/setup/wifi") => return with_the_key(request, body),
        (_, path) if on_the_setup_network(asker) && !path.starts_with("/api/") => {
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
    let right = claim::right(request.key);
    let command = match wanted(request, body, right, net::CLAIMED.load(Relaxed)) {
        Err((code, why)) => return Response::refused(code, why),
        Ok(Wanted::Command(command)) => command,
        Ok(Wanted::Matter) => {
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
        Ok(Wanted::Status) => {
            let uptime_s = Instant::now().as_secs() as u32;
            let about = About { version: VERSION, built: env!("BUILT"), uptime_s };
            return match shared(|s| s.status.clone()) {
                Some(status) => Response::json(200, status.json(about, now_ms())),
                None => Response::refused(503, "starting"),
            };
        }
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
        head +=
            &format!("Content-Type: {}\r\nContent-Length: {}\r\n", r.kind, r.file.map_or(r.body.len(), <[u8]>::len));
    }
    head += "\r\n";
    head += &r.body;
    for mut rest in [head.as_bytes(), r.file.unwrap_or_default()] {
        while !rest.is_empty() {
            rest = &rest[socket.write(rest).await.ok()?..];
        }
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
