//! The test of a way to draw: another NotepadEX makes a window that nobody
//! sees, draws what the program is made of there, and compares it with the
//! same picture calculated by the processor. A driver that crashes, hangs or
//! draws nonsense does so in that process, and the way cannot be chosen.

use super::cards::{self, Card};
use super::choice::Test;
use crate::raster::{self, Image, Textures};
use eframe::glow::{self, HasContext as _};
use egui::{pos2, vec2, Color32, Rect};
use std::io::{BufRead as _, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const ARGUMENT: &str = "--test-graphics";
/// What the answer begins with: drivers write to the output too.
const ANSWER: &str = "notepadex-graphics ";
/// The picture that is compared.
const SMALL: [u32; 2] = [480, 320];
/// The one whose time is taken: about a window.
const LARGE: [u32; 2] = [1280, 800];
const TIMED: usize = 24;

/// Of the test's own process: true answers need a `why` only when it failed.
#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Answer {
    renderer: String,
    ms: f32,
    /// Empty when the picture was right.
    why: String,
}

/// Tests the way `id` in a process of its own, and waits for it no longer
/// than `patience`.
pub fn test(id: &str, cards: &[Card], patience: Duration) -> Test {
    let failed = |why: &str| Test {
        why: why.to_owned(),
        ..Test::default()
    };
    // (not appimage::program: this one is mounted already)
    let Ok(program) = std::env::current_exe() else {
        return failed("it could not be tested");
    };
    let mut command = Command::new(program);
    command
        .args([ARGUMENT, id])
        .envs(cards::environment(id, cards))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(mut child) = command.spawn() else {
        return failed("it could not be tested");
    };
    let began = Instant::now();
    let output = child.stdout.take();
    // line by line: something the driver started may keep the output open
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in output
            .into_iter()
            .flat_map(|o| BufReader::new(o).split(b'\n'))
        {
            let Ok(line) = line else {
                return;
            };
            let line = String::from_utf8_lossy(&line).into_owned();
            let last = line.starts_with(ANSWER);
            if tell.send(line).is_err() || last {
                return;
            }
        }
    });
    let hung = loop {
        match child.try_wait() {
            Ok(Some(_)) => break false,
            _ if began.elapsed() > patience => break true,
            _ => std::thread::sleep(Duration::from_millis(15)),
        }
    };
    if hung {
        let _ = child.kill();
        let _ = child.wait();
        return failed("the driver does not answer");
    }
    let mut text = String::new();
    while let Ok(line) = told.recv_timeout(Duration::from_secs(1)) {
        text += &line;
        text.push('\n');
    }
    judge(id, cards, &text)
}

fn judge(id: &str, cards: &[Card], output: &str) -> Test {
    let answer: Option<Answer> = output
        .lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix(ANSWER))
        .and_then(|l| serde_json::from_str(l).ok());
    let Some(answer) = answer else {
        return Test {
            why: "the driver ends the program".into(),
            ..Test::default()
        };
    };
    let why = match answer.why.as_str() {
        "" => cards::wrong_card(id, cards, &answer.renderer).unwrap_or_default(),
        why => why.to_owned(),
    };
    Test {
        ok: why.is_empty(),
        why,
        ms: answer.ms,
        renderer: answer.renderer,
        last: false,
    }
}

// ----- in the process of the test --------------------------------------------

