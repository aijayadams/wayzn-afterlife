//! The Thread chip (ESP32-H2, firmware/h2-door): Matter for this door, over a serial line. What the two say is in
//! `door_logic::matter`.
//!
//! For flashing it, `h2 bridge on` on the console opens port 3334 for 10 minutes: whoever connects there gets the chip in
//! its bootloader, and its serial line (`tools/h2-pairing/h2test.py flash`). That one connection isn't encrypted.

use alloc::{format, vec};

use door_logic::matter::{ASK_PAIRING, Forget, LEAVE_THREAD, Lines, Next, OPEN_PAIRING, Said, understand};
use embassy_futures::select::{Either4, select, select4};
use embassy_net::{Stack, tcp::TcpSocket};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, pipe::Pipe};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::{
    Async, Blocking,
    gpio::{DriveMode, Level, Output, OutputConfig},
    peripherals::{GPIO2, GPIO3, GPIO13, GPIO14, UART1},
    uart::{Config, RxConfig, Uart, UartRx, UartTx},
};

use crate::shared::{self, FOR_THREAD, ForThread, MATTER_ASKER, log, shared, to_console};

const AGAIN: Duration = Duration::from_secs(5);
const ASK_AGAIN: Duration = Duration::from_secs(30);
const BRIDGE_PORT: u16 = 3334;
const BRIDGE_OPEN: Duration = Duration::from_secs(600);

/// What the chip says, as it comes in. Its serial port holds 11 ms of it, and the rest of this program can be busy for
/// longer than that.
static HEARD: Pipe<CriticalSectionRawMutex, 4096> = Pipe::new();

/// Runs above everything but the door.
#[embassy_executor::task]
pub async fn listen(from: UartRx<'static, Blocking>) {
    let mut from = from.into_async();
    let mut part = [0; 128];
    loop {
        match from.read_async(&mut part).await {
            // What doesn't fit is lost: nobody has come for 4 KB of it.
            Ok(n) => {
                let mut rest = &part[..n];
                // It takes only as much at once as fits before the end of its ring.
                while !rest.is_empty()
                    && let Ok(n) = HEARD.try_write(rest)
                {
                    rest = &rest[n..];
                }
            }
            // Noise, or too much at once: the next line is good again.
            Err(_) => Timer::after_millis(1).await,
        }
    }
}

/// The serial line to the chip. RX = the chip's TX.
pub fn line(
    uart: UART1<'static>,
    rx: GPIO13<'static>,
    tx: GPIO14<'static>,
) -> Option<(UartRx<'static, Blocking>, UartTx<'static, Blocking>)> {
    // Half of what it can hold: there is time to come and get it.
    let config = Config::default().with_rx(RxConfig::default().with_fifo_full_threshold(64));
    Some(Uart::new(uart, config).ok()?.with_rx(rx).with_tx(tx).split())
}

/// Its two pins that decide how it starts. Low = pulled; otherwise let go, and its own resistors hold them high.
struct Start {
    enable: Output<'static>,
    boot: Output<'static>,
}

impl Start {
    /// Restarts it: into its program, or into its bootloader.
    async fn again(&mut self, bootloader: bool) {
        if bootloader {
            self.boot.set_low();
        }
        self.enable.set_low();
        Timer::after_millis(30).await; // empties the capacitor there
        self.enable.set_high();
        Timer::after_millis(60).await;
        self.boot.set_high();
    }
}

/// Everything between a computer and the chip's bootloader, until one of them is gone.
async fn carry(socket: &mut TcpSocket<'_>, to: &mut UartTx<'static, Async>) {
    let (mut net_from, mut net_to) = socket.split();
    let there = async {
        let mut part = [0; 512];
        while let Ok(n @ 1..) = net_from.read(&mut part).await {
            send_bytes(to, &part[..n]).await;
        }
    };
    let back = async {
        let mut part = [0; 256];
        loop {
            let n = HEARD.read(&mut part).await;
            let mut rest = &part[..n];
            while !rest.is_empty() {
                let Ok(n @ 1..) = net_to.write(rest).await else { return };
                rest = &rest[n..];
            }
        }
    };
    select(there, back).await;
}

