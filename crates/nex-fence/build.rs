//! Puts the programs that keep code on servers inside the fence
//! (src/there.rs) into NotepadEX: `linux-x64` and `linux-arm64` in the
//! folder that `NOTEPADEX_FENCE` names, which `.github/scripts/build-fence.sh`
//! makes. A build without that folder has none, and looks for them as it
//! runs.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=NOTEPADEX_FENCE");
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let from = std::env::var_os("NOTEPADEX_FENCE").filter(|v| !v.is_empty());
    for name in ["linux-x64", "linux-arm64"] {
        let program = match &from {
            Some(dir) => {
                let file = PathBuf::from(dir).join(name);
                println!("cargo:rerun-if-changed={}", file.display());
                std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
            }
            None => Vec::new(),
        };
        std::fs::write(out.join(name), program).unwrap();
    }
}