/// The process of a test: runs it and says how it went.
pub fn run_if_asked() -> Option<i32> {
    let mut args = std::env::args().skip(1);
    if args.next()? != ARGUMENT {
        return None;
    }
    let id = args.next()?;
    // a crash is an answer: no box of the system tells anyone about it
    #[cfg(windows)]
    // SAFETY: sets a number of this process
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{
            SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
        };
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    }
    #[cfg(unix)]
    // SAFETY: sets a limit of this process: no memory of it is written down
    unsafe {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &none);
    }
    std::panic::set_hook(Box::new(|p| {
        let why = nex_core::panics::message(p.payload());
        let why = why.lines().next().unwrap_or_default().trim().to_owned();
        end(Answer {
            why: format!("the driver cannot do it: {why}"),
            ..Answer::default()
        })
    }));
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("NotepadEX")
            .with_app_id("notepadex")
            .with_inner_size([320.0, 200.0])
            .with_visible(false)
            .with_active(false)
            .with_taskbar(false),
        dithering: crate::repaint::DITHERING,
        system_font_fallback: false,
        ..Default::default()
    };
    crate::graphics::prepare(&id, &mut options);
    let result = eframe::run_native(
        "NotepadEX",
        options,
        Box::new(|cc| {
            let answer = draw(cc);
            end(answer.unwrap_or_else(|why| Answer {
                why,
                ..Answer::default()
            }))
        }),
    );
    let why = match result {
        Err(eframe::Error::NoGlutinConfigs(_, e)) => e.to_string(),
        Err(e) => e.to_string(),
        Ok(()) => "there is no window".into(),
    };
    end(Answer {
        why: format!("the driver cannot do it: {why}"),
        ..Answer::default()
    })
}

fn end(answer: Answer) -> ! {
    use std::io::Write as _;
    let line = serde_json::to_string(&answer).unwrap_or_default();
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "\n{ANSWER}{line}");
    let _ = out.flush();
    std::process::exit(0)
}

/// Something that puts a frame of egui into a picture.
trait Drawer {
    fn draw(&mut self, frame: &mut Frame, size: [u32; 2]) -> Result<(), String>;
    /// The picture drawn last.
    fn read(&mut self, size: [u32; 2]) -> Result<Image, String>;
}

struct Frame {
    shapes: Vec<egui::ClippedPrimitive>,
    delta: egui::TexturesDelta,
}

const PAGE: Color32 = Color32::from_rgb(24, 27, 33);

fn draw(cc: &eframe::CreationContext<'_>) -> Result<Answer, String> {
    #[cfg(windows)]
    if let Some(state) = &cc.wgpu_render_state {
        let renderer = state.adapter.get_info().name;
        return compare(directx::Wgpu::new(state), renderer);
    }
    let gl = cc.gl.clone().ok_or("the driver has no OpenGL")?;
    // SAFETY: asks the context that is current here
    let (renderer, side) = unsafe {
        (
            gl.get_parameter_string(glow::RENDERER),
            gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE),
        )
    };
    if side < 4096 {
        return Err("the driver is too old".into());
    }
    compare(OpenGl::new(gl)?, renderer)
}

/// Draws some frames and compares them, and takes the time of others.
fn compare(mut with: impl Drawer, renderer: String) -> Result<Answer, String> {
    let ctx = egui::Context::default();
    let textures = Textures::default();
    // the second frame changes the texture of the letters, the third is as
    // another window size would be
    for (n, size) in [SMALL, SMALL, [SMALL[0] - 77, SMALL[1] - 33]]
        .into_iter()
        .enumerate()
    {
        let mut frame = scene(&ctx, n, size);
        textures.update(&mut frame.delta.clone());
        let right = raster::draw(
            &frame.shapes,
            &textures,
            size.map(|s| s as usize),
            1.0,
            PAGE.to_array(),
        );
        with.draw(&mut frame, size)?;
        let drawn = with.read(size)?;
        if let Some(why) = differs(&right, &drawn) {
            return Err(why);
        }
    }
    let mut took = Vec::new();
    for n in 0..TIMED {
        let mut frame = scene(&ctx, 3 + n, LARGE);
        let began = Instant::now();
        with.draw(&mut frame, LARGE)?;
        with.read([1, 1])?;
        took.push(began.elapsed().as_secs_f32() * 1000.0);
    }
    took.sort_by(f32::total_cmp);
    Ok(Answer {
        renderer,
        ms: took[TIMED / 2],
        why: String::new(),
    })
}

