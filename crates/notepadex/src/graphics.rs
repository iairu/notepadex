//! What the window is drawn with, and what happens when that fails.
//!
//! NotepadEX draws with OpenGL. Windows has none without a graphics driver:
//! on a remote desktop, in a virtual machine or with an old driver it only
//! offers OpenGL 1.1, which is too old. There the window is made again with
//! DirectX 12, and if the driver fails there too, with the DirectX that
//! Windows itself calculates on the processor (WARP), which needs no
//! graphics card. When nothing works, a message says so.
//!
//! A driver that is updated or that crashes while NotepadEX runs takes away
//! all that was made with it. eframe then makes the drawing again in the same
//! window (vendor/eframe/NOTEPADEX.md), crate::textures brings the pictures
//! back, and when the driver does not come back to this process, NotepadEX
//! starts again with its session ([`crate::crash::graphics_lost`]).
//!
//! Preferences > Graphics chooses one of them, and the graphics card
//! ([`crate::gpu`]). When there is no window with that, NotepadEX starts
//! again as if nothing had been chosen.
//!
//! `-graphics=opengl|directx|software` begins with another one of these, for
//! a driver that starts and then draws badly. A safe start
//! ([`crate::safe_start`]) begins with DirectX, as a driver's OpenGL can also
//! end the whole program.

use eframe::{AppCreator, NativeOptions};
use std::cell::RefCell;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Way {
    OpenGl,
    #[cfg(windows)]
    DirectX,
    /// DirectX without a graphics card.
    #[cfg(windows)]
    Software,
}

/// In the order they are tried.
const WAYS: &[Way] = &[
    Way::OpenGl,
    #[cfg(windows)]
    Way::DirectX,
    #[cfg(windows)]
    Way::Software,
];

static USED: OnceLock<Way> = OnceLock::new();
/// The graphics card, as the driver calls it.
static RENDERER: OnceLock<String> = OnceLock::new();

impl Way {
    fn name(self) -> &'static str {
        match self {
            Way::OpenGl => "OpenGL",
            #[cfg(windows)]
            Way::DirectX => "DirectX 12",
            #[cfg(windows)]
            Way::Software => "DirectX 12 without a graphics card",
        }
    }

    /// Its name in `-graphics=`.
    fn switch(self) -> &'static str {
        match self {
            Way::OpenGl => "opengl",
            #[cfg(windows)]
            Way::DirectX => "directx",
            #[cfg(windows)]
            Way::Software => "software",
        }
    }

    /// That of a choice in Preferences. (Linux draws without a graphics card
    /// with OpenGL too.)
    fn of(id: &str) -> Way {
        let way = crate::gpu::cards::parts(id).0;
        WAYS.iter()
            .copied()
            .find(|w| w.switch() == way)
            .unwrap_or(Way::OpenGl)
    }

    /// `card`: the maker and the model of the one to draw with.
    #[cfg_attr(not(windows), allow(unused_variables))]
    fn set(self, options: &mut NativeOptions, card: Option<(u32, u32)>) {
        match self {
            Way::OpenGl => options.renderer = eframe::Renderer::Glow,
            #[cfg(windows)]
            Way::DirectX => directx(options, false, card),
            #[cfg(windows)]
            Way::Software => directx(options, true, None),
        }
    }
}

/// Makes the window draw as the choice `id` says. What the driver reads from
/// the environment is not part of it ([`crate::gpu::choice::enter`]).
pub fn prepare(id: &str, options: &mut NativeOptions) -> Way {
    let card = crate::gpu::cards::parts(id).1.and_then(|c| {
        let (maker, model) = c.split_once(':')?;
        let number = |s| u32::from_str_radix(s, 16).ok();
        Some((number(maker)?, number(model)?))
    });
    let way = Way::of(id);
    way.set(options, card);
    way
}

#[cfg(windows)]
fn directx(options: &mut NativeOptions, software: bool, card: Option<(u32, u32)>) {
    use eframe::{egui_wgpu, wgpu};

    options.renderer = eframe::Renderer::Wgpu;
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = wgpu::Backends::DX12;
    // an editor does not need the graphics card that uses the most power
    setup.power_preference = wgpu::PowerPreference::LowPower;
    if software || card.is_some() {
        setup.native_adapter_selector = Some(std::sync::Arc::new(move |adapters, _| {
            let fits = |i: wgpu::AdapterInfo| match card {
                Some(card) => (i.vendor, i.device) == card,
                None => i.device_type == wgpu::DeviceType::Cpu,
            };
            (adapters.iter().find(|a| fits(a.get_info())).cloned()).ok_or_else(|| match software {
                true => "Windows has no software graphics".to_owned(),
                false => "the graphics card is not there".to_owned(),
            })
        }));
    }
    options.wgpu_options.wgpu_setup = setup.into();
    options.wgpu_options.surface = egui_wgpu::SurfaceConfig::LOW_LATENCY;
}

