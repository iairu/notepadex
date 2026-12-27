//! Starts this very file again as processes with and without protection, and
//! tries to get a library into them. Each attempt is made without
//! protection too: it has to work there, or it would show nothing.

#[cfg(not(windows))]
fn main() {
    println!("only for Windows");
}

#[cfg(windows)]
fn main() {
    attempts::main();
}

#[cfg(windows)]
mod attempts {
    use nex_foreign::Hooks;
    use std::ffi::OsStr;
    use std::io::{BufRead, BufReader};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::ptr::{null, null_mut};
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// The library that must not get in.
    const LIBRARY: &str = "nex_foreign_hook.dll";

    fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain([0]).collect()
    }

    fn load(path: impl AsRef<OsStr>, flags: u32) -> Option<HMODULE> {
        // SAFETY: libraries of this test or of Windows
        let m = unsafe { LoadLibraryExW(wide(path).as_ptr(), null_mut(), flags) };
        (!m.is_null()).then_some(m)
    }

    fn found(name: &str) -> bool {
        let got = load(name, 0);
        if let Some(m) = got {
            // SAFETY: just loaded
            unsafe { FreeLibrary(m) };
        }
        got.is_some()
    }

    fn hook_of(library: HMODULE) -> HOOKPROC {
        // SAFETY: hook.rs.txt has it, with this type
        unsafe { std::mem::transmute(GetProcAddress(library, c"hook".as_ptr().cast())) }
    }

    fn called(library: HMODULE) -> u32 {
        // SAFETY: as above
        unsafe {
            let f = GetProcAddress(library, c"called".as_ptr().cast()).unwrap();
            let f: extern "system" fn() -> u32 = std::mem::transmute(f);
            f()
        }
    }

    /// A window that gets messages, for a while.
    fn messages(count: u32) {
        // SAFETY: a window of this thread, gone at the end
        unsafe {
            let class = wide("STATIC");
            let w = CreateWindowExW(
                0,
                class.as_ptr(),
                null(),
                0,
                0,
                0,
                9,
                9,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!w.is_null());
            for _ in 0..count {
                PostMessageW(w, WM_USER, 0, 0);
                let mut m: MSG = std::mem::zeroed();
                while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            DestroyWindow(w);
        }
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match args[..] {
            ["starts"] => {
                // the C runtime is part of the program
                // SAFETY: only looks for it
                let m = unsafe { GetModuleHandleW(wide("VCRUNTIME140.dll").as_ptr()) };
                assert!(m.is_null());
                println!("yes");
            }
            ["finds", how, folder] => {
                match how {
                    "open" => {}
                    "window" => assert!(nex_foreign::only_from_windows()),
                    "plugin" => assert!(nex_foreign::not_from_current_folder()),
                    _ => {
                        assert!(nex_foreign::only_from_windows());
                        assert!(nex_foreign::also_from(Path::new(folder)));
                    }
                }
                println!("{}", found(LIBRARY));
                // as plugins are loaded, and what Windows has
                let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
                assert!(load(Path::new(folder).join(LIBRARY), flags).is_some());
                assert!(found("opengl32.dll"));
            }
            // a program that hooks every window, until its input ends
            ["hooks", library] => {
                let m = load(library, 0).unwrap();
                // SAFETY: the hook goes with this process
                let hook = unsafe { SetWindowsHookExW(WH_GETMESSAGE, hook_of(m), m, 0) };
                println!("{}", !hook.is_null());
                let _ = std::io::stdin().read_line(&mut String::new());
            }
            ["hooked", how] => {
                if how == "window" {
                    println!("{:?}", nex_foreign::refuse_hooks());
                } else {
                    println!("open");
                }
                messages(25);
                // SAFETY: only looks for it
                let m = unsafe { GetModuleHandleW(wide(LIBRARY).as_ptr()) };
                println!("{}", !m.is_null());
            }
            // what plugins do for their own dialogs
            ["own-hook", library] => {
                assert_eq!(nex_foreign::refuse_hooks(), Hooks::Refused);
                let m = load(library, 0).unwrap();
                for module in [null_mut(), m] {
                    let before = called(m);
                    // SAFETY: a hook of this thread, removed again
                    unsafe {
                        let thread = GetCurrentThreadId();
                        let hook = SetWindowsHookExW(WH_GETMESSAGE, hook_of(m), module, thread);
                        assert!(!hook.is_null());
                        messages(3);
                        UnhookWindowsHookEx(hook);
                    }
                    assert!(called(m) > before);
                }
                println!("yes");
            }
            ["locked", library] => {
                assert!(nex_foreign::lock());
                println!("{}", load(library, 0).is_some());
                assert!(found("dwmapi.dll"));
                assert_eq!(std::thread::spawn(|| 7).join().unwrap(), 7);
                assert!(std::panic::catch_unwind(|| panic!("caught")).is_err());
            }
            // the programs of the user are as free as ever
            ["starts-others", how, program] => {
                if how == "window" {
                    assert!(nex_foreign::only_from_windows());
                    assert_eq!(nex_foreign::refuse_hooks(), Hooks::Refused);
                }
                let folder = Path::new(program).parent().unwrap();
                let mut other = Command::new(program);
                other.args(["finds", "open"]).arg(folder);
                print!("{}", said(other.current_dir(folder)));
            }
            _ => all(),
        }
    }

    /// What a process says, which has to end well.
    fn said(command: &mut Command) -> String {
        let done = command.output().unwrap();
        let errors = String::from_utf8_lossy(&done.stderr);
        assert!(
            done.status.success(),
            "{command:?}: {} {errors}",
            done.status
        );
        String::from_utf8(done.stdout).unwrap()
    }

    fn me(args: &[&str]) -> Command {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(args);
        c
    }

    fn compile(folder: &Path) -> PathBuf {
        let source = folder.join("hook.rs");
        std::fs::write(&source, include_str!("hook.rs.txt")).unwrap();
        let library = folder.join(LIBRARY);
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        said(
            Command::new(rustc)
                .args(["--edition", "2024", "--crate-type", "cdylib", "-o"])
                .args([&library, &source]),
        );
        library
    }

    fn all() {
        let folder = std::env::temp_dir().join(format!("nex foreign {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let library = compile(&folder);
        let library = library.to_str().unwrap();
        let place = folder.to_str().unwrap();

        // a library in the current folder
        for (how, gets_in) in [
            ("open", "true"),
            ("window", "false"),
            ("plugin", "false"),
            ("plugin inside", "true"),
        ] {
            let got = said(me(&["finds", how, place]).current_dir(&folder));
            println!("found in the current folder, {how}: {got}");
            assert_eq!(got.trim(), gets_in, "{how}");
        }
        // and in one of PATH: plugins may count on that
        let path = format!("{place};{}", std::env::var("PATH").unwrap());
        for (how, gets_in) in [("window", "false"), ("plugin", "true")] {
            let got = said(me(&["finds", how, place]).env("PATH", &path));
            println!("found in PATH, {how}: {got}");
            assert_eq!(got.trim(), gets_in, "{how}");
        }

        let mut hooker = me(&["hooks", library])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut hooked = String::new();
        BufReader::new(hooker.stdout.take().unwrap())
            .read_line(&mut hooked)
            .unwrap();
        assert_eq!(hooked.trim(), "true");
        let open = said(&mut me(&["hooked", "open"]));
        let window = said(&mut me(&["hooked", "window"]));
        drop(hooker.stdin.take());
        hooker.wait().unwrap();
        println!("hooked by another program: {open} {window}");
        assert_eq!(open.split_whitespace().last(), Some("true"));
        assert_eq!(
            window.split_whitespace().collect::<Vec<_>>(),
            ["Refused", "false"]
        );
        assert_eq!(said(&mut me(&["own-hook", library])).trim(), "yes");

        assert_eq!(said(&mut me(&["locked", library])).trim(), "false");

        // a program on a network drive, started by a protected one
        let program = folder.join("other.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        let (drive, rest) = (&place[..1], &place[3..]);
        let shared = format!(r"\\localhost\{drive}$\{rest}\other.exe");
        for program in [program.to_str().unwrap(), &shared] {
            if !Path::new(program).is_file() {
                println!("{program}: this computer does not share its drives");
                continue;
            }
            for how in ["open", "window"] {
                let got = said(&mut me(&["starts-others", how, program]));
                assert_eq!(got.trim(), "true", "{program}, {how}");
            }
        }

        // libraries it needs from the start, planted beside it
        for bait in ["VCRUNTIME140.dll", "version.dll", "dwmapi.dll"] {
            std::fs::write(folder.join(bait), "not a library").unwrap();
        }
        assert_eq!(said(Command::new(&program).arg("starts")).trim(), "yes");

        // Windows may hold the file of a program for a moment after it ended
        let ended = std::time::Instant::now();
        while let Err(e) = std::fs::remove_dir_all(&folder) {
            assert!(ended.elapsed().as_secs() < 20, "{}: {e}", folder.display());
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        println!("test result: ok");
    }
}
