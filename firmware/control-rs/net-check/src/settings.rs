//! What the C++ firmware keeps in flash (NVS), read from a copy in RAM: nothing here can change the original.

use alloc::{vec, vec::Vec};

use embedded_storage::nor_flash::{ErrorType, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash};
use esp_bootloader_esp_idf::partitions::{
    DataPartitionSubType, PARTITION_TABLE_MAX_LEN, PartitionType, read_partition_table,
};
use esp_hal::flash::Flash;
use esp_nvs::{
    Get, Key, Nvs,
    platform::{Crc, software_crc32},
};

/// A partition's content. The NVS library tidies up when it opens a partition: here, only the copy.
pub struct Copy(pub Vec<u8>);

#[derive(Debug)]
pub struct OutOfRange;

impl NorFlashError for OutOfRange {
    fn kind(&self) -> NorFlashErrorKind {
        NorFlashErrorKind::OutOfBounds
    }
}

impl ErrorType for Copy {
    type Error = OutOfRange;
}

impl ReadNorFlash for Copy {
    const READ_SIZE: usize = 1;

    fn read(&mut self, at: u32, bytes: &mut [u8]) -> Result<(), OutOfRange> {
        let from = self.0.get(at as usize..).and_then(|b| b.get(..bytes.len())).ok_or(OutOfRange)?;
        bytes.copy_from_slice(from);
        Ok(())
    }

    fn capacity(&self) -> usize {
        self.0.len()
    }
}

impl NorFlash for Copy {
    const WRITE_SIZE: usize = 4;
    const ERASE_SIZE: usize = 4096;

    fn erase(&mut self, from: u32, to: u32) -> Result<(), OutOfRange> {
        self.0.get_mut(from as usize..to as usize).ok_or(OutOfRange)?.fill(0xFF);
        Ok(())
    }

    fn write(&mut self, at: u32, bytes: &[u8]) -> Result<(), OutOfRange> {
        let to = self.0.get_mut(at as usize..).and_then(|b| b.get_mut(..bytes.len())).ok_or(OutOfRange)?;
        to.iter_mut().zip(bytes).for_each(|(to, b)| *to &= b);
        Ok(())
    }
}

impl Crc for Copy {
    fn crc32(init: u32, data: &[u8]) -> u32 {
        software_crc32(init, data)
    }
}

pub struct Settings(Nvs<Copy>);

impl Settings {
    /// `None` if there is no such partition, or it can't be read.
    pub fn read(flash: &mut Flash<'_, esp_hal::Blocking>) -> Option<Self> {
        let mut table = [0; PARTITION_TABLE_MAX_LEN];
        let nvs = read_partition_table(flash, &mut table)
            .ok()?
            .find_partition(PartitionType::Data(DataPartitionSubType::Nvs))
            .ok()??;
        let mut words = vec![0u32; nvs.len() as usize / 4];
        flash.read(nvs.offset(), &mut words).ok()?;
        Self::open(words.iter().flat_map(|w| w.to_le_bytes()).collect()).ok()
    }

    fn open(partition: Vec<u8>) -> Result<Self, esp_nvs::error::Error> {
        let size = partition.len();
        Nvs::new(0, size, Copy(partition)).map(Self)
    }

    /// `None` if it was never set, or isn't of this type.
    pub fn get<T>(&mut self, namespace: &str, key: &str) -> Option<T>
    where
        Nvs<Copy>: Get<T>,
    {
        self.0.get(&Key::from_str(namespace), &Key::from_str(key)).ok()
    }

    #[allow(dead_code, reason = "only the network check counts them")]
    pub fn count(&mut self) -> usize {
        self.0.keys().filter(Result::is_ok).count()
    }
}