/// What the window is drawn with (Debug Info).
pub fn used() -> String {
    known().unwrap_or_else(|| "not known".into())
}

/// The switch of the way in use, and what its driver calls itself.
pub fn in_use() -> Option<(&'static str, &'static str)> {
    Some((USED.get()?.switch(), RENDERER.get()?))
}

/// The same as [`used`], once there is a window.
pub fn known() -> Option<String> {
    let way = USED.get()?.name();
    match RENDERER.get().map(String::as_str) {
        None | Some("") => Some(way.to_owned()),
        Some(card) => Some(format!("{way}, {card}")),
    }
}

fn renderer(cc: &eframe::CreationContext<'_>) -> String {
    #[cfg(windows)]
    if let Some(state) = &cc.wgpu_render_state {
        return state.adapter.get_info().name;
    }
    use eframe::glow::HasContext as _;
    // SAFETY: asks the context that is current while the window is made
    cc.gl.as_ref().map_or_else(String::new, |gl| unsafe {
        gl.get_parameter_string(eframe::glow::RENDERER)
    })
}

/// The ways to try, from the one `-graphics=` names on.
fn ways(wanted: Option<&str>) -> &'static [Way] {
    let first = wanted
        .and_then(|name| {
            WAYS.iter()
                .position(|w| w.switch().eq_ignore_ascii_case(name))
        })
        .unwrap_or(0);
    &WAYS[first..]
}

/// Opens the window and runs the program in it, with the first way of
/// drawing that works.
pub fn run(options: NativeOptions, wanted: Option<&str>, create: AppCreator<'_>) -> eframe::Result {
    // the thread that makes the windows
    #[cfg(windows)]
    crate::sharpness::begin();
    // taken once the window is there: from then on nothing is tried again
    let create = Rc::new(RefCell::new(Some(create)));
    let mut failed = Vec::new();
    let mut last = Ok(());
    let chosen = crate::gpu::choice::id().filter(|_| wanted.is_none());
    let one = chosen.as_deref().map(|id| [Way::of(id)]);
    let ways = one.as_ref().map_or_else(|| ways(wanted), |w| w.as_slice());
    for way in ways.iter().copied() {
        let mut options = options.clone();
        match &chosen {
            Some(id) => {
                prepare(id, &mut options);
                crate::gpu::choice::enter();
                crate::gpu::choice::watch();
            }
            None => way.set(&mut options, None),
        }
        crate::relaunch::graphics(way.name());
        let creator = create.clone();
        let result = nex_core::panics::handled(|| {
            catch_unwind(AssertUnwindSafe(|| {
                eframe::run_native(
                    "NotepadEX",
                    options,
                    Box::new(move |cc| {
                        nex_core::panics::handled_no_more();
                        crate::gpu::choice::leave();
                        let _ = USED.set(way);
                        let _ = RENDERER.set(renderer(cc));
                        simulate(&cc.egui_ctx);
                        #[cfg(windows)]
                        display::watch(cc);
                        let create = creator.take().ok_or("the window was made twice")?;
                        create(cc)
                    }),
                )
            }))
        });
        let started = create.borrow().is_none();
        let error = match result {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(e)) => {
                let text = match &e {
                    // without the long list of what was looked for
                    eframe::Error::NoGlutinConfigs(_, e) => e.to_string(),
                    e => e.to_string(),
                };
                last = Err(e);
                text
            }
            // a failure of the program itself, which crate::crash wrote down
            Err(panic) if started => {
                crate::relaunch::failed();
                resume_unwind(panic)
            }
            // glutin and drivers' missing functions
            Err(panic) => {
                let text = nex_core::panics::message(&*panic);
                last = Err(eframe::Error::AppCreation(text.clone().into()));
                text
            }
        };
        eprintln!("NotepadEX: {} does not work: {error}", way.name());
        failed.push(format!("{}: {}", way.name(), error.trim()));
        if started {
            break;
        }
        if chosen.is_some() {
            crate::gpu::choice::leave();
            crate::gpu::choice::no_window(error.trim());
            // in another process: this driver may not let go of everything
            crate::safe_start::again();
            return Ok(());
        }
    }
    // the message says what is wrong: the next start need not ask
    if create.borrow().is_some() {
        crate::safe_start::over();
    }
    // without a display there is nowhere to show a message either
    let no_display =
        cfg!(target_os = "linux") && matches!(last, Err(eframe::Error::WinitEventLoop(_)));
    if !no_display {
        tell(&failed, create.borrow().is_none());
    }
    last
}

