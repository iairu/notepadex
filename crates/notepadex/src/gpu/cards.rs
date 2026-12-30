//! The graphics cards of the computer, the ways to draw with them, and what
//! a driver has to be told to use one of them.

/// A graphics card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    /// Its place on Linux (`0000:01:00.0`), and on Windows its maker and
    /// model (`10de:1fb9`).
    pub id: String,
    pub name: String,
    /// The maker's PCI number.
    pub maker: u32,
    /// The driver, with its version where the system says it.
    pub driver: String,
}

/// A way to draw that can be chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// As it is stored: `opengl`, `directx:10de:1fb9`, `software`.
    pub id: String,
    pub name: String,
    /// What it means, in a few words.
    pub what: String,
}

pub const NVIDIA: u32 = 0x10de;
const AMD: u32 = 0x1002;
const INTEL: u32 = 0x8086;

/// `id` without the card, and the card's.
pub fn parts(id: &str) -> (&str, Option<&str>) {
    match id.split_once(':') {
        Some((way, card)) => (way, Some(card)),
        None => (id, None),
    }
}

/// What can be chosen besides Automatic. Each is tested before it is.
pub fn offers(cards: &[Card]) -> Vec<Offer> {
    let offer = |id: String, name: String, what: &str| Offer {
        id,
        name,
        what: what.into(),
    };
    let mut out = Vec::new();
    if cfg!(windows) {
        out.push(offer(
            "opengl".into(),
            "OpenGL".into(),
            "Windows chooses the graphics card",
        ));
        out.push(offer(
            "directx".into(),
            "DirectX 12".into(),
            match cards {
                [one] => &one.name,
                _ => "the graphics card that needs the least power",
            },
        ));
        for card in cards.iter().filter(|_| cards.len() > 1) {
            out.push(offer(
                format!("directx:{}", card.id),
                "DirectX 12".into(),
                &card.name,
            ));
        }
        out.push(offer(
            "software".into(),
            "DirectX 12".into(),
            &crate::native_lang::ui("without a graphics card, slower"),
        ));
    } else if cfg!(target_os = "linux") {
        for card in cards {
            out.push(offer(
                format!("opengl:{}", card.id),
                "OpenGL".into(),
                &card.name,
            ));
        }
        out.push(offer(
            "software".into(),
            "OpenGL".into(),
            &crate::native_lang::ui("without a graphics card, slower"),
        ));
    }
    out
}

/// Another NotepadEX, card or driver, and what was tested is tested again.
pub fn fingerprint(cards: &[Card]) -> String {
    let mut out = env!("CARGO_PKG_VERSION").to_owned();
    for card in cards {
        out += &format!("|{} {}", card.id, card.driver);
    }
    #[cfg(target_os = "linux")]
    {
        out += &linux::driver_files();
    }
    out
}

/// Why `renderer`, which the driver says that it draws with, is not what
/// was chosen. None if it is.
pub fn wrong_card(id: &str, cards: &[Card], renderer: &str) -> Option<String> {
    let name = renderer.to_lowercase();
    let calculated = ["llvmpipe", "softpipe", "swrast", "software rasterizer"]
        .iter()
        .chain(&["gdi generic", "swiftshader", "microsoft basic render"])
        .any(|s| name.contains(s));
    let (way, card) = parts(id);
    if way == "software" {
        return (!calculated).then(|| format!("the driver takes {renderer} instead"));
    }
    if calculated {
        return Some("the driver does not draw with a graphics card".into());
    }
    let card = cards.iter().find(|c| Some(c.id.as_str()) == card)?;
    let words: &[&str] = match card.maker {
        NVIDIA => &["nvidia", "geforce", "quadro", "tesla"],
        AMD => &["amd", "radeon", "ati "],
        INTEL => &["intel"],
        _ => return None,
    };
    // the open driver for NVIDIA cards calls them NV167 and such
    let open = card.maker == NVIDIA && name.starts_with("nv");
    let fits = open || words.iter().any(|w| name.contains(w));
    (!fits).then(|| format!("the driver takes {renderer} instead"))
}

