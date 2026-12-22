//! What a run found, kept in flash for the C++ firmware to print (console: `rust log`), and the way back to it.
//!
//! The image arrives as an over-the-air update and never confirms itself, so the bootloader returns to the firmware
//! that was there before at the next restart, whatever the reason for it: the end of the run, a panic or the watchdog.

use core::{
    cell::RefCell,
    fmt::{self, Write},
};

use critical_section::Mutex;
use esp_bootloader_esp_idf::{
    ota::OtaImageState,
    ota_updater::OtaUpdater,
    partitions::{DataPartitionSubType, PARTITION_TABLE_MAX_LEN, PartitionType, read_partition_table},
};
use esp_hal::{
    flash::{Config, Flash},
    peripherals::FLASH,
};

/// The report's size in flash, at the start of the `spiffs` partition (which nothing else uses).
const SIZE: u32 = 2 * 4096;
const LINE: usize = 200;

struct Report {
    flash: Flash<'static, esp_hal::Blocking>,
    at: u32,
    end: u32,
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
            // SAFETY: inside the spiffs partition, which holds no code and no data of this program.
            let _ = unsafe { self.flash.write(self.at, &words[..used]) };
            self.at += used as u32 * 4;
        }
    }
}

/// Clears the last report and gives up this image's place: the next restart is the previous firmware's.
pub fn begin(flash: FLASH<'static>) {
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

    let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
    let mut ota = OtaUpdater::new(&mut flash, &mut table).unwrap();
    let state = ota.current_ota_state();
    let given_up = ota.set_current_ota_state(OtaImageState::Invalid);
    critical_section::with(|cs| REPORT.replace(cs, Some(Report { flash, at, end: at + SIZE })));
    crate::say!("image state was {state:?}, given up: {given_up:?}");
}

/// Adds a line to the report, and to the serial port.
pub fn say(args: fmt::Arguments) {
    let mut line = Line { text: [0; LINE], len: 0 };
    let _ = line.write_fmt(args);
    log::info!("{args}");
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

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    crate::driver_asleep();
    crate::say!("PANIC {info}");
    esp_hal::system::software_reset()
}
