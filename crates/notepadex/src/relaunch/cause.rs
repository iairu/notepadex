//! What most likely made NotepadEX crash: told from the files whose code was
//! running, and from the exception.

use super::Fault;

#[derive(Debug, Clone, PartialEq)]
pub enum Cause {
    Driver {
        file: String,
        maker: &'static str,
    },
    /// A Notepad++ plugin inside NotepadEX. `sure`: its code failed.
    Plugin {
        name: String,
        sure: bool,
    },
    /// NotepadEX itself.
    Own,
    /// Its memory was overwritten, which shows only later.
    Damaged,
    /// The program's file could not be read any more.
    Disk,
    NoMemory,
    /// A file that is neither: of the system or of another program.
    File(String),
    Unknown,
}

impl Cause {
    /// For the user: a sentence.
    pub fn text(&self) -> String {
        match self {
            Cause::Driver { file, maker } => {
                let maker = if maker.is_empty() {
                    String::new()
                } else {
                    format!("{maker} ")
                };
                format!("the {maker}graphics driver ({file}). Updating it may help.")
            }
            Cause::Plugin { name, sure: true } => format!("the Notepad++ plugin {name}."),
            Cause::Plugin { name, .. } => {
                format!("the Notepad++ plugin {name}, which was running at that moment.")
            }
            Cause::Own => "an error in NotepadEX itself.".into(),
            Cause::Damaged => {
                "damaged memory. A plugin, a driver or NotepadEX itself can do that.".into()
            }
            Cause::Disk => {
                "the drive that NotepadEX is on could not be read. It may have been disconnected."
                    .into()
            }
            Cause::NoMemory => "the computer ran out of memory.".into(),
            Cause::File(file) if cfg!(windows) => {
                format!("{file}, a part of Windows or of another program.")
            }
            Cause::File(file) => format!("{file}, a library of the system."),
            Cause::Unknown => "not known.".into(),
        }
    }
}

/// Files of graphics drivers and what they are called by, by the beginning of
/// their names, in lower case. Drivers of one maker have many.
const DRIVERS: &[(&str, &str)] = &[
    ("nvoglv", "NVIDIA"),
    ("nvwgf2", "NVIDIA"),
    ("nvd3d", "NVIDIA"),
    ("nvldumd", "NVIDIA"),
    ("nvgpucomp", "NVIDIA"),
    ("nvapi", "NVIDIA"),
    ("libnvidia", "NVIDIA"),
    ("libglx_nvidia", "NVIDIA"),
    ("libegl_nvidia", "NVIDIA"),
    ("atio", "AMD"),
    ("atig", "AMD"),
    ("atidxx", "AMD"),
    ("aticfx", "AMD"),
    ("amdxc", "AMD"),
    ("amdxx", "AMD"),
    ("amdxn", "AMD"),
    ("amdihk", "AMD"),
    ("amdvlk", "AMD"),
    ("ig4icd", "Intel"),
    ("ig7icd", "Intel"),
    ("ig75icd", "Intel"),
    ("ig8icd", "Intel"),
    ("ig9icd", "Intel"),
    ("ig11icd", "Intel"),
    ("ig12icd", "Intel"),
    ("igxelp", "Intel"),
    ("igxehp", "Intel"),
    ("igxe2", "Intel"),
    ("igd", "Intel"),
    ("igc", "Intel"),
    ("igvk", "Intel"),
    ("qcdx", "Qualcomm"),
    ("qcogl", "Qualcomm"),
    ("vm3dgl", "VMware"),
    ("vm3dum", "VMware"),
    ("vboxgl", "VirtualBox"),
    ("vboxdx", "VirtualBox"),
    ("vboxicd", "VirtualBox"),
    ("libgallium", "Mesa"),
    ("swrast_dri", "Mesa"),
    ("iris_dri", "Mesa"),
    ("radeonsi_dri", "Mesa"),
    ("nouveau_dri", "Mesa"),
    ("libglx_mesa", "Mesa"),
    ("libegl_mesa", "Mesa"),
    ("opengl32", ""),
    ("d3d12", ""),
    ("d3d11", ""),
    ("d3d10warp", ""),
    ("dxgi", ""),
    ("dxcore", ""),
    ("libgl.so", ""),
    ("libglx.so", ""),
    ("libegl.so", ""),
    ("libgldispatch", ""),
    // macOS
    ("agxmetal", "Apple"),
    ("applemetalopenglrenderer", "Apple"),
    ("appleintel", "Intel"),
    ("amdradeon", "AMD"),
    ("amdmtl", "AMD"),
    ("geforce", "NVIDIA"),
    ("glengine", ""),
    ("libgl.dylib", ""),
];

/// Everything goes through these: they say nothing about who called them.
const RUNTIMES: &[&str] = &[
    "ntdll.dll",
    "kernel32.dll",
    "kernelbase.dll",
    "ucrtbase",
    "msvcrt.dll",
    "msvcp1",
    "vcruntime",
    "verifier.dll",
    "win32u.dll",
    "user32.dll",
    "libc.so",
    "libc-",
    "libm.so",
    "libpthread",
    "ld-linux",
    "ld-musl",
    "libstdc++",
    "libgcc_s",
    "[vdso]",
    "dyld",
    "libsystem_",
    "libdyld",
    "libdispatch",
    "libobjc",
    "libc++",
    "corefoundation",
];

