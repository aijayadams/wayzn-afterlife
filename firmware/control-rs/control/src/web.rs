//! The local API (docs/API.md): the same answers as the C++ firmware's.

use alloc::{collections::VecDeque, format, string::String, vec, vec::Vec};
use core::{cell::RefCell, sync::atomic::Ordering::Relaxed};

use crate::{
    claim, setup,
    shared::{self, count, net, now_ms, shared},
    talks,
    update::{self, PAGE_PART},
};
use critical_section::Mutex;
use door_logic::{
    board::Command,
    http::{self, Request, Wanted, escaped, inner, parse, refusal, update_part, wanted},
    setup::{ADDRESS, PAGE_END, chosen, joining},
    status::About,
};
use door_noise::Kind;
use embassy_net::{
    Ipv4Address, Stack,
    tcp::{State, TcpSocket},
};
use embassy_time::{Duration, Instant, Timer, with_timeout};

const HEAD_MAX: usize = 2048;
/// The longest body it takes, as in the C++ firmware.
const BODY_MAX: usize = 399;
/// The same encrypted, as text.
/// A part of an update is the longest.
const SEALED_MAX: usize = 4300;

const JSON: &str = "application/json";
const HOME: &str = include_str!("home.html");
/// The setup page's encryption (`setup-page`).
const MODULE: &str = include_str!(env!("PAGE_MODULE"));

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
    /// What follows the body.
    rest: [&'static str; 2],
}

