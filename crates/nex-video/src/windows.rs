//! Media Foundation, in a process without files: the video is its standard
//! input.

use crate::own::{rgba, Out};
use std::fs::File;
use std::mem::ManuallyDrop;
use std::os::windows::fs::FileExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use windows::core::{implement, s, w, Interface, Ref, Result, GUID, HRESULT, PCSTR, PCWSTR};
use windows::Win32::Foundation::{E_NOTIMPL, S_FALSE, S_OK};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
pub const NO_DECODER: &str = "Windows has no decoder for this kind of video";
/// Media Foundation counts in tenths of a microsecond.
const SECOND: f64 = 1e7;

/// The file that the process was given.
#[implement(IStream)]
struct Input {
    file: ManuallyDrop<File>,
    size: u64,
    at: AtomicU64,
}

impl ISequentialStream_Impl for Input_Impl {
    fn Read(&self, to: *mut core::ffi::c_void, len: u32, got: *mut u32) -> HRESULT {
        // SAFETY: the caller has room for `len` bytes
        let to = unsafe { std::slice::from_raw_parts_mut(to.cast::<u8>(), len as usize) };
        let mut done = 0;
        while done < to.len() {
            let at = self.at.load(Relaxed);
            match self.file.seek_read(&mut to[done..], at) {
                Ok(n) if n > 0 => {
                    done += n;
                    self.at.store(at + n as u64, Relaxed);
                }
                _ => break,
            }
        }
        if !got.is_null() {
            // SAFETY: it points to a number
            unsafe { *got = done as u32 };
        }
        if done == to.len() {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn Write(&self, _: *const core::ffi::c_void, _: u32, _: *mut u32) -> HRESULT {
        E_NOTIMPL
    }
}

impl IStream_Impl for Input_Impl {
    fn Seek(&self, by: i64, from: STREAM_SEEK, now: *mut u64) -> Result<()> {
        let base = match from {
            STREAM_SEEK_SET => 0,
            STREAM_SEEK_CUR => self.at.load(Relaxed),
            _ => self.size,
        };
        let at = base.saturating_add_signed(by);
        self.at.store(at, Relaxed);
        if !now.is_null() {
            // SAFETY: it points to a number
            unsafe { *now = at };
        }
        Ok(())
    }

    fn Stat(&self, to: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        let about = STATSTG {
            r#type: STGTY_STREAM.0 as u32,
            cbSize: self.size,
            ..Default::default()
        };
        // SAFETY: the caller has room for it
        unsafe { to.write(about) };
        Ok(())
    }

    fn SetSize(&self, _: u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Commit(&self, _: &STGC) -> Result<()> {
        Ok(())
    }
    fn Revert(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Clone(&self) -> Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}

/// What Media Foundation is asked through. They are looked up by name: a
/// program that is linked with them does not start where they are missing.
struct Library {
    startup: unsafe extern "system" fn(u32, u32) -> HRESULT,
    attributes: unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT,
    media_type: unsafe extern "system" fn(*mut Option<IMFMediaType>) -> HRESULT,
    stream:
        unsafe extern "system" fn(*mut core::ffi::c_void, *mut Option<IMFByteStream>) -> HRESULT,
    reader: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        *mut Option<IMFSourceReader>,
    ) -> HRESULT,
}

impl Library {
    fn load() -> Result<Library> {
        /// The function `name` as an `F`.
        unsafe fn get<F: Copy>(library: PCWSTR, name: PCSTR) -> Result<F> {
            const { assert!(size_of::<F>() == size_of::<usize>()) };
            unsafe {
                let library = LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
                let f =
                    GetProcAddress(library, name).ok_or_else(windows::core::Error::from_thread)?;
                Ok(std::mem::transmute_copy(&f))
            }
        }
        // SAFETY: these are their types in mfapi.h and mfreadwrite.h
        unsafe {
            Ok(Library {
                startup: get(w!("mfplat.dll"), s!("MFStartup"))?,
                attributes: get(w!("mfplat.dll"), s!("MFCreateAttributes"))?,
                media_type: get(w!("mfplat.dll"), s!("MFCreateMediaType"))?,
                stream: get(w!("mfplat.dll"), s!("MFCreateMFByteStreamOnStream"))?,
                reader: get(
                    w!("mfreadwrite.dll"),
                    s!("MFCreateSourceReaderFromByteStream"),
                )?,
            })
        }
    }
}

/// What a function put into the place it was given.
fn made<T>(r: HRESULT, place: Option<T>) -> Result<T> {
    r.ok()?;
    place.ok_or_else(|| E_NOTIMPL.into())
}

pub fn decode(from: f64, size: [u32; 2], out: &mut Out) -> std::result::Result<(), String> {
    let library = Library::load().map_err(|e| {
        format!(
            "this Windows has no Media Foundation, which plays videos: {}",
            e.message()
        )
    })?;
    // SAFETY: one thread uses all of it, and what is given to Windows lives
    // through its calls.
    let reader = unsafe { open(&library, size) }.map_err(|e| match e.code() {
        MF_E_TOPO_CODEC_NOT_FOUND
        | MF_E_INVALIDMEDIATYPE
        | MF_E_UNSUPPORTED_BYTESTREAM_TYPE
        | MF_E_NO_MORE_TYPES => NO_DECODER.to_string(),
        _ => format!("Windows cannot play it: {}", e.message()),
    })?;
    // SAFETY: as above
    unsafe { pictures(&reader, from, out) }
}

/// A reader that gives the video in blue, green and red, as large as `size`
/// if Windows does that.
unsafe fn open(library: &Library, size: [u32; 2]) -> Result<IMFSourceReader> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        const NO_SOCKETS: u32 = 1;
        (library.startup)(MF_VERSION, NO_SOCKETS).ok()?;

        let file = File::from_raw_handle(std::io::stdin().as_raw_handle());
        let file = ManuallyDrop::new(file);
        let size_of_file = file.metadata()?.len();
        let input: IStream = Input {
            file,
            size: size_of_file,
            at: AtomicU64::new(0),
        }
        .into();
        let mut stream = None;
        let stream = made((library.stream)(input.as_raw(), &mut stream), stream)?;
        let mut how = None;
        let how = made((library.attributes)(&mut how, 1), how)?;
        how.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let mut reader = None;
        let r = (library.reader)(stream.as_raw(), how.as_raw(), &mut reader);
        let reader = made(r, reader)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(VIDEO, true)?;

        let wanted = |size: Option<[u32; 2]>| -> Result<()> {
            let mut kind = None;
            let kind = made((library.media_type)(&mut kind), kind)?;
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            if let Some([w, h]) = size {
                kind.SetUINT64(&MF_MT_FRAME_SIZE, u64::from(w) << 32 | u64::from(h))?;
            }
            reader.SetCurrentMediaType(VIDEO, None, &kind)
        };
        // Windows turns it as the file says, and presses it into the size
        // that is asked for.
        let native = reader.GetNativeMediaType(VIDEO, 0)?;
        let size = match native.GetUINT32(&MF_MT_VIDEO_ROTATION) {
            Ok(90 | 270) => [size[1], size[0]],
            _ => size,
        };
        wanted(Some(size)).or_else(|_| wanted(None))?;
        Ok(reader)
    }
}

/// The size of the pictures, and from one row to the next in bytes.
unsafe fn layout(reader: &IMFSourceReader) -> Result<([u32; 2], isize)> {
    unsafe {
        let kind = reader.GetCurrentMediaType(VIDEO)?;
        let size = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let size = [(size >> 32) as u32, size as u32];
        let stride = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE);
        // (a number with a sign, kept as one without)
        let stride = stride.map_or(size[0] as isize * 4, |s| s as i32 as isize);
        Ok((size, stride))
    }
}

