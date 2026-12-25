//! The pictures of the documentation (website/static/docs-img).
//!
//! Each file of website/shots is a scene: the lines of it start NotepadEX,
//! click, type and take pictures. website/shots/README.md lists what a line
//! can say, and website/shots/take.py plays the scenes and writes the
//! pictures.

use super::driver::{Seen, Ui};
use egui::{pos2, vec2, Event, Modifiers, PointerButton, Pos2, Rect};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Pixels of a picture for each point of the window, unless the scene says
/// `scale`.
const SCALE: f32 = 1.5;

/// How long a scene waits for something to show up.
const PATIENCE: Duration = Duration::from_secs(25);

struct Scene {
    ui: Option<Ui>,
    /// A second NotepadEX, for two people who work together.
    other: Option<Ui>,
    out: PathBuf,
    scale: f32,
}

/// "a b" 'c' d: the words of a line, quotes around the ones with spaces.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' || c == '\'' {
            chars.next();
            out.push(chars.by_ref().take_while(|x| *x != c).collect());
        } else {
            let mut w = String::new();
            while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                w.push(c);
            }
            out.push(w);
        }
    }
    out
}

fn number(s: &str) -> f32 {
    s.parse().unwrap_or_else(|_| panic!("not a number: {s:?}"))
}

fn point(s: &str) -> Pos2 {
    let (x, y) = s
        .split_once(',')
        .unwrap_or_else(|| panic!("not x,y: {s:?}"));
    pos2(number(x), number(y))
}

fn is_point(s: &str) -> bool {
    s.split_once(',')
        .is_some_and(|(x, y)| x.parse::<f32>().is_ok() && y.parse::<f32>().is_ok())
}

/// Whether `s` is what `want` names: "Close", "Button:Close" with its role,
/// "Clos*" by its start.
fn is(s: &Seen, want: &str) -> bool {
    let (role, text) = match want.split_once(':') {
        Some((r, t)) if !r.is_empty() && !t.is_empty() && r.chars().all(char::is_alphanumeric) => {
            (Some(r), t)
        }
        _ => (None, want),
    };
    let named = |have: &str| {
        let have = have.trim().trim_start_matches("✔ ");
        match text.strip_suffix('*') {
            Some(start) => have.starts_with(start),
            None => have == text,
        }
    };
    if role.is_some_and(|r| format!("{:?}", s.role) == r) {
        return named(&s.label) || named(&s.value);
    }
    // a colon of the text itself
    let whole = want.strip_suffix('*');
    let has = |have: &str| match whole {
        Some(start) => have.trim().starts_with(start),
        None => have.trim().trim_start_matches("✔ ") == want,
    };
    has(&s.label) || has(&s.value)
}

impl Scene {
    fn ui(&mut self) -> &mut Ui {
        self.ui.as_mut().expect("a scene starts with `open`")
    }

    fn all(&mut self, want: &str) -> Vec<Seen> {
        let screen = Rect::from_min_size(Pos2::ZERO, self.ui().size);
        self.ui()
            .seen()
            .into_iter()
            .filter(|s| is(s, want) && s.rect.is_positive() && screen.contains(s.rect.center()))
            .collect()
    }

    /// Until `want` is on the screen.
    fn wait(&mut self, want: &str) -> Vec<Seen> {
        let started = Instant::now();
        loop {
            let found = self.all(want);
            if !found.is_empty() {
                return found;
            }
            if started.elapsed() > PATIENCE {
                self.save("missing", None);
                self.dump();
                panic!("no {want:?} on the screen");
            }
            std::thread::sleep(Duration::from_millis(30));
            self.ui().settle();
        }
    }

    /// The middle of what the words name: a place, or a text and, if there
    /// are several, which one (from 1, or -1 for the last), and where in it.
    fn place(&mut self, args: &[String]) -> Pos2 {
        if is_point(&args[0]) {
            return point(&args[0]);
        }
        let found = self.wait(&args[0]);
        let n: isize = match args.get(1) {
            Some(n) if n != "at" => n.parse().unwrap(),
            _ => -1,
        };
        let i = if n < 0 {
            found.len() as isize + n
        } else {
            n - 1
        };
        let rect = found
            .get(i as usize)
            .unwrap_or_else(|| panic!("{} of {:?}, not {n}", found.len(), args[0]))
            .rect;
        match args.iter().position(|a| a == "at") {
            Some(i) => rect.min + point(&args[i + 1]).to_vec2(),
            None => rect.center(),
        }
    }

    fn dump(&mut self) {
        for s in self.ui().seen() {
            if !s.label.is_empty() || !s.value.is_empty() {
                let value: String = s.value.chars().take(60).collect();
                println!(
                    "{:?} {:?} {value:?} {:.0},{:.0} {:.0}x{:.0} {:?}",
                    s.role,
                    s.label,
                    s.rect.left(),
                    s.rect.top(),
                    s.rect.width(),
                    s.rect.height(),
                    s.dialog
                );
            }
        }
    }