impl Response {
    fn json(code: u16, body: impl Into<String>) -> Self {
        Self { code, kind: JSON, body: body.into(), preflight: false, location: None, rest: [""; 2] }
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
        "/setup/hello" => match talks::hello(Kind::Setup, body) {
            Some(answer) => text(200, &answer),
            None => text(400, "The encryption failed. Reload the page and try again."),
        },
        "/setup/join" => {
            let Some((mut talk, sent)) = talks::open(body).filter(|(c, _)| c.kind == Kind::Setup) else {
                return text(400, "The encryption failed. Reload the page and try again.");
            };
            let network = door_logic::setup::sent(&sent);
            let reply = match &network {
                None => "This network name or password can't be right: a password has 8 to 63 characters.",
                Some(_) if moving() => "The door is moving: try again.",
                Some(_) => "ok",
            };
            if let (Some((name, password)), "ok") = (network, reply) {
                shared::log("setup: a network came encrypted".into());
                setup::ASK.signal(setup::Ask::Join(name, password));
            }
            text(200, &talk.seal(reply.as_bytes()))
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
fn with_the_key(request: &Request<'_>, body: &str, right: bool) -> Response {
    if request.path != "/setup/wifi" || !right {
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

fn give_key(key: Result<String, &str>) -> Response {
    match key {
        Ok(key) => Response::json(200, format!("{{\"ok\":true,\"token\":\"{key}\"}}")),
        Err(why) => Response::refused(403, why),
    }
}

/// New firmware from a web page.
async fn new_firmware(request: &Request<'_>, body: &str, part: Option<(usize, &[u8])>) -> Response {
    let so_far =
        |at: usize, done: &str| Response::json(200, format!("{{\"ok\":true,\"part\":{PAGE_PART},\"at\":{at}{done}}}"));
    match (request.path, part) {
        ("/api/update", _) => {
            let Some((size, md5)) = http::update(body) else {
                return Response::refused(400, "body must be {\"size\":<bytes>,\"md5\":\"<32 digits>\"}");
            };
            match update::page_begins(size, md5).await {
                Ok(at) => so_far(at, ""),
                Err(why) => Response::refused(409, why),
            }
        }
        ("/api/update/part", Some((at, bytes))) if bytes.len() <= PAGE_PART => match update::page_part(at, bytes) {
            Ok((at, done)) => so_far(at, if done { ",\"done\":true" } else { "" }),
            Err((Some(at), why)) => Response::json(409, format!("{{\"ok\":false,\"reason\":\"{why}\",\"at\":{at}}}")),
            Err((None, why)) => Response::refused(409, why),
        },
        ("/api/update/part", _) => Response::refused(400, "not a part of it"),
        _ => Response::refused(404, "not found"),
    }
}

/// Encrypted conversations: `claim` and `key` start one, `talk` goes on. Inside is a request as without encryption, and
/// back comes the code, a line break, and the answer.
async fn encrypted(asker: usize, request: &Request<'_>, body: &str) -> Response {
    let kind = match request.path {
        "/noise/claim" => Kind::Claim,
        "/noise/key" => {
            let Some(key) = claim::secret() else { return not_in("not claimed") };
            // Or with the key that is to replace it.
            let keys = [Some(key), claim::next()];
            let answer = keys.into_iter().flatten().find_map(|key| talks::hello(Kind::Key(key), body));
            return answer.map_or_else(|| not_in("unauthorized"), |a| text(200, &a));
        }
        "/noise/talk" => {
            // Whoever sent it starts anew.
            let Some((mut c, sent)) = talks::open(body) else { return Response::refused(410, "start again") };
            let part = update_part(&sent);
            let sent = String::from_utf8_lossy(&sent);
            let r = match (c.kind, inner(&sent)) {
                (_, None) => Response::refused(400, "not a request"),
                (Kind::Claim, Some((r, _))) if (r.method, r.path) == ("POST", "/api/claim") => give_key(claim::claim()),
                (Kind::Key(key), Some((r, body))) => match claim::used(&key) {
                    Err(why) => Response::refused(409, why),
                    Ok(()) if (r.method, r.path) == ("POST", "/api/key") => give_key(claim::replace()),
                    Ok(()) if r.method == "POST" && r.path.starts_with("/api/update") => {
                        new_firmware(&r, body, part).await
                    }
                    Ok(()) if r.path == "/setup/wifi" => with_the_key(&r, body, true),
                    Ok(()) => api(asker, &r, body, true).await,
                },
                _ => Response::refused(401, "not in this conversation"),
            };
            let reply = c.seal(format!("{}\n{}", r.code, r.body).as_bytes());
            // A key given out meanwhile has ended the others, and ends this one.
            if matches!(c.kind, Kind::Key(key) if [claim::secret(), claim::next()].contains(&Some(key))) {
                c.go_on();
            }
            return text(200, &reply);
        }
        _ => return Response::refused(404, "not found"),
    };
    match talks::hello(kind, body) {
        Some(answer) => text(200, &answer),
        None => not_in("unauthorized"),
    }
}

/// `noise`: this comes from a door that speaks encrypted, not from old firmware that doesn't know the path.
fn not_in(reason: &str) -> Response {
    Response::json(401, format!("{{\"ok\":false,\"reason\":\"{reason}\",\"noise\":1}}"))
}

async fn respond(asker: usize, request: &Request<'_>, body: &str) -> Response {
    match (request.method, request.path) {
        ("OPTIONS", _) => {
            return Response { code: 204, preflight: true, ..Response::page("") };
        }
        ("GET", "/") if on_the_setup_network(asker) => {
            setup::used();
            return Response { rest: [MODULE, PAGE_END], ..Response::page(setup::home()) };
        }
        ("GET", "/") => return Response::page(HOME),
        ("POST", path) if on_the_setup_network(asker) && path.starts_with("/setup/") => {
            return from_the_page(request, body);
        }
        ("POST", "/setup/scan" | "/setup/wifi") => return with_the_key(request, body, claim::right(request.key)),
        (_, path) if on_the_setup_network(asker) && !path.starts_with("/api/") => {
            // Every address leads to the setup page: that is how phones find it.
            let location = Some(format!("http://{}/", Ipv4Address::from(ADDRESS)));
            return Response { code: 302, location, ..Response::page("") };
        }
        ("POST", "/api/claim") => {
            shared::log("setup: somebody asked for the key without encryption: refused".into());
            return Response::refused(403, "only encrypted: update what you claim the door with");
        }
        ("POST", path) if path.starts_with("/noise/") => return encrypted(asker, request, body).await,
        ("POST", path) if path.starts_with("/api/update") => return Response::refused(403, "only encrypted"),
        (_, path) if path.starts_with("/api/") && claim::only_encrypted() && net::CLAIMED.load(Relaxed) => {
            return not_in("this door only takes encrypted requests");
        }
        _ => {}
    }
    api(asker, request, body, claim::right(request.key)).await
}

/// right: it has the door's key.
async fn api(asker: usize, request: &Request<'_>, body: &str, right: bool) -> Response {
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
        410 => "Gone",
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
        head += &format!(
            "Content-Type: {}\r\nContent-Length: {}\r\n",
            r.kind,
            r.body.len() + r.rest.iter().map(|t| t.len()).sum::<usize>()
        );
    }
    head += "\r\n";
    head += &r.body;
    for mut rest in [head.as_bytes(), r.rest[0].as_bytes(), r.rest[1].as_bytes()] {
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
    let response = if length > if request.path.starts_with("/noise/") { SEALED_MAX } else { BODY_MAX } {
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
        // Right after joining a network its answers can get lost for a while: whoever keeps trying then mustn't take
        // all of these.
        socket.set_timeout(Some(Duration::from_secs(2)));
        if socket.accept(80).await.is_err() {
            continue;
        }
        socket.set_timeout(Some(Duration::from_secs(5)));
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
