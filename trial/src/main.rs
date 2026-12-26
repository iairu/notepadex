#[path = "../../crates/notepadex/src/update/windows_installer.rs"]
mod windows_installer;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let r = windows_installer::install(a[1].as_ref(), "INSTALLFOLDER=\"C:\\Program Files\\NotepadEX\" MSIRMSHUTDOWN=2 REBOOT=ReallySuppress", a[2].as_ref(), "NotepadEX is being updated");
    std::fs::write(&a[3], format!("{r:?}")).unwrap();
}
