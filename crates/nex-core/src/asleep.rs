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
//! Only a document that was not edited since it was opened sleeps: the new
//! buffer is then the same as the old one, down to the anchors of bookmarks
//! and folds, and there is no undo history to lose.

use std::sync::{Arc, OnceLock};
use text::{Buffer, BufferId, LineEnding, ReplicaId, Rope};

/// The text is packed in blocks of about this many bytes.
const BLOCK: usize = 1 << 20;

/// A buffer over `text`, as every document begins with.
pub(crate) fn new_buffer(text: &str, cr_breaks: bool) -> Buffer {
    let mut buffer = Buffer::new_normalized(
        ReplicaId::LOCAL,
        BufferId::new(1).expect("1 is a valid buffer id"),
        LineEnding::Unix,
        Rope::from(text),
    );
    // Notepad++ keeps every line break as typed or loaded.
    buffer.set_keep_line_endings(!cr_breaks);
    // Undo steps are grouped by what was typed, not by timing.
    buffer.set_group_interval(std::time::Duration::ZERO);
    buffer
}

/// The text of a sleeping document.
pub(crate) struct Packed {
    blocks: Vec<Vec<u8>>,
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
                let mut packed = lz4_flex::compress_prepend_size(block);
                packed.shrink_to_fit();
                blocks.push(packed);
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
            cr_breaks,
            bytes: rope.len(),
            chars: rope.offset_to_char(rope.len()),
            lines: rope.max_point().row as usize + 1,
        }
    }

    fn text(&self) -> String {
        let mut text = Vec::with_capacity(self.bytes);
        for block in &self.blocks {
            let block = lz4_flex::decompress_size_prepended(block);
            text.extend_from_slice(&block.expect("packed by Packed::new"));
        }
        String::from_utf8(text).expect("packed from a str")
    }

    /// How much memory it takes.
    pub fn size(&self) -> usize {
        self.blocks.iter().map(Vec::len).sum()
    }
}

/// The buffer of a document, or its packed text until somebody asks for it.
pub(crate) struct Cell {
    buffer: OnceLock<Buffer>,
    /// Kept when the document was only read since, to sleep again at once.
    packed: Option<Arc<Packed>>,
}

impl Cell {
    pub fn new(buffer: Buffer) -> Cell {
        Cell {
            buffer: OnceLock::from(buffer),
            packed: None,
        }
    }

    /// The packed text, while the document sleeps.
    pub fn asleep(&self) -> Option<&Packed> {
        match self.buffer.get() {
            Some(_) => None,
            None => self.packed.as_deref(),
        }
    }

    /// The packed text, awake or not.
    pub fn packed(&self) -> Option<&Arc<Packed>> {
        self.packed.as_ref()
    }

    /// Puts the packed text in place of the buffer, which is returned:
    /// dropping it takes a moment, another thread can do that.
    pub fn sleep(&mut self, packed: Arc<Packed>) -> Option<Buffer> {
        self.packed = Some(packed);
        self.buffer.take()
    }
}

impl std::ops::Deref for Cell {
    type Target = Buffer;

    fn deref(&self) -> &Buffer {
        self.buffer.get_or_init(|| {
            let packed = self.packed.as_ref().expect("asleep or awake");
            new_buffer(&packed.text(), packed.cr_breaks)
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
pub struct Bedding(pub(crate) Option<Buffer>);
