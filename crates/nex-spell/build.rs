//! Packs the bundled en_US dictionary (dicts/), so that the program and the
//! web app carry it compressed.

use std::path::PathBuf;

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    for name in ["en_US.aff", "en_US.dic"] {
        let src = PathBuf::from("dicts").join(name);
        println!("cargo:rerun-if-changed={}", src.display());
        let bytes = std::fs::read(&src).expect("bundled dictionary");
        let packed = miniz_oxide::deflate::compress_to_vec(&bytes, 10);
        std::fs::write(out.join(format!("{name}.deflate")), packed).unwrap();
    }
}
