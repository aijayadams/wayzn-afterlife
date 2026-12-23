//! The Wi-Fi: keeps the board on its network, and starts a setup network (open, `wayzn-door-xxxx`) when it has none.
//! The page and the packets are in `door_logic::setup`.

use alloc::{format, string::String, vec, vec::Vec};
use core::{
    cell::RefCell,
    pin::pin,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

use critical_section::Mutex;
use door_logic::{
    key,
    setup::{self, ADDRESS, Leases},
};
use door_noise::Talk;
use embassy_futures::select::{Either, select};
use embassy_net::{
    IpEndpoint, Ipv4Address, Stack,
    udp::{PacketMetadata, UdpSocket},
};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::rng::Trng;
use esp_radio::wifi::{
    AuthenticationMethodConfig, Config, ConnectionError, WifiController,
    ap::AccessPointConfig,
    scan::{ScanConfig, ScanTypeConfig},
    sta::{ScanMethod, StationConfig},
};

use crate::{
    shared::{address, log, net, now_ms},
    storage,
};

pub const HOST: &str = "wayzn-control";

pub enum Ask {
    /// The button was held for 5 s.
    Held,
    /// For networks, again.
    Look,
    Join(String, String),
}

pub static ASK: Signal<CriticalSectionRawMutex, Ask> = Signal::new();
/// When a phone last asked for something here, ms.
static USED_MS: AtomicU32 = AtomicU32::new(0);

struct Page {
    networks: Vec<String>,
    failed: Option<String>,
    name: String,
}

static PAGE: Mutex<RefCell<Page>> =
    Mutex::new(RefCell::new(Page { networks: Vec::new(), failed: None, name: String::new() }));

fn page<T>(f: impl FnOnce(&mut Page) -> T) -> T {
    critical_section::with(|cs| f(&mut PAGE.borrow_ref_mut(cs)))
}

pub fn used() {
    USED_MS.store(now_ms(), Relaxed);
}

pub fn home() -> String {
    let (networks, failed) = page(|p| (p.networks.clone(), p.failed.clone()));
    setup::page(&networks, failed.as_deref(), HOST)
}

/// Phones that have said hello, the last ones: each can send one network.
static TALKS: Mutex<RefCell<Vec<(u32, Talk)>>> = Mutex::new(RefCell::new(Vec::new()));
const TALKS_MAX: usize = 4;

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    Trng::try_new().ok()?.read(&mut bytes);
    Some(bytes)
}

/// A phone's first message, and what it gets back: the number of the conversation and the door's answer.
pub fn hello(body: &str) -> Option<String> {
    let start = Instant::now();
    let (talk, answer) = door_noise::answer(random()?, &setup::unhex(body)?)?;
    let id = u32::from_be_bytes(random()?);
    critical_section::with(|cs| {
        let mut talks = TALKS.borrow_ref_mut(cs);
        if talks.len() >= TALKS_MAX {
            talks.remove(0);
        }
        talks.push((id, talk));
    });
    log(format!("setup: a phone started an encrypted conversation, {} ms", start.elapsed().as_millis()));
    Some(format!("{id:08x}{}", key::hex(&answer)))
}

/// The network a phone sends, and the conversation to answer in. `None` = not from a phone that said hello.
pub fn opened(body: &str) -> Option<(Talk, Option<(String, String)>)> {
    let (id, message) = body.split_at_checked(8)?;
    let id = u32::from_str_radix(id, 16).ok()?;
    let mut talk = critical_section::with(|cs| {
        let mut talks = TALKS.borrow_ref_mut(cs);
        let at = talks.iter().position(|t| t.0 == id)?;
        Some(talks.remove(at).1)
    })?;
    let text = talk.open(&setup::unhex(message)?)?;
    Some((talk, setup::sent(&text)))
}

pub fn looking() -> String {
    setup::looking(&page(|p| p.name.clone()))
}

fn station(network: Option<&(String, String)>) -> Option<StationConfig> {
    let config = StationConfig::default().with_scan_method(ScanMethod::AllChannels);
    let Some((name, password)) = network else { return Some(config) };
    let auth = if password.is_empty() {
        AuthenticationMethodConfig::Open
    } else {
        AuthenticationMethodConfig::Wpa2Personal(password.as_str().try_into().ok()?)
    };
    Some(config.with_ssid(name.as_str().try_into().ok()?).with_authentication(auth))
}

pub struct Radio {
    wifi: WifiController<'static>,
    stack: Stack<'static>,
    network: Option<(String, String)>,
    /// The network has been joined at least once.
    worked: bool,
    name: String,
    /// The setup network is on.
    on: bool,
}

