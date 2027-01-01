# Releasing NotepadEX

[README](../README.md) · [Contributing](../CONTRIBUTING.md) · [Build from source](BUILDING.md)

Every push to `main` is released automatically by the [release workflow](../.github/workflows/release.yml), once CI has passed on that commit. It builds the Windows .zip and .msi, the Linux .tar.gz, .AppImage and .deb and the web app, tags the commit and publishes a GitHub release with notes generated from the merged pull requests. Nothing is released when CI fails. The Windows packages and the web app are not built a second time: they are the ones that CI built and tested in the pull request, from exactly the same files and with the same version. Only when there are none, or when SignPath signs the packages, the release builds them itself. The macOS .dmg and .zip come later, because GitHub has few Macs: once the release is out, it starts [macos.yml](../.github/workflows/macos.yml), which checks the fence around programs on macOS, builds the packages, [tries them](BUILDING.md#the-real-app) and adds them to the release. It runs only on `main` and builds the files of the release's tag. When it fails or gets no Mac, it opens an issue assigned to the owner of the repository: start it again by hand then, with `main` as the branch. The issue closes itself once the packages are there.

The version is the newest release's with the patch number raised by one (0.2.6, then 0.2.7, and so on). For a new minor or major version, set it in `Cargo.toml` (for example `0.3.0`) and merge that through `develop` to `main`; the next release uses it.

Each release also scans the packages NotepadEX uses for known vulnerabilities, with the [package scan workflow](../.github/workflows/package-scan.yml). It takes about a minute. When it finds one, the run is marked as failed and nothing is signed or published. The pull request from `develop` into `main` has the same scan, and the [package watch](../.github/workflows/package-watch.yml) runs it every morning on `develop` and opens an issue. Since a vulnerability can become known at any time, start the package scan on `develop` once more right before a release is approved. Update the package, or if NotepadEX does not use the part concerned (or has to go out before there is a fix), add the advisory with the reason to [`.cargo/audit.toml`](../.cargo/audit.toml). Then merge that through `develop` to `main`, which starts the release again. The npm packages have no such list: update them, or set a fixed version under `overrides` in `crates/nex-lsp/web/package.json`. When only the scan itself did not work, for example because a download failed, start the failed jobs of the run again. Before that, [ci.yml](../.github/workflows/ci.yml) checks that every package was reviewed or is listed as not reviewed: see [The packages of others](PACKAGES.md). To scan at any other time, start the workflow by hand or run `.github/scripts/scan-packages.sh rust`.

A release is also compared with the one before it, on Windows and Linux: both programs do the same work by turns on one computer ([`bench/run.py --against`](../bench/README.md)). It is stopped when a step takes clearly longer than before, by 30 % and by a few milliseconds, or all steps with a document together by 25 %, and still does when measured again. The page of the run (the job **Speed**) says which step it was. Make that faster and merge it through `develop` to `main`, which starts the release again. If the release may be slower, add its version with the reason to [`bench/slower-releases.txt`](../bench/slower-releases.txt) on `develop` and start the failed jobs of the run again. Do that too when only the comparison itself did not work.

The Windows and Linux builds are optimized with a profile of real use, which [`build-cache.yml`](../.github/workflows/build-cache.yml) makes every 30 days and keeps in the build cache ([`bench/train.py`](../bench/README.md)). When there is none, they are built without it. The profile is a file of the release, `NotepadEX-<version>-<system>.profile.xz`, because only with the same one can the release be [built again](#build-a-release-again).

The workflows name every action of others by its commit and not by a tag such as `v7`, because whoever takes over an action can move its tags. Do the same for a new action, with the version in a comment behind it (`uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1`). Dependabot proposes newer versions every week, once they are a week old.

The website follows on its own: [`website/build.mjs`](../website/build.mjs) reads the published releases from GitHub, makes a download page for any release that has no hand-written one in `website/content/downloads/`, and points every download button and the `notepadex.com/downloads/latest/...` links at the newest release that has its macOS packages. A newer one without them is not on the website yet: it keeps offering the release before. After it added the packages, the macOS workflow runs the [website workflow](../.github/workflows/website.yml), which moves the `production` branch to the newest `main`; Vercel deploys that branch to notepadex.com. A push to `main` alone only makes a Preview. To publish a change to the website without a release, start the website workflow by hand.

When started by hand (it does not run on releases), the [winget workflow](../.github/workflows/winget.yml) submits a release's .msi to [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs) as `iairu.notepadex` (it needs the `WINGET_TOKEN` secret); see [packaging/winget/README.md](../packaging/winget/README.md).

A release can also be made by hand by pushing a tag that matches `Cargo.toml`: `git tag v0.3.0 && git push origin v0.3.0`. A tag with a hyphen, such as `v0.3.0-beta.1`, is published as a pre-release.

## Signing updates

NotepadEX updates itself from GitHub releases. The packages and their checksums both come from there, so somebody who took over the GitHub account could publish a fake update with a matching checksum. A signature prevents that: installed copies only accept packages that are signed with a key that GitHub never sees.

The first public key is in `crates/notepadex/src/update/keys.txt`, and later ones are added by [signed steps](#replace-the-key). In a build where that file has no key, updates are not checked for a signature.

**Do not put the secret key or its password on GitHub**, not as an Actions secret either. Whoever controls the account can start a workflow that uses or copies every secret, and the signature would protect nothing. That is why a release is signed by hand.

### Make the key, once

This is done. The steps are here for a new key.

1. Install [minisign](https://jedisct1.github.io/minisign/), for example with `scoop install minisign`.
2. In PowerShell, in a clone of this repository, run `powershell -ExecutionPolicy Bypass -File tools\sign-release.ps1 -NewKey` and choose a password. It writes `notepadex-update.key` (secret) and `notepadex-update.pub` to your user folder. For a second key, give another place with `-Key`.
3. Keep a copy of `notepadex-update.key` and the password somewhere else, such as a password manager. If both are lost, only the [recovery key](#the-recovery-key) helps.
4. Let installed copies trust it as in [Replace the key](#replace-the-key). `keys.txt` stays as it is.

The first version with the key is still installed the old way, because the older versions (0.6.8 and before) do not know about signatures. They keep updating as they always did. From that version on, every release has to be signed.

Sign the release before it too, with `-Tag` (for example `-Tag v0.6.8`). When an update does not start, NotepadEX offers to return to the previous version. With the Windows installer and the .deb it downloads that version again, and that also needs a signature.

### Sign each release

1. Wait until the release is on the [releases page](https://github.com/iairu/notepadex/releases).
2. Run `powershell -ExecutionPolicy Bypass -File tools\sign-release.ps1`, in an up-to-date clone. It needs `git` and [`gh`](https://cli.github.com/) (`scoop install gh`). It takes the newest release, checks that the checksums belong to the files and [what they were built from](#what-a-release-was-built-from), shows what it is about to sign and asks for the password.
3. It uploads the signatures.

Sign only a release you expected. The script proves that the files were made by this repository's workflows from the code of the tag. It cannot know whether that code is good: somebody who took over the GitHub account could have merged a change. So it lists what changed since the release before in how NotepadEX is built (the workflows, build scripts, packages of others, the installer and the signing itself), with a link to all changes. Look at a change there that you do not remember.

Until a release is signed, copies that check signatures do not install or announce it, and **? > Update NotepadEX** says that it is not signed yet. The macOS packages are added to a release later (`macos.yml`): run the script once they are there, or again if you ran it before. It signs only what is missing.

What is signed is each package's `.sha256` file, which names the package and its version, so an old package cannot be passed off as a new one. The signature is `<package>.sha256.minisig`. Anybody can check it: `minisign -Vm <package>.sha256 -P <public key>`.

### What a release was built from

After the packages are built, a job that compiles nothing has GitHub sign three statements about them ([`actions/attest`](../.github/actions/attest/action.yml)). They are public, and kept in a log that nobody can change afterwards.

| Statement | Says |
|---|---|
| Provenance | which workflow made the file, in which run and from which commit of the workflow |
| Build | the commit and the git tree of the code, and the versions of Rust and of the C compiler |
| Parts | every package of others in it, with version, license and checksum. It is also a file of the release, `NotepadEX-<version>-<system>.sbom.json` (CycloneDX) |

The second is there because GitHub's own statement names the commit that the workflow ran on. A release runs the workflow of `develop`, and the Windows packages come from the pull request into `main`, so that commit is not the one of the tag. The git tree is a checksum of all files of the code, and it is the same.

`sign-release.ps1` signs a file only when:

- `ci.yml`, `release.yml` or `macos.yml` of this repository made it, on GitHub's own machines,
- from exactly the files of the tag, which it reads with `git` and not from the release, and
- with the workflow that the tag has. A release can run a newer one of `develop`. Then the script shows the files that are not the same.

Anybody can check a package:

```sh
gh attestation verify NotepadEX-<version>-windows-x64.msi --repo iairu/notepadex
```

Releases up to 0.6.19 have no such statements. To sign one of those, add `-WithoutProof`.

### Build a release again

The statements come from GitHub. Only a build on another computer shows that GitHub's machines did what they say. With `-Rebuild`, `sign-release.ps1` builds the Linux packages again on yours before it signs, in [Docker](https://www.docker.com/products/docker-desktop/), from the code of the tag and with the same Rust. Then it compares every file in them ([`tools/rebuild-linux.sh`](../tools/rebuild-linux.sh)). It takes 20 minutes to an hour, and refuses to sign when a file differs.

Everything that is compiled has to come out the same each time for this. Up to 0.6.19 it did not: one package of others wrote its code in another order with every build, and another put new random numbers into the program. Such a mistake shows as a program of the same size in which some bytes differ. `CONST_RANDOM_SEED` in [`.cargo/config.toml`](../.cargo/config.toml) takes care of the random numbers.

The Windows packages cannot be compared like that on just any computer, because the program also depends on the version of Microsoft's compiler and on the folder it was compiled in. The workflow [Build a release again](../.github/workflows/rebuild.yml), started by hand, does it on another of GitHub's machines, for Linux too. It compares the programs in the .zip and in the installer. The installer itself is never the same, because each has a [certificate of its own](../installer/build.sh) in it. The macOS packages are not compared.

A difference does not have to be an attack. First look whether the compilers are the same: the script says when they are not, and Ubuntu and GitHub update theirs now and then.

### Small updates

NotepadEX downloads only what changed when it can. [`small-updates.sh`](../.github/scripts/small-updates.sh) makes a patch from each of the five releases before to the new one, for Windows, Linux (.tar.gz and .deb) and macOS, and [small-updates.yml](../.github/workflows/small-updates.yml) installs one on Windows before the release is published. From the patch and the installed program, NotepadEX makes the new package on the user's computer and installs it as usual ([`crates/nex-patch`](../crates/nex-patch/src/lib.rs)).

The release gets one list of patches for each system, such as `NotepadEX-0.7.0-windows-x64.patches.json`, with the SHA-256 of every patch and of the packages they make. `sign-release.ps1` signs its `.sha256` like the others, so there is nothing more to do. NotepadEX uses a patch only when that signature is good, and checks the package it made against the signed SHA-256 too.

The whole package is downloaded instead when the installed version is older than those five, when its program was changed, when the list is not signed, or when anything goes wrong. The .AppImage always is, and so is the version to return to when an update does not start. A release whose patches could not be made or did not work goes out without them.

The package made on the computer is not compressed, because the program changes all of a compressed one. For the Windows installer that means that Windows keeps about 250 MB instead of 80 MB of it in `C:\Windows\Installer`, until the next update.

To try a change to this with a release that is out, start small-updates.yml by hand. It publishes nothing.

### Updates go out in stages

The auto-updater does not take a new release on every computer at once, so that a fault is noticed before everybody has it:

| After the package was signed | Computers that take it |
|---|---|
| at once | 10% |
| 24 hours | 50% |
| 48 hours | all |

Each computer draws its place itself, a new one for every release, from a random number that is never sent ([`stages.rs`](../crates/notepadex/src/update/stages.rs)). Until its turn comes, a computer takes the newest release before that one whose turn has come, so releases that follow each other quickly do not hold anybody back. **? > Update NotepadEX** gives the newest release to everybody who asks. Versions from before this take every release at once, as they always did.

To change it for a release, start the [Update stages workflow](../.github/workflows/update-stages.yml) by hand:

- **Nobody else for now (paused)** when a release has a fault. Computers that have not taken it yet get the release before, and **? > Update NotepadEX** still offers it. One that has downloaded it already installs it when NotepadEX is quit. To stop that too, [withdraw the release](#withdraw-a-release).
- **Everybody at once** when a release repairs such a fault or closes a security hole. Pause the faulty release too: a computer that waits for the repaired one could still take it.
- **By turns, as usual** undoes either.

It adds a small file to the release, `updates-paused.txt` or `updates-everybody.txt`, or removes it. An open NotepadEX looks every six hours, so a change takes that long to arrive.

### Withdraw a release

When a release is bad, for example because it damages files:

`powershell -ExecutionPolicy Bypass -File tools\withdraw-release.ps1 -Version 0.7.0 -Reason "It can damage files."`

Installed copies then do not offer or install that version any more, also not from **? > Update NotepadEX**, and not when they have downloaded it already. They take the newest other release instead. A copy that runs the withdrawn version says so with your reason and takes the next release without waiting for its turn. An open NotepadEX looks every six hours, and once more just before it installs an update.

`-Version 0.7.0 -Undo` takes it back. The release itself stays on GitHub: change its notes or delete it there if nobody should download it by hand.

The list is signed with the update key, so nobody else can withdraw a release, and it ends 90 days after it was signed. Somebody who took over the GitHub account can hide a newer list only until then. `sign-release.ps1` renews it with every release. Without a release for 90 days, run `withdraw-release.ps1` without a version. When the list is over, copies that have seen one do not update by themselves, and **? > Update NotepadEX** says that it cannot tell whether the version was withdrawn.

The list, `withdrawn-versions.txt`, is in the pre-release [update-trust](https://github.com/iairu/notepadex/releases/tag/update-trust), which the scripts make the first time. Do not delete that release. Your computer keeps a copy of the list beside the key, and the scripts use it when GitHub has an older one. Versions from before this list know nothing of it.

### The recovery key

It is a second key for the day when the update key is lost or stolen. It signs nothing until then, and helps only copies that were built with its public half.

1. Plug in a USB stick and run `powershell -ExecutionPolicy Bypass -File tools\update-keys.ps1 -NewRecoveryKey -Key E:\notepadex-recovery.key` (with the letter of the stick). Choose a password that you use nowhere else.
2. Keep the stick in a safe place, not beside the update key, and the password in another. Make a second copy of both.
3. Add the public half that the script shows, a line that starts with `RW`, to `crates/notepadex/src/update/recovery.txt`, and release that. It is no secret.

**When the update key is lost or stolen:**

1. Make a new update key: `tools\sign-release.ps1 -NewKey -Key <new place>`.
2. Plug in the stick and run `tools\update-keys.ps1 -Recover -Add <the new public key> -Key E:\notepadex-recovery.key`. From then on installed copies trust only the new key, also when a thief has signed changes of their own. What they downloaded before is dropped.
3. Sign the list of withdrawn versions with the new key: `tools\withdraw-release.ps1 -Key <new place>`, or with `-Version` for one that the thief published.
4. Commit `crates/notepadex/src/update/key-chain.txt` and release it, signed with the new key.

Copies from before the recovery key have to be updated by hand then.

### Replace the key

As long as you have the old key, the recovery key is not needed:

1. Make the new key with `tools\sign-release.ps1 -NewKey -Key <new place>`.
2. Run `tools\update-keys.ps1 -Add <the new public key>`. It signs with the old key that the new one counts too, publishes that in `key-chain.txt` beside the list of withdrawn versions, and writes it to `crates/notepadex/src/update/key-chain.txt`. Commit that file, so that new versions are built with it.
3. Sign releases with the old key for as long as you can: versions from before `key-chain.txt` know only that one.
4. Later, `tools\update-keys.ps1 -Remove <the old public key> -Key <new place>` ends the old one. Run `tools\withdraw-release.ps1 -Key <new place>` right after it, because a list that the old key signed no longer counts.

Each step names all the keys that count from then on and is signed with one that counted before, so a copy that skipped any number of releases still finds its way to the newest key ([`trust.rs`](../crates/notepadex/src/update/trust.rs)). Never change `keys.txt`: every chain starts from it.

## Signing the Windows packages

Windows shows an "unknown publisher" warning for the installer until it is signed with a certificate that Windows knows. This is separate from the signature above: the updater does not look at it, and one works without the other.

The release workflow is ready for [SignPath Foundation](https://signpath.org/), which signs open source projects for free. Windows then shows "SignPath Foundation" as the publisher. The part is skipped until the variable below exists.

1. Read the [conditions](https://signpath.org/terms) and [apply](https://signpath.org/apply). Among them are two-factor sign-in on GitHub and SignPath, a "Code signing policy" on the project's home page with a privacy statement, and a certain reputation of the project, which they judge.
2. When they accept, create in SignPath a project with the slug `notepadex`, with [`packaging/windows/signpath.xml`](../packaging/windows/signpath.xml) as its artifact configuration and the signing policy `release-signing`. Link the trusted build system "GitHub.com" to it and install SignPath's GitHub App on this repository.
3. In this repository's Settings > Secrets and variables > Actions, add the secret `SIGNPATH_API_TOKEN` (the token of a SignPath user who may submit requests) and the variable `SIGNPATH_ORGANIZATION_ID`.

From then on, each release waits up to five hours for you to approve the signing request on SignPath's website. If you miss it, the release is not published; start the failed jobs of the run again. To release unsigned packages again, delete the variable.

The installer has no small updates then: its signature covers the compressed files, which a patch cannot make. The portable .zip still has them.

A signed installer can still show a SmartScreen warning at first: Microsoft also goes by how often a file was downloaded.
