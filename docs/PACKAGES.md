# The packages of others

[README](../README.md) · [Contributing](../CONTRIBUTING.md) · [Releasing](RELEASING.md)

NotepadEX uses about 1,400 Rust packages. Each of them can do on a user's computer what NotepadEX can, and its build script can do on the build server what it likes. [cargo-vet](https://mozilla.github.io/cargo-vet/) keeps a list of which ones somebody looked at, in the folder [`supply-chain`](../supply-chain):

- **`audits.toml`**: what we reviewed ourselves.
- **`imports.lock`**: reviews by Mozilla, Google, the Bytecode Alliance, Embark Studios, ISRG and Zcash, which we take over.
- **`config.toml`**: whose reviews those are, and under `exemptions` every version that nobody reviewed. That is most of them: the ones that were there when the list began. An exemption says that we use the package without a review, and not that it is safe.

The check is that every version of every package is in one of the three. It is the job **Reviewed packages** of [ci.yml](../.github/workflows/ci.yml), and nothing is released when it fails. So a new package, or a new version of one, never gets in unseen.

## When you add or update a package

Install the tool once with `cargo install cargo-vet --locked`. Then, after the change to `Cargo.lock`:

```sh
cargo vet
```

It downloads the newest reviews of the others. If it succeeds, commit what changed in `supply-chain`. If not, it names each package and the command to look at it:

- `cargo vet diff <package> <old version> <new version>` shows what an update changed, and `cargo vet inspect <package> <version>` shows a new package.
- Look for what does not belong there: a build script that downloads or starts something, code that is made to be hard to read, files that are not text, access to files or the network in a package that needs neither, and a name that is almost that of a well-known package.
- If you read it all, record that with `cargo vet certify`. Who reviewed it goes into the file, so do not write somebody else's name there. An AI that reviewed it says so in the notes.
- If you did not, `cargo vet add-exemption <package> <version>` lets it in without a review. Say in the pull request which packages those are and why NotepadEX needs them.

`cargo vet regenerate exemptions` does the last for everything at once. Use it only for a large update of versions, after a look at the list that it makes.

The npm packages of the web app are not in these lists: cargo-vet does not know them. Their versions and checksums are fixed in the `package-lock.json` files, and the [package scan](../.github/workflows/package-scan.yml) looks them up in the list of known vulnerabilities, as it does with the Rust ones.
