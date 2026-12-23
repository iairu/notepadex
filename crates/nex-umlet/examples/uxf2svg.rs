//! `uxf2svg out-dir file.uxf…`: writes the pictures of diagrams.

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(dir) = args.next() else {
        eprintln!("uxf2svg out-dir file.uxf...");
        return;
    };
    for a in args {
        let path = std::path::Path::new(&a);
        let source = std::fs::read_to_string(path).expect("a diagram");
        let d = nex_umlet::file::parse(&source).expect("UMLet's format");
        for e in &d.elements {
            if let Some(error) = nex_umlet::draw(e, &nex_umlet::Look::PRINT).error {
                eprintln!("{a}: {}: {}", e.id, error.replace('\n', " / "));
            }
        }
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let out = std::path::Path::new(&dir).join(format!("{name}.svg"));
        std::fs::write(out, nex_umlet::export::svg(&d, false)).expect("a picture");
    }
}
