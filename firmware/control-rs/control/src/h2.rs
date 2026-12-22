//! The Thread chip (ESP32-H2, firmware/h2-door): Matter for this door, over a serial line. What the two say is in
//! `door_logic::matter`.

use alloc::format;

use door_logic::matter::{ASK_PAIRING, Lines, OPEN_PAIRING, Said, understand};
use embassy_futures::select::{Either3, select3};
use embassy_time::{Duration, Instant, Timer};
use esp_hal::{
    Async,
    peripherals::{GPIO13, GPIO14, UART1},
    uart::{Config, Uart, UartTx},
};

use crate::shared::{self, MATTER_ASKER, log, shared};

const AGAIN: Duration = Duration::from_secs(5);
const ASK_AGAIN: Duration = Duration::from_secs(30);

async fn send(to: &mut UartTx<'static, Async>, line: &str) {
    for text in [line, "\n"] {
        let mut rest = text.as_bytes();
        while !rest.is_empty() {
            let Ok(n) = to.write_async(rest).await else { return };
            rest = &rest[n..];
        }
    }
}

/// True = it needs the door's state now.
async fn hear(line: &str) -> bool {
    match understand(line) {
        None => {}
        Some(Said::Hello) => {
            log("matter: the Thread radio has started".into());
            return true;
        }
        Some(Said::Command(command)) => {
            log(format!("matter: {} asked", command.name()));
            if shared::ask(MATTER_ASKER, command).await.is_none() {
                log("matter: no answer from the door's loop".into());
            }
        }
        Some(Said::Unknown(what)) => log(format!("matter: unknown command \"{what}\"")),
        // The code itself is never logged.
        Some(Said::Pairing(pairing)) => {
            let open = |p: &Option<_>| p.as_ref().is_some_and(|p: &door_logic::matter::Pairing| p.open);
            let (now, paired) = (open(&pairing), pairing.as_ref().map_or(0, |p| p.fabrics));
            let was = shared(|s| core::mem::replace(&mut s.matter, pairing));
            if open(&was) != now {
                let what = if now { "open for 15 minutes" } else { "closed" };
                log(format!("matter: pairing {what} ({paired} paired)"));
            }
        }
    }
    false
}

/// RX = the chip's TX.
#[embassy_executor::task]
pub async fn h2(uart: UART1<'static>, rx: GPIO13<'static>, tx: GPIO14<'static>) {
    let Ok(uart) = Uart::new(uart, Config::default()) else { return };
    let (mut from, mut to) = uart.with_rx(rx).with_tx(tx).into_async().split();
    let (mut lines, mut part) = (Lines::default(), [0; 64]);
    let (mut told, mut told_at) = (None, Instant::now());
    let mut asked: Option<Instant> = None;
    loop {
        match select3(from.read_async(&mut part), shared::PAIR.wait(), Timer::after_millis(100)).await {
            Either3::First(Ok(n)) => {
                for byte in &part[..n] {
                    if let Some(line) = lines.add(*byte)
                        && hear(&line).await
                    {
                        told = None;
                    }
                }
            }
            // Noise, or too much at once: the next line is good again.
            Either3::First(Err(_)) => Timer::after_millis(1).await,
            Either3::Second(()) => send(&mut to, OPEN_PAIRING).await,
            Either3::Third(()) => {}
        }
        if shared(|s| s.matter.is_none()) && asked.is_none_or(|t| t.elapsed() > ASK_AGAIN) {
            asked = Some(Instant::now());
            send(&mut to, ASK_PAIRING).await;
        }
        // Without a word from the door's loop there is nothing true to say.
        let line = shared(|s| s.status.clone()).map(|s| s.matter_line());
        if let Some(line) = line
            && (told.as_ref() != Some(&line) || told_at.elapsed() >= AGAIN)
        {
            send(&mut to, &line).await;
            (told, told_at) = (Some(line), Instant::now());
        }
    }
}
