//! The time of day, for the log: from the router, or else from the internet.

use alloc::format;
use core::cell::Cell;

use critical_section::Mutex;
use door_logic::clock::{answer, question, text};
use embassy_net::{
    IpAddress, IpEndpoint, Stack,
    dns::DnsQueryType,
    udp::{PacketMetadata, UdpSocket},
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::rng::Rng;

use crate::shared::log;

const SERVER: &str = "pool.ntp.org";
const PORT: u16 = 123;

/// When this program started, ms since 1970. `None` = not known yet.
static STARTED: Mutex<Cell<Option<u64>>> = Mutex::new(Cell::new(None));

pub fn now() -> Option<u64> {
    critical_section::with(|cs| STARTED.borrow(cs).get()).map(|t| t + Instant::now().as_millis())
}

async fn ask(socket: &UdpSocket<'_>, server: IpAddress) -> Option<u64> {
    let rng = Rng::new();
    let cookie = (rng.random() as u64) << 32 | rng.random() as u64;
    let asked = Instant::now();
    socket.send_to(&question(cookie), IpEndpoint::new(server, PORT)).await.ok()?;
    let mut buf = [0; 128];
    let wait = async {
        loop {
            if let Ok((n, _)) = socket.recv_from(&mut buf).await
                && let Some(time) = answer(&buf[..n], cookie)
            {
                return time;
            }
        }
    };
    let time = with_timeout(Duration::from_secs(3), wait).await.ok()?;
    // Said half way between the question and now.
    Some(time + asked.elapsed().as_millis() / 2)
}

async fn ask_all(stack: Stack<'static>, socket: &UdpSocket<'_>) -> Option<(u64, &'static str)> {
    if let Some(router) = stack.config_v4().and_then(|c| c.gateway)
        && let Some(time) = ask(socket, router.into()).await
    {
        return Some((time, "the router"));
    }
    let found = with_timeout(Duration::from_secs(10), stack.dns_query(SERVER, DnsQueryType::A)).await.ok()?.ok()?;
    Some((ask(socket, *found.first()?).await?, SERVER))
}

#[embassy_executor::task]
pub async fn clock(stack: Stack<'static>) {
    let (mut rx_meta, mut tx_meta) = ([PacketMetadata::EMPTY; 2], [PacketMetadata::EMPTY; 1]);
    let (mut rx, mut tx) = ([0; 128], [0; 64]);
    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx);
    if socket.bind(PORT).is_err() {
        return;
    }
    loop {
        crate::shared::address(stack).await;
        let got = ask_all(stack, &socket).await;
        if let Some((time, from)) = got {
            let started = time.saturating_sub(Instant::now().as_millis());
            let before = critical_section::with(|cs| STARTED.borrow(cs).replace(Some(started)));
            if before.is_none() {
                log(format!("clock: {} from {from}", text(time)));
            }
        }
        Timer::after_secs(if got.is_some() { 3600 } else { 30 }).await;
    }
}
