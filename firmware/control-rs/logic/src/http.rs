//! Reading a request for the local API (docs/API.md), and what it asks for. The connections are the firmware's.

use alloc::{format, string::String};

use crate::board::Command;

#[derive(Debug, PartialEq, Eq)]
pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    /// What it gives as the door's key.
    pub key: Option<&'a str>,
}

/// The first line and the headers, and how long the body is. `None` = not HTTP.
pub fn parse(head: &str) -> Option<(Request<'_>, usize)> {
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

/// A request that came encrypted: `POST /api/open`, and what belongs to it after a line break.
pub fn inner(text: &str) -> Option<(Request<'_>, &str)> {
    let (first, body) = text.split_once('\n').unwrap_or((text, ""));
    let (method, path) = first.split_once(' ')?;
    Some((Request { method, path, key: None }, body))
}

/// `{"size":1300000,"md5":"..."}`: the firmware that is to come.
pub fn update(body: &str) -> Option<(usize, String)> {
    let body: String = body.chars().filter(|c| *c != ' ').collect();
    let size = body.split_once("\"size\":")?.1;
    let size = &size[..size.find(|c: char| !c.is_ascii_digit()).unwrap_or(size.len())];
    let md5 = body.split_once("\"md5\":\"")?.1.split_once('"')?.0;
    let good = md5.len() == 32 && md5.bytes().all(|b| b.is_ascii_hexdigit());
    let size = size.parse().ok().filter(|n| *n > 0)?;
    good.then(|| (size, md5.to_ascii_lowercase()))
}

/// Whether a program that begins like this is for the ESP32-C5.
pub fn for_this_chip(program: &[u8]) -> bool {
    program.len() >= 16 && program[0] == 0xE9 && program[12..14] == [23, 0]
}

/// A part of it: where it begins, a line break, and the bytes.
pub fn update_part(sent: &[u8]) -> Option<(usize, &[u8])> {
    let sent = sent.strip_prefix(b"POST /api/update/part\n")?;
    let line = sent.iter().position(|b| *b == b'\n')?;
    let at = core::str::from_utf8(&sent[..line]).ok()?.parse().ok()?;
    Some((at, &sent[line + 1..])).filter(|(_, bytes)| !bytes.is_empty())
}

/// For inside a JSON string.
pub fn escaped(s: &str) -> String {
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

pub fn refusal(reason: &str) -> String {
    format!("{{\"ok\":false,\"reason\":\"{}\"}}", escaped(reason))
}

#[derive(Debug, PartialEq)]
pub enum Wanted {
    Status,
    Matter,
    Command(Command),
}

/// What it asks for, or the code and reason of the refusal. right: it has the door's key. Nothing at all is done or
/// told without it.
pub fn wanted(request: &Request, body: &str, right: bool, claimed: bool) -> Result<Wanted, (u16, &'static str)> {
    let wanted = match (request.method, request.path) {
        ("GET", "/api/status") => Ok(Wanted::Status),
        ("GET", "/api/matter") => Ok(Wanted::Matter),
        ("POST", "/api/open") => Ok(Wanted::Command(Command::Open)),
        ("POST", "/api/close") => Ok(Wanted::Command(Command::Close)),
        ("POST", "/api/stop") => Ok(Wanted::Command(Command::Stop)),
        ("POST", "/api/clear_fault") => Ok(Wanted::Command(Command::ClearFault)),
        ("POST", "/api/calibrate") => Ok(Wanted::Command(Command::Calibrate)),
        ("POST", "/api/setup/again") => Ok(Wanted::Command(Command::On(false))),
        ("POST", "/api/setup/cancel") => Ok(Wanted::Command(Command::On(true))),
        ("POST", "/api/setup/arm") => Ok(Wanted::Command(Command::Measure)),
        ("POST", "/api/setup/door") => Ok(Wanted::Command(Command::SetUp)),
        ("POST", "/api/relearn") => Ok(Wanted::Command(Command::Relearn)),
        ("POST", "/api/matter/open") => Ok(Wanted::Command(Command::MatterOpen)),
        ("POST", "/api/matter/forget") => Ok(Wanted::Command(Command::MatterForget)),
        ("POST", "/api/settings") => Ok(Wanted::Command(Command::Settings(body.into()))),
        ("POST", "/api/auto") => {
            let packed: String = body.chars().filter(|c| *c != ' ').collect();
            if packed.contains("\"on\":true") {
                Ok(Wanted::Command(Command::Auto(true)))
            } else if packed.contains("\"on\":false") {
                Ok(Wanted::Command(Command::Auto(false)))
            } else {
                Err((400, "body must be {\"on\":true|false}"))
            }
        }
        _ => return Err((404, "not found")),
    };
    if !right {
        return Err((401, if claimed { "unauthorized" } else { "not claimed" }));
    }
    wanted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request() {
        let head = "POST /api/close?x=1 HTTP/1.1\r\nHost: a\r\ncontent-LENGTH:  12 \r\nAUTHORIZATION: Bearer abc";
        assert_eq!(parse(head), Some((Request { method: "POST", path: "/api/close", key: Some("abc") }, 12)));
        let key = |line| parse(line).unwrap().0.key;
        assert_eq!(key("GET / HTTP/1.1\r\nAuthorization: Basic abc"), None);
        assert_eq!(key("GET / HTTP/1.1\r\nAuthorization: bearer abc"), None);
        assert_eq!(key("GET / HTTP/1.1"), None);
        for bad in ["", "GET", "GET / HTTP/1.1\r\nContent-Length: -1", "GET / HTTP/1.1\r\nContent-Length: 1e3"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_encrypted_request() {
        let request = |method, path| Request { method, path, key: None };
        assert_eq!(inner("GET /api/status"), Some((request("GET", "/api/status"), "")));
        assert_eq!(inner("POST /api/auto\n{\n}"), Some((request("POST", "/api/auto"), "{\n}")));
        assert_eq!((inner(""), inner("GET\n/ x")), (None, None));
    }

    #[test]
    fn new_firmware() {
        let md5 = "0123456789abcdef0123456789ABCDEF";
        let body = |size: &str, md5: &str| update(&format!("{{\"size\": {size}, \"md5\": \"{md5}\"}}"));
        assert_eq!(body("1300000", md5), Some((1_300_000, md5.to_ascii_lowercase())));
        for (size, sum) in [("0", md5), ("-1", md5), ("\"5\"", md5), ("5", &md5[1..]), ("5", &md5.replace('0', "g"))] {
            assert_eq!(body(size, sum), None, "{size} {sum}");
        }
        assert_eq!((update(""), update("{\"md5\":\"")), (None, None));

        // Any bytes, line breaks and zeros too.
        assert_eq!(update_part(b"POST /api/update/part\n4096\n\0\n\xff"), Some((4096, &b"\0\n\xff"[..])));
        for bad in [
            &b"POST /api/update/part\n0\n"[..],
            b"POST /api/update/part\n-1\nx",
            b"POST /api/update/part\nx",
            b"POST /api/update\n0\nx",
        ] {
            assert_eq!(update_part(bad), None, "{bad:?}");
        }

        let program = |magic, chip| [magic, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, chip, 0, 0, 0];
        assert!(for_this_chip(&program(0xE9, 23)));
        assert!(
            !for_this_chip(&program(0xE9, 0))
                && !for_this_chip(&program(0, 23))
                && !for_this_chip(&program(0xE9, 23)[..15])
        );
    }

    /// Each of docs/API.md's requests, and that none works without the key.
    #[test]
    fn nothing_without_the_key() {
        use Command::*;
        let command = |c| Ok(Wanted::Command(c));
        let on = "{ \"on\" : true }";
        for (method, path, body, is) in [
            ("GET", "/api/status", "", Ok(Wanted::Status)),
            ("GET", "/api/matter", "", Ok(Wanted::Matter)),
            ("POST", "/api/open", "", command(Open)),
            ("POST", "/api/close", "", command(Close)),
            ("POST", "/api/stop", "", command(Stop)),
            ("POST", "/api/clear_fault", "", command(ClearFault)),
            ("POST", "/api/calibrate", "", command(Calibrate)),
            ("POST", "/api/relearn", "", command(Relearn)),
            ("POST", "/api/setup/again", "", command(On(false))),
            ("POST", "/api/setup/cancel", "", command(On(true))),
            ("POST", "/api/setup/arm", "", command(Measure)),
            ("POST", "/api/setup/door", "", command(SetUp)),
            ("POST", "/api/matter/open", "", command(MatterOpen)),
            ("POST", "/api/matter/forget", "", command(MatterForget)),
            ("POST", "/api/settings", "{\"hold_s\":9}", command(Settings("{\"hold_s\":9}".into()))),
            ("POST", "/api/auto", on, command(Auto(true))),
            ("POST", "/api/auto", "{\"on\":false}", command(Auto(false))),
            ("POST", "/api/auto", "{\"on\":1}", Err((400, "body must be {\"on\":true|false}"))),
        ] {
            let request = Request { method, path, key: None };
            assert_eq!(wanted(&request, body, true, true), is, "{path}");
            assert_eq!(wanted(&request, body, false, true), Err((401, "unauthorized")), "{path}");
            assert_eq!(wanted(&request, body, false, false), Err((401, "not claimed")), "{path}");
            let other = Request { method: if method == "GET" { "POST" } else { "GET" }, path, key: None };
            assert_eq!(wanted(&other, body, true, true), Err((404, "not found")), "a {} of {path}", other.method);
        }
    }

    #[test]
    fn a_refusal_is_json() {
        let nasty = "a \"b\" \\ \n\t\u{1} é </script>";
        let json: serde_json::Value = serde_json::from_str(&refusal(nasty)).unwrap();
        assert_eq!(json["reason"], "a \"b\" \\  é </script>");
        assert_eq!(json["ok"], false);
    }
}
