//! What stays over a power cut: in NVS, under the names and types the Arduino firmware before this one used, so
//! an update from it finds everything.
//!
//! A flash write stops the whole program for up to tens of ms, so nothing is written while the door moves.

use alloc::{string::String, vec, vec::Vec};
use core::cell::RefCell;

use critical_section::Mutex;
use door_logic::settings::{Learned, Settings};
use embedded_storage::nor_flash::{ErrorType, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash};
use esp_bootloader_esp_idf::partitions::{
    DataPartitionSubType, PARTITION_TABLE_MAX_LEN, PartitionType, read_partition_table,
};
use esp_nvs::{
    Get, Key, Nvs, Set,
    platform::{Crc, software_crc32},
};

use crate::{report, say};

/// Words read or written at once, from the stack: flash can't be used with anything in PSRAM, where the heap may put it.
pub const PART: usize = 64;

#[derive(Debug)]
pub struct Failed;

impl NorFlashError for Failed {
    fn kind(&self) -> NorFlashErrorKind {
        NorFlashErrorKind::Other
    }
}

/// The NVS partition in flash. Nothing outside it can be reached.
pub struct Partition {
    at: u32,
    len: u32,
}

impl Partition {
    fn find() -> Option<Self> {
        report::with_flash(|flash| {
            let mut table = [0; PARTITION_TABLE_MAX_LEN];
            let nvs = read_partition_table(flash, &mut table)
                .ok()?
                .find_partition(PartitionType::Data(DataPartitionSubType::Nvs))
                .ok()??;
            Some(Self { at: nvs.offset(), len: nvs.len() })
        })
    }

    fn inside(&self, from: u32, len: usize) -> Result<u32, Failed> {
        let end = from as usize + len;
        if end <= self.len as usize { Ok(self.at + from) } else { Err(Failed) }
    }
}

impl ErrorType for Partition {
    type Error = Failed;
}

impl ReadNorFlash for Partition {
    const READ_SIZE: usize = 4;

    fn read(&mut self, from: u32, bytes: &mut [u8]) -> Result<(), Failed> {
        let at = self.inside(from, bytes.len())?;
        for (at, part) in (at..).step_by(PART * 4).zip(bytes.chunks_mut(PART * 4)) {
            let mut words = [0u32; PART];
            let words = &mut words[..part.len().div_ceil(4)];
            report::with_flash(|flash| flash.read(at, words)).map_err(|_| Failed)?;
            part.iter_mut().zip(words.iter().flat_map(|w| w.to_le_bytes())).for_each(|(to, b)| *to = b);
        }
        Ok(())
    }

    fn capacity(&self) -> usize {
        self.len as usize
    }
}

impl NorFlash for Partition {
    const WRITE_SIZE: usize = 4;
    const ERASE_SIZE: usize = 4096;

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Failed> {
        let at = self.inside(from, to.checked_sub(from).ok_or(Failed)? as usize)?;
        // SAFETY: inside the NVS partition, which only this module writes.
        report::with_flash(|flash| unsafe { flash.erase(at, at + (to - from)) }).map_err(|_| Failed)
    }

    fn write(&mut self, from: u32, bytes: &[u8]) -> Result<(), Failed> {
        let at = self.inside(from, bytes.len())?;
        let (parts, rest) = bytes.as_chunks::<4>();
        if !rest.is_empty() {
            return Err(Failed);
        }
        for (at, part) in (at..).step_by(PART * 4).zip(parts.chunks(PART)) {
            let mut words = [0u32; PART];
            words.iter_mut().zip(part).for_each(|(word, b)| *word = u32::from_le_bytes(*b));
            // SAFETY: as in `erase`.
            report::with_flash(|flash| unsafe { flash.write(at, &words[..part.len()]) }).map_err(|_| Failed)?;
        }
        Ok(())
    }
}

impl Crc for Partition {
    fn crc32(init: u32, data: &[u8]) -> u32 {
        software_crc32(init, data)
    }
}

pub struct Store(Nvs<Partition>);

static STORE: Mutex<RefCell<Option<Store>>> = Mutex::new(RefCell::new(None));

/// False = there is none, or it can't be read.
pub fn open() -> bool {
    let store = Partition::find().and_then(|p| {
        let len = p.len as usize;
        Nvs::new(0, len, p).ok().map(Store)
    });
    let ok = store.is_some();
    critical_section::with(|cs| STORE.replace(cs, store));
    ok
}

fn with<T>(f: impl FnOnce(&mut Store) -> T) -> Option<T> {
    critical_section::with(|cs| STORE.borrow_ref_mut(cs).as_mut().map(f))
}

