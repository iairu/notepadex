# Contributing to NotepadEX

[README](README.md) · [Build from source](docs/BUILDING.md) · [Releasing](docs/RELEASING.md) · [Roadmap](docs/ROADMAP.md)

Bugs and ideas go to the [issue tracker](https://github.com/iairu/notepadex/issues/new/choose). [SUPPORT.md](.github/SUPPORT.md) says which form to use.

Open pull requests against the `develop` branch; they are squash-merged there. `develop` is merged into `main` through a pull request once it has gathered 10 or more commits and its CI passes.

CI does not run on every commit or feature pull request. It runs on pull requests from `develop` into `main` when they are marked ready for review, and on pushes to `main` whose files no pull request has checked yet: formatting, Clippy (what points to a bug fails, unused code and style only warn), the tests, the fence around programs on Windows and Linux (on macOS it is checked when the macOS packages of a release are built), the web app build and the Windows release with its installer tests and app artifacts. To get an app build of `develop` in between, start the NotepadEX workflow by hand from the Actions tab.

The pull request from `develop` into `main` is opened as a draft and stays one while commits are still coming, so they start no checks and it cannot be merged. After the last commit, press **Ready for review**: the checks run once, on that commit. If another commit follows, convert the pull request back to a draft and mark it ready again. Merge it only when the checks have passed on its newest commit.

## Before you send a change

Run the same checks as the build server. [docs/BUILDING.md](docs/BUILDING.md) has what you need to install.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D clippy::suspicious -D unused_must_use -D unconditional_recursion
cargo test --workspace --all-targets
```
