# Profiler

**Run > Profiler > Profile Program at Caret** runs the program in the active file and records where its time goes. When it ends, each slow line in the editor shows how much of the time it took, and the Profiler panel shows a flame graph. Nothing has to be changed in the code.

| Language | Recorded by | Needs |
| --- | --- | --- |
| Python 3 | itself, every 2 ms or so | nothing |
| JavaScript and TypeScript (Node.js) | itself (V8), every 1 ms | nothing |
| Ruby | itself, every 10 ms (every 100 ms before Ruby 3.4) | nothing |
| Java and other languages of the JVM | itself (Flight Recorder), every 10 ms | a JDK 11 or newer |
| Tests of Go | `go test -cpuprofile` | nothing |
| Rust, C, C++, Go and other compiled programs | Linux: `perf`. Windows: NotepadEX itself. macOS: `sample` | Linux: `perf`, and the permission to use it |

When something is missing on Linux, the panel says so and has a button that runs the command in the terminal.

## What to record

- **Profile Program at Caret** runs what the ▶ at the caret would, or the file.
- **Profile Task…** records any task of the list, those of `tasks.json` included. The tasks it depends on run first and are not recorded.
- **Profile Last Program Again** is for after a change. The last ten recordings stay in the panel, to compare.
- **Run > Tests > Profile Test at Caret**, or Profile Test in the context menu of the Test Explorer, records tests.
- **Open Profile…** reads what another tool wrote: a `.cpuprofile` of Node.js or Chrome, a `pprof` file, the text of `perf script`, or folded stacks.

**Stop** ends a program that runs on, such as a server, as Ctrl+C does, and shows what was recorded until then. A second click ends it at once; then Python and Ruby may have written nothing.

## Read the result

- **In the editor:** `38% · 1.2 s` is the share of the time spent on the line, with the libraries it called. `100% · 3.1 s in calls` is a line that mostly waited for other functions of the project. The deeper the tint, the slower the line itself. The marks follow your edits, a line that you change loses its mark, and **Show Slow Lines in Editor** hides them.
- **Flame Graph:** each bar is a function, below the one that called it, and as wide as its time. Orange bars are your code, the deeper the more time in the function itself; grey ones are libraries. Click a bar to give it all the room, double-click it to go to the source, and search to frame what matches. **My code** leaves out what a runtime or a test runner does before your code is reached.
- **Slow Lines** and **Slow Functions** list the same times. Click the head of a column to sort by it, and a row to go there.

The times are estimates from many looks at the program, so what ran for a few milliseconds only may be missing. For Python and Ruby they include waiting, for a disk, a network or `sleep`; for all others only computing counts. The panel says which it is.

Rust, C and C++ are much slower without optimisation, and other lines may be the slow ones: record `cargo run --release` for what your users get. NotepadEX has Cargo keep the line numbers in release builds. For your own C and C++ builds, add `-g`.

## Limits

- Programs of .NET and PHP cannot be recorded.
- Programs and tests on servers, in containers and in WSL cannot be recorded yet.
- Python lets the profiler look only at certain points, so the time of a loop can be shown on one of its lines instead of each. The times of functions are right.
- What runs in **Restricted Mode**, as the code of folders you have not trusted does, cannot be recorded. If you trust the project, allow it in Run > Restricted Mode.
- For JavaScript, a line has only its own time, because V8 does not tell on which line a call was made.
- Gradle runs without its daemon while it is recorded, which takes longer to start.
- The web app has no profiler, because it cannot start programs.
