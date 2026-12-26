fn main() {
    let env = |n: &str| std::env::var(n).unwrap_or_default();
    if env("CARGO_CFG_TARGET_ENV") == "msvc" && std::env::var_os("PROBE_LINK").is_some() {
        println!("cargo:rustc-link-arg-tests=/DEPENDENTLOADFLAG:0x800");
        println!("cargo:rustc-link-arg-tests=/NODEFAULTLIB:vcruntime.lib");
        println!("cargo:rustc-link-arg-tests=/DEFAULTLIB:libvcruntime.lib");
    }
    println!("cargo:rerun-if-env-changed=PROBE_LINK");
}