/// The way to flash it, until it is closed or its time is over. Meanwhile it gets no word of the door, and says so itself
/// after 15 s.
async fn bridge(stack: Stack<'static>, to: &mut UartTx<'static, Async>, start: &mut Start) {
    to_console(format!(
        "h2 bridge on, port {BRIDGE_PORT}, for 10 minutes: connecting puts the radio in its bootloader"
    ));
    log("matter: the way to flash the Thread radio is open".into());
    let (mut rx, mut tx) = (vec![0; 4096], vec![0; 2048]);
    let closed = async {
        loop {
            match FOR_THREAD.receive().await {
                ForThread::Bridge(false) => return,
                _ => to_console("h2: the bridge is open (h2 bridge off)".into()),
            }
        }
    };
    let connections = async {
        loop {
            let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
            socket.set_keep_alive(Some(Duration::from_secs(5)));
            socket.set_timeout(Some(Duration::from_secs(20)));
            socket.set_nagle_enabled(false);
            if socket.accept(BRIDGE_PORT).await.is_err() {
                Timer::after_millis(100).await;
                continue;
            }
            HEARD.clear();
            start.again(true).await;
            to_console("h2 bridge: connected, the radio is in its bootloader".into());
            carry(&mut socket, to).await;
            socket.close();
            let _ = with_timeout(Duration::from_secs(1), socket.flush()).await;
            start.again(false).await;
            to_console("h2 bridge: the connection is gone, the radio starts again".into());
        }
    };
    let _ = with_timeout(BRIDGE_OPEN, select(closed, connections)).await;
    start.again(false).await;
    to_console("h2 bridge off".into());
    log("matter: the way to flash the Thread radio is closed".into());
}

async fn send_bytes(to: &mut UartTx<'static, Async>, mut rest: &[u8]) {
    while !rest.is_empty() {
        let Ok(n) = to.write_async(rest).await else { return };
        rest = &rest[n..];
    }
}

async fn send(to: &mut UartTx<'static, Async>, line: &str) {
    send_bytes(to, line.as_bytes()).await;
    send_bytes(to, b"\n").await;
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

#[embassy_executor::task]
pub async fn h2(
    to: UartTx<'static, Blocking>,
    enable: GPIO3<'static>,
    boot: GPIO2<'static>,
    stack: Option<Stack<'static>>,
) {
    let mut to = to.into_async();
    let pulled = OutputConfig::default().with_drive_mode(DriveMode::OpenDrain);
    let mut start =
        Start { enable: Output::new(enable, Level::High, pulled), boot: Output::new(boot, Level::High, pulled) };
    let (mut lines, mut part) = (Lines::default(), [0; 64]);
    let (mut told, mut told_at) = (None, Instant::now());
    let mut asked: Option<Instant> = None;
    let mut watched = false;
    let mut forget: Option<Forget> = None;
    let mut open_next = false;
    loop {
        let heard =
            select4(HEARD.read(&mut part), shared::TELL_THREAD.wait(), FOR_THREAD.receive(), Timer::after_millis(100));
        let mut next = None;
        match heard.await {
            Either4::First(n) => {
                for byte in &part[..n] {
                    let Some(line) = lines.add(*byte) else { continue };
                    // Not what repeats every 5 s, and not its pairing code.
                    if watched && !line.contains("door set ") && !line.contains("door: pairing ") {
                        to_console(format!("h2| {line}"));
                    }
                    if let Some(f) = &mut forget
                        && next.is_none()
                    {
                        next = f.hear(Instant::now().as_millis(), &line);
                    }
                    if hear(&line).await {
                        told = None;
                        if core::mem::take(&mut open_next) {
                            send(&mut to, OPEN_PAIRING).await;
                        }
                    }
                }
            }
            Either4::Second(line) => send(&mut to, line).await,
            Either4::Third(ForThread::Line(line)) => send(&mut to, &line).await,
            Either4::Third(ForThread::Restart) => start.again(false).await,
            Either4::Third(ForThread::Watch(on)) => watched = on,
            Either4::Third(ForThread::Forget) => {
                log("matter: forgetting every pairing".into());
                next = Some(forget.insert(Forget::default()).start(Instant::now().as_millis()));
            }
            Either4::Third(ForThread::Bridge(true)) => match stack {
                Some(stack) => {
                    bridge(stack, &mut to, &mut start).await;
                    (lines, told, asked, forget) = (Lines::default(), None, None, None);
                }
                None => to_console("h2 bridge: no network".into()),
            },
            Either4::Third(ForThread::Bridge(false)) => to_console("h2 bridge: it isn't open".into()),
            Either4::Fourth(()) => next = forget.as_mut().and_then(|f| f.wait(Instant::now().as_millis())),
        }
        match next {
            None => {}
            Some(Next::Ask(line)) => send(&mut to, &line).await,
            Some(Next::StartOver) => {
                log("matter: every pairing is forgotten".into());
                for line in LEAVE_THREAD {
                    send(&mut to, line).await;
                    Timer::after_millis(1500).await;
                }
                // Also if that got lost. What it said until now is about the start before this one.
                start.again(false).await;
                HEARD.clear();
                (lines, forget, open_next) = (Lines::default(), None, true);
            }
            Some(Next::GiveUp) => {
                log("matter: the pairings are NOT all forgotten: the Thread radio doesn't answer".into());
                forget = None;
            }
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
