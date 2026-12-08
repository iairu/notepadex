//! Prints the language / server table of `docs/LANGUAGE_SERVERS.md`:
//! `cargo run -p nex-lsp --example servers_table`.

use nex_lsp::servers::{for_language, Install};

fn main() {
    println!("| Language | Servers, best first | Installable from NotepadEX |");
    println!("|---|---|---|");
    for l in nex_core::lang::LANGUAGES {
        if l.name == "searchResult" {
            continue;
        }
        let servers: Vec<_> = for_language(l.name).collect();
        if servers.is_empty() {
            println!(
                "| {} | none known (add one in `lsp.json`) | |",
                l.short_name
            );
            continue;
        }
        let names: Vec<String> = servers.iter().map(|s| format!("`{}`", s.id)).collect();
        let install = if servers.iter().any(|s| s.install != Install::Manual) {
            "yes".to_string()
        } else {
            format!("no: {}", servers[0].hint)
        };
        println!("| {} | {} | {} |", l.short_name, names.join(", "), install);
    }
}
