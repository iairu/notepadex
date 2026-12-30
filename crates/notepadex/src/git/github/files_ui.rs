//! The Files tab of a pull request: the review being written, and every
//! file's changes with the comments on their lines.

use super::drafts::LineDraft;
use super::model::{Item, Row};
use super::ui::comment_box;
use super::*;
use crate::motion::UiExt as _;
use crate::roles::roles;
use crate::theme::Theme;
use egui::{pos2, vec2, Color32, FontId, Rect, RichText, Ui};

/// What the clicks asked for, done once the tab is drawn.
#[derive(Default)]
struct Acts {
    compose: Option<Composer>,
    /// Shift+click: the comment being written starts or ends here.
    extend: Option<(String, Side, usize)>,
    add_to_review: bool,
    post_now: bool,
    cancel: bool,
    /// A comment of the review to remove, or to write again.
    remove: Option<LineDraft>,
    edit: Option<LineDraft>,
    open: Option<(PathBuf, usize)>,
    diff: Option<(String, String)>,
    submit: Option<&'static str>,
    save: bool,
}

/// The comments on one line: the first and its answers.
type Thread<'a> = Vec<&'a LineComment>;

/// Groups the comments on file `path` into threads, oldest first.
fn threads<'a>(all: &'a [LineComment], path: &str) -> Vec<Thread<'a>> {
    let mut list: Vec<Thread> = Vec::new();
    for c in all.iter().filter(|c| c.path == path) {
        match c.reply_to {
            Some(first) => match list.iter_mut().find(|t| t[0].id == first) {
                Some(t) => t.push(c),
                // the first one was deleted: its answers stay together
                None => match list.iter_mut().find(|t| t[0].reply_to == Some(first)) {
                    Some(t) => t.push(c),
                    None => list.push(vec![c]),
                },
            },
            None => list.push(vec![c]),
        }
    }
    list
}

/// The local file of a path the server gave, when it is one inside the folder.
fn local_file(root: &Path, path: &str) -> Option<PathBuf> {
    let rel = Path::new(path);
    rel.components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
        .then(|| root.join(rel))
}

