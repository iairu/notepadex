//! What a document may load on its own: the pictures, recordings and files
//! that a note, a canvas, a diagram or a comment names.
//!
//! A picture on a network share (`![](\\server\share\a.png)`) makes Windows
//! sign in to that server, and one on the web tells its site that the
//! document was opened. Whoever wrote the document chooses both, so neither
//! is loaded until the user says so. A bar at the bottom of the window names
//! what was left out:
//!
//! - web pictures are shown for a site until NotepadEX closes, or always
//!   (Preferences > Cloud & Link);
//! - a network server goes through the Network Path Warning (netpath), and
//!   its answers are kept there.
//!
//! What is on the server the document itself was opened from is loaded, as
//! Windows has signed in to that one already.
//!
//! Every reader asks [`web`] or [`file`] before it touches an address.

use crate::app::App;
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;

/// Preferences > Cloud & Link > "Show web pictures without asking".
pub const SETTING: &str = "IDC_CHECK_WEBPICTURES";
pub const PAGE: &str = "Cloud & Link";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Source {
    /// The site of a web picture.
    Web(String),
    /// A network server.
    Server(String),
}

struct Blocked {
    source: Source,
    /// The first path or address that was left out.
    what: String,
    /// The frame it was last asked for.
    seen: u64,
}

#[derive(Default)]
struct State {
    /// Web pictures need no answer.
    always: bool,
    /// The sites whose pictures are shown until NotepadEX closes.
    sites: HashSet<String>,
    /// The servers that documents were opened from.
    own: HashSet<String>,
    blocked: Vec<Blocked>,
    /// What the user chose to leave out: the bar does not name it again.
    hidden: HashSet<Source>,
    frame: u64,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn block(source: Source, what: &str) {
    with(|s| {
        let frame = s.frame;
        match s.blocked.iter_mut().find(|b| b.source == source) {
            Some(b) => b.seen = frame,
            None => s.blocked.push(Blocked {
                source,
                what: what.to_string(),
                seen: frame,
            }),
        }
    });
}

/// The site of a web address, as the download reads it.
fn site(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    url.host_str().map(|h| h.to_ascii_lowercase())
}

/// Whether the web picture `url` may be downloaded now, or why not.
pub fn web(url: &str) -> Result<(), String> {
    let site = site(url).ok_or("This web address can't be read")?;
    if with(|s| s.always || s.sites.contains(&site)) {
        return Ok(());
    }
    block(Source::Web(site.clone()), url);
    Err(format!(
        "Not loaded: this picture is on the web, at {site}. Choose Show in the bar at the \
         bottom of the window, or turn on \"Show web pictures without asking\" in \
         Preferences > Cloud & Link"
    ))
}

/// Where a path leads.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    Here,
    Server(String),
    /// A path of Windows' own namespaces that is no drive and no share. It
    /// can lead to a server too, without naming it where one looks.
    Odd,
}

fn place(path: &str) -> Place {
    let p = path.replace('/', "\\");
    // \\?\C:\x, \\.\C:\x and \??\C:\x are files here
    if let Some(rest) = ["\\\\?\\", "\\\\.\\", "\\??\\"]
        .iter()
        .find_map(|n| p.strip_prefix(n))
    {
        let b = rest.as_bytes();
        if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' {
            return Place::Here;
        }
        if !crate::netpath::is_unc_path(&p) || !p.starts_with("\\\\?\\") {
            return Place::Odd;
        }
    }
    if !crate::netpath::is_unc_path(&p) || nex_core::wsl::split_str(&p).is_some() {
        return Place::Here;
    }
    match crate::netpath::server_name(&p) {
        Some(s) if s != "." && s != "?" => Place::Server(s.to_ascii_lowercase()),
        _ => Place::Odd,
    }
}