/// `None` if it was never set, or isn't of this type.
pub fn get<T>(namespace: &str, key: &str) -> Option<T>
where
    Nvs<Partition>: Get<T>,
{
    with(|s| s.0.get(&Key::from_str(namespace), &Key::from_str(key)).ok())?
}

/// Only writes what changed. now: what `get` finds for it, to compare.
fn put<T, U>(namespace: &str, key: &str, value: T) -> bool
where
    T: PartialEq<U>,
    Nvs<Partition>: Set<T> + Get<U>,
{
    let same = get::<U>(namespace, key).is_some_and(|now| value == now);
    let (namespace, key) = (Key::from_str(namespace), Key::from_str(key));
    same || with(|s| s.0.set(&namespace, &key, value).is_ok()) == Some(true)
}

const DOOR: &str = "door";

/// False = something couldn't be written.
pub fn save_settings(s: &Settings) -> bool {
    [
        put::<bool, bool>(DOOR, "auto", s.auto_open),
        put::<bool, bool>(DOOR, "aclose", s.auto_close),
        put::<u32, u32>(DOOR, "hold", s.hold_s),
        put::<bool, bool>(DOOR, "obst", s.obstruction),
        put::<i32, i32>(DOOR, "opento", s.open_counts),
        put::<i32, i32>(DOOR, "etravel", s.expected_travel),
        put::<i32, i32>(DOOR, "stallal", s.stall_allowance),
        // Arduino stores a float as its four bytes.
        put::<&[u8], Vec<u8>>(DOOR, "on2", &s.presence.to_le_bytes()),
        put::<&[u8], Vec<u8>>(DOOR, "occ", &s.occupied.to_le_bytes()),
        put::<u32, u32>(DOOR, "muted", s.muted.into()),
        put::<u32, u32>(DOOR, "cellview", s.view.into()),
        put::<bool, bool>(DOOR, "cutmove", s.move_after_power_cut),
        put::<bool, bool>(DOOR, "needarm", s.need_arm_sensor),
    ]
    .iter()
    .all(|ok| *ok)
}

/// One more start, and how many there have been.
pub fn count_start() -> u32 {
    let starts = get::<u32>(DOOR, "boots").unwrap_or(0).wrapping_add(1);
    put::<u32, u32>(DOOR, "boots", starts);
    starts
}

pub fn save_on(on: bool) -> bool {
    put::<bool, bool>(DOOR, "door_on", on)
}

pub fn save_travel(travel: i32) -> bool {
    put::<i32, i32>(DOOR, "travel", travel)
}

/// `None` = not found yet.
pub fn save_closed(closed: Option<i32>) -> bool {
    put::<i32, i32>(DOOR, "closed", closed.unwrap_or(0))
}

/// How the arm hangs with the panel on it, mg; zeros = not set.
pub fn save_arm(reference: Option<[f32; 3]>) -> bool {
    let bytes: Vec<u8> = reference.unwrap_or_default().iter().flat_map(|v| v.to_le_bytes()).collect();
    put::<&[u8], Vec<u8>>(DOOR, "arm_ref", &bytes)
}

pub fn save_learned(learned: &Learned) -> bool {
    put::<&[u8], Vec<u8>>(DOOR, "learned", &learned.to_bytes())
}

///
/// `enc` = the key was given out encrypted, so it is never taken in plain. Before the key: the old one then only works
/// encrypted should the power go in between.
pub fn save_key(sha: &[u8; 32], md5: &str) -> bool {
    let encrypted = put::<bool, bool>("setup", "enc", true);
    // The update password first: a key that opens the API but not updates would be worse than the old one.
    encrypted && put::<&str, String>("setup", "tmd5", md5) && put::<&[u8], Vec<u8>>("setup", "tsha", sha)
}

/// A new network: not known to work yet.
pub fn save_network(name: &str, password: &str) -> bool {
    save_worked(false) && put::<&str, String>("setup", "ssid", name) && put::<&str, String>("setup", "psk", password)
}

/// Where the log goes; "off" = nowhere.
pub fn save_log(to: &str) -> bool {
    put::<&str, String>("setup", "log", to)
}

/// The network has been joined.
pub fn save_worked(worked: bool) -> bool {
    put::<bool, bool>("setup", "wok", worked)
}

/// The Wi-Fi and the door's key; not how the door was learned.
pub fn forget_setup() -> bool {
    let gone = |key| {
        let (namespace, key) = (Key::from_str("setup"), Key::from_str(key));
        with(|s| match s.0.delete(&namespace, &key) {
            Ok(()) | Err(esp_nvs::error::Error::KeyNotFound | esp_nvs::error::Error::NamespaceNotFound) => true,
            Err(_) => false,
        }) == Some(true)
    };
    // All of them, even if one fails.
    ["ssid", "psk", "wok", "tsha", "tmd5", "enc", "log"].map(gone) == [true; 7]
}

