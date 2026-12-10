//! Downloads one server the way the editor does, for checking a download
//! by hand: `cargo run -p nex-lsp --example install -- taplo /tmp/servers`.
//! `node` as the server name fetches NotepadEX's own Node.js.

use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let id = args.next().expect("server id");
    let dir = PathBuf::from(args.next().expect("install folder"));
    std::fs::create_dir_all(&dir).expect("install folder");
    if id == "node" {
        match nex_lsp::install::ensure_node(&dir) {
            Ok(node) => println!("node: {}", node.display()),
            Err(e) => println!("failed: {e}"),
        }
        return;
    }
    let spec = nex_lsp::servers::by_id(&id).expect("known server");
    match nex_lsp::install::install(spec, &dir) {
        Ok(()) => {
            let found = nex_lsp::install::which(spec.command, Some(&dir), &id);
            println!("installed: {found:?}");
        }
        Err(e) => println!("failed: {e}"),
    }
}
