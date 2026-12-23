//! The setup network of a door that has no working Wi-Fi: which addresses phones get (DHCP), every name leading to the
//! door (DNS), so that they open its page by themselves, and that page. Packets and text only; the sockets are the
//! firmware's.

use alloc::{format, string::String, vec, vec::Vec};

pub const ADDRESS: [u8; 4] = [192, 168, 4, 1];
const LEASE_S: u32 = 3600;
/// As many phones as get an address: 192.168.4.2 and on.
const LEASES: usize = 8;

/// When it comes up by itself: for a door with no network, or one whose network has never worked (a mistyped password).
/// One that has worked is only asked for again and again; then it takes a 5 s hold of the button.
pub fn comes_up(network: bool, has_worked: bool, trying_s: u32) -> bool {
    !network || (!has_worked && trying_s > 60)
}

// ---------------------------------------------------------------- DHCP (RFC 2131)

const COOKIE: [u8; 4] = [99, 130, 83, 99];

/// Who has which address, the one unheard of for the longest first.
#[derive(Default)]
pub struct Leases(Vec<([u8; 6], u8)>);

impl Leases {
    fn of(&mut self, mac: [u8; 6]) -> [u8; 4] {
        let known = self.0.iter().position(|(m, _)| *m == mac);
        let last = match known {
            Some(i) => self.0.remove(i).1,
            None if self.0.len() < LEASES => ADDRESS[3] + 1 + self.0.len() as u8,
            None => self.0.remove(0).1,
        };
        self.0.push((mac, last));
        [ADDRESS[0], ADDRESS[1], ADDRESS[2], last]
    }

    /// The answer to everybody (port 68), or `None` if the packet wants none.
    pub fn answer(&mut self, packet: &[u8]) -> Option<Vec<u8>> {
        // A request, from Ethernet.
        if packet.get(..3)? != [1, 1, 6] || packet.get(236..240)? != COOKIE {
            return None;
        }
        let mac = packet.get(28..34)?.try_into().ok()?;
        let (mut kind, mut wanted, mut server) = (0, None, None);
        let mut rest = packet.get(240..)?;
        while let [code, tail @ ..] = rest {
            match code {
                0 => rest = tail,
                255 => break,
                _ => {
                    let (len, tail) = tail.split_first()?;
                    let value = tail.get(..*len as usize)?;
                    match code {
                        53 => kind = *value.first()?,
                        50 => wanted = Some(value),
                        54 => server = Some(value),
                        _ => {}
                    }
                    rest = &tail[value.len()..];
                }
            }
        }
        // Another server was chosen.
        if server.is_some_and(|s| s != ADDRESS) {
            return None;
        }
        let current = packet.get(12..16)?;
        let wanted = wanted.or_else(|| (current != [0; 4]).then_some(current));
        const DISCOVER: u8 = 1;
        const OFFER: u8 = 2;
        const REQUEST: u8 = 3;
        const ACK: u8 = 5;
        const NAK: u8 = 6;
        let (reply, address) = match kind {
            DISCOVER => (OFFER, self.of(mac)),
            REQUEST => {
                let address = self.of(mac);
                // An address from its last network: no, so it asks anew at once.
                if wanted == Some(&address[..]) { (ACK, address) } else { (NAK, [0; 4]) }
            }
            _ => return None,
        };
        let mut to = vec![0; 236];
        to[..3].copy_from_slice(&[2, 1, 6]);
        to[4..8].copy_from_slice(&packet[4..8]); // its number for this exchange
        to[10] = 0x80; // to everybody
        to[16..20].copy_from_slice(&address);
        to[28..34].copy_from_slice(&mac);
        to.extend_from_slice(&COOKIE);
        to.extend_from_slice(&[53, 1, reply]);
        let mut option = |code, value: &[u8]| {
            to.extend_from_slice(&[code, value.len() as u8]);
            to.extend_from_slice(value);
        };
        option(54, &ADDRESS);
        if reply != NAK {
            option(51, &LEASE_S.to_be_bytes());
            option(1, &[255, 255, 255, 0]);
            option(3, &ADDRESS);
            option(6, &ADDRESS);
        }
        to.push(255);
        to.resize(to.len().max(300), 0); // some old clients want at least this much
        Some(to)
    }
}

// ---------------------------------------------------------------- DNS