/// A window that nobody uses draws nothing, so it would stay empty after a
/// driver was updated. Windows tells every window that the screens changed:
/// the frame drawn then finds out about the reset.
#[cfg(windows)]
mod display {
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_DISPLAYCHANGE, WM_NCDESTROY};

    const ID: usize = 0x4e45_5844;

    pub fn watch(cc: &eframe::CreationContext<'_>) {
        let Ok(RawWindowHandle::Win32(window)) = cc.window_handle().map(|h| h.as_raw()) else {
            return;
        };
        crate::sharpness::window(window.hwnd.get());
        let ctx = Box::into_raw(Box::new(cc.egui_ctx.clone()));
        // SAFETY: the window of this thread. `ctx` lives until it is gone.
        unsafe {
            if SetWindowSubclass(window.hwnd.get() as HWND, Some(proc), ID, ctx as usize) == 0 {
                drop(Box::from_raw(ctx));
            }
        }
    }

    unsafe extern "system" fn proc(
        window: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
        _: usize,
        ctx: usize,
    ) -> LRESULT {
        let ctx = ctx as *mut egui::Context;
        match message {
            // (not from here: egui may be in the middle of a frame)
            WM_DISPLAYCHANGE => {
                let ctx = (*ctx).clone();
                std::thread::spawn(move || ctx.request_repaint());
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(window, Some(proc), ID);
                drop(Box::from_raw(ctx));
            }
            _ => {}
        }
        DefSubclassProc(window, message, w, l)
    }
}

/// Development hook: `NOTEPADEX_GRAPHICS_RESET=5` loses the graphics device
/// every five seconds, and `=5,gone` once and for good.
fn simulate(ctx: &egui::Context) {
    let Ok(wanted) = std::env::var("NOTEPADEX_GRAPHICS_RESET") else {
        return;
    };
    let (seconds, back) = match wanted.split_once(',') {
        Some((seconds, _)) => (seconds, false),
        None => (&*wanted, true),
    };
    let Ok(seconds) = seconds.parse() else {
        return;
    };
    // (the program that is started again is well)
    std::env::remove_var("NOTEPADEX_GRAPHICS_RESET");
    let ctx = ctx.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(seconds));
        eprintln!("NotepadEX: the graphics device is lost now (NOTEPADEX_GRAPHICS_RESET)");
        eframe::simulate_graphics_reset(back);
        ctx.request_repaint();
    });
}

/// Says why there is no window.
fn tell(failed: &[String], started: bool) {
    let what = if started {
        "NotepadEX had to close, because its window could no longer be drawn."
    } else {
        "NotepadEX cannot start, because its window cannot be drawn on this computer."
    };
    let text = format!(
        "{what}\n\n\
         Update the driver of the graphics card, or of the virtual machine, and start NotepadEX again.\n\n\
         {}",
        failed.join("\n")
    );
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("NotepadEX")
        .set_description(text)
        .show();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn begins_with_the_one_that_was_asked_for() {
        assert_eq!(ways(None), WAYS);
        assert_eq!(ways(Some("no such")), WAYS);
        for (n, way) in WAYS.iter().enumerate() {
            assert_eq!(ways(Some(way.switch())), &WAYS[n..]);
            assert_eq!(Way::of(way.switch()), *way);
        }
        assert_eq!(ways(Some("OpenGL")), WAYS);
    }

    #[test]
    fn every_choice_is_a_way_to_draw() {
        assert_eq!(Way::of("opengl:0000:01:00.0"), Way::OpenGl);
        #[cfg(windows)]
        assert_eq!(Way::of("directx:10de:1fb9"), Way::DirectX);
        for id in ["opengl", "directx:10de:1fb9", "software", "nonsense"] {
            let way = prepare(id, &mut NativeOptions::default());
            assert!(WAYS.contains(&way));
        }
    }
}
