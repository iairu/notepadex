# Build NotepadEX from source

[README](../README.md) · [Contributing](../CONTRIBUTING.md) · [Releasing](RELEASING.md) · [Packaging](../packaging/README.md)

You need [Rust](https://rustup.rs/) (the stable toolchain) on Windows 10 or later, with the MSVC build tools that `rustup` offers to install.

```sh
git clone https://github.com/iairu/notepadex
cd notepadex
cargo build --release
```

The program is written to `target/release/`. On Windows the NotepadEX icon is built into `notepadex.exe`. On Linux, `packaging/linux/install.sh` adds the launcher entry and icon; on macOS, `packaging/macos/make-app.sh` makes `NotepadEX.app` (see [packaging/README.md](../packaging/README.md)).

To run the same checks as the build server before sending a change:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D clippy::suspicious -D unused_must_use -D unconditional_recursion
cargo test --workspace --all-targets
```

## Damaged files

The tests also give damaged files to everything that reads files: documents, tables, diagrams, pictures, PDF, notes and settings. A reader may refuse such a file, but it may not crash, run out of memory or hang. With `cargo test` each reader gets 150 files. To run them for longer:

```sh
NEX_DAMAGED_SECONDS=30 cargo test --release -p nex-damaged
NEX_DAMAGED_SECONDS=30 cargo test --release -p notepadex damaged::
```

`NEX_DAMAGED_SECONDS` is the time for each reader. `NEX_DAMAGED_SEED=2` damages the files in other ways, and `NEX_DAMAGED_ONLY=pdf` tests only the readers with that in their name. Files that crash a reader are kept in the folder that the failure names. To repeat one, add `NEX_DAMAGED_FILE=<path>` to `NEX_DAMAGED_ONLY`.

The [Damaged files workflow](../.github/workflows/damaged-files.yml) does the same on GitHub. It is optional and runs only when started by hand. A new reader of files belongs in [`crates/nex-damaged/tests/readers.rs`](../crates/nex-damaged/tests/readers.rs), or in [`crates/notepadex/src/damaged.rs`](../crates/notepadex/src/damaged.rs) when it is part of the program itself.

## The test robot

`cargo test` also lets a robot use the program at random, kill it and look for lost text, for some seconds. [ROBOT.md](ROBOT.md) says how to let it run for hours and how to repeat what it finds.
