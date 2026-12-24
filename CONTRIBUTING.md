# Contributing to NotepadEX

[README](README.md) · [Build from source](docs/BUILDING.md) · [Releasing](docs/RELEASING.md) · [Roadmap](docs/ROADMAP.md)

Bugs and ideas go to the [issue tracker](https://github.com/iairu/notepadex/issues/new/choose). [SUPPORT.md](.github/SUPPORT.md) says which form to use.

Open pull requests against the `develop` branch; they are squash-merged there. `develop` is merged into `main` through a pull request once it has gathered 10 or more commits and its CI passes.

CI does not run on every commit or feature pull request. It runs on pull requests from `develop` into `main` and on pushes to `main`: formatting, Clippy with warnings as errors, the tests, the web app build and the Windows release with its installer tests and app artifacts. To get an app build of `develop` in between, start the NotepadEX workflow by hand from the Actions tab.

## Before you send a change

Run the same checks as the build server. [docs/BUILDING.md](docs/BUILDING.md) has what you need to install.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --all-targets
```
