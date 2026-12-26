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
            let archive = nex_ext::registry::download(&args[1]).unwrap();
            let pending = store.prepare(Some(&args[1]), &archive).unwrap();
            if let Some(changes) = &pending.review {
                println!("{} {:?} -> {}", changes.id, changes.from, changes.to);
                for line in changes.warnings.iter().chain(&changes.notes) {
                    println!("  {line}");
                }
                for f in &changes.files {
                    println!("  {:?} {} {:?}", f.kind, f.path, f.sizes);
                }
            }
            store.apply(pending).unwrap();
            println!("installed {}", args[1]);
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