impl GitHub {
    pub(super) fn files_ui(
        &mut self,
        app: &mut App,
        ui: &mut Ui,
        root: &Path,
        key: &Key,
        item: &Item,
    ) {
        let t = app.theme;
        let ctx = ui.ctx().clone();
        let d = self.detail(key.clone());
        let (sha, files) = match &d.files.value {
            None => {
                ui.busy();
                return;
            }
            Some(Err(e)) => {
                ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
                return;
            }
            Some(Ok(f)) => (f.sha.clone(), f.files.clone()),
        };
        let comments: Vec<LineComment> = d.line_comments.ok().cloned().unwrap_or_default();
        let comments_error = match &d.line_comments.value {
            Some(Err(e)) => Some(e.clone()),
            _ => None,
        };
        let login = self.login(&key.0.host).map(|l| l.name.clone());
        let signed_in = login.is_some();
        // GitHub takes no verdict on one's own pull request; GitLab leaves
        // that to the project's settings
        let own = key.0.forge() == Forge::GitHub
            && login.is_some_and(|l| l.eq_ignore_ascii_case(&item.author));
        let mut acts = Acts::default();
        egui::ScrollArea::vertical()
            .id_salt(("github_files", key.1))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if signed_in {
                    self.review_ui(ui, key, &files, own, &mut acts);
                } else {
                    ui.label(RichText::new("Sign in to comment and review.").weak());
                }
                if let Some(e) = comments_error {
                    ui.add(egui::Label::new(RichText::new(e).color(t.error)).wrap());
                }
                ui.horizontal_wrapped(|ui| {
                    let d = self.details.entry(key.clone()).or_default();
                    if ui.small_button("Expand All").clicked() {
                        d.open = files.iter().map(|f| f.path.clone()).collect();
                    }
                    if ui.small_button("Collapse All").clicked() {
                        d.open.clear();
                    }
                    if ui
                        .small_button("Open Diff in a Tab")
                        .on_hover_text("All the changes, as a read-only diff document")
                        .clicked()
                    {
                        let text: String = files.iter().map(File::unified).collect();
                        let sign = key.0.forge().sign(true);
                        acts.diff = Some((format!("{} {sign}{}.diff", key.0.name, key.1), text));
                    }
                    if !d.viewed.is_empty() {
                        ui.label(
                            RichText::new(crate::said!(
                                "{} of {} viewed",
                                d.viewed.len(),
                                files.len()
                            ))
                            .small()
                            .weak(),
                        );
                    }
                });
                for f in files.iter() {
                    self.file_ui(ui, root, key, f, &comments, signed_in, &t, &mut acts);
                }
                ui.add_space(12.0);
            });
        self.do_acts(app, &ctx, key, &sha, &files, acts);
    }

    /// The review being written: its text, its comments and the verdicts.
    fn review_ui(&mut self, ui: &mut Ui, key: &Key, files: &[File], own: bool, acts: &mut Acts) {
        let busy = self.running(&sending(key));
        let draft = self.drafts.of(key);
        let n = draft.lines.len();
        let title = match n {
            0 => crate::native_lang::ui("Review").into_owned(),
            1 => crate::native_lang::ui("Review (1 comment)").into_owned(),
            n => crate::said!("Review ({n} comments)"),
        };
        egui::CollapsingHeader::new(RichText::new(title).strong())
            .id_salt(("github_review", key.1))
            .default_open(n > 0)
            .show(ui, |ui| {
                let field = ui.add(
                    egui::TextEdit::multiline(&mut draft.summary)
                        .hint_text("What do you think of the changes as a whole?")
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                acts.save |= field.lost_focus();
                let stale: Vec<&LineDraft> =
                    draft.lines.iter().filter(|l| !l.fits(files)).collect();
                for l in &stale {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} line {} changed since you commented on it: \"{}\"",
                                l.path, l.line, l.body
                            ))
                            .color(roles().warn),
                        );
                        if ui.small_button("Remove").clicked() {
                            acts.remove = Some((*l).clone());
                        }
                    });
                }
                let written = !draft.summary.trim().is_empty();
                let ready = !busy && stale.is_empty();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(ready && (written || n > 0), egui::Button::new("Comment"))
                        .on_hover_text("Submit the review without a verdict")
                        .clicked()
                    {
                        acts.submit = Some("COMMENT");
                    }
                    let tip = if own {
                        "This is your own pull request"
                    } else {
                        "Submit the review and approve the changes"
                    };
                    if ui
                        .add_enabled(ready && !own, egui::Button::new("Approve"))
                        .on_hover_text(tip)
                        .on_disabled_hover_text(tip)
                        .clicked()
                    {
                        acts.submit = Some("APPROVE");
                    }
                    let tip = if own {
                        "This is your own pull request"
                    } else {
                        "Submit the review and ask for changes: say above what has to change"
                    };
                    if ui
                        .add_enabled(
                            ready && !own && written,
                            egui::Button::new("Request Changes"),
                        )
                        .on_hover_text(tip)
                        .on_disabled_hover_text(tip)
                        .clicked()
                    {
                        acts.submit = Some("REQUEST_CHANGES");
                    }
                });
            });
    }

    #[allow(clippy::too_many_arguments)]
    fn file_ui(
        &mut self,
        ui: &mut Ui,
        root: &Path,
        key: &Key,
        f: &File,
        comments: &[LineComment],
        signed_in: bool,
        t: &Theme,
        acts: &mut Acts,
    ) {
        let threads = threads(comments, &f.path);
        let d = self.details.entry(key.clone()).or_default();
        let open = d.open.contains(&f.path);
        ui.add_space(4.0);
        egui::Frame::new()
            .fill(t.soft_bg)
            .inner_margin(egui::Margin::symmetric(4, 2))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (letter, colour) = match f.status.as_str() {
                        "added" | "copied" => ("A", roles().good),
                        "removed" => ("D", roles().bad),
                        "renamed" => ("R", roles().changed),
                        _ => ("M", roles().warn),
                    };
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut viewed = d.viewed.contains(&f.path);
                        if ui
                            .checkbox(&mut viewed, "")
                            .on_hover_text("Viewed: hides its changes")
                            .changed()
                        {
                            if viewed {
                                d.viewed.insert(f.path.clone());
                                d.open.remove(&f.path);
                            } else {
                                d.viewed.remove(&f.path);
                            }
                        }
                        if !threads.is_empty() {
                            ui.label(RichText::new(format!("🗨 {}", threads.len())).small());
                        }
                        ui.label(RichText::new(format!("−{}", f.deletions)).small().color(roles().bad));
                        ui.label(RichText::new(format!("+{}", f.additions)).small().color(roles().good));
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let arrow = if open { "⏷" } else { "⏵" };
                            if ui.add(egui::Button::new(arrow).frame(false)).clicked()
                                && !d.open.remove(&f.path)
                            {
                                d.open.insert(f.path.clone());
                            }
                            ui.label(RichText::new(letter).monospace().strong().color(colour));
                            let name = match &f.previous {
                                Some(p) if p != &f.path => format!("{p} → {}", f.path),
                                _ => f.path.clone(),
                            };
                            let resp = ui
                                .add(
                                    egui::Label::new(RichText::new(&name).strong())
                                        .sense(egui::Sense::click())
                                        .truncate(),
                                )
                                .on_hover_text(format!(
                                    "{name}\nClick to show or hide its changes, right-click for more"
                                ));
                            if resp.clicked() && !d.open.remove(&f.path) {
                                d.open.insert(f.path.clone());
                            }
                            resp.context_menu(|ui| {
                                if ui
                                    .button("Open File")
                                    .on_hover_text("The file in your folder, as checked out")
                                    .clicked()
                                {
                                    acts.open = local_file(root, &f.path).map(|p| (p, 1));
                                    ui.close();
                                }
                                if ui.button("Open Diff in a Tab").clicked() {
                                    let short = f.path.rsplit('/').next().unwrap_or(&f.path);
                                    acts.diff = Some((format!("{short}.diff"), f.unified()));
                                    ui.close();
                                }
                                if ui.button("Copy Path").clicked() {
                                    ui.ctx().copy_text(f.path.clone());
                                    ui.close();
                                }
                            });
                        });
                    });
                });
            });
        if !open {
            return;
        }
        if f.rows.is_empty() {
            ui.label(
                RichText::new(if f.too_large {
                    let forge = key.0.forge();
                    format!(
                        "{} does not send changes this large. Check the {} out to see them.",
                        forge.name(),
                        forge.pull()
                    )
                } else {
                    "No text changes to show.".to_string()
                })
                .small()
                .weak(),
            );
        }
        let drafts: Vec<LineDraft> = self
            .drafts
            .of(key)
            .lines
            .iter()
            .filter(|l| l.path == f.path)
            .cloned()
            .collect();
        let font = FontId::monospace(11.5);
        let digit = ui
            .painter()
            .layout_no_wrap("0".into(), font.clone(), t.text)
            .size();
        let gutter = digit.x * 11.0 + 14.0;
        let view = (ui.available_width() - gutter).max(1.0);
        let max_scroll = ((f.width + 2) as f32 * digit.x - view).max(0.0);
        // the lines marked by the comment being written
        let marked = self
            .composer
            .as_ref()
            .filter(|c| c.key == *key && c.path == f.path && c.reply_to.is_none())
            .map(|c| (c.side, c.start.unwrap_or(c.line), c.line));
        for row in &f.rows {
            let scroll = self.detail(key.clone()).scroll_x.min(max_scroll);
            let in_mark = row
                .anchor()
                .zip(marked)
                .is_some_and(|((s, l), (ms, a, b))| s == ms && (a..=b).contains(&l));
            let look = Look {
                font: &font,
                digit,
                gutter,
                scroll,
                marked: in_mark,
                can_comment: signed_in,
            };
            let did = row_ui(ui, row, &look, t);
            if let Some(dx) = did.scrolled {
                self.detail(key.clone()).scroll_x = (scroll - dx).clamp(0.0, max_scroll);
            }
            if did.open {
                let line = row.new.or(row.old).unwrap_or(1);
                acts.open = local_file(root, &f.path).map(|p| (p, line));
            }
            let Some((side, line)) = row.anchor() else {
                continue;
            };
            if did.comment {
                if did.shift && marked.is_some() {
                    acts.extend = Some((f.path.clone(), side, line));
                } else {
                    acts.compose = Some(Composer {
                        key: key.clone(),
                        path: f.path.clone(),
                        side,
                        line,
                        start: None,
                        reply_to: None,
                        text: String::new(),
                        fresh: true,
                    });
                }
            }
            for th in threads
                .iter()
                .filter(|th| th[0].side == side && th[0].line == Some(line))
            {
                self.thread_ui(ui, key, th, signed_in, t, acts);
            }
            for l in drafts.iter().filter(|l| l.side == side && l.line == line) {
                draft_ui(ui, l, t, acts);
            }
            if marked.is_some_and(|(s, _, l)| s == side && l == line) {
                self.composer_ui(ui, key, acts);
            }
        }
        // comments on lines that changed since, or on the whole file
        for th in &threads {
            let shown = th[0]
                .line
                .is_some_and(|l| f.line_text(th[0].side, l).is_some());
            if !shown {
                let on = match th[0].original_line {
                    Some(l) => format!("On line {l} of an earlier version"),
                    None => crate::native_lang::ui("On the file").into_owned(),
                };
                ui.label(RichText::new(on).small().weak());
                self.thread_ui(ui, key, th, signed_in, t, acts);
            }
        }
    }

    /// A thread of comments, and answering in it.
    fn thread_ui(
        &mut self,
        ui: &mut Ui,
        key: &Key,
        thread: &[&LineComment],
        signed_in: bool,
        t: &Theme,
        acts: &mut Acts,
    ) {
        let first = thread[0];
        for c in thread {
            let did = match c.start {
                Some(s) if c.reply_to.is_none() => {
                    crate::said!("on lines {s} to {}", c.line.unwrap_or(s))
                }
                _ => String::new(),
            };
            comment_box(
                ui,
                &mut self.markdown,
                ("github_line", c.id),
                (&c.author, &did, &c.created),
                &c.body,
                t,
            );
        }
        let id = first.reply_to.unwrap_or(first.id);
        let answering = self
            .composer
            .as_ref()
            .is_some_and(|c| c.key == *key && c.reply_to == Some(id));
        if answering {
            self.composer_ui(ui, key, acts);
        } else if signed_in && ui.small_button("Reply").clicked() {
            acts.compose = Some(Composer {
                key: key.clone(),
                path: first.path.clone(),
                side: first.side,
                line: first.line.unwrap_or(0),
                start: None,
                reply_to: Some(id),
                text: String::new(),
                fresh: true,
            });
        }
        ui.add_space(4.0);
    }

    /// The comment being written, under its line.
    fn composer_ui(&mut self, ui: &mut Ui, key: &Key, acts: &mut Acts) {
        let busy = self.running(&sending(key));
        let Some(c) = &mut self.composer else {
            return;
        };
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if c.reply_to.is_none() {
                let on = match c.start {
                    Some(s) => crate::said!("Lines {s} to {}", c.line),
                    None => crate::said!("Line {}", c.line),
                };
                ui.label(RichText::new(on).small().weak())
                    .on_hover_text("Shift+click the + of another line to comment on several");
            }
            let field = ui.add(
                egui::TextEdit::multiline(&mut c.text)
                    .hint_text("Comment (Markdown)")
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
            if std::mem::take(&mut c.fresh) {
                field.request_focus();
            }
            let ok = !busy && !c.text.trim().is_empty();
            ui.horizontal_wrapped(|ui| {
                if c.reply_to.is_some() {
                    acts.post_now |= ui.add_enabled(ok, egui::Button::new("Reply")).clicked();
                } else {
                    acts.add_to_review |= ui
                        .add_enabled(ok, egui::Button::new("Add to Review"))
                        .on_hover_text("Nobody sees it until you submit the review")
                        .clicked();
                    acts.post_now |= ui
                        .add_enabled(ok, egui::Button::new("Comment Now"))
                        .on_hover_text("Post this comment alone")
                        .clicked();
                }
                acts.cancel |= ui.button("Cancel").clicked();
            });
        });
    }

    fn do_acts(
        &mut self,
        app: &mut App,
        ctx: &egui::Context,
        key: &Key,
        sha: &str,
        files: &[File],
        acts: Acts,
    ) {
        let forge = key.0.forge();
        let site = forge.name();
        if let Some(new) = acts.compose {
            // a comment half written is not thrown away
            match &self.composer {
                Some(c) if !c.text.trim().is_empty() => {
                    app.notify(
                        ctx,
                        format!("{site}: finish or cancel the comment you are writing first"),
                    );
                }
                _ => self.composer = Some(new),
            }
        }
        if let (Some((path, side, line)), Some(c)) = (acts.extend, &mut self.composer) {
            let from = c.start.unwrap_or(c.line);
            let (a, b) = (from.min(line), from.max(line));
            let fits = files
                .iter()
                .find(|f| f.path == path)
                .is_some_and(|f| f.one_hunk(side, a, b));
            if c.path == path && c.side == side && fits {
                c.start = (a < b).then_some(a);
                c.line = b;
            } else {
                app.notify(
                    ctx,
                    format!("{site}: a comment covers lines of one side of one change"),
                );
            }
        }
        if acts.cancel {
            self.composer = None;
        }
        if acts.add_to_review {
            if let Some(c) = self.composer.take() {
                let text = files
                    .iter()
                    .find(|f| f.path == c.path)
                    .and_then(|f| f.line_text(c.side, c.line))
                    .unwrap_or_default();
                let line = LineDraft::from_composer(&c, text);
                self.drafts.of(key).lines.push(line);
                self.drafts.save();
            }
        }
        if acts.post_now {
            if let Some(c) = self.composer.clone() {
                self.error = None;
                self.post_line_comment(ctx, &c, sha);
            }
        }
        if let Some(l) = acts.remove {
            self.drafts.of(key).lines.retain(|o| *o != l);
            self.drafts.save();
        }
        if let Some(l) = acts.edit {
            if self
                .composer
                .as_ref()
                .is_some_and(|c| !c.text.trim().is_empty())
            {
                app.notify(
                    ctx,
                    format!("{site}: finish or cancel the comment you are writing first"),
                );
            } else {
                self.drafts.of(key).lines.retain(|o| *o != l);
                self.composer = Some(Composer {
                    key: key.clone(),
                    path: l.path,
                    side: l.side,
                    line: l.line,
                    start: l.start,
                    reply_to: None,
                    text: l.body,
                    fresh: true,
                });
            }
        }
        if acts.save {
            self.drafts.save();
        }
        if let Some(event) = acts.submit {
            self.error = None;
            self.submit_review(ctx, key, sha, event);
        }
        if let Some((name, text)) = acts.diff {
            super::super::open_text(app, &name, &text, Some("diff"));
        }
        if let Some((path, line)) = acts.open {
            if path.is_file() {
                super::super::open_at(app, &path, Some(line.saturating_sub(1)));
            } else {
                app.notify(
                    ctx,
                    format!(
                        "{site}: the file is not in your folder. Check the {} out first.",
                        forge.pull()
                    ),
                );
            }
        }
    }
}

