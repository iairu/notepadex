//! Documents nobody has looked at for a while, asleep: their text packed
//! (LZ4) in place of the buffer, which takes two to three times the size of
//! the file.
//!
//! Nothing outside has to know. Whatever asks for the text of a document
//! that sleeps wakes it ([`Cell`]): the buffer is made again from the packed
//! text. Its file is not read for that, so it does not matter whether the
//! file changed, was deleted or is on a drive that is gone. What is asked of
//! every document all the time (its length, whether it is modified, its
//! [`TextState`](crate::TextState)) is known without waking it.
//!
//! The undo steps of an edited document are first moved out of its buffer
//! (`document::history`), which then holds nothing but the text it began
//! with: the one made again is the same, down to the anchors of bookmarks and
//! folds.
//!
//! A file that is followed goes on growing while its document sleeps:
//! [`Document::append_asleep`](crate::Document::append_asleep) puts the new
//! text after the packed one.

use std::sync::{Arc, OnceLock};
use text::{Buffer, BufferSnapshot, Rope};

use crate::document::{large::rope_of, new_buffer};

/// The text is packed in blocks of about this many bytes.
const BLOCK: usize = 1 << 20;

/// The text of a sleeping document.
#[derive(Clone)]
pub(crate) struct Packed {
    blocks: Vec<Arc<[u8]>>,
    /// Text added since, too short for a block of its own.
    tail: String,
    cr_breaks: bool,
    pub bytes: usize,
    pub chars: usize,
    pub lines: usize,
}

impl Packed {
    pub fn new(rope: &Rope, cr_breaks: bool) -> Packed {
        let mut blocks = Vec::new();
        let mut block = Vec::with_capacity(BLOCK.min(rope.len()) + 1024);
        let mut pack = |block: &mut Vec<u8>| {
            if !block.is_empty() {
                blocks.push(lz4_flex::compress_prepend_size(block).into());
                block.clear();
            }
        };
        for chunk in rope.chunks() {
            block.extend_from_slice(chunk.as_bytes());
            if block.len() >= BLOCK {
                pack(&mut block);
            }
        }
        pack(&mut block);
        Packed {
            blocks,
            tail: String::new(),
            cr_breaks,
            bytes: rope.len(),
            chars: rope.offset_to_char(rope.len()),
            lines: rope.max_point().row as usize + 1,
        }
    }

    /// The text, unpacked a block at a time.
    pub fn rope(&self) -> Rope {
        let blocks = self.blocks.iter().map(|block| {
            let block = lz4_flex::decompress_size_prepended(block);
            let block = block.expect("packed by Packed::new");
            String::from_utf8(block).expect("packed from a str")
        });
        let tail = std::iter::once(self.tail.clone());
        rope_of(self.bytes, blocks.chain(tail))
    }

    /// Hands out the text piece by piece.
    pub fn read(&self, mut piece: impl FnMut(&[u8])) {
        for block in &self.blocks {
            let block = lz4_flex::decompress_size_prepended(block);
            piece(&block.expect("packed by Packed::new"));
        }
        piece(self.tail.as_bytes());
    }

    /// Puts `text` after what there is.
    fn append(&mut self, text: &str) {
        self.bytes += text.len();
        self.chars += text.chars().count();
        self.lines += text.bytes().filter(|b| *b == b'\n').count();
        self.tail.push_str(text);
        if self.tail.len() >= BLOCK {
            let packed = lz4_flex::compress_prepend_size(self.tail.as_bytes());
            self.blocks.push(packed.into());
            self.tail = String::new();
        }
    }

    /// How much memory it takes.
    pub fn size(&self) -> usize {
        self.blocks.iter().map(|b| b.len()).sum::<usize>() + self.tail.capacity()
    }
}

/// The buffer of a document, or its packed text until somebody asks for it.
pub(crate) struct Cell {
    buffer: OnceLock<Buffer>,
    /// Kept when the document was only read since, to sleep again at once.
    packed: Option<Arc<Packed>>,
    /// The clock of the buffer: it goes on where it was, so that the
    /// numbers of undo steps are never used twice.
    clock: Option<clock::Lamport>,
}

impl Cell {
    pub fn new(buffer: Buffer) -> Cell {
        Cell {
            buffer: OnceLock::from(buffer),
            packed: None,
            clock: None,
        }
    }

    /// The packed text, while the document sleeps.
    pub fn asleep(&self) -> Option<&Packed> {
        match self.buffer.get() {
            Some(_) => None,
            None => self.packed.as_deref(),
        }
    }

    /// The same, to be kept.
    pub fn asleep_text(&self) -> Option<Arc<Packed>> {
        self.asleep().and(self.packed.clone())
    }

    /// The packed text, awake or not.
    pub fn packed(&self) -> Option<&Arc<Packed>> {
        self.packed.as_ref()
    }

    /// Puts `text` after the packed one. False while the document is awake.
    pub fn append(&mut self, text: &str) -> bool {
        if self.asleep().is_none() {
            return false;
        }
        match self.packed.as_mut().map(Arc::make_mut) {
            Some(packed) => packed.append(text),
            None => return false,
        }
        true
    }

    /// Puts the packed text in place of the buffer, which is returned:
    /// dropping it takes a moment, another thread can do that.
    pub fn sleep(&mut self, packed: Arc<Packed>) -> Option<Buffer> {
        self.packed = Some(packed);
        let buffer = self.buffer.take();
        self.clock = buffer.as_ref().map(|b| b.lamport_clock);
        buffer
    }
}

impl std::ops::Deref for Cell {
    type Target = Buffer;

    fn deref(&self) -> &Buffer {
        self.buffer.get_or_init(|| {
            let packed = self.packed.as_ref().expect("asleep or awake");
            let mut buffer = new_buffer(packed.rope(), packed.cr_breaks);
            if let Some(clock) = self.clock {
                buffer.lamport_clock = clock;
            }
            buffer
        })
    }
}

impl std::ops::DerefMut for Cell {
    fn deref_mut(&mut self) -> &mut Buffer {
        let _ = &**self;
        // the text may change now
        self.packed = None;
        self.buffer.get_mut().expect("just woken")
    }
}

/// The text of a document on its way to sleep: see
/// [`Document::packer`](crate::Document::packer).
pub struct Packer {
    pub(crate) rope: Rope,
    pub(crate) cr_breaks: bool,
    pub(crate) state: crate::TextState,
    /// There already.
    pub(crate) packed: Option<Arc<Packed>>,
}

/// A packed text, for [`Document::sleep`](crate::Document::sleep).
pub struct Bed {
    pub(crate) packed: Arc<Packed>,
    pub(crate) state: crate::TextState,
}

impl Packer {
    /// Packs the text. This takes a moment for a long one, and may be done
    /// on another thread.
    pub fn pack(self) -> Bed {
        Bed {
            packed: self
                .packed
                .unwrap_or_else(|| Arc::new(Packed::new(&self.rope, self.cr_breaks))),
            state: self.state,
        }
    }
}

/// What a document that fell asleep no longer needs. Dropping it takes a
/// moment for a long text: best done on another thread.
#[allow(dead_code)]
pub struct Bedding(pub(crate) Option<Buffer>, pub(crate) Option<BufferSnapshot>);