    fn save(&mut self, name: &str, crop: Option<Rect>) {
        let p = self.ui().picture();
        let [w, h] = p.size.map(|n| n as u32);
        let mut picture = image::RgbaImage::from_raw(w, h, p.px.concat()).unwrap();
        if let Some(r) = crop {
            let scale = self.scale;
            let px = |v: f32| (v * scale).round() as u32;
            picture = image::imageops::crop_imm(
                &picture,
                px(r.left()),
                px(r.top()),
                px(r.width()),
                px(r.height()),
            )
            .to_image();
        }
        picture.save(self.out.join(format!("{name}.png"))).unwrap();
    }

    fn double_click(&mut self, pos: Pos2) {
        self.ui().hover(pos);
        // in one frame: frames are too far apart here for a double click
        for pressed in [true, false, true, false] {
            self.ui().h.input_mut().events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        self.ui().settle();
    }

    fn button(&mut self, pos: Pos2, pressed: bool) {
        self.ui().h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        self.ui().settle();
    }

    fn drag(&mut self, stops: &[Pos2]) {
        self.ui().hover(stops[0]);
        self.button(stops[0], true);
        for pair in stops.windows(2) {
            for i in 1..=6 {
                let at = pair[0].lerp(pair[1], i as f32 / 6.0);
                self.ui().hover(at);
            }
        }
    }

    /// Offsets of `text` in the document, in characters.
    fn find_text(&mut self, text: &str) -> (usize, usize) {
        let doc = self.ui().text();
        let text = &text.replace("\\n", "\n");
        let at = doc
            .find(text)
            .unwrap_or_else(|| panic!("{text:?} is not in the document"));
        let start = doc[..at].chars().count();
        (start, start + text.chars().count())
    }

    fn run(&mut self, args: &[String]) {
        let ctx = self.ui().h.ctx.clone();
        let name = &args[0];
        let id = name
            .parse()
            .ok()
            .or_else(|| crate::resources::command_id(name))
            .unwrap_or_else(|| panic!("no command {name}"));
        self.ui().app().run_command(&ctx, id);
        self.ui().settle();
    }

    fn play(&mut self, line: &str) {
        let args = words(line);
        let (verb, args) = args.split_first().unwrap();
        let rest = line[verb.len()..].trim();
        match verb.as_str() {
            "open" => {
                self.ui = None;
                let (w, h) = args[1].split_once('x').expect("open dark 1100x700 ...");
                let files: Vec<PathBuf> = args[2..]
                    .iter()
                    .map(|a| {
                        if a.starts_with('-') {
                            return a.into();
                        }
                        let p = std::env::current_dir().unwrap().join(a);
                        assert!(p.exists(), "no file {}", p.display());
                        p
                    })
                    .collect();
                let size = vec2(number(w), number(h));
                let mut ui = Ui::sized(args[0] != "light", &files, size);
                // symbols and other scripts, as eframe finds them
                let fonts = egui_system_font_provider::SystemFontProvider::new();
                ui.h.ctx.add_font_provider(std::sync::Arc::new(fonts));
                ui.h.set_pixels_per_point(self.scale);
                ui.settle();
                ui.h.set_size(size);
                ui.settle();
                ui.settle();
                self.ui = Some(ui);
            }
            // scale 2: for the windows opened after it
            "scale" => self.scale = number(&args[0]),
            "folder" => {
                let dirs = args
                    .iter()
                    .map(|a| std::env::current_dir().unwrap().join(a))
                    .collect();
                self.ui().app().panels.folders = dirs;
                self.ui().settle();
            }
            "run" => self.run(args),
            "palette" => {
                self.ui().app().palette.show(&format!(">{rest}"));
                self.ui().settle();
                self.ui().key(Modifiers::NONE, egui::Key::Enter);
            }
            "find" => {
                self.ui().app().palette.show(rest);
                self.ui().settle();
            }
            "click" => {
                let at = self.place(args);
                self.ui().click_at(at);
            }
            "right-click" => {
                let at = self.place(args);
                self.ui().press_at(at, PointerButton::Secondary);
            }
            "double-click" => {
                let at = self.place(args);
                self.double_click(at);
            }
            "hover" => {
                let at = self.place(args);
                self.ui().hover(at);
            }
            "wheel" => self.ui().wheel(number(&args[0])),
            // drag 10,10 200,40; hold leaves the button down
            "drag" | "hold" => {
                let stops: Vec<Pos2> = args.iter().map(|a| point(a)).collect();
                self.drag(&stops);
                if verb == "drag" {
                    self.button(*stops.last().unwrap(), false);
                }
            }
            "key" => {
                let k = crate::keymap::parse_key(rest).unwrap_or_else(|| panic!("no key {rest}"));
                let mut modifiers = k.modifiers;
                modifiers.command = modifiers.command || modifiers.ctrl;
                modifiers.ctrl = modifiers.command;
                self.ui().key(modifiers, k.logical_key);
            }
            // hold-keys Ctrl+Tab: Ctrl stays down
            "hold-keys" => {
                let k = crate::keymap::parse_key(rest).unwrap_or_else(|| panic!("no key {rest}"));
                let mut modifiers = k.modifiers;
                modifiers.command = modifiers.command || modifiers.ctrl;
                modifiers.ctrl = modifiers.command;
                self.ui().h.event(Event::ModifiersChanged(modifiers));
                for pressed in [true, false] {
                    self.ui().h.event(Event::Key {
                        key: k.logical_key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers,
                    });
                    self.ui().frame();
                }
            }
            // type text\nmore; \s is a space at the end
            "type" => {
                let text = rest.replace("\\s", " ");
                for (i, part) in text.split("\\n").enumerate() {
                    if i > 0 {
                        self.ui().key(Modifiers::NONE, egui::Key::Enter);
                    }
                    if !part.is_empty() {
                        self.ui().type_text(part);
                    }
                }
            }
            "tab" => {
                let i = args[0].parse::<usize>().unwrap() - 1;
                self.ui().app().activate(i);
                self.ui().settle();
            }
            // caret "text": after it
            "caret" => {
                let (_, end) = self.find_text(&args[0]);
                self.ui().app().doc().set_caret(end, false);
                self.ui().settle();
            }
            "select" => {
                let (start, _) = self.find_text(&args[0]);
                let (_, end) = self.find_text(args.last().unwrap());
                self.ui().app().doc().select(start, end);
                self.ui().settle();
            }
            "wait" => {
                self.wait(&args[0]);
            }
            "gone" => {
                let started = Instant::now();
                while !self.all(&args[0]).is_empty() {
                    assert!(started.elapsed() < PATIENCE, "{:?} stays", args[0]);
                    std::thread::sleep(Duration::from_millis(30));
                    self.ui().settle();
                }
            }
            "sleep" => {
                let until = Instant::now() + Duration::from_secs_f32(number(&args[0]));
                while Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(40));
                    self.ui().settle();
                }
            }
            "frames" => {
                for _ in 0..number(&args[0]) as usize {
                    self.ui().frame();
                }
            }
            // the next box of the system for files is answered with these
            "answer" => {
                let dir = std::env::current_dir().unwrap();
                rfd::script::answer_paths(args.iter().map(|a| dir.join(a)));
            }
            // linked 1 notes shapes: Cloud Sync, linked and with this many
            // documents and these synced folders
            "linked" => {
                let dir = std::env::current_dir().unwrap();
                let folders: Vec<PathBuf> = args[1..].iter().map(|a| dir.join(a)).collect();
                crate::cloud::pose_linked(self.ui().app(), number(&args[0]) as usize, &folders);
                self.ui().settle();
            }
            // debug Debugpy 5678 {"program": ...}: with the debug adapter
            // that listens on that port
            "debug" => {
                let ctx = self.ui().h.ctx.clone();
                let here = std::env::current_dir().unwrap();
                let json = rest.splitn(3, ' ').last().unwrap();
                let json = json.replace("$PWD", &here.to_string_lossy());
                let start = nex_ext_host::dap::SessionStart {
                    adapter_id: args[0].clone(),
                    adapter: nex_ext_host::dap::AdapterStart {
                        tcp: Some(("127.0.0.1".into(), args[1].parse().unwrap(), None)),
                        ..Default::default()
                    },
                    request: "launch".into(),
                    configuration: serde_json::from_str(&json).unwrap(),
                    ..Default::default()
                };
                let title = args[0].clone();
                crate::debugger::start_session(self.ui().app(), &ctx, title, start);
                self.ui().settle();
            }
            // sessions of other devices
            "sessions" => {
                crate::cloud::demo_sessions(self.ui().app());
                self.ui().settle();
            }
            // to the other NotepadEX: `open` starts it the first time
            "swap" => std::mem::swap(&mut self.ui, &mut self.other),
            "env" => std::env::set_var(&args[0], args.get(1).map_or("", |s| s)),
            "sh" => {
                let status = std::process::Command::new("sh")
                    .args(["-ec", rest])
                    .status()
                    .unwrap();
                assert!(status.success(), "{rest}: {status}");
            }
            "dump" => self.dump(),
            // shot name, or shot name 0,0 600,400
            "shot" => {
                // the pointer is not in the picture, nor what it points at
                let crop = args
                    .get(1)
                    .map(|a| Rect::from_min_max(point(a), point(&args[2])));
                self.save(&args[0], crop);
            }
            _ => panic!("what is {verb:?}?"),
        }
    }
}

#[test]
#[ignore = "takes pictures: website/shots/take.py"]
fn pictures() {
    let scene = std::env::var("NOTEPADEX_SCENE").expect("NOTEPADEX_SCENE: a file of website/shots");
    let out = std::env::var("NOTEPADEX_SHOTS").expect("NOTEPADEX_SHOTS: a folder");
    let text = std::fs::read_to_string(&scene).unwrap();
    let mut scene = Scene {
        ui: None,
        other: None,
        out: PathBuf::from(out),
        scale: SCALE,
    };
    std::fs::create_dir_all(Path::new(&scene.out)).unwrap();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if !line.is_empty() && !line.starts_with('#') {
            println!("{}: {line}", n + 1);
            scene.play(line);
        }
    }
}
