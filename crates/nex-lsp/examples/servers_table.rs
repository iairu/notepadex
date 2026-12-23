//! Prints the language / server tables of `docs/LANGUAGE_SERVERS.md`:
//! `cargo run -p nex-lsp --example servers_table`.

use nex_lsp::servers::{for_language, Install, ServerSpec, SERVERS};

fn how(servers: &[&ServerSpec]) -> String {
    let main: Vec<_> = servers.iter().filter(|s| !s.addon).collect();
    match main.iter().find(|s| s.install != Install::Manual) {
        Some(s) => match s.install {
            Install::GitHub(_) | Install::Url(_) => "downloaded".into(),
            Install::Npm(_) => "npm".into(),
            Install::Go(_) => "go".into(),
            Install::Cargo(_) => "cargo".into(),
            Install::Dotnet(_) => "dotnet".into(),
            Install::Pip(_) => "pip".into(),
            Install::Nix(_) => "nix".into(),
            Install::Gem(_) => "gem".into(),
            Install::BuiltIn => "part of NotepadEX".into(),
            Install::Manual => unreachable!(),
        },
        None => format!("no: {}", main.first().map_or("", |s| s.hint)),
    }
}

fn row(name: &str, servers: &[&ServerSpec]) {
    let names: Vec<String> = servers
        .iter()
        .map(|s| {
            if s.addon {
                format!("`{}` (beside)", s.id)
            } else {
                format!("`{}`", s.id)
            }
        })
        .collect();
    println!("| {} | {} | {} |", name, names.join(", "), how(servers));
}

fn main() {
    let mut with = 0;
    let mut auto = 0;
    let mut count = |servers: &[&ServerSpec]| {
        if servers.iter().any(|s| !s.addon) {
            with += 1;
            if !how(servers).starts_with("no:") {
                auto += 1;
            }
        }
    };
    println!("| Language | Servers, best first | Installed by NotepadEX |");
    println!("|---|---|---|");
    for l in nex_core::lang::LANGUAGES {
        if l.name == "searchResult" {
            continue;
        }
        let servers: Vec<_> = for_language(l.name).collect();
        count(&servers);
        if servers.is_empty() {
            println!(
                "| {} | none known (add one in `lsp.json`) | |",
                l.short_name
            );
            continue;
        }
        row(l.short_name, &servers);
    }
    println!();
    println!("Languages that zedex extensions add (enabled under Settings > Extensions):");
    println!();
    println!("| Language | Servers, best first | Installed by NotepadEX |");
    println!("|---|---|---|");
    let mut ext: Vec<&str> = SERVERS
        .iter()
        .flat_map(|s| s.languages.iter().copied())
        .filter(|l| l.starts_with("ext:") && *l != "ext:")
        .collect();
    ext.sort();
    ext.dedup();
    for l in ext {
        let servers: Vec<_> = for_language(l).collect();
        count(&servers);
        let name = &l["ext:".len()..];
        let name = name[..1].to_uppercase() + &name[1..];
        row(&name, &servers);
    }
    println!();
    println!(
        "{} servers; {with} languages have one, {auto} of them installed by NotepadEX.",
        SERVERS.len()
    );
}
