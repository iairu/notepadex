//! Every pixel NotepadEX draws is one pixel of the screen.
//!
//! Windows draws a program that does not say it knows the DPI of the screen
//! in a small picture and stretches that: the text, the icons and all else is
//! blurry then, whatever the window is drawn with. NotepadEX says it in three
//! ways, as the first two can be overruled:
//!
//! * its manifest (`build.rs`), which counts before any code runs. winit's own
//!   call comes later, and fails without a word when something loaded into the
//!   process (a driver, an overlay) was faster;
//! * winit's call, where the manifest was taken away;
//! * [`begin`], for the thread that makes the windows: each window gets what
//!   its thread has, also when the process is told something else.
//!
//! [`look`] asks Windows what came of it. Someone may have chosen in the
//! properties of `notepadex.exe` that Windows scales it, which can win over
//! all of that. Then a window says so, once, and how to change it
//! ([`take_note`]); ? > Debug Info always has it ([`debug_info`]).

/// How a window and its screen fit together.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// Pixels an inch, as the window was told.
    dpi: u32,
    aware: &'static str,
    /// The width of the screen in its own pixels, and in those the window has.
    screen: (u32, u32),
    /// What the properties of the program say about scaling, if anything.
    layers: String,
}

impl Look {
    /// Windows makes the picture of the window larger or smaller.
    fn stretched(&self) -> bool {
        let (real, seen) = self.screen;
        // (0: Windows did not say)
        real != 0 && seen != 0 && real != seen
    }

    fn line(&self) -> String {
        let (real, seen) = self.screen;
        let mut s = format!(
            "{} DPI ({}%), {}, ",
            self.dpi,
            (self.dpi * 100 + 48) / 96,
            self.aware
        );
        s += &match self.stretched() {
            true => format!("stretched by Windows from {seen} to {real} pixels"),
            false => "not stretched".to_owned(),
        };
        if !self.layers.is_empty() {
            s += &format!(", compatibility: {}", self.layers);
        }
        s
    }

    fn note(&self) -> Option<String> {
        self.stretched().then(|| {
            let why = match self.layers.is_empty() {
                true => "",
                false => " The compatibility settings of the program ask for that.",
            };
            format!(
                "Windows draws NotepadEX smaller or larger than it is and stretches the picture, \
                 so the text and the icons look blurry.{why}\n\n\
                 To make it sharp, right-click notepadex.exe, choose Properties > Compatibility > \
                 Change high DPI settings, and either untick \"Override high DPI scaling \
                 behavior\" or choose \"Application\" below it. Then start NotepadEX again."
            )
        })
    }
}

/// Those of the words in a program's compatibility settings that are about
/// scaling. (`~ DPIUNAWARE WIN8RTM`)
fn scaling_layers(all: &str) -> String {
    let words = all.split_whitespace().filter(|w| w.contains("DPI"));
    words.collect::<Vec<_>>().join(" ")
}

#[cfg(windows)]
pub use windows::{begin, debug_info, take_note, window};

