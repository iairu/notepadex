//! What happens when a shared server ends, or the process it runs in.

mod windows;

use nex_lsp::Command;
use windows::two;

#[test]
fn both_get_a_new_server() {
    let (mut a, mut b, dir) = two("again", "--crash");
    a.open(1, "a.tcl", "ERR");
    a.runs();
    b.open(1, "b.tcl", "ERR");
    b.runs();
    // it crashes
    assert_eq!(a.hover(1), None);
    a.runs();
    b.runs();
    // somebody restarts it
    b.m.send(Command::Restart { doc: 1 });
    b.runs();
    a.runs();
    a.errors(1, 1);
    // what it ran in crashes
    assert!(nex_share::connect("die", &"").is_ok());
    a.runs();
    b.runs();
    a.errors(1, 1);
    // it is listed in both, and ended for both
    let id = |u: &nex_helpers::Usage| (u.name == "fake").then_some(u.id);
    let listed: Vec<u64> = nex_helpers::usage().iter().filter_map(id).collect();
    assert!(listed.len() >= 2, "{listed:?}");
    nex_helpers::stop(*listed.iter().max().unwrap(), true);
    a.runs();
    b.runs();
    assert!(b.hover(1).is_none());
    a.runs();
    b.runs();
    // it goes on crashing: windows run their servers themselves
    while nex_share::is_available() {
        let _ = nex_share::connect("die", &"");
        a.runs();
        b.runs();
    }
    a.m.send(Command::Restart { doc: 1 });
    a.runs();
    assert!(a.hover(1).is_none());
    a.runs();
    drop((a, b));
    let _ = std::fs::remove_dir_all(&dir);
}