unsafe fn pictures(
    reader: &IMFSourceReader,
    from: f64,
    out: &mut Out,
) -> std::result::Result<(), String> {
    let why = |e: windows::core::Error| format!("Windows cannot play it: {}", e.message());
    unsafe {
        if from > 0.0 {
            let to = PROPVARIANT::from((from * SECOND) as i64);
            // (what cannot be searched plays from its start, up to there)
            let _ = reader.SetCurrentPosition(&GUID::zeroed(), &to);
        }
        let mut told: Option<([u32; 2], isize)> = None;
        loop {
            let (mut flags, mut at, mut sample) = (0, 0, None);
            let r = reader.ReadSample(
                VIDEO,
                0,
                None,
                Some(&mut flags),
                Some(&mut at),
                Some(&mut sample),
            );
            match r {
                // cut short: what there was of it
                Err(_) if told.is_some() => return Ok(()),
                r => r.map_err(why)?,
            }
            if let Some(sample) = sample {
                let now = layout(reader).map_err(why)?;
                match told {
                    None => {
                        out.size(now.0).map_err(|e| e.to_string())?;
                        told = Some(now);
                    }
                    // it changes its size on the way
                    Some(t) if t.0 != now.0 => return Ok(()),
                    _ => told = Some(now),
                }
                let buffer = sample.ConvertToContiguousBuffer().map_err(why)?;
                let (mut bytes, mut len) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut bytes, None, Some(&mut len)).map_err(why)?;
                let rows = std::slice::from_raw_parts(bytes, len as usize);
                let done = out.frame(at as f64 / SECOND, || rgba(rows, now.1, now.0));
                let _ = buffer.Unlock();
                if done.is_err() {
                    // nobody looks any more
                    return Ok(());
                }
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(());
            }
        }
    }
}