#[cfg(windows)]
mod windows {
    use super::{scaling_layers, Look};
    use std::os::windows::ffi::OsStrExt as _;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromWindow, DEVMODEW, ENUM_CURRENT_SETTINGS,
        MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
    };
    use windows_sys::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, GetAwarenessFromDpiAwarenessContext, GetDpiForWindow,
        GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        DPI_AWARENESS_PER_MONITOR_AWARE, DPI_AWARENESS_SYSTEM_AWARE,
    };

    /// The main window.
    static WINDOW: AtomicIsize = AtomicIsize::new(0);

    /// Before this thread makes a window.
    pub fn begin() {
        // SAFETY: plain calls. One that is not known changes nothing.
        unsafe {
            if SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_null() {
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE);
            }
        }
    }

    pub fn window(hwnd: isize) {
        WINDOW.store(hwnd, Ordering::Relaxed);
    }

    /// This thread sees the screens as the window does, until it is dropped.
    struct As(DPI_AWARENESS_CONTEXT);

    impl As {
        fn of(context: DPI_AWARENESS_CONTEXT) -> As {
            // SAFETY: a plain call
            As(unsafe { SetThreadDpiAwarenessContext(context) })
        }
    }

    impl Drop for As {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: what the thread had before
                unsafe { SetThreadDpiAwarenessContext(self.0) };
            }
        }
    }

    fn look() -> Option<Look> {
        let hwnd = WINDOW.load(Ordering::Relaxed) as HWND;
        if hwnd.is_null() {
            return None;
        }
        // SAFETY: a window that is gone makes the calls fail.
        unsafe {
            let dpi = GetDpiForWindow(hwnd);
            if dpi == 0 {
                return None;
            }
            let context = GetWindowDpiAwarenessContext(hwnd);
            let v2 = DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2;
            let aware = match GetAwarenessFromDpiAwarenessContext(context) {
                _ if AreDpiAwarenessContextsEqual(context, v2) != 0 => "per monitor (v2)",
                DPI_AWARENESS_PER_MONITOR_AWARE => "per monitor",
                DPI_AWARENESS_SYSTEM_AWARE => "of the first screen only",
                _ => "unaware",
            };
            let layers = scaling_layers(&layers());
            Some(Look {
                dpi,
                aware,
                screen: screen(hwnd, context).unwrap_or_default(),
                layers,
            })
        }
    }

    /// The widths of the window's screen: its own, which Windows tells every
    /// program as it is, and the one the window is told.
    unsafe fn screen(hwnd: HWND, context: DPI_AWARENESS_CONTEXT) -> Option<(u32, u32)> {
        let _as = As::of(context);
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(monitor, (&raw mut info).cast()) == 0 {
            return None;
        }
        let mut mode: DEVMODEW = std::mem::zeroed();
        mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) == 0 {
            return None;
        }
        let seen = info.monitorInfo.rcMonitor;
        Some((mode.dmPelsWidth, (seen.right - seen.left).unsigned_abs()))
    }

    /// The compatibility settings of this program: of the user, of the
    /// computer, and those of the program that started it.
    fn layers() -> String {
        const KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
        let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
        let mut all = std::env::var("__COMPAT_LAYER").unwrap_or_default();
        let Ok(exe) = std::env::current_exe() else {
            return all;
        };
        let (key, exe) = (wide(KEY.as_ref()), wide(exe.as_os_str()));
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            let mut text = [0u16; 512];
            let mut size = std::mem::size_of_val(&text) as u32;
            // SAFETY: the strings end with 0, and `size` is that of `text`.
            let got = unsafe {
                RegGetValueW(
                    root,
                    key.as_ptr(),
                    exe.as_ptr(),
                    RRF_RT_REG_SZ,
                    std::ptr::null_mut(),
                    text.as_mut_ptr().cast(),
                    &mut size,
                )
            };
            if got == 0 {
                let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
                all += " ";
                all += &String::from_utf16_lossy(&text[..end]);
            }
        }
        all
    }

    /// The line of ? > Debug Info.
    pub fn debug_info() -> String {
        look().map_or_else(|| "not known".into(), |l| l.line())
    }

    /// What to say when Windows stretches the window: only the first time.
    pub fn take_note() -> Option<String> {
        let note = look()?.note()?;
        let told = crate::app::local_config_dir().join("stretched.txt");
        if told.exists() {
            return None;
        }
        // where it cannot be written, it is not said at every start either
        std::fs::write(told, "NotepadEX has said that Windows stretches it.\n").ok()?;
        Some(note)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_when_windows_stretches_the_window() {
        let mut look = Look {
            dpi: 192,
            aware: "per monitor (v2)",
            screen: (2880, 2880),
            layers: String::new(),
        };
        assert_eq!(look.note(), None);
        assert_eq!(
            look.line(),
            "192 DPI (200%), per monitor (v2), not stretched"
        );
        // Windows did not say how large the screen is
        look.screen = (0, 0);
        assert_eq!(look.note(), None);
        look = Look {
            dpi: 96,
            aware: "unaware",
            screen: (2880, 1440),
            layers: scaling_layers("~ DPIUNAWARE WIN8RTM"),
        };
        assert_eq!(
            look.line(),
            "96 DPI (100%), unaware, stretched by Windows from 1440 to 2880 pixels, \
             compatibility: DPIUNAWARE"
        );
        assert!(look.note().unwrap().contains("compatibility settings"));
    }

    #[test]
    fn only_what_is_about_scaling() {
        assert_eq!(scaling_layers("~ RUNASADMIN WIN7RTM"), "");
        assert_eq!(
            scaling_layers(" ~ GDIDPISCALING DPIUNAWARE ~ HIGHDPIAWARE"),
            "GDIDPISCALING DPIUNAWARE HIGHDPIAWARE"
        );
    }
}
