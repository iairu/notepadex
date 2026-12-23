//! With a real model, which is downloaded (43 MB):
//!
//! ```text
//! NOTEPADEX_SPEECH_FILES=<folder> cargo test -p nex-speech --release -- --ignored
//! ```
//!
//! The folder holds recordings of "And so my fellow Americans, ask not what
//! your country can do for you, ask what you can do for your country.", such
//! as `samples/jfk.wav` of whisper.cpp, in any format there is.

use nex_speech::whisper::{Error, Options};
use nex_speech::{audio, models};

#[test]
#[ignore]
fn writes_down_every_format() {
    let folder = std::env::var("NOTEPADEX_SPEECH_FILES").expect("NOTEPADEX_SPEECH_FILES");
    let home = std::env::temp_dir().join("nex-speech-real");
    let info = models::find("tiny").unwrap();
    info.download(&home, &mut |_| true).unwrap();
    assert!(info.ready(&home));
    let model = info.load(&home).unwrap();
    let mut heard = 0;
    for file in std::fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path();
        let known = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| audio::EXTENSIONS.contains(&e));
        if !known {
            continue;
        }
        let sound = audio::read(&path, &mut || true).unwrap();
        let t = model
            .transcribe(&sound, &Options::default(), &mut |_, _| true)
            .unwrap();
        println!("{}: {t:?}", path.display());
        assert_eq!(t.language, "en");
        let text = t.text().to_lowercase();
        assert!(text.contains("ask not what your country can do for you"));
        heard += 1;
    }
    assert!(heard > 0);
    // cancelled, and nothing to hear
    let options = Options::default();
    let r = model.transcribe(&[0.1; 16000], &options, &mut |_, _| false);
    assert_eq!(r, Err(Error::Cancelled));
    let t = model.transcribe(&[], &options, &mut |_, _| true).unwrap();
    assert!(t.segments.is_empty());
}