/// Every name is the door.
pub fn name_answer(packet: &[u8]) -> Option<Vec<u8>> {
    let word = |at: usize| Some(u16::from_be_bytes(packet.get(at..at + 2)?.try_into().ok()?));
    // An ordinary question, and only one, as everybody sends them.
    if word(2)? & 0xF800 != 0 || word(4)? != 1 {
        return None;
    }
    let mut at = 12;
    loop {
        match *packet.get(at)? {
            0 => break,
            n @ 1..=63 => at += 1 + n as usize,
            _ => return None,
        }
    }
    let (kind, end) = (word(at + 1)?, at + 5);
    let question = packet.get(12..end)?;
    // Anything but an IPv4 address: there is none, which is an answer too.
    let address = kind == 1;
    let mut to = packet[..2].to_vec();
    to.extend_from_slice(&[0x85, 0x80, 0, 1, 0, address as u8, 0, 0, 0, 0]);
    to.extend_from_slice(question);
    if address {
        // The name of the question, A, IN, for 10 s: it isn't true for long.
        to.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 10, 0, 4]);
        to.extend_from_slice(&ADDRESS);
    }
    Some(to)
}

// ---------------------------------------------------------------- the page

fn html(text: &str) -> String {
    text.chars().fold(String::new(), |mut to, c| {
        match c {
            '&' => to += "&amp;",
            '<' => to += "&lt;",
            '>' => to += "&gt;",
            '"' => to += "&quot;",
            '\'' => to += "&#39;",
            c => to.push(c),
        }
        to
    })
}