/// Every value there is, as text, except the ones named.
fn all<P: esp_nvs::platform::Platform>(nvs: &mut Nvs<P>, except: &[&str]) -> Option<Vec<String>> {
    let keys: Vec<_> = nvs.typed_entries().collect::<Result<_, _>>().ok()?;
    let mut all = Vec::new();
    for (namespace, key, kind) in keys {
        if except.iter().any(|e| Key::from_str(e) == key) {
            continue;
        }
        // Not all types are readable as one: the first that fits.
        let value = nvs.get::<i32>(&namespace, &key).map(|v| alloc::format!("{v}"));
        let value = value.or_else(|_| nvs.get::<u32>(&namespace, &key).map(|v| alloc::format!("{v}")));
        let value = value.or_else(|_| nvs.get::<u8>(&namespace, &key).map(|v| alloc::format!("{v}")));
        let value = value.or_else(|_| nvs.get::<String>(&namespace, &key));
        let value = value.or_else(|_| nvs.get::<Vec<u8>>(&namespace, &key).map(|v| alloc::format!("{v:?}")));
        let value = value.unwrap_or_else(|e| alloc::format!("{e:?}"));
        all.push(alloc::format!("{namespace:?} {key:?} {kind:?} {value}"));
    }
    all.sort();
    Some(all)
}

/// Before this program writes to the store for the first time: makes the changes in a copy in RAM, looks whether
/// everything else is still the same there, and keeps the original in spare flash. Values are never logged.
pub fn rehearse() -> bool {
    use crate::settings::Copy;
    let Some(mut p) = Partition::find() else { return false };
    let mut bytes = vec![0; p.len as usize];
    if p.read(0, &mut bytes).is_err() || !backup(&bytes) {
        return false;
    }
    let len = bytes.len();
    let Ok(mut nvs) = Nvs::new(0, len, Copy(bytes)) else { return false };
    let changed = ["hold", "on2", "auto"];
    let Some(before) = all(&mut nvs, &changed) else { return false };
    let door = Key::from_str(DOOR);
    // Often enough to fill pages and make it tidy up.
    for i in 0..300u32 {
        let float = (i as f32).to_le_bytes();
        let ok = nvs.set(&door, &Key::from_str("hold"), i).is_ok()
            && nvs.set(&door, &Key::from_str("on2"), &float[..]).is_ok()
            && nvs.set(&door, &Key::from_str("auto"), i % 2 == 0).is_ok();
        if !ok {
            say!("      store: change {i} failed");
            return false;
        }
    }
    let Ok(mut nvs) = Nvs::new(0, len, nvs.into_inner()) else { return false };
    let after = all(&mut nvs, &changed);
    let hold = nvs.get::<u32>(&door, &Key::from_str("hold"));
    say!(
        "      store: {} other values before, {:?} after 900 changes in RAM",
        before.len(),
        after.as_ref().map(Vec::len)
    );
    after == Some(before) && hold == Ok(299) && rehearse_new(len)
}

/// On a new board there is nothing at all yet: erased flash.
fn rehearse_new(len: usize) -> bool {
    use crate::settings::Copy;
    let (door, key) = (Key::from_str(DOOR), Key::from_str("boots"));
    let Ok(mut nvs) = Nvs::new(0, len, Copy(vec![0xFF; len])) else { return false };
    let empty = nvs.get::<u32>(&door, &key).is_err();
    let written = nvs.set(&door, &key, 1u32).is_ok() && nvs.set(&door, &key, 2u32).is_ok();
    let Ok(mut nvs) = Nvs::new(0, len, nvs.into_inner()) else { return false };
    let found = nvs.get::<u32>(&door, &key);
    say!("      a new store: empty {empty}, written {written}, then {found:?}");
    empty && written && found == Ok(2)
}

/// 1 MB into the `spiffs` partition, which nothing uses.
fn backup(bytes: &[u8]) -> bool {
    let words: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
    report::with_flash(|flash| {
        let mut table = [0; PARTITION_TABLE_MAX_LEN];
        let spiffs = read_partition_table(flash, &mut table)
            .ok()?
            .find_partition(PartitionType::Data(DataPartitionSubType::Spiffs))
            .ok()??;
        let at = spiffs.offset() + 0x10_0000;
        if 0x10_0000 + bytes.len() > spiffs.len() as usize {
            return None;
        }
        // SAFETY: inside the spiffs partition, which holds no code and no data of this program.
        unsafe { flash.erase(at, at + bytes.len() as u32).and_then(|()| flash.write(at, &words)) }.ok()?;
        let mut back = vec![0u32; words.len()];
        flash.read(at, &mut back).ok()?;
        (back == words).then_some(())
    })
    .is_some()
}
