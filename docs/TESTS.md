# Test Explorer

**Run > Tests > Test Explorer** lists the tests of the open project and runs them with the project's own tool. Nothing has to be set up.

| Tool | Found by | Coverage needs | Debugging needs |
| --- | --- | --- | --- |
| `cargo test` | `Cargo.toml` | `cargo install cargo-llvm-cov` | nothing: CodeLLDB is downloaded on first use |
| pytest | `test_*.py` and `*_test.py` | `pip install coverage` | `pip install debugpy` |
| Jest | `jest` in `package.json` | nothing | nothing: Microsoft's js-debug is downloaded on first use |
| Vitest | `vitest` in `package.json` | `npm install -D @vitest/coverage-v8` | the same |
| `go test` | `go.mod` | nothing | `go install github.com/go-delve/delve/cmd/dlv@latest` |
| Maven | `pom.xml` | nothing: JaCoCo is run by Maven | not available |
| Gradle | `build.gradle` or `build.gradle.kts` | nothing: JaCoCo is run by Gradle | not available |
| `dotnet test` (xUnit, NUnit, MSTest) | a test project's `.csproj` | `dotnet add package coverlet.collector`, which new test projects have | nothing: netcoredbg is downloaded on first use. On macOS, build it and put it on the `PATH` |
| GoogleTest, Catch2 and doctest | `CMakeLists.txt` | `pip install gcovr`, and GCC or Clang | nothing: CodeLLDB is downloaded on first use |
| PHPUnit and Pest | `composer.json` or `phpunit.xml` | the PHP extension PCOV or Xdebug | Xdebug: its debug adapter is downloaded on first use, after you agree, and needs Node.js |
| RSpec and Minitest | `*_spec.rb`, `*_test.rb` and `test_*.rb` | nothing | `gem install debug` |

When something is missing, the panel says so and has a button that runs the command in the terminal. For Python, the `.venv` of the project is used when there is one.

Java, C# and C++ are compiled first; the Log tab shows what the compiler says. A C++ project is built in the folder of its last build, or in `build`, and for coverage in `notepadex-coverage` inside it. When that build has no debug information, debugging makes one in `notepadex-debug`. Tests that only CTest knows are listed under CTest after the first run.

- **Running:** Run All, Failed (only the ones that failed), or ▶ on a test, a group or a file. The ▶ beside a test in the editor does the same and turns into its result: ✓, ✖ or – for skipped.
- **Results:** select a test for its message, output and a link to the line that failed. That line also shows the message in the editor.
- **Debugging:** the bug button, or Debug Test in the context menu, starts the test in the debugger with your breakpoints. CodeLLDB crashes on some classes of GoogleTest; when LLVM's `lldb-dap` is on the `PATH`, that is used instead.
- **Coverage:** the Coverage button runs the tests and draws a strip in the editor margin: green lines ran, red ones did not, yellow ones left a branch out. The Coverage tab lists the files. The strip follows your edits, and Run > Tests > Show Coverage in Margin hides it.
- **Profiling:** Profile Test in the context menu, or Run > Tests > Profile Test at Caret, records where the test spends its time. See [Profiler](PROFILER.md).

Tests made while running, such as parameter sets, `test.each`, data sets and Go subtests, appear under their test after the first run. So do Rust's doc tests, which cannot be debugged and are not measured.

## Tests on every save

Turn on **Run > Tests > Run Affected Tests on Save**, or the On Save button of the Test Explorer. Each time you save a file, the tests in it run, and so do the tests in files that use it, directly or by way of other files. The results appear in the margin and in the panel. A message appears only when tests begin to fail or pass again.

What uses a file is read from the code: imports in Rust, Python, Go, JavaScript and TypeScript, `#include` in C++, and the names of classes in Java, C#, PHP and Ruby. A test that reaches a file in another way, such as by reading it or by its name in a string, is not found: use Run All for those. Saving again while the tests run starts them again with the new code. Tests you started yourself are finished first.

## Remote folders, containers and WSL

In a folder opened with **File > Open Remote Folder (SSH)**, in a dev container, and in a folder of a WSL distro, the tests are found, run, measured and debugged there, with the tools installed there: `cargo`, `go`, `node`, and the Python of the project's `.venv` or the server's own. Stop ends them there too. CodeLLDB, js-debug, netcoredbg and the adapter for PHP are downloaded on your computer, for the server's system, and copied once to its `~/.cache/notepadex`; debugpy, Delve, Xdebug and Ruby's debug gem have to be installed on the server.

The web app has no Test Explorer, because it cannot start programs.