/// A comment of the review not submitted yet.
fn draft_ui(ui: &mut Ui, l: &LineDraft, t: &Theme, acts: &mut Acts) {
    egui::Frame::group(ui.style())
        .stroke(egui::Stroke::new(1.0, roles().warn))
        .fill(t.soft_bg)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("In your review, not submitted yet")
                        .small()
                        .color(roles().warn),
                );
                if ui.small_button("Edit").clicked() {
                    acts.edit = Some(l.clone());
                }
                if ui.small_button("Remove").clicked() {
                    acts.remove = Some(l.clone());
                }
            });
            ui.add(egui::Label::new(&l.body).wrap());
        });
}

/// How the lines of a diff are drawn.
struct Look<'a> {
    font: &'a FontId,
    digit: egui::Vec2,
    /// The width of the line numbers and the + button.
    gutter: f32,
    scroll: f32,
    marked: bool,
    can_comment: bool,
}

/// What was done on a line of a diff.
#[derive(Default)]
struct Did {
    comment: bool,
    shift: bool,
    open: bool,
    scrolled: Option<f32>,
}

/// One line of a diff: its numbers (click them to comment) and its text.
fn row_ui(ui: &mut Ui, row: &Row, look: &Look, t: &Theme) -> Did {
    let mut did = Did::default();
    ui.spacing_mut().item_spacing.y = 0.0;
    let (rect, resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), look.digit.y + 3.0),
        egui::Sense::click(),
    );
    ui.spacing_mut().item_spacing.y = 3.0;
    if !ui.is_rect_visible(rect) {
        return did;
    }
    let gutter = Rect::from_min_size(rect.min, vec2(look.gutter, rect.height()));
    let p = ui.painter_at(rect);
    let fill = match row.kind {
        '+' => roles().added,
        '-' => roles().removed,
        '@' => t.link.gamma_multiply(0.10),
        _ => Color32::TRANSPARENT,
    };
    p.rect_filled(rect, 0.0, fill);
    if look.marked {
        p.rect_filled(rect, 0.0, roles().caution);
    }
    let y = rect.center().y - look.digit.y / 2.0;
    for (n, right) in [(row.old, 5.0), (row.new, 10.5)] {
        if let Some(n) = n {
            let g = p.layout_no_wrap(n.to_string(), look.font.clone(), t.dim_text);
            let x = rect.left() + 12.0 + right * look.digit.x - g.size().x;
            p.galley(pos2(x, y), g, t.dim_text);
        }
    }
    let (sign, colour) = match row.kind {
        '+' => ("+", t.text),
        '-' => ("-", t.text),
        '@' | '\\' => ("", t.dim_text),
        _ => ("", t.text),
    };
    // what is off the panel's side is not laid out: lines can be endless
    let skip = (look.scroll / look.digit.x) as usize;
    let fit = (rect.width() / look.digit.x) as usize + 2;
    let shown: String = row.text.chars().skip(skip).take(fit).collect();
    let text = p.with_clip_rect(Rect::from_min_max(
        pos2(gutter.right() + look.digit.x, rect.top()),
        rect.max,
    ));
    p.text(
        pos2(gutter.right(), y),
        egui::Align2::LEFT_TOP,
        sign,
        look.font.clone(),
        colour,
    );
    let g = text.layout_no_wrap(shown, look.font.clone(), colour);
    text.galley(pos2(gutter.right() + look.digit.x, y), g, colour);

    if let (Some((_, line)), true) = (row.anchor(), look.can_comment) {
        let r = ui
            .interact(gutter, resp.id.with("comment"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        crate::a11y::button(&r, &format!("Comment on line {line}"));
        if r.hovered() || resp.hovered() || r.has_focus() {
            let b =
                Rect::from_center_size(pos2(rect.left() + 6.0, rect.center().y), vec2(12.0, 12.0));
            p.rect_filled(b, 2.0, t.link);
            let s = egui::Stroke::new(1.5, t.bg);
            p.line_segment(
                [b.center() - vec2(3.5, 0.0), b.center() + vec2(3.5, 0.0)],
                s,
            );
            p.line_segment(
                [b.center() - vec2(0.0, 3.5), b.center() + vec2(0.0, 3.5)],
                s,
            );
        }
        did.comment = r.clicked();
        did.shift = ui.input(|i| i.modifiers.shift);
        r.on_hover_text("Comment on this line. Shift+click to comment on several.");
    }
    if ui.rect_contains_pointer(rect) {
        let dx = crate::autoscroll::wheel(ui, [true, false]).x;
        if dx != 0.0 {
            did.scrolled = Some(dx);
        }
    }
    did.open = row.kind != '@' && resp.double_clicked();
    resp.context_menu(|ui| {
        if ui.button("Open Line in Editor").clicked() {
            did.open = true;
            ui.close();
        }
        if ui.button("Copy Line").clicked() {
            ui.ctx().copy_text(row.text.clone());
            ui.close();
        }
    });
    did
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_form_threads() {
        let c = |id: u64, reply_to: Option<u64>, path: &str| LineComment {
            id,
            reply_to,
            author: String::new(),
            body: String::new(),
            created: String::new(),
            path: path.into(),
            side: Side::Right,
            line: Some(1),
            start: None,
            original_line: None,
            discussion: String::new(),
        };
        let all = [
            c(1, None, "a"),
            c(2, None, "a"),
            c(3, Some(1), "a"),
            c(4, None, "b"),
            // answers to a deleted comment
            c(5, Some(9), "a"),
            c(6, Some(9), "a"),
        ];
        let ids: Vec<Vec<u64>> = threads(&all, "a")
            .iter()
            .map(|t| t.iter().map(|c| c.id).collect())
            .collect();
        assert_eq!(ids, [vec![1, 3], vec![2], vec![5, 6]]);
    }

    #[test]
    fn paths_stay_in_the_folder() {
        let root = Path::new("/w");
        assert_eq!(local_file(root, "src/a.rs"), Some(root.join("src/a.rs")));
        assert_eq!(local_file(root, "../a"), None);
        assert_eq!(local_file(root, "/etc/passwd"), None);
    }
}
