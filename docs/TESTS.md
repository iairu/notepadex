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

## Restricted Mode

In a folder you do not trust, tests, tasks, the programs you debug, terminals and notebooks run in a fence that the operating system keeps. They open the project, the repository around it, the system, and the tools and caches in the home folder (the list is in `crates/nex-fence/src/places.rs`). The rest of the home folder, other users' folders and other drives are closed, and variables that look like keys (`GITHUB_TOKEN`, `AWS_SECRET_ACCESS_KEY`) are taken out. **Run > Restricted Mode** turns this on for every folder or a single one, where it covers formatters too, and opens more folders and sites to a project. The choices are in `restricted.json` in this computer's settings folder and are not synced.

It is the fence of [agents and language servers](AGENT.md#what-programs-may-open), made narrower:

- What the project's own files name is not opened: the folder, the program and the variables of a task, or another repository in a `.git` file.
- Programs in the caches that run later, such as `~/.dotnet/tools`, are only read.
- **Linux:** the sockets of the desktop's services, X11, Docker, ssh-agent and tmux are hidden, because each of them can start a program outside the fence. Wayland stays. This needs user namespaces, which Ubuntu 24.04 and later do not allow. The files are closed there too, but a program that means harm can get around that, and the window says so.
- **macOS:** launchd, `open`, Docker, ssh-agent and tmux are closed.
- **Windows:** it uses the Windows user of File > Program Access. A task in the terminal gets a console of that user.

### Sites

The code connects to no site unless you allow it. When it tries, a notice names the site: **Allow** lets it through from then on, also for what runs already. The list of a project is in Run > Restricted Mode, where "Any site" lifts the limit, and File > Program Connections shows every attempt.

- The way out is a proxy that NotepadEX runs, and the usual variables (`HTTPS_PROXY`) point to it. A program that does not know them, such as Java, reaches no site, also not an allowed one. The sites are not decrypted.
- This computer stays reachable, so that servers, debuggers and notebooks work. A database or another proxy that runs here can be used by the code.
- **Linux:** needs Linux 5.13 or later. UDP is closed. Before Linux 6.7 a program that means harm can get around the limit, and the window says so. A server that detaches itself, such as the Gradle daemon, may be refused connections.
- If sites cannot be limited on a computer, code of folders you do not trust still runs with its files limited. A project you chose yourself does not run until you pick "Any site".

### Terminals and notebooks

**Restricted** in the caption of the terminal shows that it is limited. Your own startup files and history are not used there, and `sudo` and SSH keys do not work. A terminal that is open stays as it was, also when it [keeps running](https://notepadex.com/docs/code/terminal/#programs-that-keep-running) while NotepadEX starts again: open a new one after you trust the folder. "For terminals and notebooks too" in Run > Restricted Mode turns this off. On Windows a limited notebook cannot be interrupted, only restarted, and shells that Windows Terminal opens are not limited.

A terminal you share with others has narrower limits of its own, whatever is chosen here: see [Limits of a shared terminal](COLLABORATION.md#limits-of-a-shared-terminal).

### On servers, in WSL and in dev containers

The same limits hold where the code runs elsewhere. NotepadEX copies a small Linux program (under 1 MB) to `~/.local/share/notepadex/fence` there, which starts the code inside the fence and answers for its sites. The home folder that is closed is the one there. Run > Restricted Mode is about the server's project then, and says what the server can do. **Allow** opens a site to what runs there already.

- It needs Linux on an x64 or ARM64 processor, 5.13 or later. On other servers, such as a Mac, code of folders you do not trust runs without limits and says so, and a project you chose yourself does not run.
- Current WSL 2 systems can do all of it. The programs of Windows on the `PATH` do not start there.
- Docker and Podman do not let NotepadEX close every way around the limit on sites, and the window says so. A dev container only starts in a folder you trust, so its code is limited only if you choose that for the folder or for every folder.
- A terminal or notebook of the home folder itself is not limited, as on your computer.
- Tasks in a folder of a WSL distro run on Windows, with the limits there. A PowerShell or Command Prompt opened in such a folder is not limited.
- Language servers and agents on servers have limits of their own: see [On servers](AGENT.md#on-servers).

### What it does not cover

The code can change the project, its `.git` folder included, and the caches that projects share, such as `~/.cargo/registry`. What it leaves there can run later outside the fence.

## Remote folders, containers and WSL

In a folder opened with **File > Open Remote Folder (SSH)**, in a dev container, and in a folder of a WSL distro, the tests are found, run, measured and debugged there, with the tools installed there: `cargo`, `go`, `node`, and the Python of the project's `.venv` or the server's own. Stop ends them there too. CodeLLDB, js-debug, netcoredbg and the adapter for PHP are downloaded on your computer, for the server's system, and copied once to its `~/.cache/notepadex`; debugpy, Delve, Xdebug and Ruby's debug gem have to be installed on the server.

The web app has no Test Explorer, because it cannot start programs.