/// The networks found, the strongest first, each name once.
pub fn networks(mut found: Vec<(String, i8)>) -> Vec<String> {
    found.sort_by_key(|(_, dbm)| -(*dbm as i32));
    let mut names: Vec<String> = Vec::new();
    for (name, _) in found {
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

const HEAD: &str = "<!DOCTYPE html><html><head><meta charset=utf-8>\
    <meta name=viewport content='width=device-width,initial-scale=1'><title>Dog door setup</title>\
    <style>body{font-family:sans-serif;max-width:28em;margin:2em auto;padding:0 1em}\
    input,select,button{box-sizing:border-box;font-size:1.1em;width:100%;margin:.4em 0;padding:.4em}</style>";

/// Up to where the module goes (base64), which [`PAGE_END`] follows.
/// failed: the network that was tried last and didn't work.
pub fn page(networks: &[String], failed: Option<&str>, host: &str) -> String {
    let options: String =
        networks.iter().map(|n| html(n)).map(|n| format!("<option value=\"{n}\">{n}</option>")).collect();
    let failed = failed.map_or(String::new(), |n| {
        format!("<p><b>The door couldn't join {}.</b> Check the password and try again.</p>", html(n))
    });
    format!(
        "{HEAD}</head><body><h1>Dog door setup</h1>{failed}\
         <div id=state><p>Getting the encryption ready… If this doesn't go away, open http://192.168.4.1 in Safari or \
         Chrome.</p></div>\
         <noscript><p><b>This needs JavaScript.</b> Open http://192.168.4.1 in an ordinary browser.</p></noscript>\
         <div id=ask hidden><p>Pick your home Wi-Fi and type its password.</p><form id=form><select id=ssid>{options}</select>\
         <input id=other placeholder='or type a network name' autocapitalize=off autocorrect=off>\
         <input id=psk type=password placeholder='Wi-Fi password'><button id=go>Connect</button></form>\
         <form id=again method=post action=/setup/scan><button>My Wi-Fi isn't listed: look again</button></form>\
         <p>The door joins it and this network goes away. If the password was wrong, it comes back within about a \
         minute. Then add the door in Home Assistant, or open http://{host}.local.</p></div>\
         <script>const MODULE='"
    )
}

/// Sends the password encrypted, or not at all.
pub const PAGE_END: &str = concat!("';\n", include_str!("setup.js"), "</script></body></html>");

/// While it looks again.
pub fn looking(own_name: &str) -> String {
    format!(
        "{HEAD}<meta http-equiv=refresh content='12;url=/'></head><body><h1>Looking for networks</h1>\
         <p>The list comes back in about 12 seconds. If your phone leaves the <b>{own_name}</b> network meanwhile, \
         join it again.</p></body></html>"
    )
}

pub fn joining(name: &str) -> String {
    let name = html(name);
    format!("{HEAD}</head><body><p>Joining {name}. This network goes away once the door is on it.</p></body></html>")
}

/// A field of a form, as browsers send it.
fn field(body: &str, name: &str) -> Option<String> {
    let value = body.split('&').filter_map(|f| f.split_once('=')).find(|(n, _)| *n == name)?.1;
    let mut bytes = Vec::new();
    let mut rest = value.as_bytes();
    while let [b, tail @ ..] = rest {
        rest = tail;
        bytes.push(match b {
            b'+' => b' ',
            b'%' => {
                let code = core::str::from_utf8(tail.get(..2)?).ok()?;
                rest = &tail[2..];
                u8::from_str_radix(code, 16).ok()?
            }
            b => *b,
        });
    }
    String::from_utf8(bytes).ok()
}

/// The network's name and password from the page's form. `None` = not usable.
pub fn chosen(body: &str) -> Option<(String, String)> {
    let typed = field(body, "other").filter(|n| !n.is_empty());
    let name = typed.or_else(|| field(body, "ssid"))?;
    // One that can't be read is not the same as none.
    let password = if body.contains("psk=") { field(body, "psk")? } else { String::new() };
    usable(name, password)
}

fn usable(name: String, password: String) -> Option<(String, String)> {
    // 0 = an open network; WPA wants at least 8.
    let fits = (1..=32).contains(&name.len()) && (password.is_empty() || (8..=63).contains(&password.len()));
    fits.then_some((name, password))
}

/// The same from the setup page, once decrypted: the name, a zero, the password.
pub fn sent(text: &[u8]) -> Option<(String, String)> {
    let (name, password) = core::str::from_utf8(text).ok()?.split_once('\0')?;
    usable(name.into(), password.into())
}

/// Bytes written as hexadecimal.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let (pairs, []) = text.as_bytes().as_chunks::<2>() else { return None };
    let digit = |b: u8| (b as char).to_digit(16);
    pairs.iter().map(|[a, b]| Some((digit(*a)? << 4 | digit(*b)?) as u8)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(kind: u8, mac: u8, options: &[u8]) -> Vec<u8> {
        let mut p = vec![0; 236];
        p[..3].copy_from_slice(&[1, 1, 6]);
        p[4..8].copy_from_slice(&[9, 8, 7, 6]);
        p[33] = mac;
        p.extend_from_slice(&COOKIE);
        p.extend_from_slice(&[53, 1, kind]);
        p.extend_from_slice(options);
        p.push(255);
        p
    }

    fn told(reply: &[u8]) -> (u8, [u8; 4]) {
        assert_eq!((reply[0], &reply[4..8]), (2, &[9, 8, 7, 6][..]));
        (reply[242], reply[16..20].try_into().unwrap())
    }

    #[test]
    fn a_phone_gets_an_address() {
        let mut l = Leases::default();
        let mut say = |p: &[u8]| l.answer(p).map(|r| told(&r));
        assert_eq!(say(&ask(1, 1, &[])), Some((2, [192, 168, 4, 2])));
        assert_eq!(say(&ask(3, 1, &[50, 4, 192, 168, 4, 2, 54, 4, 192, 168, 4, 1])), Some((5, [192, 168, 4, 2])));
        assert_eq!(say(&ask(1, 2, &[])), Some((2, [192, 168, 4, 3])), "another phone");
        assert_eq!(say(&ask(1, 1, &[])), Some((2, [192, 168, 4, 2])), "the same again");
        assert_eq!(say(&ask(3, 1, &[50, 4, 10, 0, 0, 7])), Some((6, [0; 4])), "from its last network");
        assert_eq!(say(&ask(3, 1, &[54, 4, 10, 0, 0, 1])), None, "another server's");
        assert_eq!(say(&ask(7, 1, &[])), None, "it leaves");
    }

    #[test]
    fn what_a_phone_is_told() {
        let mut l = Leases::default();
        let offer = l.answer(&ask(1, 1, &[])).unwrap();
        assert_eq!(offer.len(), 300, "some old clients want at least this much");
        assert_eq!((&offer[..3], offer[10], &offer[28..34]), (&[2, 1, 6][..], 0x80, &[0, 0, 0, 0, 0, 1][..]));
        let options: &[u8] = &[
            99, 130, 83, 99, 53, 1, 2, 54, 4, 192, 168, 4, 1, 51, 4, 0, 0, 14, 16, 1, 4, 255, 255, 255, 0, 3, 4, 192,
            168, 4, 1, 6, 4, 192, 168, 4, 1, 255, 0,
        ];
        assert_eq!(&offer[236..236 + options.len()], options);
        let no = l.answer(&ask(3, 1, &[50, 4, 10, 0, 0, 7])).unwrap();
        assert_eq!(&no[240..251], [53, 1, 6, 54, 4, 192, 168, 4, 1, 255, 0], "a no gives nothing");
    }

    #[test]
    fn a_renewal_and_too_many_phones() {
        let mut l = Leases::default();
        for mac in 0..20 {
            let (_, address) = told(&l.answer(&ask(1, mac, &[])).unwrap());
            assert!((2..10).contains(&address[3]));
            let mut renew = ask(3, mac, &[]);
            renew[12..16].copy_from_slice(&address);
            assert_eq!(told(&l.answer(&renew).unwrap()), (5, address));
        }
        let mut last: Vec<u8> = l.0.iter().map(|l| l.1).collect();
        last.sort();
        assert_eq!(last, (2..10).collect::<Vec<u8>>(), "never one address twice");
    }

    #[test]
    fn every_name_is_the_door() {
        let q =
            |kind: u8| [&[5, 6, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 2, b'a', b'b', 1, b'c', 0, 0, kind, 0, 1][..]].concat();
        let a = name_answer(&q(1)).unwrap();
        assert_eq!((&a[..2], a[7], &a[a.len() - 4..]), (&[5, 6][..], 1, &ADDRESS[..]));
        let none = name_answer(&q(28)).unwrap();
        assert_eq!((none[7], none[3] & 15), (0, 0), "no IPv6 address, but no error");
        let long = |n: u8| {
            let mut q = [5, 6, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, n].to_vec();
            q.resize(13 + n as usize, b'x');
            [&q[..], &[0, 0, 1, 0, 1]].concat()
        };
        assert!(name_answer(&long(63)).is_some() && name_answer(&long(64)).is_none(), "63 is the most there is");
        assert!(name_answer(&a).is_none(), "answers aren't questions");
    }

    #[test]
    fn broken_packets() {
        let (dhcp, dns) =
            (ask(1, 1, &[50, 4, 1, 2, 3, 4]), [1, 2, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, b'a', 0, 0, 1, 0, 1]);
        for n in 0..243 {
            let _ = Leases::default().answer(&dhcp[..n]);
        }
        assert!(Leases::default().answer(&ask(1, 1, &[50, 200, 1])).is_none());
        for n in 0..dns.len() {
            assert!(name_answer(&dns[..n]).is_none());
        }
        assert!(name_answer(&dns).is_some());
    }

    #[test]
    fn what_was_typed() {
        let c = |b| chosen(b);
        let is = |a: &str, b: &str| Some((String::from(a), String::from(b)));
        assert_eq!(c("ssid=My+Home&other=&psk=p%26ss%3Dw%2Brd"), is("My Home", "p&ss=w+rd"));
        assert_eq!(c("ssid=My+Home&other=Caf%C3%A9&psk="), is("Café", ""));
        assert_eq!(c("ssid=&other=&psk=12345678"), None);
        assert_eq!(c("ssid=a&psk=short"), None);
        assert_eq!(c("ssid=a&psk=1234567%"), None);
        assert_eq!(c(""), None);
    }

    #[test]
    fn what_was_sent() {
        let is = |a: &str, b: &str| Some((String::from(a), String::from(b)));
        assert_eq!(sent("Café &=\0p&ss=w+rd".as_bytes()), is("Café &=", "p&ss=w+rd"));
        assert_eq!(sent(b"open\0"), is("open", ""));
        for bad in [&b""[..], b"name", b"\0password", b"a\0short", b"a\0pass\xffword", &[b'a'; 40]] {
            assert_eq!(sent(bad), None);
        }
        assert_eq!(unhex("00fFa1"), Some(vec![0, 255, 0xa1]));
        assert!(unhex("0").is_none() && unhex("0g").is_none() && unhex("+1").is_none());
    }

    #[test]
    fn the_page() {
        let found = [("b", -70), ("", -10), ("<i>\"x\"", -50), ("b", -40)].map(|(n, d)| (String::from(n), d));
        let names = networks(found.into());
        assert_eq!(names, ["b", "<i>\"x\""]);
        let page = page(&names, Some("<b>"), "door");
        assert!(page.contains("<option value=\"&lt;i&gt;&quot;x&quot;\">") && page.contains("join &lt;b&gt;."));
        assert!(!page.contains("<i>"));
        assert!(!page.contains("/setup/wifi") && !page.contains("name=psk"), "nothing sends the password as it is");
        assert!(page.contains("<div id=ask hidden>"), "nothing asks for it before it can be encrypted");
    }

    #[test]
    fn when_it_comes_up() {
        assert!(comes_up(false, false, 0));
        assert!(comes_up(true, false, 61) && !comes_up(true, false, 60));
        assert!(!comes_up(true, true, 100_000), "a network that is only away");
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    /// Whatever a phone asks: no crash, and never an address that isn't this door's.
    #[kani::proof]
    #[kani::unwind(26)]
    fn any_name_question() {
        const N: usize = 24;
        let packet: [u8; N] = kani::any();
        let len = kani::any();
        kani::assume(len <= N);
        if let Some(a) = name_answer(&packet[..len]) {
            assert!(a[..2] == packet[..2] && a[2] & 0x80 != 0);
            assert!(a[7] == 0 || a[a.len() - 4..] == ADDRESS);
        }
    }
}