impl Radio {
    pub fn new(
        wifi: WifiController<'static>,
        stack: Stack<'static>,
        network: Option<(String, String)>,
        mac: [u8; 6],
    ) -> Self {
        let name = format!("wayzn-door-{:02x}{:02x}", mac[4], mac[5]);
        page(|p| p.name = name.clone());
        let worked = option_env!("WRONG_PASSWORD").is_none() && storage::get("setup", "wok").unwrap_or(false);
        Self { wifi, stack, network, worked, name, on: false }
    }

    /// Tells the radio what to be now.
    pub fn configure(&mut self) {
        let config = station(self.network.as_ref()).and_then(|station| {
            Some(if self.on {
                let own = AccessPointConfig::default().with_ssid(self.name.as_str().try_into().ok()?);
                Config::AccessPointStation(station, own)
            } else {
                Config::Station(station)
            })
        });
        let start = Instant::now();
        let done = config.map(|c| self.wifi.set_config(&c));
        log(format!("wifi: set up in {} ms, from {} ms", start.elapsed().as_millis(), start.as_millis()));
        match done {
            Some(Ok(())) => {}
            Some(Err(why)) => log(format!("wifi: can't be set up: {why:?}")),
            None => log("wifi: this name or password can't be used".into()),
        }
    }

    async fn leave(&mut self) {
        let _ = with_timeout(Duration::from_secs(3), self.wifi.disconnect_async()).await;
    }

    /// Takes the radio off the setup network's channel for some seconds.
    async fn look(&mut self) {
        self.leave().await;
        let start = Instant::now();
        // Networks announce themselves about every 100 ms.
        let ms = esp_hal::time::Duration::from_millis;
        let config = ScanConfig::default().with_scan_type(ScanTypeConfig::Active { min: ms(60), max: ms(120) });
        let Ok(Ok(found)) = with_timeout(Duration::from_secs(15), self.wifi.scan_async(&config)).await else {
            log("setup: the search for networks failed".into());
            return; // the last list stays
        };
        let networks =
            setup::networks(found.iter().map(|n| (String::from(n.ssid.as_str()), n.signal_strength)).collect());
        log(format!("setup: {} networks found in {} ms", networks.len(), start.elapsed().as_millis()));
        page(|p| p.networks = networks);
    }

    /// The search comes first: during one a phone would lose the setup network.
    async fn raise(&mut self) {
        if self.on {
            return;
        }
        self.look().await;
        self.on = true;
        self.configure();
        net::SETUP.store(true, Relaxed);
        log(format!("setup: no Wi-Fi: setup network {} is on (http://{})", self.name, Ipv4Address::from(ADDRESS)));
    }

    async fn asked(&mut self, ask: Ask) {
        match ask {
            Ask::Held => self.raise().await,
            Ask::Look => {
                Timer::after_millis(500).await; // the page that says so is still on its way
                self.look().await;
            }
            Ask::Join(name, password) => {
                self.leave().await;
                log(format!(
                    "setup: new Wi-Fi network: {}",
                    if storage::save_network(&name, &password) { "stored" } else { "NOT stored" }
                ));
                (self.network, self.worked) = (Some((name, password)), false);
                page(|p| p.failed = None);
                self.configure();
            }
        }
    }

    async fn join(&mut self) -> bool {
        match with_timeout(Duration::from_secs(20), self.wifi.connect_async()).await {
            Ok(Ok(_)) => {
                if with_timeout(Duration::from_secs(20), address(self.stack)).await.is_ok() {
                    return true;
                }
                log("wifi: joined, but no address".into());
            }
            // Never the whole of it: the network's name is in there.
            Ok(Err(ConnectionError::Failed(info))) => log(format!("wifi: not joined: {:?}", info.reason)),
            Ok(Err(_)) => log("wifi: not joined".into()),
            Err(_) => log("wifi: not joined within 20 s".into()),
        }
        false
    }

