# Benchmark

Measures startup, typing, moving the caret, scrolling, idle CPU, memory and
the size of the program, on five documents it makes itself.

```
cargo build --release -p notepadex
python3 bench/run.py --exe target/release/notepadex --runs 3 --save before.json
# change something, build again
python3 bench/run.py --exe target/release/notepadex --runs 3 --compare before.json
```

`--case NAME` runs one document only. Settings and plugins of your own are not
used or changed. On Linux without a display it needs `xvfb-run`. Compare
numbers from the same computer only, with nothing else running.
