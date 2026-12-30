# Build NotepadEX from source

[README](../README.md) · [Contributing](../CONTRIBUTING.md) · [Releasing](RELEASING.md) · [Packaging](../packaging/README.md)

You need [Rust](https://rustup.rs/) (the stable toolchain) on Windows 10 or later, with the MSVC build tools that `rustup` offers to install.

```sh
git clone https://github.com/iairu/notepadex
cd notepadex
cargo build --release
```

The program is written to `target/release/`. On Windows the NotepadEX icon is built into `notepadex.exe`. On Linux, `packaging/linux/install.sh` adds the launcher entry and icon; on macOS, `packaging/macos/make-app.sh` makes `NotepadEX.app` (see [packaging/README.md](../packaging/README.md)).

[Restricted Mode](TESTS.md#restricted-mode) needs a small Linux program on SSH servers, in WSL and in dev containers, which the releases carry in them. To build it into your own NotepadEX, run `.github/scripts/build-fence.sh` first (in Git Bash on Windows), and give its folder to the build. Without it, everything else works, and code on servers runs without limits.

```sh
.github/scripts/build-fence.sh
NOTEPADEX_FENCE="$PWD/target/fence" cargo build --release
```

## The tables of the languages

Each tree-sitter grammar has tables of up to 13 MB, 96 MB for all of them. They are not in the program as they are: the build script of `crates/nex-syntax` takes them out of the C code of the grammars' crates and packs them to 7 MB, and the program unpacks those of a language when it first needs it. To add a grammar, name it in [`grammars.rs`](../crates/nex-syntax/src/grammars.rs) and in [`tests/packed.rs`](../crates/nex-syntax/tests/packed.rs), which compares the packed tables with the crate's own. If the grammar is not in the `src` folder of its crate, name its folder in [`build.rs`](../crates/nex-syntax/build.rs).

The web app has the grammars unpacked, because it is compressed as a whole when it is downloaded.

## Checks

To run the same checks as the build server before sending a change:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --keep-going -- -D clippy::suspicious -D unused_must_use -D unconditional_recursion
python tools/test.py
```

`tools/test.py` runs every test, whatever fails on the way. `cargo test` runs nothing at all when one crate does not compile, and loses the other tests of a program that crashes; here only what needs the broken crate is left out. It ends with one list of everything that failed. Repair all of it, then run only those tests again:

```sh
python tools/test.py --failed
```

`python tools/test.py -p nex-core` tests one package, and `python tools/test.py -p nex-core -- undo` only the tests with `undo` in their name.

## Damaged files

The tests also give damaged files to everything that reads files: documents, tables, diagrams, pictures, PDF, notes and settings. A reader may refuse such a file, but it may not crash, run out of memory or hang. With `cargo test` each reader gets 150 files. To run them for longer:

```sh
NEX_DAMAGED_SECONDS=30 cargo test --release -p nex-damaged
NEX_DAMAGED_SECONDS=30 cargo test --release -p notepadex damaged::
```

`NEX_DAMAGED_SECONDS` is the time for each reader. `NEX_DAMAGED_SEED=2` damages the files in other ways, and `NEX_DAMAGED_ONLY=pdf` tests only the readers with that in their name. Files that crash a reader are kept in the folder that the failure names. To repeat one, add `NEX_DAMAGED_FILE=<path>` to `NEX_DAMAGED_ONLY`.

The [Damaged files workflow](../.github/workflows/damaged-files.yml) does the same on GitHub. It is optional and runs only when started by hand. A new reader of files belongs in [`crates/nex-damaged/tests/readers.rs`](../crates/nex-damaged/tests/readers.rs), or in [`crates/notepadex/src/damaged.rs`](../crates/notepadex/src/damaged.rs) when it is part of the program itself.

## Drives that fail, and no memory

On Linux the tests also save files, store sessions and write settings on a drive that fails: broken, pulled out, full, read-only, or with no memory left for it. It fails at the first step of the work, then at the second one and so on, for one step, for three or until the end ([`lost_drive.rs`](../crates/notepadex/src/uitest/lost_drive.rs)). A file must have its old content or the new one each time, and what counts as saved must be there.

[`no_memory.rs`](../crates/notepadex/src/uitest/no_memory.rs) takes the memory away from NotepadEX until it ends, and looks at its files and its next start. `NEX_NO_MEMORY_RUNS=50` does that 50 times.

One more test needs root, so it runs only by hand. It makes an ext4 drive in a file, lets a program save on it as fast as it can, and cuts the drive off with what was not on it yet. Then it mounts the drive again and compares:

```sh
sudo -E env "PATH=$PATH" NEX_REAL_DRIVE_CUTS=200 cargo test -p notepadex --bin notepadex -- --ignored lost_drive::a_real_drive
```

## The test robot

`cargo test` also lets a robot use the program at random, kill it and look for lost text, for some seconds. [ROBOT.md](ROBOT.md) says how to let it run for hours and how to repeat what it finds.

## The real app

The tests above run parts of the program, or the program without a window. [`installer/test/real_app.py`](../installer/test/real_app.py) takes the finished packages, as a user gets them:

1. It installs the release before, opens a file in it, and writes text that it does not save.
2. It lets that version update itself to the new package, and starts the new one.
3. It opens, searches, changes and saves in the new version, kills it, and starts it again.

After each step every document must be there, unsaved text included, and saved files must be whole. It drives the program through its [MCP server](MCP.md), so it does not test the keyboard or the mouse. It also doesn't test that the updater finds and downloads a release and checks its signature: it gives the updater a package that is already downloaded.

- **Windows:** in the installer job of [ci.yml](../.github/workflows/ci.yml), with the `.msi`, when `develop` goes into `main`. A failure stops the release.
- **macOS:** in [macos.yml](../.github/workflows/macos.yml), after a release is out. A failure keeps back only the macOS packages.
- **Published releases:** [real-app.yml](../.github/workflows/real-app.yml), started by hand, tries an update between two of them on Windows or macOS in a few minutes. With the number of a run of **Test and build the app** ([ci.yml](../.github/workflows/ci.yml)) it takes the Windows installer that was built there. Its option for plugins does something else instead: it installs ComparePlus and HexEditor, and maximizes, restores, moves and resizes the window while those plugins are slow, changes text while they are stopped, and makes the connection to them fail. It does the same with the release before first.

A picture of the program is in the run's artifacts `installer-test-...` and `real-app-macos`. After a failure, so are one of the screen, the logs and the settings folder.

To run it yourself, on a computer or virtual machine without NotepadEX (on Windows as administrator):

```sh
python installer/test/real_app.py --old NotepadEX-0.6.8-linux-x64.tar.gz --new NotepadEX-0.6.9-linux-x64.tar.gz --version 0.6.9
```