/// What the driver reads from the environment to draw as `id` says. Empty
/// where NotepadEX itself chooses the card.
#[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
pub fn environment(id: &str, cards: &[Card]) -> Vec<(&'static str, String)> {
    #[cfg(target_os = "linux")]
    return linux::environment(id, cards, |file| std::path::Path::new(file).is_file());
    #[cfg(not(target_os = "linux"))]
    Vec::new()
}

/// The cards of this computer. Fast enough for a start: no driver is loaded.
pub fn list() -> Vec<Card> {
    #[cfg(target_os = "linux")]
    return linux::list(std::path::Path::new("/sys"));
    #[cfg(windows)]
    return windows_cards().unwrap_or_default();
    #[cfg(not(any(windows, target_os = "linux")))]
    Vec::new()
}

#[cfg(windows)]
fn windows_cards() -> Option<Vec<Card>> {
    use windows::core::Interface as _;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
    };
    let mut out: Vec<Card> = Vec::new();
    // SAFETY: plain calls; what they return is checked
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        for n in 0..16 {
            let Ok(adapter) = factory.EnumAdapters1(n) else {
                break;
            };
            let Ok(d) = adapter.GetDesc1() else {
                continue;
            };
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let id = format!("{:04x}:{:04x}", d.VendorId, d.DeviceId);
            if out.iter().any(|c| c.id == id) {
                continue;
            }
            let end = d.Description.iter().position(|c| *c == 0).unwrap_or(128);
            let version = adapter
                .CheckInterfaceSupport(&IDXGIDevice::IID)
                .unwrap_or_default();
            out.push(Card {
                id,
                name: String::from_utf16_lossy(&d.Description[..end])
                    .trim()
                    .into(),
                maker: d.VendorId,
                driver: format!("{version:x}"),
            });
        }
    }
    Some(out)
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Card, AMD, INTEL, NVIDIA};
    use std::path::Path;

    fn text(path: &Path) -> String {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    fn number(path: &Path) -> Option<u32> {
        u32::from_str_radix(text(path).trim_start_matches("0x"), 16).ok()
    }

    /// The PCI cards that `sys` (`/sys`) has.
    pub fn list(sys: &Path) -> Vec<Card> {
        let mut out: Vec<Card> = Vec::new();
        for e in std::fs::read_dir(sys.join("class/drm"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = e.file_name().to_string_lossy().into_owned();
            // not card0-HDMI-A-1, a connector
            let digits = name.strip_prefix("card").unwrap_or_default();
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let device = e.path().join("device");
            let (Some(maker), Some(model)) = (
                number(&device.join("vendor")),
                number(&device.join("device")),
            ) else {
                continue;
            };
            let last = |link: &str| {
                let to = std::fs::canonicalize(device.join(link)).ok()?;
                Some(to.file_name()?.to_string_lossy().into_owned())
            };
            let Some(id) = last("").filter(|id| is_place(id)) else {
                continue;
            };
            let driver = last("driver").unwrap_or_default();
            let version = text(&sys.join("module").join(&driver).join("version"));
            out.push(Card {
                id,
                name: name_of(maker, model),
                maker,
                driver: format!("{driver} {version}").trim().to_owned(),
            });
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out.dedup_by(|a, b| a.id == b.id);
        out
    }

    /// `0000:01:00.0`, and nothing that could mean something else to a driver.
    fn is_place(id: &str) -> bool {
        id.len() == 12
            && id.as_bytes()[4] == b':'
            && id
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
    }

    fn name_of(maker: u32, model: u32) -> String {
        let short = match maker {
            NVIDIA => "NVIDIA",
            AMD => "AMD",
            INTEL => "Intel",
            _ => "",
        };
        let known = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"]
            .iter()
            .find_map(|f| std::fs::read(f).ok())
            .and_then(|b| in_pci_ids(&String::from_utf8_lossy(&b), maker, model));
        match known {
            Some(name) => format!("{short} {name}").trim().to_owned(),
            None if short.is_empty() => crate::said!("graphics card {maker:04x}:{model:04x}"),
            None => crate::said!("{short} graphics card"),
        }
    }

    /// The name in the list of PCI devices: the one in brackets, which is
    /// how the card is sold, or else the chip's.
    pub fn in_pci_ids(list: &str, maker: u32, model: u32) -> Option<String> {
        let maker = format!("{maker:04x}  ");
        let model = format!("\t{model:04x}  ");
        let name = list
            .lines()
            .skip_while(|l| !l.starts_with(&maker))
            .skip(1)
            .take_while(|l| l.starts_with(['\t', '#']))
            .find_map(|l| l.strip_prefix(&model))?;
        let sold = name.split_once('[').and_then(|(_, n)| n.split_once(']'));
        Some(sold.map_or(name, |(n, _)| n).trim().to_owned())
    }

    /// When Mesa was changed last: its version is not written down anywhere.
    pub fn driver_files() -> String {
        let folders = ["/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu"];
        let mut out = String::new();
        for folder in folders.iter().chain(&["/usr/lib64", "/usr/lib"]) {
            for file in ["libEGL_mesa.so.0", "libGLX_mesa.so.0"] {
                let changed = std::fs::metadata(Path::new(folder).join(file))
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                if let Some(t) = changed {
                    out += &format!("|{}", t.as_secs());
                }
            }
        }
        out
    }

    const MESA_EGL: &str = "/usr/share/glvnd/egl_vendor.d/50_mesa.json";
    const NVIDIA_EGL: &str = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json";

    pub fn environment(
        id: &str,
        cards: &[Card],
        is_file: impl Fn(&str) -> bool,
    ) -> Vec<(&'static str, String)> {
        const LIBRARY: &str = "__GLX_VENDOR_LIBRARY_NAME";
        const EGL: &str = "__EGL_VENDOR_LIBRARY_FILENAMES";
        let (way, card) = super::parts(id);
        let card = cards.iter().find(|c| Some(c.id.as_str()) == card);
        let mut out = Vec::new();
        let mesa = match (way, card) {
            ("software", _) => {
                out.push(("LIBGL_ALWAYS_SOFTWARE", "1".into()));
                true
            }
            (_, Some(card)) if card.driver.split(' ').next() == Some("nvidia") => {
                out.push(("__NV_PRIME_RENDER_OFFLOAD", "1".into()));
                false
            }
            (_, Some(card)) => {
                let place = card.id.replace([':', '.'], "_");
                out.push(("DRI_PRIME", format!("pci-{place}")));
                true
            }
            _ => return out,
        };
        out.push((LIBRARY, if mesa { "mesa" } else { "nvidia" }.into()));
        let file = if mesa { MESA_EGL } else { NVIDIA_EGL };
        if is_file(file) {
            out.push((EGL, file.into()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, maker: u32, driver: &str) -> Card {
        Card {
            id: id.into(),
            name: "a card".into(),
            maker,
            driver: driver.into(),
        }
    }

    #[test]
    fn a_driver_that_draws_with_something_else_is_found_out() {
        let cards = [
            card("0000:00:02.0", INTEL, "i915"),
            card("0000:01:00.0", NVIDIA, "nvidia 595.1"),
        ];
        let wrong = |id: &str, renderer: &str| wrong_card(id, &cards, renderer).is_some();
        assert!(!wrong(
            "opengl:0000:01:00.0",
            "NVIDIA T1200 Laptop GPU/PCIe/SSE2"
        ));
        assert!(!wrong("opengl:0000:01:00.0", "Quadro P2000"));
        assert!(!wrong("opengl:0000:01:00.0", "NV167"));
        assert!(wrong("opengl:0000:01:00.0", "Mesa Intel(R) UHD Graphics"));
        assert!(!wrong(
            "opengl:0000:00:02.0",
            "Mesa Intel(R) UHD Graphics (TGL GT1)"
        ));
        assert!(wrong(
            "opengl:0000:00:02.0",
            "llvmpipe (LLVM 20.1.2, 256 bits)"
        ));
        assert!(wrong("opengl", "GDI Generic"));
        assert!(!wrong("software", "llvmpipe (LLVM 20.1.2, 256 bits)"));
        assert!(!wrong("software", "Microsoft Basic Render Driver"));
        assert!(wrong("software", "NVIDIA T1200"));
    }

    #[test]
    fn there_is_a_way_without_a_card_where_the_system_has_one() {
        let ids: Vec<String> = offers(&[]).into_iter().map(|o| o.id).collect();
        assert_eq!(
            ids.last().is_some_and(|id| id == "software"),
            cfg!(any(windows, target_os = "linux"))
        );
        let two = [
            card("10de:1fb9", NVIDIA, "1"),
            card("8086:9a60", INTEL, "1"),
        ];
        let two = offers(&two);
        for id in ["10de:1fb9", "8086:9a60"] {
            assert_eq!(
                two.iter().any(|o| parts(&o.id).1 == Some(id)),
                cfg!(any(windows, target_os = "linux"))
            );
        }
        let mut seen = std::collections::HashSet::new();
        assert!(two.iter().all(|o| seen.insert(&o.id)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_says_which_cards_there_are() {
        use std::os::unix::fs::symlink;
        let sys = std::env::temp_dir().join(format!("nex-cards-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&sys);
        for (n, place, maker, driver) in [
            (1, "0000:01:00.0", "0x10de", "nvidia"),
            (0, "0000:00:02.0", "0x8086", "i915"),
        ] {
            let device = sys.join("devices").join(place);
            let module = sys.join("module").join(driver);
            let class = sys.join(format!("class/drm/card{n}"));
            for dir in [&device, &module, &class] {
                std::fs::create_dir_all(dir).unwrap();
            }
            std::fs::create_dir_all(sys.join(format!("class/drm/card{n}-HDMI-A-1"))).unwrap();
            std::fs::write(device.join("vendor"), format!("{maker}\n")).unwrap();
            std::fs::write(device.join("device"), "0x1fb9\n").unwrap();
            symlink(&module, device.join("driver")).unwrap();
            symlink(&device, class.join("device")).unwrap();
        }
        std::fs::write(sys.join("module/nvidia/version"), "595.10\n").unwrap();
        let cards = linux::list(&sys);
        let _ = std::fs::remove_dir_all(&sys);
        let short: Vec<_> = cards
            .iter()
            .map(|c| (c.id.as_str(), c.maker, c.driver.as_str()))
            .collect();
        assert_eq!(
            short,
            [
                ("0000:00:02.0", INTEL, "i915"),
                ("0000:01:00.0", NVIDIA, "nvidia 595.10")
            ]
        );
        let of = |id: &str| linux::environment(id, &cards, |_| true);
        assert!(of("opengl:0000:00:02.0").contains(&("DRI_PRIME", "pci-0000_00_02_0".into())));
        assert!(of("opengl:0000:01:00.0").contains(&("__GLX_VENDOR_LIBRARY_NAME", "nvidia".into())));
        assert!(of("software").contains(&("LIBGL_ALWAYS_SOFTWARE", "1".into())));
        assert!(of("opengl:0000:09:00.0").is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cards_have_the_names_they_are_sold_under() {
        let list = "# list\n8086  Intel Corporation\n\t9a60  TigerLake-H GT1 [UHD Graphics]\n\t\t1028 0a1f  x\n10de  NVIDIA Corporation\n\t1fbc  TU117GLM\n";
        let of = |maker, model| linux::in_pci_ids(list, maker, model);
        assert_eq!(of(INTEL, 0x9a60).as_deref(), Some("UHD Graphics"));
        assert_eq!(of(NVIDIA, 0x1fbc).as_deref(), Some("TU117GLM"));
        assert_eq!(of(NVIDIA, 0x9a60), None);
        assert_eq!(of(AMD, 1), None);
    }
}
