//! Records a command and prints its slowest functions and lines:
//! `cargo run -p nex-profile --example record -- program arguments`.

use nex_profile::{Profile, Recording};

fn main() -> Result<(), String> {
    let mut argv: Vec<String> = std::env::args().skip(1).collect();
    let native = !argv.first().is_some_and(|a| nex_profile::is_inside(a));
    let mut recording = Recording::new(native).map_err(|m| m.text)?;
    let mut env = Vec::new();
    recording.env(&mut env);
    let words = argv.clone();
    recording.wrap(&mut argv, &words);
    let (program, args) = argv.split_first().ok_or("no command")?;
    let mut child = std::process::Command::new(program)
        .args(args)
        .envs(env)
        .spawn()
        .map_err(|e| e.to_string())?;
    recording.attach(child.id());
    child.wait().map_err(|e| e.to_string())?;
    let raw = recording.finish()?;
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    let p = Profile::new(&raw, &root);
    println!("{:.2} s, {} samples, {:?}", p.seconds, p.samples, p.clock);
    for f in p.funcs.iter().take(12) {
        let at = f
            .file
            .as_ref()
            .map_or(f.at.clone(), |p| p.display().to_string());
        println!(
            "{:8.3} {:8.3} {} {} {at}:{}",
            f.time.own,
            f.time.total,
            if f.mine { "*" } else { " " },
            f.name,
            f.line + 1
        );
    }
    for (path, line, t) in p.slowest_lines().iter().take(12) {
        println!(
            "{:8.3} {:8.3} {}:{}",
            t.own,
            t.total,
            path.display(),
            line + 1
        );
    }
    Ok(())
}
