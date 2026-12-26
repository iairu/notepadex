//! macOS: ScreenCaptureKit's single pictures from macOS 14 on, and
//! CoreGraphics' before that, which later versions no longer allow.
//! ScreenCaptureKit is looked up at run time, as older versions lack it.

use super::{named, Screen};
use crate::{fit, Frame};
use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::{autoreleasepool, Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
#[allow(deprecated)]
use objc2_core_graphics::CGDisplayCreateImage;
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGDirectDisplayID, CGDisplayPixelsHigh,
    CGDisplayPixelsWide, CGGetActiveDisplayList, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo,
    CGMainDisplayID, CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess,
};
use objc2_foundation::{NSArray, NSError};
use std::ffi::c_void;
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::Once;
use std::time::Duration;

/// How long the system may take for an answer.
const PATIENCE: Duration = Duration::from_secs(5);
const NOT_ALLOWED: &str = "macOS does not let NotepadEX see the screen. Allow it in System \
                           Settings > Privacy & Security > Screen & System Audio Recording, \
                           then start NotepadEX again";

fn displays() -> Vec<CGDirectDisplayID> {
    let mut ids = [0; 16];
    let mut n = 0u32;
    // SAFETY: there is room for as many as it is told.
    unsafe {
        CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut n);
    }
    let main = CGMainDisplayID();
    let mut all = ids[..(n as usize).min(ids.len())].to_vec();
    all.sort_by_key(|id| *id != main);
    all
}

pub fn screens() -> Result<Vec<Screen>, String> {
    let main = CGMainDisplayID();
    let all: Vec<Screen> = displays()
        .into_iter()
        .enumerate()
        .map(|(n, id)| Screen {
            id: id.to_string(),
            name: named(
                n,
                CGDisplayPixelsWide(id),
                CGDisplayPixelsHigh(id),
                id == main,
            ),
        })
        .collect();
    match all.is_empty() {
        true => Err("macOS names no screen".into()),
        false => Ok(all),
    }
}

/// The class of ScreenCaptureKit with this name, if there is one.
fn class(name: &std::ffi::CStr) -> Option<&'static AnyClass> {
    static LOADED: Once = Once::new();
    LOADED.call_once(|| {
        let path = c"/System/Library/Frameworks/ScreenCaptureKit.framework/ScreenCaptureKit";
        // SAFETY: a framework of the system, by its whole path.
        unsafe {
            libc::dlopen(path.as_ptr(), libc::RTLD_LAZY);
        }
    });
    AnyClass::get(name)
}

/// Something that a block on another thread hands over.
struct Handed<T: ?Sized>(Retained<T>);
// SAFETY: only what does not change any more is handed over (shareable
// content), and one thread at a time has it.
unsafe impl<T: ?Sized> Send for Handed<T> {}

type Answer = Result<Handed<AnyObject>, String>;

fn wait(answer: &Receiver<Answer>) -> Result<Retained<AnyObject>, String> {
    match answer.recv_timeout(PATIENCE) {
        Ok(Ok(o)) => Ok(o.0),
        Ok(Err(why)) => Err(why),
        Err(_) => Err("macOS does not answer".into()),
    }
}

/// What a completion handler of ScreenCaptureKit was given.
///
/// # Safety
/// `object` has to be null or an object, and `error` null or an NSError.
unsafe fn given(object: *mut AnyObject, error: *mut NSError) -> Answer {
    // SAFETY: as the caller says.
    unsafe {
        match Retained::retain(object) {
            Some(o) => Ok(Handed(o)),
            None => Err(error.as_ref().map_or_else(
                || "macOS gave no picture".into(),
                |e| e.localizedDescription().to_string(),
            )),
        }
    }
}

/// ScreenCaptureKit's way.
struct Kit {
    manager: &'static AnyClass,
    filter: Retained<AnyObject>,
    config: Retained<AnyObject>,
}

impl Kit {
    /// None when this macOS has no single pictures.
    fn open(
        display: CGDirectDisplayID,
        width: usize,
        height: usize,
    ) -> Option<Result<Kit, String>> {
        let manager = class(c"SCScreenshotManager")?;
        let (content, filter, config) = (
            class(c"SCShareableContent")?,
            class(c"SCContentFilter")?,
            class(c"SCStreamConfiguration")?,
        );
        let (send, answer) = sync_channel::<Answer>(1);
        let block = RcBlock::new(move |all: *mut AnyObject, error: *mut NSError| {
            // SAFETY: that is what this handler gets.
            let _ = send.try_send(unsafe { given(all, error) });
        });
        // SAFETY: the signatures are those of ScreenCaptureKit's headers.
        // The handler is a block on the heap, which the system keeps for as
        // long as it needs it.
        Some(unsafe {
            let _: () = msg_send![content, getShareableContentWithCompletionHandler: &*block];
            wait(&answer).and_then(|all| {
                let all: Retained<NSArray<AnyObject>> = msg_send![&*all, displays];
                let there = all.iter().find(|d| {
                    let id: CGDirectDisplayID = msg_send![&**d, displayID];
                    id == display
                });
                let Some(there) = there else {
                    return Err("the screen was unplugged".into());
                };
                let nothing: Retained<NSArray<AnyObject>> = NSArray::new();
                let new: Allocated<AnyObject> = msg_send![filter, alloc];
                let filter: Retained<AnyObject> =
                    msg_send![new, initWithDisplay: &*there, excludingWindows: &*nothing];
                let config: Retained<AnyObject> = msg_send![config, new];
                let _: () = msg_send![&*config, setWidth: width];
                let _: () = msg_send![&*config, setHeight: height];
                let _: () = msg_send![&*config, setShowsCursor: true];
                Ok(Kit {
                    manager,
                    filter,
                    config,
                })
            })
        })
    }