/// Text in several sizes, lines, round corners, a clipped part and a picture
/// that is made larger: what NotepadEX draws all day.
fn scene(ctx: &egui::Context, n: usize, size: [u32; 2]) -> Frame {
    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(size[0] as f32, size[1] as f32));
    let input = egui::RawInput {
        screen_rect: Some(rect),
        time: Some(n as f64),
        ..Default::default()
    };
    let checks = ctx.data(|d| d.get_temp::<egui::TextureHandle>(egui::Id::NULL));
    let checks = checks.unwrap_or_else(|| {
        let pixels = (0..=255u8)
            .map(|i| Color32::from_rgb(i % 16 * 16, i / 16 * 16, 90))
            .collect();
        let image = egui::ColorImage::new([16, 16], pixels);
        let made = ctx.load_texture("test", image, egui::TextureOptions::LINEAR);
        ctx.data_mut(|d| d.insert_temp(egui::Id::NULL, made.clone()));
        made
    });
    let mut out = ctx.run_ui(input, |ui| {
        let p = ui.ctx().layer_painter(egui::LayerId::background());
        let ink = Color32::from_rgb(214, 218, 226);
        let accent = Color32::from_rgb(88, 160, 250);
        for line in 0..(size[1] / 18) as usize {
            let y = 4.0 + line as f32 * 18.0;
            let text = format!("{line:3}  fn frame_{n}(gjpq: &str) {{ \"{line}\" + 0x{n:X} }}");
            let font = match line % 3 {
                0 => egui::FontId::proportional(14.0 + n.min(2) as f32),
                _ => egui::FontId::monospace(13.0),
            };
            let colour = if line % 4 == 0 { accent } else { ink };
            p.text(pos2(6.0, y), egui::Align2::LEFT_TOP, text, font, colour);
        }
        let side = Rect::from_min_size(pos2(size[0] as f32 - 130.0, 10.0), vec2(118.0, 90.0));
        p.rect(
            side,
            8.0,
            Color32::from_rgba_unmultiplied(120, 60, 160, 140),
            egui::Stroke::new(2.0, accent),
            egui::StrokeKind::Inside,
        );
        p.circle_filled(side.center(), 24.0, Color32::from_rgb(230, 120, 40));
        p.line_segment([side.min, side.max], egui::Stroke::new(1.0, ink));
        let clip = Rect::from_min_size(side.left_bottom() + vec2(0.0, 12.0), vec2(80.0, 40.0));
        let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        p.with_clip_rect(clip)
            .image(checks.id(), clip.expand(20.0), all, Color32::WHITE);
    });
    Frame {
        shapes: ctx.tessellate(std::mem::take(&mut out.shapes), 1.0),
        delta: out.textures_delta,
    }
}

/// Whether two pictures look different. Cards round differently, and draw
/// the edges of slanted lines a little differently: that is no fault.
fn differs(right: &Image, drawn: &Image) -> Option<String> {
    if right.size != drawn.size {
        return Some("the picture has another size".into());
    }
    let (mut sum, mut wrong) = (0u64, 0usize);
    for (a, b) in std::iter::zip(&right.px, &drawn.px) {
        let off = (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap_or(0);
        sum += u64::from(off);
        wrong += usize::from(off > 40);
    }
    let all = right.px.len().max(1);
    let share = wrong as f32 / all as f32;
    let mean = sum as f32 / all as f32;
    (share > 0.004 || mean > 2.0)
        .then(|| format!("it draws wrongly ({:.1}% of the picture)", share * 100.0))
}

// ----- OpenGL ------------------------------------------------------------------

struct OpenGl {
    gl: std::sync::Arc<glow::Context>,
    painter: eframe::egui_glow::Painter,
    size: [u32; 2],
    texture: glow::Texture,
}

impl OpenGl {
    fn new(gl: std::sync::Arc<glow::Context>) -> Result<Self, String> {
        let painter = eframe::egui_glow::Painter::new(gl.clone(), "", None, false)
            .map_err(|e| e.to_string())?;
        // SAFETY: the context is current, and what is made is kept
        let texture = unsafe {
            let texture = gl.create_texture()?;
            let buffer = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(buffer));
            texture
        };
        Ok(Self {
            gl,
            painter,
            size: [0, 0],
            texture,
        })
    }

    fn resize(&mut self, size: [u32; 2]) -> Result<(), String> {
        if self.size == size {
            return Ok(());
        }
        self.size = size;
        let gl = &self.gl;
        // SAFETY: as in `new`
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                size[0] as i32,
                size[1] as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            let nearest = glow::NEAREST as i32;
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, nearest);
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.texture),
                0,
            );
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                return Err("the driver cannot draw into a picture".into());
            }
        }
        Ok(())
    }
}

