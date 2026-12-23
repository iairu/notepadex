//! `palettes out-dir`: writes the pictures of the palettes.

fn main() {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    for p in &nex_umlet::palettes::PALETTES {
        let d = p.diagram();
        for e in &d.elements {
            if let Some(error) = nex_umlet::draw(e, &nex_umlet::Look::PRINT).error {
                eprintln!("{}: {}: {error}", p.name, e.id);
            }
        }
        let out = std::path::Path::new(&dir).join(format!("{}.svg", p.name.replace(' ', "")));
        std::fs::write(out, nex_umlet::export::svg(&d, false)).expect("a picture");
    }
}
