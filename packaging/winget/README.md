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

A copy that winget installed does not update itself: **? > Update NotepadEX**
and the status bar say to run `winget upgrade iairu.notepadex`. It knows from
the switch in the installer manifest, `NEX_INSTALLED_BY=winget`, which the
.msi keeps in the registry (`HKLM\Software\NotepadEX`, `InstalledBy`). A .msi
of a version before that switch ignores it, and that version updates itself.
When somebody runs a downloaded .msi over winget's copy, it updates itself
from then on.

`New-WingetManifests.ps1` writes them for any release:

```
./New-WingetManifests.ps1 -Version 0.6.8 -MsiPath NotepadEX-0.6.8-windows-x64.msi -OutDir out
```

The [winget workflow](../../.github/workflows/winget.yml) runs it only when
started by hand (Actions > winget > Run workflow), for any version; releases do
not start it. Each run keeps the manifests as the `winget-manifests-<version>`
artifact, which you can download from the run's page, and then submits them to
winget-pkgs (turn off "submit" to only get the manifests).

It needs the `WINGET_TOKEN` repository secret: a classic personal access token
with the `public_repo` scope. Without it, runs only make the downloadable
manifests. wingetcreate forks winget-pkgs into that token's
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
