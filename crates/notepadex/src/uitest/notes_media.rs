//! Handwriting and recordings in notes (crate::ink, crate::note_audio).

use super::driver::Ui;
use egui::{pos2, vec2, Event, Key, Modifiers, PointerButton, Pos2, Rect};
use std::path::PathBuf;

const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

const NOTE: &str = "# Physics, lecture 4\n\nEnergy is **conserved**:\n\n\nAsk about the exam.\n";

fn open(dark: bool, name: &str, text: &str) -> (Ui, PathBuf) {
    let f = super::work_dir().join(name);
    std::fs::write(&f, text).unwrap();
    let mut ui = Ui::sized(dark, std::slice::from_ref(&f), vec2(1100.0, 860.0));
    ui.app().live_markdown.set_all(true);
    ui.settle();
    (ui, f)
}

fn caret_to(ui: &mut Ui, line: usize) {
    let doc = &mut ui.app().tab().doc;
    let at = doc.line_start(line);
    doc.set_caret(at, false);
    ui.settle();
}

fn press(ui: &mut Ui, label: &str) {
    let all = ui.seen();
    let s = all.iter().find(|s| s.label == label).unwrap_or_else(|| {
        let all: Vec<&String> = all.iter().map(|s| &s.label).collect();
        panic!("no {label}: {all:?}")
    });
    let at = s.rect.center();
    ui.click_at(at);
}

/// Whether something on the screen is called `label`.
#[cfg(target_os = "linux")]
fn has(ui: &Ui, label: &str) -> bool {
    ui.seen()
        .iter()
        .any(|s| s.label.contains(label) || s.value.contains(label))
}

/// Moves the pointer along `way`, pressed.
fn draw(ui: &mut Ui, way: &[Pos2]) {
    ui.hover(way[0]);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    ui.h.event(button(way[0], true));
    // several points a frame, as a pen sends them
    for some in way.chunks(4) {
        for p in some {
            ui.h.event(Event::PointerMoved(*p));
        }
        ui.frame();
    }
    ui.h.event(button(way[way.len() - 1], false));
    ui.settle();
}

/// The way of the pen that writes "E = mc²", more or less.
fn formula(r: Rect) -> Vec<Vec<Pos2>> {
    let o = r.left_top() + vec2(60.0, 60.0);
    let line = |a: (f32, f32), b: (f32, f32)| -> Vec<Pos2> {
        (0..=14)
            .map(|k| {
                let t = k as f32 / 14.0;
                let bend = (t * 7.0).sin() * 1.3;
                o + vec2(a.0 + (b.0 - a.0) * t + bend, a.1 + (b.1 - a.1) * t - bend)
            })
            .collect()
    };
    let arc = |c: (f32, f32), r: f32, from: f32, to: f32| -> Vec<Pos2> {
        (0..=24)
            .map(|k| {
                let a = (from + (to - from) * k as f32 / 24.0).to_radians();
                o + vec2(c.0 + r * a.cos(), c.1 - r * a.sin())
            })
            .collect()
    };
    let mut m = line((130.0, 60.0), (131.0, 26.0));
    m.extend(arc((142.0, 34.0), 11.0, 160.0, 0.0));
    m.extend(line((153.0, 36.0), (153.0, 60.0)));
    m.extend(line((153.0, 58.0), (155.0, 34.0)));
    m.extend(arc((166.0, 34.0), 11.0, 160.0, 0.0));
    m.extend(line((177.0, 36.0), (179.0, 60.0)));
    let mut two = arc((232.0, 8.0), 8.0, 160.0, -40.0);
    two.extend(line((238.0, 14.0), (224.0, 28.0)));
    two.extend(line((224.0, 28.0), (244.0, 27.0)));
    vec![
        line((0.0, 0.0), (1.0, 60.0)),
        line((0.0, 0.0), (36.0, -2.0)),
        line((1.0, 29.0), (28.0, 28.0)),
        line((1.0, 60.0), (38.0, 58.0)),
        line((64.0, 26.0), (96.0, 25.0)),
        line((64.0, 40.0), (96.0, 40.0)),
        m,
        arc((206.0, 44.0), 15.0, 50.0, 310.0),
        two,
    ]
}

fn sheet(ui: &Ui) -> Rect {
    let all = ui.seen();
    all.iter()
        .find(|s| s.label.starts_with("Handwriting: draw"))
        .expect("the sheet")
        .rect
}

