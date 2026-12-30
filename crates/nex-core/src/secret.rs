//! The one type for what must not lie about in memory: keys and passwords.
//!
//! A [`Secret`] is overwritten when it is dropped, does not show itself in
//! messages, and compares without telling how much was right. On the desktop
//! its bytes are in pages that the system keeps out of the swap file (and, on
//! Linux, out of core dumps). Where the system refuses that, because it
//! allows a program only so much, the secret is still overwritten.
//!
//! [`Key`] is one of 32 bytes. What is made of a secret for a moment (its
//! text in hex, a buffer that is read into) goes into a [`Wiped`], or is
//! overwritten with [`wipe`].
//!
//! What this cannot do: a program of the same user that may read the memory
//! of others can read a secret while it is there.

use std::ops::{Deref, DerefMut};

/// Overwrites `bytes`, also when nothing reads them any more.
pub fn wipe(bytes: &mut [u8]) {
    for b in bytes {
        // SAFETY: a valid reference to a byte
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

/// Overwrites a text, and what its buffer held after it.
pub fn wipe_text(text: &mut String) {
    let mut bytes = std::mem::take(text).into_bytes();
    let room = bytes.capacity();
    // (no other allocation: the room is there)
    bytes.resize(room, 0);
    wipe(&mut bytes);
}

/// Bytes that are overwritten when they are dropped. They may be in the swap
/// file: for a moment only.
#[derive(Default)]
pub struct Wiped(pub Vec<u8>);

impl Wiped {
    pub fn text(text: String) -> Wiped {
        Wiped(text.into_bytes())
    }

    /// "" when it is no text.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
}

impl Deref for Wiped {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Wiped {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// See the module.
pub struct Secret(room::Room);

impl Secret {
    /// A copy of `bytes`. Who has those overwrites them.
    pub fn new(bytes: &[u8]) -> Secret {
        let mut room = room::Room::new(bytes.len());
        room.bytes_mut().copy_from_slice(bytes);
        Secret(room)
    }

    /// Takes a text, which is overwritten.
    pub fn take(text: &mut String) -> Secret {
        let secret = Secret::new(text.as_bytes());
        wipe_text(text);
        secret
    }

    pub fn bytes(&self) -> &[u8] {
        self.0.bytes()
    }

    /// "" when it is no text.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(self.bytes()).unwrap_or_default()
    }

    /// Whether the system keeps it out of the swap file.
    pub fn is_kept_in_memory(&self) -> bool {
        self.0.is_locked()
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Secret {
        Secret::new(text.as_bytes())
    }
}

impl From<String> for Secret {
    fn from(mut text: String) -> Secret {
        Secret::take(&mut text)
    }
}

impl Clone for Secret {
    fn clone(&self) -> Secret {
        Secret::new(self.bytes())
    }
}

impl PartialEq for Secret {
    fn eq(&self, other: &Secret) -> bool {
        let (a, b) = (self.bytes(), other.bytes());
        let differ = a.iter().zip(b).fold(0, |d, (a, b)| d | (a ^ b));
        a.len() == b.len() && std::hint::black_box(differ) == 0
    }
}

impl Eq for Secret {}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// A key of 32 bytes: a [`Secret`] of that length.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Key(Secret);

impl Key {
    /// Takes the bytes, and overwrites them where they were.
    pub fn take(bytes: &mut [u8; 32]) -> Key {
        let mut key = Key::zero();
        key.copy_from_slice(bytes);
        wipe(bytes);
        key
    }

    /// None when there are not 32.
    pub fn from_slice(bytes: &[u8]) -> Option<Key> {
        (bytes.len() == 32).then(|| Key(Secret::new(bytes)))
    }

    /// A new one; none when the system has no random numbers.
    pub fn random() -> Option<Key> {
        let mut key = Key::zero();
        getrandom::fill(&mut *key).ok()?;
        Some(key)
    }

    /// To be written into.
    pub fn zero() -> Key {
        Key(Secret(room::Room::new(32)))
    }

    /// Another key that follows from this one, which cannot be found from it.
    pub fn derive(&self, what: &[u8]) -> Key {
        use hmac::{Hmac, KeyInit, Mac};
        let mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(&**self);
        let mut mac = mac.expect("any length is a key");
        mac.update(what);
        let mut out: [u8; 32] = mac.finalize().into_bytes().into();
        Key::take(&mut out)
    }
}

impl Deref for Key {
    type Target = [u8; 32];

    fn deref(&self) -> &[u8; 32] {
        self.0.bytes().try_into().expect("made with 32 bytes")
    }
}

impl DerefMut for Key {
    fn deref_mut(&mut self) -> &mut [u8; 32] {
        let bytes = self.0 .0.bytes_mut();
        bytes.try_into().expect("made with 32 bytes")
    }
}

/// Room in pages that stay in memory. The pages are never given back: a page
/// that is unlocked would unlock it for all secrets in it.
#[cfg(all(any(unix, windows), not(miri)))]
mod room {
    use std::alloc::{alloc_zeroed, handle_alloc_error, Layout};
    use std::ptr::NonNull;
    use std::sync::{Mutex, MutexGuard};

    /// A multiple of the size of a page on all systems (16 KB on a Mac).
    const PAGE: usize = 16 << 10;
    /// Secrets take a multiple of this.
    const SLOT: usize = 32;
    const SLOTS: usize = PAGE / SLOT;

    struct Page {
        start: NonNull<u8>,
        /// How many slots there are: a long secret has pages of its own.
        slots: usize,
        used: Vec<bool>,
        locked: bool,
    }

    // SAFETY: the pages belong to all threads; who has a room of them is
    // the only one to use it
    unsafe impl Send for Page {}

    static PAGES: Mutex<Vec<Page>> = Mutex::new(Vec::new());

    fn pages() -> MutexGuard<'static, Vec<Page>> {
        PAGES.lock().unwrap_or_else(|e| e.into_inner())
    }

    impl Page {
        fn new(slots: usize) -> Page {
            let slots = slots.next_multiple_of(SLOTS);
            let size = slots * SLOT;
            let layout = Layout::from_size_align(size, PAGE).expect("a small multiple of a page");
            // SAFETY: the size is not 0
            let start = NonNull::new(unsafe { alloc_zeroed(layout) });
            let start = start.unwrap_or_else(|| handle_alloc_error(layout));
            Page {
                start,
                slots,
                used: vec![false; slots],
                locked: lock(start, size),
            }
        }

        /// The first of `count` free slots next to each other.
        fn free(&self, count: usize) -> Option<usize> {
            let mut run = 0;
            for (i, used) in self.used.iter().enumerate() {
                run = if *used { 0 } else { run + 1 };
                if run == count {
                    return Some(i + 1 - count);
                }
            }
            None
        }
    }

    #[cfg(unix)]
    fn lock(start: NonNull<u8>, size: usize) -> bool {
        // SAFETY: the pages are ours, and whole
        unsafe {
            #[cfg(target_os = "linux")]
            libc::madvise(start.as_ptr().cast(), size, libc::MADV_DONTDUMP);
            libc::mlock(start.as_ptr().cast(), size) == 0
        }
    }

    #[cfg(windows)]
    fn lock(start: NonNull<u8>, size: usize) -> bool {
        // SAFETY: the pages are ours, and whole
        unsafe { windows_sys::Win32::System::Memory::VirtualLock(start.as_ptr().cast(), size) != 0 }
    }

    pub struct Room {
        start: NonNull<u8>,
        len: usize,
        locked: bool,
    }

    // SAFETY: a room belongs to its secret alone, as a Box would
    unsafe impl Send for Room {}
    // SAFETY: it is only written through `&mut`
    unsafe impl Sync for Room {}

    fn slots_of(len: usize) -> usize {
        len.div_ceil(SLOT).max(1)
    }

    impl Room {
        /// All zeros.
        pub fn new(len: usize) -> Room {
            let count = slots_of(len);
            let mut pages = pages();
            let found =
                (pages.iter().enumerate()).find_map(|(p, page)| Some((p, page.free(count)?)));
            let (p, first) = found.unwrap_or_else(|| {
                pages.push(Page::new(count));
                (pages.len() - 1, 0)
            });
            let page = &mut pages[p];
            page.used[first..first + count].fill(true);
            Room {
                // SAFETY: the slot is in the page
                start: unsafe { page.start.add(first * SLOT) },
                len,
                locked: page.locked,
            }
        }

        pub fn bytes(&self) -> &[u8] {
            // SAFETY: `len` bytes from `start` on are this room's, and were
            // written (with zeros) before
            unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.len) }
        }

        pub fn bytes_mut(&mut self) -> &mut [u8] {
            // SAFETY: as above, and nobody else has them
            unsafe { std::slice::from_raw_parts_mut(self.start.as_ptr(), self.len) }
        }

        pub fn is_locked(&self) -> bool {
            self.locked
        }
    }

    impl Drop for Room {
        fn drop(&mut self) {
            super::wipe(self.bytes_mut());
            let mut pages = pages();
            let at = self.start.as_ptr() as usize;
            let page = pages.iter_mut().find(|p| {
                let start = p.start.as_ptr() as usize;
                (start..start + p.slots * SLOT).contains(&at)
            });
            if let Some(page) = page {
                let first = (at - page.start.as_ptr() as usize) / SLOT;
                page.used[first..first + slots_of(self.len)].fill(false);
            }
        }
    }
}

/// A browser has no swap file that a page knows of.
#[cfg(any(not(any(unix, windows)), miri))]
mod room {
    pub struct Room(Box<[u8]>);

    impl Room {
        pub fn new(len: usize) -> Room {
            Room(vec![0; len].into())
        }

        pub fn bytes(&self) -> &[u8] {
            &self.0
        }

        pub fn bytes_mut(&mut self) -> &mut [u8] {
            &mut self.0
        }

        pub fn is_locked(&self) -> bool {
            false
        }
    }

    impl Drop for Room {
        fn drop(&mut self) {
            super::wipe(&mut self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_have_rooms_of_their_own() {
        let texts: Vec<String> = (0..2_000).map(|n| format!("{n}").repeat(n % 90)).collect();
        let mut all: Vec<Secret> = texts.iter().map(|t| Secret::from(t.as_str())).collect();
        // some go, and others come in their place
        for i in (0..texts.len()).step_by(3) {
            all[i] = Secret::from(texts[i].as_str());
        }
        let long = "x".repeat(100_000);
        assert_eq!(Secret::from(long.as_str()).as_str(), long);
        for (secret, text) in all.iter().zip(&texts) {
            assert_eq!(secret.as_str(), text);
        }
    }

    #[test]
    fn they_are_compared_and_never_shown() {
        let a = Secret::from("FAKE SECRET");
        assert_eq!(a, a.clone());
        assert_ne!(a, Secret::from("FAKE SECRE"));
        assert_ne!(a, Secret::from("fAKE SECRET"));
        assert!(!format!("{a:?} {:?}", Key::zero()).contains("FAKE"));
    }

    #[test]
    fn what_a_key_is_made_of_is_overwritten() {
        let mut bytes = [7; 32];
        let key = Key::take(&mut bytes);
        assert_eq!((bytes, *key), ([0; 32], [7; 32]));
        let mut text = String::from("FAKE SECRET");
        assert_eq!(Secret::take(&mut text).as_str(), "FAKE SECRET");
        assert_eq!(text, "");
        assert_ne!(key.derive(b"a"), key.derive(b"b"));
        assert_ne!(Key::random(), Key::random());
        assert!(Key::from_slice(&[0; 31]).is_none());
    }

    /// What a secret leaves behind is zeros.
    #[test]
    #[cfg(all(any(unix, windows), not(miri)))]
    fn nothing_stays_behind() {
        // so long that the small ones of other tests do not get to its end
        const LONG: usize = 4 << 20;
        let secret = Secret::new(&vec![0xab; LONG]);
        let at = secret.bytes().as_ptr();
        drop(secret);
        // SAFETY: the pages are never given back
        let left = unsafe { std::slice::from_raw_parts(at.add(LONG / 2), LONG / 2) };
        assert!(left.iter().all(|b| *b == 0));
    }

    /// The system keeps them out of the swap file, as it says itself.
    #[test]
    #[cfg(target_os = "linux")]
    fn they_are_locked() {
        let secret = Secret::from("FAKE SECRET");
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let locked = status.lines().find_map(|l| l.strip_prefix("VmLck:"));
        let kb: usize = locked
            .unwrap()
            .trim_end_matches("kB")
            .trim()
            .parse()
            .unwrap();
        assert_eq!(secret.is_kept_in_memory(), kb > 0);
    }
}