/// Whether the file at `path`, which a document names, may be read now, or
/// why not. Nothing is looked up on the disk for the answer: that alone
/// would sign in.
pub fn file(path: &Path) -> Result<(), String> {
    // (the web app has only the folders it was given)
    if crate::platform::IS_WEB {
        return Ok(());
    }
    let path = path.to_string_lossy();
    let server = match place(&path) {
        Place::Here => return Ok(()),
        Place::Odd => return Err("Not loaded: this is not the path of an ordinary file".into()),
        Place::Server(s) => s,
    };
    if with(|s| s.own.contains(&server)) {
        return Ok(());
    }
    use crate::netpath::{verdict, Verdict};
    match verdict(&path, false) {
        Verdict::Load => return Ok(()),
        // "Always skip" was chosen: nothing to ask
        Verdict::Skip => {}
        Verdict::Ask => block(Source::Server(server.clone()), &path),
    }
    Err(format!(
        "Not loaded: this is on the network server {server}, and loading it can give that \
         server your Windows login details"
    ))
}

/// The user opened a document (or a folder) at `path`: what it names on the
/// same server is loaded.
pub fn opened(path: &Path) {
    // (every frame: most paths are not on a server)
    let text = path.to_string_lossy();
    if !text.starts_with(['/', '\\']) {
        return;
    }
    if let Place::Server(server) = place(&text) {
        with(|s| s.own.insert(server));
    }
}

/// `names`, the first few of them.
fn list(names: &[String]) -> String {
    const SHOWN: usize = 3;
    let mut out: Vec<String> = names.iter().take(SHOWN).map(|n| shorten(n)).collect();
    if names.len() > SHOWN {
        out.push(crate::said!("{} more", names.len() - SHOWN));
    }
    match out.pop() {
        Some(last) if !out.is_empty() => crate::said!("{} and {last}", out.join(", ")),
        Some(last) => last,
        None => String::new(),
    }
}

/// A long name without its start: its end says whose site it is.
fn shorten(name: &str) -> String {
    const MAX: usize = 40;
    let n = name.chars().count();
    if n <= MAX {
        return name.to_string();
    }
    let end: String = name.chars().skip(n - MAX + 1).collect();
    format!("…{end}")
}

enum Answer {
    ShowWeb,
    AlwaysWeb,
    ShowServers,
    Hide(Vec<Source>),
}

/// Once a frame, after the documents were drawn: the bar. Returns the room
/// it takes above the bottom of the window.
pub fn frame(app: &mut App, ctx: &egui::Context) -> f32 {
    let always = app.dialogs.preference_page(PAGE).checked(SETTING);
    let (web, servers) = with(|s| {
        if std::mem::replace(&mut s.always, always) != always {
            ctx.request_repaint();
        }
        // what the last two frames did not ask for is no longer on screen
        let now = s.frame;
        s.frame += 1;
        s.blocked.retain(|b| b.seen + 1 >= now);
        let (mut web, mut servers) = (Vec::new(), Vec::new());
        for b in s.blocked.iter().filter(|b| !s.hidden.contains(&b.source)) {
            match &b.source {
                Source::Web(site) if !always && !s.sites.contains(site) => web.push(site.clone()),
                Source::Web(_) => {}
                Source::Server(server) => servers.push((server.clone(), b.what.clone())),
            }
        }
        (web, servers)
    });
    if web.is_empty() && servers.is_empty() {
        return 0.0;
    }
    let names: Vec<String> = servers.iter().map(|(s, _)| s.clone()).collect();
    let (answer, height) = bar(ctx, &app.theme, &web, &names);
    match answer {
        None => return height,
        Some(Answer::ShowWeb) => with(|s| s.sites.extend(web)),
        Some(Answer::AlwaysWeb) => app
            .dialogs
            .preference_page_mut(PAGE)
            .set_checked(SETTING, true),
        // the Network Path Warning, once for each server
        Some(Answer::ShowServers) => {
            for (server, path) in servers {
                // (not asked for twice while the question waits)
                with(|s| s.hidden.insert(Source::Server(server.clone())));
                let origin = crate::netpath::Origin::Document;
                crate::netpath::ask(&path, origin, move |_, ctx, load| {
                    if load {
                        with(|s| s.hidden.remove(&Source::Server(server)));
                    }
                    ctx.request_repaint();
                });
            }
        }
        Some(Answer::Hide(sources)) => with(|s| s.hidden.extend(sources)),
    }
    ctx.request_repaint();
    height
}

