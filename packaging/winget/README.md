# winget

NotepadEX is published in the [Windows Package Manager](https://learn.microsoft.com/windows/package-manager/)
catalog as `iairu.notepadex`:

```
winget install notepadex
winget upgrade notepadex
```

`manifests/i/iairu/notepadex/<version>` holds the manifests in the layout of
[microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs): the version,
installer (the release's x64 .msi with its sha256 and product code) and en-US
locale manifests.

The [winget workflow](../../.github/workflows/winget.yml) submits them. It runs after every
successful Release and can be started by hand with a version. While the package
is not in winget-pkgs yet it submits the manifests here as they are; after that
wingetcreate writes each new version from the previous one and the release's
.msi, so no manifests need to be added here for later versions.

It needs the `WINGET_TOKEN` repository secret: a classic personal access token
with the `public_repo` scope. wingetcreate forks winget-pkgs into that token's
account and opens the pull request from the fork. Microsoft's validation
pipeline and a moderator review every pull request before it merges.

To submit by hand instead, on Windows:

```
winget install wingetcreate
wingetcreate submit packaging\winget\manifests\i\iairu\notepadex\0.6.0
```

To check the manifests locally: `winget validate --manifest <folder>`, and
`winget install --manifest <folder>` to test the installation (needs
`winget settings --enable LocalManifestFiles` once, as administrator).
