# Test Explorer

**Run > Tests > Test Explorer** lists the tests of the open project and runs them with the project's own tool. Nothing has to be set up.

| Tool | Found by | Coverage needs | Debugging needs |
| --- | --- | --- | --- |
| `cargo test` | `Cargo.toml` | `cargo install cargo-llvm-cov` | nothing: CodeLLDB is downloaded on first use |
| pytest | `test_*.py` and `*_test.py` | `pip install coverage` | `pip install debugpy` |
| Jest | `jest` in `package.json` | nothing | nothing: Microsoft's js-debug is downloaded on first use |
| Vitest | `vitest` in `package.json` | `npm install -D @vitest/coverage-v8` | the same |
| `go test` | `go.mod` | nothing | `go install github.com/go-delve/delve/cmd/dlv@latest` |

When something is missing, the panel says so and has a button that runs the command in the terminal. For Python, the `.venv` of the project is used when there is one.

- **Running:** Run All, Failed (only the ones that failed), or ▶ on a test, a group or a file. The ▶ beside a test in the editor does the same and turns into its result: ✓, ✖ or – for skipped.
- **Results:** select a test for its message, output and a link to the line that failed. That line also shows the message in the editor.
- **Debugging:** the bug button, or Debug Test in the context menu, starts the test in the debugger with your breakpoints.
- **Coverage:** the Coverage button runs the tests and draws a strip in the editor margin: green lines ran, red ones did not, yellow ones left a branch out. The Coverage tab lists the files. The strip follows your edits, and Run > Tests > Show Coverage in Margin hides it.

Tests made while running, such as the parameter sets of pytest, `test.each` and Go subtests, appear under their test after the first run. So do Rust's doc tests, which cannot be debugged and are not measured.

## Remote folders, containers and WSL

In a folder opened with **File > Open Remote Folder (SSH)**, in a dev container, and in a folder of a WSL distro, the tests are found, run, measured and debugged there, with the tools installed there: `cargo`, `go`, `node`, and the Python of the project's `.venv` or the server's own. Stop ends them there too. CodeLLDB and js-debug are downloaded on your computer, for the server's system, and copied once to its `~/.cache/notepadex`; debugpy and Delve have to be installed on the server.

The web app has no Test Explorer, because it cannot start programs.