#[test]
fn handwriting_in_a_note() {
    super::isolated("notes_media::handwriting_in_a_note", || {
        for dark in [false, true] {
            let name = if dark { "dark" } else { "light" };
            let (mut ui, file) = open(dark, &format!("{name}.md"), NOTE);
            caret_to(&mut ui, 4);
            press(&mut ui, "Handwriting");
            let r = sheet(&ui);
            assert!(r.width() > 500.0 && r.height() > 200.0, "{r:?}");
            for way in formula(r) {
                draw(&mut ui, &way);
            }
            press(&mut ui, "Highlighter");
            let y = r.top() + 130.0;
            draw(
                &mut ui,
                &[pos2(r.left() + 50.0, y), pos2(r.left() + 180.0, y)],
            );
            press(&mut ui, "Pen");
            press(&mut ui, "Blue");
            draw(
                &mut ui,
                &[pos2(r.left() + 330.0, y), pos2(r.left() + 420.0, y - 40.0)],
            );
            let strokes = |ui: &mut Ui| ui.app().ink.sheet.as_ref().unwrap().drawing.strokes.len();
            assert_eq!(strokes(&mut ui), 11);
            ui.shot(&format!("ink-drawing-{name}"));
            // undo and redo are the pen's while it draws
            ui.key(CTRL, Key::Z);
            assert_eq!(strokes(&mut ui), 10);
            ui.key(CTRL, Key::Y);
            assert_eq!(strokes(&mut ui), 11);
            press(&mut ui, "Eraser: removes whole strokes");
            draw(
                &mut ui,
                &[
                    pos2(r.left() + 380.0, y - 60.0),
                    pos2(r.left() + 380.0, y + 20.0),
                ],
            );
            assert_eq!(strokes(&mut ui), 10);
            ui.key(Modifiers::NONE, Key::Escape);
            assert!(ui.app().ink.sheet.is_none());
            ui.settle();
            ui.shot(&format!("ink-note-{name}"));
            // the note links a picture next to it
            let text = ui.text().replace("\r\n", "\n");
            let link = text
                .lines()
                .find(|l| l.starts_with("![Handwriting]("))
                .unwrap();
            let svg = link
                .trim_start_matches("![Handwriting](")
                .trim_end_matches(')');
            let picture = file.with_file_name(svg);
            let kept = std::fs::read_to_string(&picture).unwrap();
            let kept = crate::ink::drawing::Drawing::from_svg(&kept).unwrap();
            assert_eq!(kept.strokes.len(), 10);
            assert!(
                text.contains(&format!("conserved**:\n\n{link}\n\nAsk about")),
                "{text}"
            );

            // the pencil over it goes on with it
            let spot = ui.app().tab().view.live_md.as_ref().unwrap().spots[0].rect;
            ui.hover(spot.center());
            press(&mut ui, "Draw on this handwriting");
            ui.settle();
            assert_eq!(strokes(&mut ui), 10);
            press(&mut ui, "Pen");
            draw(
                &mut ui,
                &[pos2(r.left() + 330.0, y), pos2(r.left() + 420.0, y)],
            );
            // another command: the drawing is done first
            let ctx = ui.h.ctx.clone();
            ui.app()
                .run_command(&ctx, crate::resources::cmd::IDM_FILE_SAVE);
            ui.settle();
            let again = std::fs::read_to_string(&picture).unwrap();
            assert_eq!(again.matches("<path").count(), 11);
            std::fs::remove_file(picture).unwrap();
        }
    });
}

#[test]
fn handwriting_without_a_file() {
    super::isolated("notes_media::handwriting_without_a_file", || {
        let mut ui = Ui::sized(false, &[], vec2(1000.0, 700.0));
        let ctx = ui.h.ctx.clone();
        let start = |ui: &mut Ui| {
            ui.app().run_command(&ctx, crate::ink::CMD_HANDWRITING);
            ui.settle();
        };
        // nothing drawn: nothing left behind
        start(&mut ui);
        sheet(&ui);
        ui.key(Modifiers::NONE, Key::Escape);
        assert!(!ui.text().contains("Handwriting"), "{}", ui.text());
        start(&mut ui);
        let r = sheet(&ui);
        // it grows as the writing gets to its end
        draw(
            &mut ui,
            &[
                r.left_bottom() + vec2(20.0, -30.0),
                r.left_bottom() + vec2(90.0, -20.0),
            ],
        );
        assert!(sheet(&ui).height() > r.height() + 50.0);
        ui.key(Modifiers::NONE, Key::Escape);
        let text = ui.text();
        assert!(
            text.starts_with("![Handwriting](data:image/svg+xml;base64,"),
            "{text}"
        );
        let spot = ui.app().tab().view.live_md.as_ref().unwrap().spots[0].rect;
        ui.click_at(spot.center());
        assert!(spot.height() > 150.0 && spot.height() < 260.0, "{spot:?}");
    });
}

