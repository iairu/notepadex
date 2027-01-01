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

## The grammars

The code of the tree-sitter grammars is generated C, and it reads every file you open. So that a file made to take over such code gets nowhere, the desktop program runs it as WebAssembly, in a memory of its own, as it does with the grammars of extensions. To compile it you need clang 17 or later with the target `wasm32`. The linker comes with Rust.

- **Windows:** install [LLVM](https://github.com/llvm/llvm-project/releases), for example with `winget install LLVM.LLVM`.
- **macOS:** `brew install llvm`. Apple's own clang does not know `wasm32`.
- **Linux:** the package `clang` of your distribution. `.github/scripts/grammar-tools.sh` gets a newer one on Ubuntu and Debian.

Without it the build says so in a warning, and the grammars run in the program's own memory. Everything works then, but without this protection. `NOTEPADEX_GRAMMARS=wasm` makes that an error, as for the releases, and `NOTEPADEX_GRAMMARS=native` builds the grammars into the program on purpose, for example to compare the two.

All grammars together take 109 MB. They are packed to 9 MB, and the program unpacks and compiles one when it first needs it, in the background: 20 to 200 ms for most, a second for Fortran. Built into the program, only their tables are packed: the build script of `crates/nex-syntax` takes them out of the C code.

To add a grammar, name it in [`grammars.rs`](../crates/nex-syntax/src/grammars.rs) and in [`tests/packed.rs`](../crates/nex-syntax/tests/packed.rs), which compares its tables with those of its crate. If the grammar is not in the `src` folder of its crate, name its folder in [`build.rs`](../crates/nex-syntax/build.rs).

What it costs, measured with files of 31 and 500 KB on Linux: a key takes 0 to 0.4 ms longer to parse, and a whole file 1.4 to 1.9 times as long (500 KB of Rust 106 ms instead of 74 ms). A process of its own (`nex-cell`) was the other way. There the tree would be in that process too, and folding, the outline, structural search and the colours all walk through it many times for each frame.

The web app has the grammars unpacked, because it is compressed as a whole when it is downloaded. The browser shuts it in.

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

## Waits of the window's thread

A disk or a network that does not answer must not freeze the window. On Linux every interface test (`crates/notepadex/src/uitest`) therefore notes where the window's thread used a disk or a network or waited for a program, and fails when that place is not in [`waits.txt`](../crates/notepadex/src/uitest/waits.txt). The list is what is left from before; it is to get shorter, not longer. What to use instead:

- `drives::ask` and `drives::Look` to look at files and folders,
- `opening::aside` to read or write a document,
- `later::write` and `app::store_config` for small settings files, which are written in order on a thread of their own.

To see all places, the longest waits first:

```sh
NEX_WAITS=/tmp/waits cargo test -p notepadex uitest::
python tools/waits.py /tmp/waits
```

`python tools/waits.py --write /tmp/waits` makes the list anew, to take away the places that are gone.

## Damaged files

The tests also give damaged files to everything that reads files: documents, tables, diagrams, pictures, PDF, notes and settings. A reader may refuse such a file, but it may not crash, run out of memory or hang. With `cargo test` each reader gets 150 files. To run them for longer:

```sh
NEX_DAMAGED_SECONDS=30 cargo test --release -p nex-damaged
NEX_DAMAGED_SECONDS=30 cargo test --release -p notepadex damaged::
```

`NEX_DAMAGED_SECONDS` is the time for each reader. `NEX_DAMAGED_SEED=2` damages the files in other ways, and `NEX_DAMAGED_ONLY=pdf` tests only the readers with that in their name. Files that crash a reader are kept in the folder that the failure names. To repeat one, add `NEX_DAMAGED_FILE=<path>` to `NEX_DAMAGED_ONLY`.

The [Damaged files workflow](../.github/workflows/damaged-files.yml) does the same on GitHub [every night](#every-night). A new reader of files belongs in [`crates/nex-damaged/tests/readers.rs`](../crates/nex-damaged/tests/readers.rs), or in [`crates/notepadex/src/damaged.rs`](../crates/notepadex/src/damaged.rs) when it is part of the program itself.

### With a fuzzer

The damage above is random. A fuzzer (LLVM's libFuzzer) also sees which code a file makes a reader run, and goes on from the files that got somewhere new. It takes the same readers, so a new one needs nothing more:

```sh
python3 tools/fuzz.py                       # every reader, a minute each
python3 tools/fuzz.py --library             # only those of the library crates, which compile much faster
python3 tools/fuzz.py --seconds 600 pdf     # ten minutes for the readers with pdf in their name
```

It needs Linux or macOS and a C++ compiler, but no other Rust. `target/fuzz/corpus` has the files that got somewhere new, for the next run to go on with, and `target/fuzz/found` those that crash a reader. To repeat one:

```sh
python3 tools/fuzz.py png --file target/fuzz/found/png-fuzz-1
```

This build also panics where a number overflows, which a release does not.

The [Fuzzing workflow](../.github/workflows/fuzz.yml) does this on GitHub every night, and goes on with the files of the night before.

## Unsafe code

What `unsafe` code does wrong often does no harm in a test: memory that was just freed mostly still has what was in it. These run the tests so that it shows, on Linux:

```sh
python3 tools/miri.py                                      # Miri: the crates without a window
python3 tools/miri.py -p nex-core -- undo                  # one crate, tests by their names
python3 tools/sanitize.py address -p notepadex -- npp::    # memory used after it was freed or beyond its end
python3 tools/sanitize.py thread -p nex-lsp                # data races
```

- **Miri** interprets a test and stops at any undefined behavior, also what no computer notices today. It is a few hundred times slower, and knows neither other programs nor C code. A test that asks for those, or whose time is over, is listed but is no failure.
- **The sanitizers** are built into the program and cost two to ten times the time, so they also run the interface tests. They see only what really happens in a run.

Both get the compiler they need, a nightly one, with rustup. The reports are in `target/miri-reports` and `target/sanitizer-reports`. New `unsafe` code belongs in a function that a test can call without a window. When it is in another crate than those in `CRATES` of [`tools/miri.py`](../tools/miri.py), add that.

## Drives that fail, and no memory

On Linux the tests also save files, store sessions and write settings on a drive that fails: broken, pulled out, full, read-only, or with no memory left for it. It fails at the first step of the work, then at the second one and so on, for one step, for three or until the end ([`lost_drive.rs`](../crates/notepadex/src/uitest/lost_drive.rs)). A file must have its old content or the new one each time, and what counts as saved must be there.

[`no_memory.rs`](../crates/notepadex/src/uitest/no_memory.rs) takes the memory away from NotepadEX until it ends, and looks at its files and its next start. `NEX_NO_MEMORY_RUNS=50` does that 50 times.

One more test needs root, so it runs only by hand. It makes an ext4 drive in a file, lets a program save on it as fast as it can, and cuts the drive off with what was not on it yet. Then it mounts the drive again and compares:

```sh
sudo -E env "PATH=$PATH" NEX_REAL_DRIVE_CUTS=200 cargo test -p notepadex --bin notepadex -- --ignored lost_drive::a_real_drive
```

## The test robot

`cargo test` also lets a robot use the program at random, kill it and look for lost text, for some seconds. [ROBOT.md](ROBOT.md) says how to let it run for hours and how to repeat what it finds.

## Every night

These run every night on `develop`, and can be started by hand under Actions:

| Workflow | What it does |
| --- | --- |
| [Damaged files](../.github/workflows/damaged-files.yml) | 30 seconds of damaged files for each reader |
| [Fuzzing](../.github/workflows/fuzz.yml) | 2 minutes of the fuzzer for each reader |
| [Test robot](../.github/workflows/robot.yml) | An hour of the robot |
| [Unsafe code](../.github/workflows/unsafe-code.yml) | [Miri and the sanitizers](#unsafe-code) |
| [Editing speed](../.github/workflows/speed.yml) | [The benchmark](../bench/README.md) with its limits, on Linux and Windows |
| [Package watch](../.github/workflows/package-watch.yml) | A look whether a package we use has become known as vulnerable, a minute every morning |

Each night has another seed. When one fails, it opens an issue "Nightly test failed: ..." with what was wrong, the seed and how to repeat it. While that is open, it gets a comment only for a failure that is not in it yet. Close it when the failures are repaired. Nothing waits for these workflows: neither a pull request nor a release.

## Screen readers

NVDA and Orca use the program too, and what they say is compared: [SCREEN-READER-TESTS.md](SCREEN-READER-TESTS.md).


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