    fn look(&self, width: usize, height: usize) -> Result<Frame, String> {
        let (send, answer) = sync_channel::<Result<Frame, String>>(1);
        let block = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
            // SAFETY: that is what this handler gets; the picture is read
            // before it returns.
            let out = unsafe {
                match (image.as_ref(), error.as_ref()) {
                    (Some(image), _) => read(image, width, height),
                    (_, Some(e)) => Err(e.localizedDescription().to_string()),
                    _ => Err("macOS gave no picture".into()),
                }
            };
            let _ = send.try_send(out);
        });
        // SAFETY: as in `open`.
        unsafe {
            let _: () = msg_send![
                self.manager,
                captureImageWithFilter: &*self.filter,
                configuration: &*self.config,
                completionHandler: &*block
            ];
        }
        answer
            .recv_timeout(PATIENCE)
            .unwrap_or_else(|_| Err("macOS does not answer".into()))
    }
}

/// The pixels of a picture, in this size.
fn read(image: &CGImage, width: usize, height: usize) -> Result<Frame, String> {
    let mut pixels = vec![0u8; width * height * 4];
    let space = CGColorSpace::new_device_rgb();
    let how = CGImageAlphaInfo::NoneSkipLast.0 | CGImageByteOrderInfo::Order32Big.0;
    // SAFETY: the pixels are as large as the size and the width of a line
    // say, and outlive the context.
    let context = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast::<c_void>(),
            width,
            height,
            8,
            width * 4,
            space.as_deref(),
            how,
        )
    };
    let Some(context) = context else {
        return Err("there is not enough memory for a picture of the screen".into());
    };
    let all = CGRect {
        origin: CGPoint { x: 0.0, y: 0.0 },
        size: CGSize {
            width: width as f64,
            height: height as f64,
        },
    };
    CGContext::draw_image(Some(&context), all, Some(image));
    drop(context);
    Ok(Frame {
        width,
        height,
        pixels,
    })
}

pub struct Eye {
    display: CGDirectDisplayID,
    kit: Option<Kit>,
    size: (usize, usize),
    /// Pictures that failed in a row.
    failed: u32,
}

/// The size a screen is sent in: its points, not the finer pixels of
/// Retina, whose letters are large enough.
fn size(display: CGDirectDisplayID) -> (usize, usize) {
    fit(CGDisplayPixelsWide(display), CGDisplayPixelsHigh(display))
}

impl Eye {
    pub fn open(id: &str) -> Result<Eye, String> {
        let display = id.parse().map_err(|_| "there is no such screen")?;
        if !CGPreflightScreenCaptureAccess() && !CGRequestScreenCaptureAccess() {
            return Err(NOT_ALLOWED.into());
        }
        let mut eye = Eye {
            display,
            kit: None,
            size: (0, 0),
            failed: 0,
        };
        eye.begin()?;
        Ok(eye)
    }

    fn begin(&mut self) -> Result<(), String> {
        self.size = size(self.display);
        self.kit =
            autoreleasepool(|_| Kit::open(self.display, self.size.0, self.size.1)).transpose()?;
        Ok(())
    }

    pub fn look(&mut self) -> Result<Option<Frame>, String> {
        if !displays().contains(&self.display) {
            return Err("the screen was unplugged".into());
        }
        let done = autoreleasepool(|_| {
            if size(self.display) != self.size {
                self.begin()?;
            }
            let (width, height) = self.size;
            match &self.kit {
                Some(kit) => kit.look(width, height),
                #[allow(deprecated)]
                None => match CGDisplayCreateImage(self.display) {
                    Some(image) => read(&image, width, height),
                    None => Err(NOT_ALLOWED.into()),
                },
            }
        });
        match done {
            Ok(f) => {
                self.failed = 0;
                Ok(Some(f))
            }
            // while the computer sleeps or is locked
            Err(why) => {
                self.failed += 1;
                if self.failed > 20 {
                    return Err(why);
                }
                Ok(None)
            }
        }
    }
}