/// Programs that stand in for the sound system: a microphone that hears
/// `hears`, and a loudspeaker that takes its time.
#[cfg(target_os = "linux")]
fn sound_system(hears: &[f32]) {
    use std::os::unix::fs::PermissionsExt;
    let dir = super::work_dir().join("bin");
    std::fs::create_dir_all(&dir).unwrap();
    let sound = hears.iter().map(|s| (s * 32767.0) as i16);
    let sound: Vec<u8> = sound.flat_map(i16::to_le_bytes).collect();
    std::fs::write(dir.join("sound"), sound).unwrap();
    let put = |name: &str, text: String| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let sound = dir.join("sound").display().to_string();
    let pieces = hears.len().div_ceil(1600);
    put(
        "parec",
        format!(
            "#!/bin/sh\nexec 3< '{sound}'\n\
             for i in $(seq {pieces}); do dd bs=3200 count=1 <&3 2>/dev/null; sleep 0.1; done\n"
        ),
    );
    put("paplay", "#!/bin/sh\nexec cat > /dev/null\n".into());
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{path}", dir.display()));
}

/// Frames until `done`, for four seconds.
#[cfg(target_os = "linux")]
fn wait(ui: &mut Ui, what: &str, done: &dyn Fn(&mut Ui) -> bool) {
    wait_long(ui, what, 4, done);
}