impl Drawer for OpenGl {
    fn draw(&mut self, frame: &mut Frame, size: [u32; 2]) -> Result<(), String> {
        self.resize(size)?;
        self.painter.clear(size, PAGE.to_normalized_gamma_f32());
        self.painter
            .paint_and_update_textures(size, 1.0, &frame.shapes, &mut frame.delta);
        // SAFETY: only asks
        match unsafe { self.gl.get_error() } {
            glow::NO_ERROR => Ok(()),
            e => Err(format!("the driver reports error {e:#x}")),
        }
    }

    fn read(&mut self, size: [u32; 2]) -> Result<Image, String> {
        let (w, h) = (size[0] as usize, size[1] as usize);
        let mut bytes = vec![0u8; w * h * 4];
        // SAFETY: the buffer has room for the pixels asked for
        unsafe {
            self.gl.read_pixels(
                0,
                0,
                w as i32,
                h as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut bytes)),
            );
        }
        // OpenGL begins at the bottom
        let rows = bytes.chunks_exact(w * 4).rev();
        Ok(Image {
            size: [w, h],
            px: rows.flat_map(|r| r.as_chunks::<4>().0.to_vec()).collect(),
        })
    }
}

// ----- DirectX -----------------------------------------------------------------

#[cfg(windows)]
mod directx {
    use super::{Drawer, Frame, Image, PAGE};
    use eframe::egui_wgpu::{RenderState, Renderer, RendererOptions, ScreenDescriptor};
    use eframe::wgpu;

    pub struct Wgpu {
        device: wgpu::Device,
        queue: wgpu::Queue,
        renderer: Renderer,
        format: wgpu::TextureFormat,
        target: Option<wgpu::Texture>,
    }

    impl Wgpu {
        pub fn new(state: &RenderState) -> Self {
            // as the window has it, if it can be read as bytes
            let format = match state.target_format {
                f @ wgpu::TextureFormat::Bgra8Unorm => f,
                _ => wgpu::TextureFormat::Rgba8Unorm,
            };
            let options = RendererOptions {
                dithering: false,
                ..Default::default()
            };
            Self {
                device: state.device.clone(),
                queue: state.queue.clone(),
                renderer: Renderer::new(&state.device, format, options),
                format,
                target: None,
            }
        }
    }