    /// Until the network is gone, or something else is wanted.
    async fn stay(&mut self) -> Option<Ask> {
        let set = |up| {
            net::UP.store(up, Relaxed);
            net::SINCE_S.store(Instant::now().as_secs() as u32, Relaxed);
        };
        set(true);
        log(format!("wifi up, {:?} dBm", self.wifi.rssi()));
        let (mut ask, mut why) = (None, None);
        let mut gone = pin!(self.wifi.wait_for_disconnect_async());
        while why.is_none()
            && self.wifi.is_connected()
            && self.stack.config_v4().is_some()
            && net::STAY_OFF_S.load(Relaxed) == 0
        {
            if let Either::First(Ok(info)) = select(gone.as_mut(), Timer::after_millis(500)).await {
                why = Some((info.reason, info.rssi)); // the rest names the network
                break;
            }
            // It is on a network, so a hold has nothing to do here.
            ask = ASK.try_take().filter(|a| matches!(a, Ask::Join(..)));
            if ask.is_some() {
                break;
            }
        }
        set(false);
        log(match why {
            Some((reason, dbm)) => format!("wifi lost: {reason:?}, {dbm} dBm"),
            None => format!("wifi lost: still joined {}", self.wifi.is_connected()),
        });
        ask
    }

    async fn run(mut self) -> ! {
        let mut trying = Instant::now();
        let mut chosen = false;
        loop {
            let trying_s = trying.elapsed().as_secs() as u32;
            if !self.on && setup::comes_up(self.network.is_some(), self.worked, trying_s) {
                self.raise().await;
            }
            // Joining takes the radio away from a phone that has the page open. What was typed there is tried at once.
            let in_use = self.on && !chosen && now_ms().wrapping_sub(USED_MS.load(Relaxed)) < 60_000;
            let mut ask = None;
            if self.network.is_some() && !in_use {
                chosen = false;
                match select(self.join(), ASK.wait()).await {
                    Either::First(true) => {
                        if !self.worked {
                            self.worked = true;
                            storage::save_worked(true);
                        }
                        page(|p| p.failed = None);
                        if self.on {
                            // This starts the radio anew, so it has to join once more.
                            self.on = false;
                            net::SETUP.store(false, Relaxed);
                            log("setup: the Wi-Fi works: setup network off".into());
                            self.configure();
                            continue;
                        }
                        ask = self.stay().await;
                        trying = Instant::now();
                    }
                    Either::First(false) if !self.worked => {
                        page(|p| p.failed = self.network.as_ref().map(|n| n.0.clone()));
                    }
                    Either::First(false) => {}
                    Either::Second(a) => ask = Some(a),
                }
                self.leave().await;
            }
            if ask.is_none() {
                let pause = if self.on { 20 } else { 2 + net::STAY_OFF_S.swap(0, Relaxed) as u64 };
                ask = with_timeout(Duration::from_secs(pause), ASK.wait()).await.ok();
            }
            if let Some(ask) = ask {
                chosen = matches!(ask, Ask::Join(..));
                if chosen {
                    trying = Instant::now();
                }
                self.asked(ask).await;
            }
        }
    }
}

#[embassy_executor::task]
pub async fn radio(radio: Radio) {
    radio.run().await
}

/// Before the setup network is on for the first time, nothing here takes any memory.
pub async fn wait_on() {
    while !net::SETUP.load(Relaxed) {
        Timer::after_millis(300).await;
    }
}

/// Gives phones an address.
#[embassy_executor::task]
pub async fn addresses(stack: Stack<'static>) {
    wait_on().await;
    let (mut rx_meta, mut tx_meta) = ([PacketMetadata::EMPTY; 4], [PacketMetadata::EMPTY; 2]);
    let (mut rx, mut tx, mut buf) = (vec![0; 1200], vec![0; 700], vec![0; 600]);
    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx);
    if socket.bind(67).is_err() {
        return;
    }
    let all = IpEndpoint::new(Ipv4Address::BROADCAST.into(), 68);
    let mut leases = Leases::default();
    loop {
        let Ok((n, _)) = socket.recv_from(&mut buf).await else { continue };
        if let Some(answer) = leases.answer(&buf[..n]) {
            used();
            let _ = socket.send_to(&answer, all).await;
        }
    }
}

/// Every name leads here, so phones open the page by themselves.
#[embassy_executor::task]
pub async fn names(stack: Stack<'static>) {
    wait_on().await;
    let (mut rx_meta, mut tx_meta) = ([PacketMetadata::EMPTY; 8], [PacketMetadata::EMPTY; 8]);
    let (mut rx, mut tx, mut buf) = (vec![0; 1024], vec![0; 1024], vec![0; 512]);
    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx);
    if socket.bind(53).is_err() {
        return;
    }
    loop {
        let Ok((n, from)) = socket.recv_from(&mut buf).await else { continue };
        if let Some(answer) = setup::name_answer(&buf[..n]) {
            let _ = socket.send_to(&answer, from).await;
        }
    }
}