#[cfg(target_os = "linux")]
fn wait_long(ui: &mut Ui, what: &str, seconds: u64, done: &dyn Fn(&mut Ui) -> bool) {
    let until = std::time::Instant::now() + super::secs(seconds);
    while std::time::Instant::now() < until {
        ui.frame();
        if done(ui) {
            ui.settle();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    ui.shot("audio-trouble");
    panic!("{what}: {:?}\n{}", ui.message(), ui.text());
}

/// With a real model, which is downloaded (43 MB), and a recording of
/// someone who speaks English for some seconds:
/// `NOTEPADEX_SPEECH_MODELS=<folder> NOTEPADEX_SPEECH_FILE=<file> cargo test
/// -p notepadex a_real_transcript -- --ignored`
#[cfg(target_os = "linux")]
#[test]
#[ignore]
fn a_real_transcript() {
    // (the test itself has no network)
    let models = PathBuf::from(std::env::var_os("NOTEPADEX_SPEECH_MODELS").unwrap());
    let tiny = nex_speech::models::find("tiny").unwrap();
    if !super::running() && !tiny.ready(&models) {
        tiny.download(&models, &mut |_| true).unwrap();
    }
    super::isolated("notes_media::a_real_transcript", || {
        let file = std::env::var("NOTEPADEX_SPEECH_FILE").unwrap();
        let sound = nex_speech::audio::read(std::path::Path::new(&file), &mut || true).unwrap();
        sound_system(&sound);
        let (mut ui, _) = open(false, "speech.md", "# Speech\n");
        ui.app().dictation.choose("tiny");
        caret_to(&mut ui, 1);
        press(&mut ui, "Record Audio");
        let all = sound.len() as u64 / 16_000 + 3;
        // the microphone ends with the file
        wait_long(&mut ui, "it goes on", all + 20, &|ui| {
            ui.text().contains("![Recording ")
                && !ui.app().command_checked(crate::note_audio::CMD_RECORD)
        });
        // with a model there, the transcript is made at once
        assert!(has(&ui, "Transcribing"));
        ui.shot("audio-writing");
        wait_long(&mut ui, "no transcript", 60, &|ui| {
            ui.text().contains("#t=") && !has(ui, "Transcribing")
        });
        ui.shot("audio-transcript");
        println!("{}", ui.text());
        assert!(!has(&ui, "Transcribe"));
    });
}

#[cfg(target_os = "linux")]
#[test]
fn a_recording_in_a_note() {
    super::isolated("notes_media::a_recording_in_a_note", || {
        use nex_speech::whisper::Segment;
        let tone = |i| (i as f32 * 0.17).sin() * 0.2;
        sound_system(&(0..16_000 * 60).map(tone).collect::<Vec<f32>>());
        for dark in [false, true] {
            let name = if dark { "dark" } else { "light" };
            let (mut ui, file) = open(dark, &format!("talk {name}.md"), NOTE);
            caret_to(&mut ui, 4);
            press(&mut ui, "Record Audio");
            wait(&mut ui, "no recording", &|ui| {
                ui.text().contains("![Recording ")
            });
            // the notes go on below it meanwhile
            ui.type_text("Kinetic and potential");
            assert!(has(&ui, "Recording into the note"));
            ui.shot(&format!("audio-recording-{name}"));
            press(&mut ui, "Stop");
            wait(&mut ui, "it does not stop", &|ui| {
                !ui.app().command_checked(crate::note_audio::CMD_RECORD)
            });
            let text = ui.text();
            let link = text
                .lines()
                .find(|l| l.starts_with("![Recording "))
                .unwrap();
            let src = link
                .rsplit_once("](")
                .unwrap()
                .1
                .trim_end_matches(')')
                .to_string();
            assert!(
                text.contains(&format!("({src})\nKinetic and potential")),
                "{text}"
            );
            let sound = nex_speech::audio::read(&file.with_file_name(&src), &mut || true);
            let sound = sound.unwrap();
            assert!(sound.len() > 1000 && sound.iter().any(|s| s.abs() > 0.1));

            // no speech model here: what one would have heard
            let long = file.with_file_name("lecture.ogg");
            let mut r = nex_speech::recorder::Recorder::create(&long).unwrap();
            r.push(&vec![0.01; 16_000 * 65]).unwrap();
            r.finish().unwrap();
            let note =
                format!("{NOTE}\n![Recording 2026-12-24 10:15](lecture.ogg)\n\nMore notes.\n");
            let doc = &mut ui.app().tab().doc;
            doc.set_text(&note);
            doc.set_caret(0, false);
            ui.settle();
            assert!(has(&ui, "Transcribe"));
            let said = |start, text: &str| Segment {
                start,
                end: start + 4.0,
                text: text.into(),
            };
            let lines = crate::note_audio::transcript::lines(
                "lecture.ogg",
                &[
                    said(
                        0.0,
                        "Good morning. Today we look at the conservation of energy.",
                    ),
                    said(
                        6.2,
                        "A ball that falls turns potential energy into kinetic energy.",
                    ),
                    said(
                        12.6,
                        "The sum of the two stays the same, as long as nothing slows it down.",
                    ),
                    said(21.0, "In the exam I will ask you to show that."),
                ],
            );
            let doc = &mut ui.app().tab().doc;
            assert!(crate::note_audio::transcript::place(
                doc,
                "lecture.ogg",
                &lines
            ));
            ui.settle();
            assert!(!has(&ui, "Transcribe"));

            // a click on a time plays from there, and its line is lit
            let doc = &ui.app().tab().doc;
            let text = doc.text();
            let line = text.lines().position(|l| l.contains("00:12")).unwrap();
            let start = doc.line_start(line);
            let live = ui.app().tab().view.live_md.clone().unwrap();
            let hit = live.hits.iter().find(|h| h.line_start == start).unwrap();
            let at = live.origin + hit.rect.min.to_vec2();
            let mut x = at.x;
            let time = loop {
                let p = pos2(x, at.y + hit.rect.height() / 2.0);
                let doc = &ui.app().tab().doc;
                let rel = p - live.origin.to_vec2();
                if crate::live_markdown::hover_clickable(&live.hits, doc, rel, false) {
                    break p + vec2(10.0, 0.0);
                }
                x += 2.0;
                assert!(x < at.x + 200.0, "no time to click");
            };
            let began = std::time::Instant::now();
            ui.click_at(time);
            wait(&mut ui, "it does not play", &|ui| has(ui, "Pause"));
            let path = long.clone();
            assert!(ui.app().note_audio.is_playing(&path));
            std::thread::sleep(std::time::Duration::from_millis(400));
            ui.frame();
            let position = |ui: &mut Ui| ui.app().note_audio.position(&path);
            let now = position(&mut ui);
            let most = 13.6 + began.elapsed().as_secs_f64();
            assert!(now > 12.7 && now < most, "{now}, not {most}");
            ui.shot(&format!("audio-playing-{name}"));

            // the preview has the same player
            ui.app()
                .panels
                .toggle(crate::panels::Panel::MarkdownPreview);
            ui.settle();
            ui.shot(&format!("audio-preview-{name}"));
            let players = ui.seen().iter().filter(|s| s.label == "Pause").count();
            assert_eq!(players, 2);
            press(&mut ui, "Pause");
            assert!(!has(&ui, "Pause"));
            assert!(position(&mut ui) > 12.7);
            press(&mut ui, "1×");
            assert!(has(&ui, "1.25×"));
            let text = ui.text();
            assert!(text.contains("![Recording 2026-12-24 10:15](lecture.ogg)\n\n- [00:00]"));
            std::fs::remove_file(long).unwrap();
        }
    });
}

/// Plays the videos of crates/nex-video with ffmpeg, where that is installed.
#[cfg(target_os = "linux")]
#[test]
fn a_video_in_a_note_and_its_preview() {
    super::isolated("notes_media::a_video_in_a_note_and_its_preview", || {
        if std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_err()
        {
            eprintln!("no ffmpeg: not tested");
            return;
        }
        sound_system(&[]);
        let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../nex-video/testdata");
        for (name, times) in [("film.mp4", "9"), ("film.webm", "9"), ("turned.mp4", "0")] {
            // (twenty seconds, so that a slow computer does not come too late)
            let made = std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-stream_loop", times, "-i"])
                .arg(from.join(name))
                .args(["-c", "copy"])
                .arg(super::work_dir().join(name))
                .status();
            assert!(made.unwrap().success());
        }
        let videos = |ui: &Ui, name: &str| -> Vec<Rect> {
            let label = format!("Video {name}");
            let all = ui.seen();
            all.iter()
                .filter(|s| s.label == label)
                .map(|s| s.rect)
                .collect()
        };
        for dark in [false, true] {
            let name = if dark { "dark" } else { "light" };
            let text = "# Videos\n\n![The film](film.mp4)\n\n\
                        <video width=\"240\" controls>\n  <source src=\"film.webm\">\n</video>\n\n\
                        ![](turned.mp4)\n\nThe end, with a [ ] box.\n";
            let (mut ui, file) = open(dark, &format!("films {name}.md"), text);
            ui.app()
                .panels
                .toggle(crate::panels::Panel::MarkdownPreview);
            // in the note, where HTML of several lines is text, and the preview
            wait(&mut ui, "no videos", &|ui| {
                videos(ui, "film.mp4").len() == 2 && videos(ui, "film.webm").len() == 1
            });
            assert!(!ui.app().note_audio.has_pictures(), "it decodes before");
            let r = videos(&ui, "film.mp4")[1];
            assert!((r.width() / r.height() - 16.0 / 9.0).abs() < 0.1, "{r:?}");
            let small = videos(&ui, "film.webm")[0];
            assert!(
                small.height() > 120.0 && small.height() < 150.0,
                "{small:?}"
            );
            if let Some(t) = videos(&ui, "turned.mp4").first() {
                assert!(t.height() > 300.0, "{t:?}");
            }

            for (video, at) in [("film.mp4", r), ("film.webm", small)] {
                let path = file.with_file_name(video);
                ui.click_at(at.center());
                assert!(ui.app().note_audio.is_playing(&path));
                wait(&mut ui, "it has no picture", &|ui| {
                    ui.app().note_audio.shown(&path).is_some_and(|s| s > 0.4)
                });
                let audio = &ui.app().note_audio;
                let late = audio.position(&path) - audio.shown(&path).unwrap();
                assert!(late.abs() < 0.3, "{video} is {late} s late");
                // a click stops it, and the picture stays
                ui.click_at(at.center());
                assert!(!ui.app().note_audio.is_playing(&path));
                assert!(ui.app().note_audio.shown(&path).is_some());
                ui.shot(&format!("video-{video}-{name}"));
                // also after the graphics driver was started again
                let ctx = ui.h.ctx.clone();
                crate::textures::again(&ctx);
                wait(&mut ui, "the picture does not come back", &|ui| {
                    let audio = &ui.app().note_audio;
                    let place = audio.position(&path);
                    audio.shown(&path).is_some_and(|s| (s - place).abs() < 0.3)
                });
            }
            // to its end, and back to the start
            let path = file.with_file_name("film.mp4");
            let ctx = ui.h.ctx.clone();
            ui.app().note_audio.play(&ctx, &path, 19.0);
            wait(&mut ui, "it does not end", &|ui| {
                !ui.app().note_audio.is_playing(&path)
            });
            wait(&mut ui, "it stays at the end", &|ui| {
                ui.app().note_audio.shown(&path).is_some_and(|s| s < 0.1)
            });
            assert_eq!(ui.message(), None);
            assert_eq!(ui.text(), text);
            // a file that is no video says so
            std::fs::write(file.with_file_name("broken.mp4"), "no video").unwrap();
            let doc = &mut ui.app().tab().doc;
            doc.set_text("![](broken.mp4)\n\n<video src=\"https://example.com/a.mp4\"></video>\n");
            ui.settle();
            wait(&mut ui, "a text plays", &|_| true);
            ui.shot(&format!("video-broken-{name}"));
        }
    });
}
