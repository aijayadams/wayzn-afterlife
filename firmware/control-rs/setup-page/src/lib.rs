//! What the setup page and the door page need to talk to the door encrypted. A page served over plain HTTP gets no encryption from the
//! browser, but it can run this. Everything goes through [`BUFFER`]: the page writes there, calls, and reads the result.

#![cfg_attr(target_arch = "wasm32", no_std)]

extern crate alloc;

use alloc::vec::Vec;
use core::cell::UnsafeCell;

use door_noise::{Kind, Phone, Seed, Talk};
use sha2::{Digest, Sha256};

/// The door's status is the longest it has to take.
const SIZE: usize = 4096;

/// A page has one thread.
struct Page<T>(UnsafeCell<T>);
// SAFETY: WebAssembly without threads.
unsafe impl<T> Sync for Page<T> {}

static BUFFER: Page<[u8; SIZE]> = Page(UnsafeCell::new([0; SIZE]));
static PHONE: Page<Option<Phone>> = Page(UnsafeCell::new(None));
static TALK: Page<Option<Talk>> = Page(UnsafeCell::new(None));

#[allow(clippy::mut_from_ref)]
fn get<T>(of: &Page<T>) -> &mut T {
    // SAFETY: one thread, and no function here calls another that uses the same one.
    unsafe { &mut *of.0.get() }
}

/// Puts it into the buffer: how long it is, or -1.
fn give(bytes: Option<Vec<u8>>) -> i32 {
    match bytes {
        Some(b) if b.len() <= SIZE => {
            get(&BUFFER)[..b.len()].copy_from_slice(&b);
            b.len() as i32
        }
        _ => -1,
    }
}

fn given(len: usize) -> &'static [u8] {
    get(&BUFFER).get(..len).unwrap_or(&[])
}

#[unsafe(no_mangle)]
pub extern "C" fn buffer() -> *mut u8 {
    BUFFER.0.get().cast()
}

fn begin(kind: Kind) -> i32 {
    let Ok(seed) = Seed::try_from(given(32)) else { return -1 };
    get(&BUFFER)[..256].fill(0);
    let Some((phone, hello)) = Phone::start(seed, kind) else { return -1 };
    *get(&PHONE) = Some(phone);
    give(Some(hello))
}

/// 32 random bytes in, the first message for the door out: to give it a network.
#[unsafe(no_mangle)]
pub extern "C" fn start() -> i32 {
    begin(Kind::Setup)
}

/// To get its key.
#[unsafe(no_mangle)]
pub extern "C" fn start_claim() -> i32 {
    begin(Kind::Claim)
}

/// With its key: that comes after the random bytes.
#[unsafe(no_mangle)]
pub extern "C" fn start_key(len: usize) -> i32 {
    let Some(key) = given(len).get(32..).filter(|key| !key.is_empty()) else { return -1 };
    let key = Sha256::digest(key).into();
    begin(Kind::Key(key))
}

/// The door's answer in: 0 = encrypted from now on.
#[unsafe(no_mangle)]
pub extern "C" fn finish(len: usize) -> i32 {
    *get(&TALK) = get(&PHONE).take().and_then(|p| p.finish(given(len)));
    if get(&TALK).is_some() { 0 } else { -1 }
}

#[unsafe(no_mangle)]
pub extern "C" fn seal(len: usize) -> i32 {
    give(get(&TALK).as_mut().and_then(|t| t.seal(given(len))))
}

#[unsafe(no_mangle)]
pub extern "C" fn open(len: usize) -> i32 {
    give(get(&TALK).as_mut().and_then(|t| t.open(given(len))))
}

#[cfg(target_arch = "wasm32")]
mod alone {
    use core::alloc::{GlobalAlloc, Layout};

    /// Never gives anything back: a page that stays open loads the module anew now and then.
    struct Bump(super::Page<(usize, usize)>);

    // SAFETY: each piece is new, aligned, and inside the memory asked for.
    unsafe impl GlobalAlloc for Bump {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            const PAGE: usize = 65536;
            let (next, end) = super::get(&self.0);
            let at = next.next_multiple_of(layout.align());
            if at + layout.size() > *end {
                let pages = layout.size().div_ceil(PAGE) + 1;
                let old = core::arch::wasm32::memory_grow(0, pages);
                if old == usize::MAX {
                    return core::ptr::null_mut();
                }
                *next = old * PAGE;
                *end = (old + pages) * PAGE;
                let at = *next;
                *next += layout.size();
                return at as *mut u8;
            }
            *next = at + layout.size();
            at as *mut u8
        }
        unsafe fn dealloc(&self, _: *mut u8, _: Layout) {}
    }

    #[global_allocator]
    static HEAP: Bump = Bump(super::Page(core::cell::UnsafeCell::new((0, 0))));

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo) -> ! {
        core::arch::wasm32::unreachable()
    }
}
