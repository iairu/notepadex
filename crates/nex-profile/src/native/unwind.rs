//! Who called whom, worked out from a copy of a thread's registers and
//! stack and from what its programs say about their functions.

use framehop::{CacheNative, ExplicitModuleSectionInfo, Module, UnwindRegsNative, UnwinderNative};
use object::{Object as _, ObjectSection as _};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

/// The most calls in a stack.
const DEEP: usize = 512;

/// A part of a program: its name, where it is and its bytes.
type Section = (String, u64, Arc<[u8]>);

/// Where a program wants to be in memory, and the parts that say how its
/// functions leave the stack.
#[derive(Default, Clone)]
pub struct Sections {
    base: u64,
    parts: Vec<Section>,
}

impl Sections {
    pub fn read(path: &Path) -> Option<Sections> {
        let data = object::ReadCache::new(std::fs::File::open(path).ok()?);
        // (a program for two kinds of Mac is two in one file)
        let (start, size) = super::symbols::own_part(&data)?;
        let file = object::File::parse(data.range(start, size)).ok()?;
        // code is looked at only where its own tables leave something out
        let code = !matches!(file.format(), object::BinaryFormat::Elf);
        let parts = file.sections().filter_map(|s| {
            let name = s.name().ok()?;
            let wanted = match name {
                ".text" => code,
                ".pdata" | ".rdata" | ".xdata" | ".eh_frame" | ".eh_frame_hdr" => true,
                "__text" | "__stubs" | "__stub_helper" | "__unwind_info" | "__eh_frame" => true,
                _ => false,
            };
            let bytes = wanted.then(|| s.data().ok())??;
            Some((name.to_string(), s.address(), bytes.into()))
        });
        Some(Sections {
            base: super::symbols::base(&file),
            parts: parts.collect(),
        })
    }

    /// The program `name` as it is at `place` in memory.
    pub fn module(&self, name: String, place: Range<u64>) -> Module<Arc<[u8]>> {
        let mut info = ExplicitModuleSectionInfo {
            base_svma: self.base,
            ..Default::default()
        };
        for (name, at, bytes) in &self.parts {
            let range = Some(*at..*at + bytes.len() as u64);
            let bytes = Some(bytes.clone());
            match name.as_str() {
                ".text" | "__text" => (info.text_svma, info.text) = (range, bytes),
                ".pdata" => info.pdata = bytes,
                ".rdata" => (info.rdata_svma, info.rdata) = (range, bytes),
                ".xdata" => (info.xdata_svma, info.xdata) = (range, bytes),
                ".eh_frame" | "__eh_frame" => {
                    (info.eh_frame_svma, info.eh_frame) = (range, bytes);
                }
                ".eh_frame_hdr" => (info.eh_frame_hdr_svma, info.eh_frame_hdr) = (range, bytes),
                "__stubs" => info.stubs_svma = range,
                "__stub_helper" => info.stub_helper_svma = range,
                "__unwind_info" => info.unwind_info = bytes,
                _ => {}
            }
        }
        let start = place.start;
        Module::new(name, place, start, info)
    }
}

/// The calls of a thread that was copied, the innermost first. `stack` is
/// what was at `sp`.
pub fn calls(
    unwinder: &UnwinderNative<Arc<[u8]>>,
    cache: &mut CacheNative,
    ip: u64,
    regs: UnwindRegsNative,
    sp: u64,
    stack: &[u8],
) -> Vec<u64> {
    let mut read = |a: u64| -> Result<u64, ()> {
        let i = a.checked_sub(sp).ok_or(())? as usize;
        let bytes = stack.get(i..i.checked_add(8).ok_or(())?).ok_or(())?;
        Ok(u64::from_le_bytes(bytes.try_into().map_err(|_| ())?))
    };
    let mut out = Vec::new();
    let mut frames = unwinder.iter_frames(ip, regs, cache, &mut read);
    while let Ok(Some(f)) = frames.next() {
        // (of a caller, the address of its call)
        out.push(f.address_for_lookup());
        if out.len() == DEEP {
            break;
        }
    }
    out
}
