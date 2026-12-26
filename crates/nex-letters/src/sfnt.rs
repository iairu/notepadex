//! A font file under another name. GDI finds a font by its name only, and
//! the one to draw with can be a changed copy of an installed one.

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?).into())
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    let word = b.get(at..at.checked_add(4)?)?.try_into().ok()?;
    usize::try_from(u32::from_be_bytes(word)).ok()
}

/// A `name` table that says `name` for all that GDI asks.
fn name_table(name: &str) -> Vec<u8> {
    let texts = [
        (1u16, name),
        (2, "Regular"),
        (3, name),
        (4, name),
        (6, name),
    ];
    let mut records = Vec::new();
    let mut strings = Vec::new();
    for (id, text) in texts {
        let from = strings.len() as u16;
        strings.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        let len = strings.len() as u16 - from;
        // Windows, Unicode, English
        for v in [3, 1, 0x409, id, len, from] {
            records.extend(v.to_be_bytes());
        }
    }
    let count = texts.len() as u16;
    let mut out = Vec::new();
    for v in [0, count, 6 + 12 * count] {
        out.extend(v.to_be_bytes());
    }
    out.extend(records);
    out.extend(strings);
    out
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0, |sum, c| {
        let mut word = [0; 4];
        word[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// Face `index` of `font` as a file of its own, called `name`.
pub fn renamed(font: &[u8], index: u32, name: &str) -> Option<Vec<u8>> {
    let start = if font.get(..4)? == b"ttcf" {
        let index = index as usize;
        if index >= u32_at(font, 8)? {
            return None;
        }
        u32_at(font, 12 + 4 * index)?
    } else {
        0
    };
    let names = name_table(name);
    let mut tables: Vec<([u8; 4], &[u8])> = Vec::new();
    for i in 0..u16_at(font, start.checked_add(4)?)? {
        let r = start + 12 + 16 * i;
        let tag: [u8; 4] = font.get(r..r + 4)?.try_into().ok()?;
        let (at, len) = (u32_at(font, r + 8)?, u32_at(font, r + 12)?);
        // the signature is of the file as it was
        if tag != *b"name" && tag != *b"DSIG" {
            tables.push((tag, font.get(at..at.checked_add(len)?)?));
        }
    }
    tables.push((*b"name", &names));
    tables.sort_by_key(|t| t.0);

    let n = u16::try_from(tables.len()).ok()?;
    let log = n.ilog2() as u16;
    let range = 16u16.checked_shl(log.into())?;
    let mut out = Vec::with_capacity(font.len().min(1 << 25));
    out.extend(font.get(start..start + 4)?);
    for v in [n, range, log, n.checked_mul(16)?.checked_sub(range)?] {
        out.extend(v.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend(tag);
        out.extend(checksum(data).to_be_bytes());
        out.extend(u32::try_from(at).ok()?.to_be_bytes());
        out.extend(u32::try_from(data.len()).ok()?.to_be_bytes());
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend(*data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}
