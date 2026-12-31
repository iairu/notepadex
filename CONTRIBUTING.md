# Contributing to NotepadEX

[README](README.md) · [Build from source](docs/BUILDING.md) · [Releasing](docs/RELEASING.md) · [Roadmap](docs/ROADMAP.md)

Bugs and ideas go to the [issue tracker](https://github.com/iairu/notepadex/issues/new/choose). [SUPPORT.md](.github/SUPPORT.md) says which form to use.

Open pull requests against the `develop` branch; they are squash-merged there. `develop` is merged into `main` through a pull request once it has gathered 10 or more commits and its CI passes.

CI does not run on every commit or feature pull request. It runs on pull requests from `develop` into `main` when they are marked ready for review, and on pushes to `main` whose files no pull request has checked yet: formatting, a review of every new package, Clippy (what points to a bug fails, unused code and style only warn), the tests, the fence around programs on Windows and Linux (on macOS it is checked when the macOS packages of a release are built), the web app build and the Windows release with its installer tests and app artifacts.

The pull request from `develop` into `main` is opened as a draft and stays one while commits are still coming, so they start no checks and it cannot be merged. After the last commit, press **Ready for review**: the checks run once, on that commit. If another commit follows, convert the pull request back to a draft and mark it ready again. Merge it only when the checks have passed on its newest commit.

## Before you send a change

Run the same checks as the build server. [docs/BUILDING.md](docs/BUILDING.md) has what you need to install.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --keep-going -- -D clippy::suspicious -D unused_must_use -D unconditional_recursion
python tools/test.py
```

The last one runs every test, whatever fails on the way, and ends with one list of what failed. Repair all of it, then run only those tests again with `python tools/test.py --failed`. The build server works the same way: a check that fails does not stop the others.

A new package in `Cargo.toml`, or a new version of one, has to be reviewed or listed as not reviewed: run `cargo vet` and see [docs/PACKAGES.md](docs/PACKAGES.md). Nothing is released without that.

The interface is translated: [docs/TRANSLATIONS.md](docs/TRANSLATIONS.md) says how to write a text so that it can be, and how to add the translations of new ones.

Leave passwords, keys and private files out of your commits. GitHub stops a push with a key it recognizes; if one gets through anyway, make the key invalid first, then tell us [privately](SECURITY.md). A vulnerability is also reported there, and not in a pull request.

## The license of your contribution

You keep the copyright of what you send, and there is no agreement to sign. By sending a change you agree that it gets the license of the files it belongs to: the [GNU GPL, version 3 or later](LICENSE), or the [MIT license](crates/nex-plugin/LICENSE) for the plugin SDK (`crates/nex-plugin` and `crates/nex-plugin-api`).

Send only what you may share under that license. If your change contains work of others, name the source and its license in the pull request, and add their notice to [docs/CREDITS.md](docs/CREDITS.md).

The [terms of service](https://www.notepadex.com/terms/) say the same in more words, the [privacy policy](https://www.notepadex.com/privacy/) says what becomes public when you contribute, and the [Code of Conduct](CODE_OF_CONDUCT.md) applies to everybody.