    fn whole(size: [u32; 2]) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        }
    }

    impl Drawer for Wgpu {
        fn draw(&mut self, frame: &mut Frame, size: [u32; 2]) -> Result<(), String> {
            let fits = |t: &wgpu::Texture| [t.width(), t.height()] == size;
            if !self.target.as_ref().is_some_and(fits) {
                self.target = Some(self.device.create_texture(&wgpu::TextureDescriptor {
                    label: None,
                    size: whole(size),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                }));
            }
            let target = self.target.as_ref().ok_or("there is no picture")?;
            for (id, changes) in std::mem::take(&mut frame.delta.set) {
                for change in &changes {
                    self.renderer
                        .update_texture(&self.device, &self.queue, id, change);
                }
            }
            let screen = ScreenDescriptor {
                size_in_pixels: size,
                pixels_per_point: 1.0,
            };
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let more = self.renderer.update_buffers(
                &self.device,
                &self.queue,
                &mut encoder,
                &frame.shapes,
                &screen,
            );
            let view = target.create_view(&Default::default());
            let [r, g, b, a] = PAGE.to_normalized_gamma_f32().map(f64::from);
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.renderer
                .render(&mut pass.forget_lifetime(), &frame.shapes, &screen);
            self.queue
                .submit(more.into_iter().chain([encoder.finish()]));
            for id in std::mem::take(&mut frame.delta.free) {
                self.renderer.free_texture(&id);
            }
            Ok(())
        }

        fn read(&mut self, size: [u32; 2]) -> Result<Image, String> {
            let target = self.target.as_ref().ok_or("there is no picture")?;
            // rows are a multiple of 256 bytes long
            let row = (size[0] * 4).next_multiple_of(256);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(row * size[1]),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut encoder = self.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                target.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                whole(size),
            );
            self.queue.submit([encoder.finish()]);
            let (tell, told) = std::sync::mpsc::channel();
            buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tell.send(r.is_ok());
            });
            let lost = "the driver lost the picture";
            self.device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|_| lost)?;
            if told.recv() != Ok(true) {
                return Err(lost.into());
            }
            let bytes = buffer.slice(..).get_mapped_range().map_err(|_| lost)?;
            let swap = self.format == wgpu::TextureFormat::Bgra8Unorm;
            let px = bytes
                .chunks_exact(row as usize)
                .flat_map(|r| r[..size[0] as usize * 4].as_chunks::<4>().0.to_vec())
                .map(|p| match swap {
                    true => [p[2], p[1], p[0], p[3]],
                    false => p,
                })
                .collect();
            Ok(Image {
                size: size.map(|s| s as usize),
                px,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The processor draws the scene: what a card's picture is held against.
    fn picture(n: usize) -> Image {
        let ctx = egui::Context::default();
        let textures = Textures::default();
        let mut frame = scene(&ctx, n, SMALL);
        textures.update(&mut frame.delta);
        let size = SMALL.map(|s| s as usize);
        raster::draw(&frame.shapes, &textures, size, 1.0, PAGE.to_array())
    }

    #[test]
    fn a_wrong_picture_is_found_out() {
        let right = picture(0);
        assert_eq!(differs(&right, &right), None);
        // rounded another way
        let mut near = right.clone();
        for p in &mut near.px {
            p[0] = p[0].saturating_add(1);
        }
        assert_eq!(differs(&right, &near), None);
        // black, upside down, without its text, one line lower, red for blue
        let mut black = right.clone();
        black.px.fill([0, 0, 0, 255]);
        let mut turned = right.clone();
        turned.px.reverse();
        let mut empty = right.clone();
        empty.px.fill(PAGE.to_array());
        let mut lower = right.clone();
        lower.px.rotate_right(right.size[0]);
        let mut swapped = right.clone();
        swapped.px.iter_mut().for_each(|p| p.swap(0, 2));
        for wrong in [black, turned, empty, lower, swapped, picture(1)] {
            assert!(differs(&right, &wrong).is_some());
        }
    }

    #[test]
    fn the_answer_is_found_in_what_drivers_write() {
        let ok = "MESA: warning\n\nnotepadex-graphics {\"renderer\":\"llvmpipe\",\"ms\":4.5,\"why\":\"\"}\nbye\n";
        let t = judge("software", &[], ok);
        assert!(t.ok && t.why.is_empty() && t.ms == 4.5);
        assert!(!judge("opengl", &[], ok).ok, "without the card");
        assert!(!judge("opengl", &[], "Segmentation fault").ok);
        let bad = "notepadex-graphics {\"renderer\":\"\",\"ms\":0,\"why\":\"it draws wrongly\"}";
        assert_eq!(judge("opengl", &[], bad).why, "it draws wrongly");
    }
}
