//! What a run found, said on the serial port (J1) and kept in flash, and the way back to the firmware before it.
//!
//! The image arrives as an over-the-air update and never confirms itself, so the bootloader returns to the firmware
//! that was there before at the next restart, whatever the reason for it: the end of the run, a panic or the watchdog.

use core::{
    cell::{Cell, RefCell},
    fmt::{self, Write},
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};

use critical_section::Mutex;
use esp_bootloader_esp_idf::{
    ota::OtaImageState,
    ota_updater::OtaUpdater,
    partitions::{DataPartitionSubType, PARTITION_TABLE_MAX_LEN, PartitionType, read_partition_table},
};
use esp_hal::{
    flash::{Config, Flash},
    gpio::{Level, Output, OutputConfig},
    peripherals::{FLASH, GPIO8, LP_WDT},
    time::Instant,
};

/// The report's size in flash, at the start of the `spiffs` partition (which nothing else uses).
pub const SIZE: u32 = 2 * 4096;
const LINE: usize = 200;

struct Report {
    flash: Flash<'static, esp_hal::Blocking>,
    at: u32,
    end: u32,
}

/// Set once somebody else feeds the watchdog.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// The start is over: from now on [`say`] neither feeds the watchdog, which would hide that the program is stuck, nor
/// prints to the serial port, which holds up everything for 9 ms per 100 characters.
#[allow(dead_code, reason = "the short checks print to the end")]
pub fn started() {
    RUNNING.store(true, Ordering::Relaxed);
}

/// How often the flash was used. The whole program stands still for each.
static USES: AtomicU32 = AtomicU32::new(0);

#[allow(dead_code, reason = "not every check asks")]
pub fn uses() -> u32 {
    USES.load(Ordering::Relaxed)
}

static REPORT: Mutex<RefCell<Option<Report>>> = Mutex::new(RefCell::new(None));

/// One line, cut off when it is too long.
struct Line {
    text: [u8; LINE],
    len: usize,
}

impl Write for Line {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let n = s.len().min(LINE - 4 - self.len);
        self.text[self.len..][..n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}

impl Report {
    fn add(&mut self, line: &mut Line) {
        // Flash is written in words: spaces fill the last one, before the line's end.
        while line.len % 4 != 3 {
            line.text[line.len] = b' ';
            line.len += 1;
        }
        line.text[line.len] = b'\n';
        let mut words = [0u32; LINE / 4];
        let used = (line.len + 1) / 4;
        for (word, bytes) in words.iter_mut().zip(line.text.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*bytes);
        }
        if self.at + used as u32 * 4 <= self.end {
            USES.fetch_add(1, Ordering::Relaxed);
            // SAFETY: inside the spiffs partition, which holds no code and no data of this program.
            let _ = unsafe { self.flash.write(self.at, &words[..used]) };
            self.at += used as u32 * 4;
        }
    }
}

/// Clears the last report and gives up this image's place: the next restart is the previous firmware's.
#[allow(dead_code, reason = "the firmware itself stays")]
pub fn begin(flash: FLASH<'static>) {
    open(flash);
    let (state, given_up) = with_flash(|flash| {
        let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
        let mut ota = OtaUpdater::new(flash, &mut table).unwrap();
        (ota.current_ota_state(), ota.set_current_ota_state(OtaImageState::Invalid))
    });
    crate::say!("image state was {state:?}, given up: {given_up:?}");
}

/// Clears the last report.
pub fn open(flash: FLASH<'static>) {
    let mut flash = Flash::new(flash, Config::default()).unwrap();
    let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
    let spiffs = read_partition_table(&mut flash, &mut table)
        .unwrap()
        .find_partition(PartitionType::Data(DataPartitionSubType::Spiffs))
        .unwrap()
        .unwrap();
    let at = spiffs.offset();
    // SAFETY: as in `add`.
    unsafe { flash.erase(at, at + SIZE) }.unwrap();

    critical_section::with(|cs| REPORT.replace(cs, Some(Report { flash, at, end: at + SIZE })));
}

/// Lends the flash out, after [`begin`].
#[allow(dead_code, reason = "not every check reads flash")]
pub fn with_flash<T>(f: impl FnOnce(&mut Flash<'static, esp_hal::Blocking>) -> T) -> T {
    USES.fetch_add(1, Ordering::Relaxed);
    critical_section::with(|cs| f(&mut REPORT.borrow_ref_mut(cs).as_mut().unwrap().flash))
}

/// RC_SLOW, which drives the RTC watchdog: about 136 kHz.
pub const SLOW_CLOCK_HZ: u32 = 136_000;

/// Sets the time of the RTC watchdog. `Rwdt::set_timeout` depends on esp-hal's measure of the slow clock, which came
/// out 35 times too long on the ESP32-C5: 60 s was less than 2 s.
pub fn watchdog_ticks(ticks: u32) {
    let wdt = LP_WDT::regs();
    // SAFETY: the key that unlocks the watchdog's registers, a time in ticks, and the lock again.
    unsafe {
        wdt.wdtwprotect().write(|w| w.bits(0x50D8_3AA1));
        // The hardware doubles the first stage's time.
        wdt.wdtconfig(0).write(|w| w.hold().bits(ticks / 2));
        wdt.wdtfeed().write(|w| w.wdt_feed().set_bit());
        wdt.wdtwprotect().write(|w| w.bits(0));
    }
}

/// Restarts the board through the RTC watchdog, which resets the whole chip. After `software_reset` the
/// Arduino firmware did not come back on the network.
pub fn restart() -> ! {
    watchdog_ticks(SLOW_CLOCK_HZ / 5);
    loop {
        core::hint::spin_loop();
    }
}

/// Adds a line to the report, and to the serial port.
pub fn say(args: fmt::Arguments) {
    let mut line = Line { text: [0; LINE], len: 0 };
    let _ = write!(line, "{:5} ms  {args}", Instant::now().duration_since_epoch().as_millis());
    if !RUNNING.load(Ordering::Relaxed) {
        log::info!("{args}");
        watchdog_ticks(10 * SLOW_CLOCK_HZ);
    }
    critical_section::with(|cs| {
        if let Ok(mut report) = REPORT.borrow(cs).try_borrow_mut()
            && let Some(report) = report.as_mut()
        {
            report.add(&mut line);
        }
    });
}

#[macro_export]
macro_rules! say {
    ($($arg:tt)*) => { $crate::report::say(format_args!($($arg)*)) };
}

/// The motor driver asleep, whoever has the pin.
fn driver_asleep() {
    // SAFETY: only turns the pin low; nothing uses it after a call from the panic handler.
    let _ = Output::new(unsafe { GPIO8::steal() }, Level::Low, OutputConfig::default());
}

/// Where else a crash is noted down.
static NOTE: Mutex<Cell<Option<fn(fmt::Arguments)>>> = Mutex::new(Cell::new(None));

#[allow(dead_code, reason = "only the firmware keeps it")]
pub fn note_crashes(with: fn(fmt::Arguments)) {
    critical_section::with(|cs| NOTE.borrow(cs).set(Some(with)));
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    driver_asleep();
    if let Some(note) = critical_section::with(|cs| NOTE.borrow(cs).take()) {
        note(format_args!("{} ms after its start: {info}", Instant::now().duration_since_epoch().as_millis()));
    }
    crate::say!("PANIC {info}");
    restart()
}
