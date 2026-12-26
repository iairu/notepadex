//! Lists the screens, looks at the first one a few times, and writes what
//! arrives at the other end to `screen.jpg`: `cargo run -p nex-screen
//! --release --example look [folder]`.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), String> {
    use nex_screen::{capture, tiles, Cutter};
    use std::time::{Duration, Instant};

    let screens = capture::screens()?;
    for s in &screens {
        println!("{}: {}", s.id, s.name);
    }
    let first = screens.first().ok_or("there is no screen")?;
    let mut eye = capture::Capture::open(&first.id)?;
    let mut cutter: Option<Cutter> = None;
    let mut there: Vec<u8> = Vec::new();
    for _ in 0..12 {
        let start = Instant::now();
        let Some(f) = eye.look()? else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let looked = start.elapsed();
        match &mut cutter {
            Some(c) if c.size() == (f.width, f.height) => {
                c.look(f);
            }
            c => {
                there = vec![0; f.width * f.height * 3];
                *c = Some(Cutter::new(f));
            }
        }
        let Some(c) = &mut cutter else {
            continue;
        };
        let (width, height) = c.size();
        let (mut squares, mut bytes) = (0, 0);
        loop {
            let some = c.next(64 << 10);
            if some.is_empty() {
                break;
            }
            for (at, data) in some {
                squares += 1;
                bytes += data.len();
                let (x, y, w, h) =
                    tiles::place(at.into(), width, height).ok_or("no such square")?;
                let pixels = tiles::open(&data, w, h).ok_or("not a square")?;
                for (i, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
                    let to = ((y + i / w) * width + x + i % w) * 3;
                    there[to..to + 3].copy_from_slice(&p[..3]);
                }
            }
        }
        println!(
            "{width} × {height}: looked {looked:?}, all {:?}, {squares} squares, {bytes} bytes",
            start.elapsed()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let (width, height) = cutter.ok_or("no picture came")?.size();
    let folder = std::env::args().nth(1).unwrap_or(".".into());
    let path = std::path::Path::new(&folder).join("screen.jpg");
    let size = (width as u32, height as u32);
    image::save_buffer(&path, &there, size.0, size.1, image::ColorType::Rgb8)
        .map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
