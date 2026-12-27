//! AVFoundation. It plays MP4 and QuickTime files; WebM it does not know.

use crate::own::{rgba, Out};
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVMediaTypeVideo, AVURLAsset,
};
use objc2_core_media::{kCMTimePositiveInfinity, CMTime, CMTimeRange};
use objc2_core_video::{
    kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
    kCVPixelFormatType_32BGRA, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress,
    CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use std::path::Path;

const NO_DECODER: &str = "macOS has no decoder for this kind of video";

pub fn decode(path: &Path, from: f64, size: [u32; 2], out: &mut Out) -> Result<(), String> {
    // SAFETY: one thread uses all of it, and the pixels are read while their
    // buffer is locked.
    unsafe {
        let name = NSString::from_str(path.to_str().ok_or("its name is not text")?);
        let url = NSURL::fileURLWithPath(&name);
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let video = AVMediaTypeVideo.ok_or(NO_DECODER)?;
        #[allow(deprecated)]
        let track = asset.tracksWithMediaType(video).firstObject();
        let track = track.ok_or(NO_DECODER)?;
        let reader = AVAssetReader::initWithAsset_error(AVAssetReader::alloc(), &asset)
            .map_err(|e| e.localizedDescription().to_string())?;
        let numbers = [kCVPixelFormatType_32BGRA, size[0], size[1]].map(NSNumber::new_u32);
        let keys = [
            kCVPixelBufferPixelFormatTypeKey,
            kCVPixelBufferWidthKey,
            kCVPixelBufferHeightKey,
        ]
        .map(|k| NSString::from_str(&k.to_string()));
        let settings = NSDictionary::<NSString, AnyObject>::from_slices(
            &keys.each_ref().map(|k| &**k),
            &numbers.each_ref().map(|n| n.as_ref()),
        );
        let output = AVAssetReaderTrackOutput::initWithTrack_outputSettings(
            AVAssetReaderTrackOutput::alloc(),
            &track,
            Some(&settings),
        );
        output.setAlwaysCopiesSampleData(false);
        reader.addOutput(&output);
        if from > 0.0 {
            reader.setTimeRange(CMTimeRange {
                start: CMTime::with_seconds(from, 600),
                duration: kCMTimePositiveInfinity,
            });
        }
        if !reader.startReading() {
            let why = reader.error().map(|e| e.localizedDescription().to_string());
            return Err(why.unwrap_or_else(|| NO_DECODER.into()));
        }
        let mut told = None;
        while autoreleasepool(|_| -> Result<bool, String> {
            let Some(sample) = output.copyNextSampleBuffer() else {
                return Ok(false);
            };
            let Some(pixels) = sample.image_buffer() else {
                return Ok(true);
            };
            let at = sample.presentation_time_stamp().seconds();
            let now = [
                CVPixelBufferGetWidth(&pixels) as u32,
                CVPixelBufferGetHeight(&pixels) as u32,
            ];
            match told {
                None => out.size(now).map_err(|e| e.to_string())?,
                Some(t) if t != now => return Ok(false),
                _ => {}
            }
            told = Some(now);
            let lock = CVPixelBufferLockFlags::ReadOnly;
            if CVPixelBufferLockBaseAddress(&pixels, lock) != 0 {
                return Ok(true);
            }
            let stride = CVPixelBufferGetBytesPerRow(&pixels);
            let first = CVPixelBufferGetBaseAddress(&pixels).cast::<u8>();
            let rows = match first.is_null() {
                true => &[][..],
                false => std::slice::from_raw_parts(first, stride * now[1] as usize),
            };
            let done = out.frame(at, || rgba(rows, stride as isize, now));
            CVPixelBufferUnlockBaseAddress(&pixels, lock);
            // (an error: nobody looks any more)
            Ok(done.is_ok())
        })? {}
        match (told, reader.status()) {
            (None, AVAssetReaderStatus::Failed) => {
                let why = reader.error().map(|e| e.localizedDescription().to_string());
                Err(why.unwrap_or_else(|| NO_DECODER.into()))
            }
            _ => Ok(()),
        }
    }
}