fn bar(
    ctx: &egui::Context,
    t: &crate::theme::Theme,
    web: &[String],
    servers: &[String],
) -> (Option<Answer>, f32) {
    let mut answer = None;
    let shown = egui::Area::new(egui::Id::unique("doc_sources_bar"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-24.0, -40.0))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(t.dialog_bg)
                .show(ui, |ui| {
                    ui.visuals_mut().override_text_color = Some(t.text);
                    if !web.is_empty() {
                        ui.horizontal(|ui| {
                            ui.label(format!("Web pictures not shown: {}", list(web)))
                                .on_hover_text(
                                    "Loading a picture tells its site that you opened this \
                                     document, and when.",
                                );
                            if ui
                                .button("Show")
                                .on_hover_text("Show pictures of these sites until you close NotepadEX")
                                .clicked()
                            {
                                answer = Some(Answer::ShowWeb);
                            }
                            if ui
                                .button("Always Show")
                                .on_hover_text(
                                    "Show all web pictures from now on (Preferences > Cloud & Link)",
                                )
                                .clicked()
                            {
                                answer = Some(Answer::AlwaysWeb);
                            }
                            if ui.button("Not Now").clicked() {
                                let all = web.iter().cloned().map(Source::Web);
                                answer = Some(Answer::Hide(all.collect()));
                            }
                        });
                    }
                    if !servers.is_empty() {
                        ui.horizontal(|ui| {
                            let names = list(servers);
                            ui.label(format!("Files on a network server not shown: {names}"))
                                .on_hover_text(
                                    "Loading them can give the server your Windows login details.",
                                );
                            if ui.button("Show...").clicked() {
                                answer = Some(Answer::ShowServers);
                            }
                            if ui.button("Not Now").clicked() {
                                let all = servers.iter().cloned().map(Source::Server);
                                answer = Some(Answer::Hide(all.collect()));
                            }
                        });
                    }
                });
        });
    (answer, shown.response.rect.height() + 8.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(s: &str) -> Place {
        Place::Server(s.into())
    }

    #[test]
    fn where_paths_lead() {
        for p in [
            "C:\\a.png",
            "/home/me/a.png",
            "\\a.png",
            "\\\\?\\C:\\a.png",
            "\\??\\C:\\a.png",
            "\\\\wsl.localhost\\Ubuntu\\a.png",
        ] {
            assert_eq!(place(p), Place::Here, "{p}");
        }
        for p in [
            "\\\\Evil\\s\\a.png",
            "//evil/s/a.png",
            "\\/evil\\s\\a.png",
            "\\\\?\\UNC\\evil\\s\\a.png",
        ] {
            assert_eq!(place(p), server("evil"), "{p}");
        }
        assert_eq!(place("\\\\evil@80\\s\\a.png"), server("evil@80"));
        for p in [
            "\\\\.\\UNC\\evil\\s\\a.png",
            "\\??\\UNC\\evil\\s\\a.png",
            "\\\\?\\GLOBALROOT\\Device\\Mup\\evil\\s\\a.png",
            "\\\\\\evil\\s\\a.png",
            "\\\\evil",
        ] {
            assert_eq!(place(p), Place::Odd, "{p}");
        }
    }

    #[test]
    fn web_pictures_wait_for_an_answer() {
        assert!(web("https://img.example.com/a.png").is_err());
        with(|s| s.sites.insert("img.example.com".into()));
        assert!(web("https://IMG.example.com/b.png").is_ok());
        // read as the download reads it, not as it looks
        assert!(web("https://img.example.com@evil.example/a.png").is_err());
        assert!(web("https://evil.example\\@img.example.com/a.png").is_err());
        with(|s| s.always = true);
        assert!(web("https://evil.example/a.png").is_ok());
    }

    #[test]
    fn a_documents_own_server_is_loaded() {
        opened(Path::new("\\\\nas\\notes\\a.md"));
        assert!(file(Path::new("\\\\NAS\\pictures\\a.png")).is_ok());
        assert!(file(Path::new("C:\\a.png")).is_ok());
    }

    #[test]
    fn long_names_keep_their_end() {
        let long = format!("{}.evil.example", "github.com.".repeat(8));
        assert!(shorten(&long).ends_with(".evil.example"));
        let names: Vec<String> = ["a", "b", "c", "d", "e"].map(String::from).into();
        assert_eq!(list(&names), "a, b, c and 2 more");
        assert_eq!(list(&names[..1]), "a");
    }
}
