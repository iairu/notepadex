//! Plays the videos in `testdata` with what this system has. They are red
//! above and blue below, with a green box at the left in their first second
//! and at the right in the other.

use nex_video::{look, Film, Frame, Shape};
use std::path::Path;
use std::time::{Duration, Instant};

const LEFT: [usize; 2] = [50, 108];
const RIGHT: [usize; 2] = [270, 108];

fn main() {
    if let Some(code) = nex_video::run_if_asked() {
        std::process::exit(code);
    }
    let mut wrong = Vec::new();
    for name in ["film.mp4", "film.webm", "turned.mp4"] {
        match plays(name) {
            Ok(()) => println!("{name}: ok"),
            // Windows Server and macOS come without a decoder for VP9 in WebM
            Err(e)
                if name == "film.webm" && !cfg!(target_os = "linux") && e.contains("decoder") =>
            {
                println!("{name}: {e}")
            }
            Err(e) if e.starts_with("install ffmpeg") => println!("{name}: not tested, {e}"),
            Err(e) => wrong.push(format!("{name}: {e}")),
        }
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let shape = look(&dir.join("testdata/film.mp4")).unwrap().unwrap();
    // no video at all
    let mut film = Film::start(&dir.join("Cargo.toml"), &shape, 0.0, [320, 320], || ());
    match wait(&mut film, |f| f.first()) {
        Err(e) => println!("no video: {e}"),
        Ok(_) => wrong.push("a text plays".into()),
    }
    for e in &wrong {
        eprintln!("{e}");
    }
    assert!(wrong.is_empty());
    println!("test result: ok");
}

/// The picture as it lies in the file, if it was turned to the left.
fn lying(f: Frame, shape: &Shape) -> Frame {
    if f.turns == shape.turns {
        return f;
    }
    assert_eq!((shape.turns, f.turns), (3, 0));
    let [w, h] = f.size;
    let rgba = (0..w)
        .flat_map(|x| (0..h).rev().map(move |y| (y * w + x) * 4))
        .flat_map(|i| f.rgba[i..i + 4].to_vec())
        .collect();
    Frame {
        size: [h, w],
        rgba,
        turns: 3,
        at: f.at,
    }
}

/// What `get` gives, once it does; or why the film has nothing.
fn wait(film: &mut Film, mut get: impl FnMut(&mut Film) -> Option<Frame>) -> Result<Frame, String> {
    let since = Instant::now();
    while since.elapsed() < Duration::from_secs(40) {
        if let Some(f) = get(film) {
            return Ok(f);
        }
        if film.ended() {
            return Err(film.error().unwrap_or_else(|| "it ended".into()));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Err("nothing came".into())
}

fn colour(f: &Frame, [x, y]: [usize; 2]) -> &'static str {
    // (as if it were 320 wide)
    let (x, y) = (x * f.size[0] / 320, y * f.size[1] / 180);
    let i = (y * f.size[0] + x) * 4;
    match f.rgba[i..i + 4] {
        [r, g, b, 255] if r > 180 && g < 90 && b < 90 => "red",
        [r, g, b, 255] if r < 90 && g > 180 && b < 90 => "green",
        [r, g, b, 255] if r < 90 && g < 90 && b > 180 => "blue",
        _ => "another",
    }
}

fn check(f: &Frame, left: &str, right: &str) -> Result<(), String> {
    for (at, want) in [
        ([160, 20], "red"),
        // the last rows: a decoder's own are a multiple of 16
        ([160, 177], "blue"),
        ([4, 4], "red"),
        ([316, 176], "blue"),
        (LEFT, left),
        (RIGHT, right),
    ] {
        let is = colour(f, at);
        if is != want {
            // (what it looks like: eight by six colours)
            let row = |y: usize| {
                (0..8usize)
                    .map(|x| &colour(f, [20 + x * 40, 15 + y * 30])[..1])
                    .collect()
            };
            let all: Vec<String> = (0..6).map(row).collect();
            let t = f.at;
            return Err(format!("at {t:.2} s {at:?} is {is}, not {want}: {all:?}"));
        }
    }
    Ok(())
}

fn plays(name: &str) -> Result<(), String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(name);
    let shape = look(&path)?.ok_or("no video")?;
    // whole, and made smaller
    for (most, size) in [([4000, 4000], [320, 180]), ([160, 160], [160, 90])] {
        let since = Instant::now();
        let mut film = Film::start(&path, &shape, 0.0, most, || ());
        let f = wait(&mut film, |f| f.first()).map(|f| lying(f, &shape))?;
        println!("{name}: {:?} after {:?}", f.size, since.elapsed());
        if f.size != size || f.at > 0.05 {
            return Err(format!("{:?} at {}", f.size, f.at));
        }
        check(&f, "green", "blue")?;
        // the rest of it, each picture later than the one before
        let (mut last, mut count) = (f, 1);
        while let Ok(f) = wait(&mut film, |f| f.first()) {
            let f = lying(f, &shape);
            if f.at <= last.at {
                return Err(format!("{} follows {}", f.at, last.at));
            }
            (last, count) = (f, count + 1);
        }
        check(&last, "blue", "green")?;
        if !(45..=62).contains(&count) || !(1.9..2.05).contains(&last.at) {
            return Err(format!("{count} pictures, up to {}", last.at));
        }
    }
    // from somewhere in it, and from behind its end
    for (from, at) in [(1.5, 1.45..1.55), (99.0, 1.85..2.0)] {
        let mut film = Film::start(&path, &shape, from, [320, 320], || ());
        let f = wait(&mut film, |f| f.first()).map(|f| lying(f, &shape))?;
        if !at.contains(&f.at) {
            return Err(format!("from {from}: {}", f.at));
        }
        check(&f, "blue", "green")?;
    }
    // what is late is passed over
    let mut film = Film::start(&path, &shape, 0.0, [320, 320], || ());
    let f = wait(&mut film, |f| f.at(1.2).filter(|f| f.at > 1.1))?;
    let f = lying(f, &shape);
    check(&f, "blue", "green")
}
