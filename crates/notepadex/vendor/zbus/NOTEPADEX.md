# zbus 5.19.0, changed

This is [zbus](https://github.com/z-galaxy/zbus) 5.19.0 from crates.io, without
its examples, tests and benchmarks. NotepadEX talks to the Linux desktop with it:
notifications, the tray icon, screen readers and screen sharing. The workspace's
`Cargo.toml` uses it in place of the published one. One thing is different, marked
`NotepadEX:`: a message whose header has a field with an unknown code no longer
ends the reading from D-Bus, the field is ignored
([RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724), corrected
in zbus 6.9.0; `src/message/field_code.rs`, `src/message/fields.rs`). The test is
`unknown_header_fields_are_ignored` in `crates/nex-screen`.

accesskit_unix, atspi and ksni (of tray-icon) still need zbus 5. When they take
6.9.0 or newer, or there is a zbus 5 with the correction, remove this folder and
the line in `[patch.crates-io]`.
