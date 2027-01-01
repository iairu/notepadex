# Working on NotepadEX

[CONTRIBUTING.md](CONTRIBUTING.md) has the branches and checks, [docs/BUILDING.md](docs/BUILDING.md) how to build.

## Tests: find everything that fails, repair it at once

- Run tests with `python3 tools/test.py` and not with `cargo test`. It takes the same packages (`-p nex-core`) and names (`-- undo`), goes on when a test fails, a crate does not compile or a program crashes, and ends with one list of what failed.
- Read the whole list, repair all of it, and only then run `python3 tools/test.py --failed`, which runs only those tests. Do not run the tests after each repair, and do not repeat a run when no file has changed.
- Before a pull request, test the packages you changed and those that use them.
- The same goes for the workflow "Test and build the app" on GitHub. Let a run that has a failure finish, because its other jobs and steps go on. Collect what failed in all of them (the page of the run lists the tests), repair all of it, also what another pull request caused, and only then start the next run.
- A new step in a workflow must not hide the others: give it `if: ${{ !cancelled() }}`, or the outcome of only the step it needs.
- What draws or moves in the editor must not hold up the caret. After a change to the caret, to typing, to how frames are drawn, to Power Mode Effects or to the Pixel Cats, run `python3 tools/test.py -p notepadex --bin notepadex -- caret_timing`: it types with both switched on. A new effect or plugin of that kind is added to `WITH` there.
- Never write something that looks like a real secret into the repository, also not a made-up one in a test: scanners and trust indexes (M8ven) report it as a leak. Where a test needs one, it has the letters FAKE SECRET in it (`FAKESECRET` or `FAKE_SECRET` where a space does not fit) and is put together while the test runs, `format!("ghp_FAKESECRET{}", "a1B2c3D4e5F6G".repeat(2))`, as the tests in `crates/nex-core/src/leaks.rs` do.
- An environment variable of our own begins with `NOTEPADEX_`, and is never a secret, nor a program to start or anything else that is a risk when another program sets it. Those are settings, and secrets are kept with `crate::passwords`, as the tokens in `crates/notepadex/src/integrations.rs`.
- In a test of many things, note what is wrong and go on, as `Problems` in `crates/notepadex/src/uitest` does, instead of ending at the first.

## Texts of the interface

- Every text is written in English and looked up in `resources/notepadex/lang` while it is drawn. A short text made with `format!` is written `crate::said!`, one that is painted by hand or only for screen readers goes through `crate::native_lang::ui` ([docs/TRANSLATIONS.md](docs/TRANSLATIONS.md)).
- With a new or changed text, add its translation in all 22 languages: `python3 tools/interface_texts.py` lists what is missing, `--todo` and `--add` take it from there.

## Packages of others

- After a change to `Cargo.lock`, run `cargo vet` and commit what it changes in `supply-chain` ([docs/PACKAGES.md](docs/PACKAGES.md)). Otherwise the next release stops. Never certify a package you did not read: list it with `cargo vet add-exemption <package> <version>` and name it in the pull request.
- A release stops at a package with a known vulnerability, and one can become known without a change of ours. Before you ask whether to publish, run the workflow "Package scan" on `develop`, and repair what it finds first.
- What is compiled must come out the same each time: no time, random number or order of a `HashMap` in what a build script writes.
- The window's thread does not wait for a disk, a network or a program: an interface test that says "waits" found a new place. Move it to another thread (docs/BUILDING.md, "Waits of the window's thread") and do not add it to `uitest/waits.txt`.
