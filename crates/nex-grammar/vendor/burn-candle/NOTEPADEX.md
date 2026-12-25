# burn-candle, left out

harper-core brings burn 0.19.1 for its small language model, which runs on
burn's own `ndarray` backend. Another backend, burn-candle, is optional and
never built, but Cargo still writes it into `Cargo.lock` with everything it
needs, an old `zip` with known vulnerabilities included.

This empty crate stands in for it, so that `Cargo.lock` lists only what is
used. It refuses to compile, so nothing can start to use it unnoticed.

When harper-core uses a burn whose burn-candle needs `zip` 9.0.5 or newer,
remove this folder and the line in `[patch.crates-io]`.
