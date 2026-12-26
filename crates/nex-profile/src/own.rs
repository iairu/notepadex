//! What our scripts in Python and Ruby write ([`crate::record`]).

use crate::profile::{Clock, Raw, RawFrame};
use serde::Deserialize;

#[derive(Deserialize)]
struct File {
    clock: String,
    #[serde(default)]
    samples: u64,
    /// Name, file, line, and the line the function starts on.
    frames: Vec<(String, String, u32, u32)>,
    /// The outermost call first, and the seconds.
    stacks: Vec<(Vec<u32>, f64)>,
}

pub fn read(text: &str) -> Result<Raw, String> {
    let file: File = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut raw = Raw::new(match file.clock.as_str() {
        "wall" => Clock::Wall,
        _ => Clock::Cpu,
    });
    let ids: Vec<u32> = file
        .frames
        .into_iter()
        .map(|(name, file, line, start)| {
            raw.frame(RawFrame {
                name,
                file,
                line,
                start,
            })
        })
        .collect();
    for (stack, seconds) in file.stacks {
        let stack = stack.iter().filter_map(|i| ids.get(*i as usize).copied());
        raw.add(stack.collect(), seconds, 0);
    }
    raw.samples = file.samples;
    Ok(raw)
}
