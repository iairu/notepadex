#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
fn main() { probe::main() }

#[cfg(windows)]
mod probe {
    use std::os::windows::io::AsRawHandle;
    use std::process::{Command, Stdio};
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::System::LibraryLoader::*;
    use windows_sys::Win32::System::Threading::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    fn wide(p: &Path) -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() }
    fn err() -> String { std::io::Error::last_os_error().to_string() }
    fn set(policy: PROCESS_MITIGATION_POLICY, flags: u32) {
        let ok = unsafe { SetProcessMitigationPolicy(policy, (&raw const flags).cast(), 4) };
        if ok == 0 { println!("  set {policy} {flags:#x}: {}", err()); }
    }
    fn get(policy: PROCESS_MITIGATION_POLICY) -> u32 {
        let mut f = 0u32;
        let ok = unsafe { GetProcessMitigationPolicy(GetCurrentProcess(), policy, (&raw mut f).cast(), 4) };
        if ok == 0 { u32::MAX } else { f }
    }
    fn state() -> String {
        format!("image {:#x} ext {:#x} dyn {:#x} sig {:#x}", get(ProcessImageLoadPolicy), get(ProcessExtensionPointDisablePolicy), get(ProcessDynamicCodePolicy), get(ProcessSignaturePolicy))
    }
    fn dll() -> PathBuf { std::env::var_os("FOREIGN_DLL").unwrap().into() }
    fn compile() {
        let dir = std::env::temp_dir().join("nex foreign lib");
        std::fs::create_dir_all(&dir).unwrap();
        let (src, dll) = (dir.join("hook.rs"), dir.join("foreign_hook.dll"));
        std::fs::write(&src, include_str!("hook.rs.txt")).unwrap();
        println!("rustc: {}", run(Command::new("rustc").args(["--edition", "2024", "--crate-type", "cdylib", "-o"]).arg(&dll).arg(&src)));
        std::env::set_var("FOREIGN_DLL", dll);
    }
    fn load(p: &Path, flags: u32) -> HMODULE {
        unsafe { LoadLibraryExW(wide(p).as_ptr(), std::ptr::null_mut(), flags) }
    }
    fn called(m: HMODULE) -> u32 {
        unsafe { let f: extern "system" fn() -> u32 = std::mem::transmute(GetProcAddress(m, c"called".as_ptr().cast()).unwrap()); f() }
    }
    fn hookproc(m: HMODULE) -> HOOKPROC {
        unsafe { std::mem::transmute(GetProcAddress(m, c"hook".as_ptr().cast())) }
    }
    fn messages(n: u32) {
        unsafe {
            let w = CreateWindowExW(0, wide(Path::new("STATIC")).as_ptr(), std::ptr::null(), 0, 0,0,10,10, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            for _ in 0..n {
                PostMessageW(w, WM_USER, 0, 0);
                let mut m: MSG = std::mem::zeroed();
                while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 { DispatchMessageW(&m); }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            DestroyWindow(w);
        }
    }
    fn me() -> Command { Command::new(std::env::current_exe().unwrap()) }
    fn run(c: &mut Command) -> String {
        match c.output() { Ok(o) => format!("{} [{}]{}", String::from_utf8_lossy(&o.stdout).trim(), o.status, String::from_utf8_lossy(&o.stderr).trim()), Err(e) => format!("not started: {e}") }
    }

    pub fn main() {
        let a: Vec<String> = std::env::args().skip(1).collect();
        match a.first().map(String::as_str) {
            Some("state") => println!("{}", state()),
            Some("inherit") => {
                set(ProcessImageLoadPolicy, a[1].parse().unwrap());
                set(ProcessExtensionPointDisablePolicy, a[2].parse().unwrap());
                println!("parent: {}", state());
                println!("child: {}", run(me().arg("state")));
                println!("grandchild by cmd: {}", run(Command::new("cmd").args(["/c", &std::env::current_exe().unwrap().display().to_string(), "state"])));
                println!("child with off: {}", with_off());
                if let Some(p) = a.get(3) { println!("child on share: {}", run(Command::new(p).arg("state"))); }
            }
            // hooks a plugin makes for its own thread
            Some("own") => {
                if a[1] == "1" { set(ProcessExtensionPointDisablePolicy, 1); }
                let m = load(&dll(), 0);
                if m.is_null() { println!("dll: {}", err()); return; }
                for (name, module) in [("null", std::ptr::null_mut()), ("dll", m)] {
                    let before = called(m);
                    let h = unsafe { SetWindowsHookExW(WH_GETMESSAGE, hookproc(m), module, GetCurrentThreadId()) };
                    let e = if h.is_null() { err() } else { String::new() };
                    messages(5);
                    println!("  hook with {name}: called {} {e}", called(m) - before);
                    unsafe { UnhookWindowsHookEx(h) };
                }
            }
            // a program that hooks all
            Some("hooker") => {
                let m = load(&dll(), 0);
                let h = unsafe { SetWindowsHookExW(WH_GETMESSAGE, hookproc(m), m, 0) };
                println!("{}", if h.is_null() { err() } else { "hooked".into() });
                let mut s = String::new();
                std::io::stdin().read_line(&mut s).unwrap();
            }
            Some("victim") => {
                if a[1] == "1" { set(ProcessExtensionPointDisablePolicy, 1); }
                messages(25);
                let got = unsafe { GetModuleHandleW(wide(Path::new("foreign_hook.dll")).as_ptr()) };
                println!("foreign library inside: {}", !got.is_null());
            }
            Some("search") => {
                let step = |what: &str| {
                    let m = load(Path::new("planted.dll"), 0);
                    println!("  {what}: {}", if m.is_null() { err() } else { "loaded".into() });
                    if !m.is_null() { unsafe { FreeLibrary(m) }; }
                };
                step("as Windows has it");
                unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS) };
                step("system only");
                let p = load(&std::env::current_dir().unwrap().join("planted.dll"), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
                println!("  whole path: {}", !p.is_null());
                if !p.is_null() { unsafe { FreeLibrary(p) }; }
                unsafe { AddDllDirectory(wide(&std::env::current_dir().unwrap()).as_ptr()) };
                step("folder added");
                println!("  opengl32 {}", !load(Path::new("opengl32.dll"), 0).is_null());
            }
            Some("remote") => {
                println!("  before: {}", !load(Path::new(&a[1]), 0).is_null());
                set(ProcessImageLoadPolicy, 1);
                let m = load(&Path::new(&a[1]).with_file_name("planted2.dll"), 0);
                println!("  after: {}", if m.is_null() { err() } else { "loaded".into() });
            }
            Some("reader") => {
                set(ProcessDynamicCodePolicy, 1); set(ProcessSignaturePolicy, 1); set(ProcessImageLoadPolicy, 7); set(ProcessExtensionPointDisablePolicy, 1); set(ProcessStrictHandleCheckPolicy, 3);
                println!("  {}", state());
                let m = load(&dll(), 0);
                println!("  own dll: {}", if m.is_null() { err() } else { "loaded".into() });
                println!("  dwmapi: {}", !load(Path::new("dwmapi.dll"), LOAD_LIBRARY_SEARCH_SYSTEM32).is_null());
                println!("  threads {}", std::thread::spawn(|| 7).join().unwrap());
            }
            _ => all(),
        }
    }

    fn with_off() -> String {
        unsafe {
            let mut size = 0;
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
            let mut list = vec![0usize; size / 8 + 1];
            let l = list.as_mut_ptr().cast();
            InitializeProcThreadAttributeList(l, 1, 0, &mut size);
            // extension points off<<32: ALWAYS_OFF = 2<<32; image: 2<<52, 2<<56, 2<<60
            let flags: u64 = (2 << 32) | (2 << 52) | (2 << 56) | (2 << 60);
            if UpdateProcThreadAttribute(l, 0, 0x20007, (&raw const flags).cast(), 8, std::ptr::null_mut(), std::ptr::null()) == 0 { return err(); }
            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            si.lpAttributeList = l;
            let mut line: Vec<u16> = format!("\"{}\" state\0", std::env::current_exe().unwrap().display()).encode_utf16().collect();
            let out = std::io::stdout(); let _ = out.lock().flush();
            si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            si.StartupInfo.hStdOutput = out.as_raw_handle();
            SetHandleInformation(out.as_raw_handle(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            if CreateProcessW(std::ptr::null(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 1, EXTENDED_STARTUPINFO_PRESENT, std::ptr::null(), std::ptr::null(), &raw const si.StartupInfo, &mut pi) == 0 { return err(); }
            WaitForSingleObject(pi.hProcess, INFINITE);
            "(line above)".into()
        }
    }

    fn all() {
        compile();
        let dir = std::env::temp_dir().join("nex foreign");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["planted.dll", "planted2.dll"] { std::fs::copy(dll(), dir.join(n)).unwrap(); }
        let exe = std::env::current_exe().unwrap();
        std::fs::copy(&exe, dir.join("copy.exe")).unwrap();
        let share = |n: &str| { let p = dir.join(n).display().to_string(); format!(r"\\localhost\{}$\{}", &p[..1], &p[3..]) };
        println!("plain: {}", run(me().arg("state")));
        println!("== inherit nothing\n{}", run(me().args(["inherit", "0", "0"]).arg(share("copy.exe"))));
        println!("== inherit all\n{}", run(me().args(["inherit", "7", "1"]).arg(share("copy.exe"))));
        println!("== remote\n{}", run(me().arg("remote").arg(share("planted.dll"))));
        for on in ["0", "1"] {
            println!("== own hooks, protection {on}\n{}", run(me().args(["own", on])));
        }
        let mut h = me().arg("hooker").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut said = String::new();
        BufReader::new(h.stdout.take().unwrap()).read_line(&mut said).unwrap();
        println!("== hooker: {said}");
        for on in ["0", "1"] { println!("victim, protection {on}: {}", run(me().args(["victim", on]))); }
        drop(h.stdin.take()); let _ = h.wait();
        println!("== search\n{}", run(me().arg("search").current_dir(&dir)));
        println!("== reader\n{}", run(me().arg("reader")));
        // libraries beside the program that it needs from the start
        for bait in ["user32.dll", "version.dll", "VCRUNTIME140.dll", "bcryptprimitives.dll"] {
            std::fs::write(dir.join(bait), b"nothing").unwrap();
            println!("beside it {bait}: {}", run(Command::new(dir.join("copy.exe")).arg("state")));
            let _ = std::fs::remove_file(dir.join(bait));
        }
    }
}
