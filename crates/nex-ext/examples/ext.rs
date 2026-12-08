//! `cargo run -p nex-ext --features net --example ext -- search <text>`
//! `cargo run -p nex-ext --features net --example ext -- install <id>`
//! `cargo run -p nex-ext --example ext -- list`

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = nex_ext::Store::default_root().expect("no config directory");
    #[allow(unused_mut)]
    let mut store = nex_ext::Store::open(root);
    match args.first().map(String::as_str) {
        #[cfg(feature = "net")]
        Some("search") => {
            for e in nex_ext::registry::search(args.get(1).map_or("", |s| s), None).unwrap() {
                println!("{:30} {:10} {:?}", e.id, e.version, e.provides());
            }
        }
        #[cfg(feature = "net")]
        Some("install") => {
            let id = nex_ext::registry::install(&mut store, &args[1]).unwrap();
            println!("installed {id}");
        }
        _ => {
            for e in &store.extensions {
                println!(
                    "{} {} {:?} {:?}",
                    e.id(),
                    e.manifest.version,
                    e.manifest.provides(),
                    e.problems
                );
            }
        }
    }
}
