# Releasing NotepadEX

[README](../README.md) · [Contributing](../CONTRIBUTING.md) · [Build from source](BUILDING.md)

Every push to `main` is released automatically by the [release workflow](../.github/workflows/release.yml), once CI has passed on that commit. It builds the Windows .zip and .msi, the macOS .dmg and .zip, the Linux .tar.gz, .AppImage and .deb and the web app, tags the commit and publishes a GitHub release with notes generated from the merged pull requests. Nothing is released when CI fails.

The version is the newest release's with the patch number raised by one (0.2.6, then 0.2.7, and so on). For a new minor or major version, set it in `Cargo.toml` (for example `0.3.0`) and merge that through `develop` to `main`; the next release uses it.

Each release also scans the packages NotepadEX uses for known vulnerabilities, with the [package scan workflow](../.github/workflows/package-scan.yml). It takes about a minute. When it finds one, the run is marked as failed, but the release still goes out. Update the package for the next release, or if NotepadEX does not use the part concerned, add the advisory with the reason to [`.cargo/audit.toml`](../.cargo/audit.toml). To scan at any other time, start the workflow by hand or run `.github/scripts/scan-packages.sh rust`.

The website follows on its own: [`website/build.mjs`](../website/build.mjs) reads the published releases from GitHub, makes a download page for any release that has no hand-written one in `website/content/downloads/`, and points every download button and the `notepadex.com/downloads/latest/...` links at the newest release. After publishing, the release workflow runs the [website workflow](../.github/workflows/website.yml), which moves the `production` branch to the newest `main`; Vercel deploys that branch to notepadex.com. A push to `main` alone only makes a Preview. To publish a change to the website without a release, start the website workflow by hand.

When started by hand (it does not run on releases), the [winget workflow](../.github/workflows/winget.yml) submits a release's .msi to [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) as `iairu.notepadex` (it needs the `WINGET_TOKEN` secret); see [packaging/winget/README.md](../packaging/winget/README.md).

A release can also be made by hand by pushing a tag that matches `Cargo.toml`: `git tag v0.3.0 && git push origin v0.3.0`. A tag with a hyphen, such as `v0.3.0-beta.1`, is published as a pre-release.