fn driver(file: &str) -> Option<Cause> {
    let name = file.to_ascii_lowercase();
    let (_, maker) = DRIVERS.iter().find(|(start, _)| name.starts_with(start))?;
    Some(Cause::Driver {
        file: file.to_owned(),
        maker,
    })
}

fn is_own(file: &str) -> bool {
    let name = file.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    // (the macOS and Linux packages have the same name)
    name == "notepadex"
}

const IN_PAGE_ERROR: u32 = 0xC000_0006;
const NO_MEMORY: u32 = 0xC000_0017;
const COMMITMENT_LIMIT: u32 = 0xC000_012D;
const HEAP_CORRUPTION: u32 = 0xC000_0374;

/// `plugin`: the one NotepadEX was in, and whether its code failed.
pub fn find(fault: &Fault, plugin: Option<(String, bool)>) -> Cause {
    match fault.code {
        IN_PAGE_ERROR => return Cause::Disk,
        NO_MEMORY | COMMITMENT_LIMIT => return Cause::NoMemory,
        _ => {}
    }
    let mut known = fault.files.iter().filter(|f| {
        let name = f.to_ascii_lowercase();
        !RUNTIMES.iter().any(|r| name.starts_with(r))
    });
    let first = known.next();
    let by_file = first.map(|f| {
        driver(f).unwrap_or_else(|| {
            if is_own(f) {
                Cause::Own
            } else {
                Cause::File(f.clone())
            }
        })
    });
    match (plugin, by_file) {
        (Some((name, true)), _) => Cause::Plugin { name, sure: true },
        (_, Some(driver @ Cause::Driver { .. })) => driver,
        (Some((name, false)), _) => Cause::Plugin { name, sure: false },
        // who damaged it is long gone
        _ if fault.code == HEAP_CORRUPTION => Cause::Damaged,
        (None, Some(cause)) => cause,
        (None, None) => Cause::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(code: u32, files: &[&str], plugin: Option<(&str, bool)>) -> Cause {
        let fault = Fault {
            code,
            files: files.iter().map(|f| f.to_string()).collect(),
            ..Default::default()
        };
        find(&fault, plugin.map(|(n, sure)| (n.to_owned(), sure)))
    }

    #[test]
    fn names_what_failed() {
        const ACCESS: u32 = 0xC000_0005;
        let nvidia = of(
            ACCESS,
            &["ntdll.dll", "nvoglv64.dll", "OPENGL32.dll", "notepadex.exe"],
            None,
        );
        assert_eq!(
            nvidia.text(),
            "the NVIDIA graphics driver (nvoglv64.dll). Updating it may help."
        );
        assert_eq!(
            of(0, &["libc.so.6", "libgallium-25.0.so", "notepadex"], None),
            Cause::Driver {
                file: "libgallium-25.0.so".into(),
                maker: "Mesa"
            }
        );
        assert_eq!(
            of(ACCESS, &["notepadex.exe", "ntdll.dll"], None),
            Cause::Own
        );
        // macOS: `abort`
        assert_eq!(
            of(
                0,
                &["libsystem_kernel.dylib", "libsystem_c.dylib", "notepadex"],
                None
            ),
            Cause::Own
        );
        // the driver called back into NotepadEX
        assert_eq!(
            of(ACCESS, &["notepadex.exe", "atio6axx.dll"], None),
            Cause::Own
        );
        assert_eq!(
            of(ACCESS, &["shellext.dll", "notepadex.exe"], None),
            Cause::File("shellext.dll".into())
        );
        assert_eq!(of(ACCESS, &["ntdll.dll"], None), Cause::Unknown);
        assert_eq!(of(ACCESS, &[], None), Cause::Unknown);
    }

    #[test]
    fn some_exceptions_say_it_themselves() {
        assert_eq!(of(IN_PAGE_ERROR, &["notepadex.exe"], None), Cause::Disk);
        assert_eq!(of(NO_MEMORY, &["nvoglv64.dll"], None), Cause::NoMemory);
        assert_eq!(
            of(HEAP_CORRUPTION, &["ntdll.dll", "notepadex.exe"], None),
            Cause::Damaged
        );
    }

    #[test]
    fn a_plugin_is_blamed_first_when_its_code_failed() {
        let files = ["nvoglv64.dll", "notepadex.exe"];
        assert!(matches!(
            of(1, &files, Some(("XML Tools", true))),
            Cause::Plugin { sure: true, .. }
        ));
        assert!(matches!(
            of(1, &files, Some(("XML Tools", false))),
            Cause::Driver { .. }
        ));
        assert!(matches!(
            of(1, &["notepadex.exe"], Some(("XML Tools", false))),
            Cause::Plugin { sure: false, .. }
        ));
    }
}
