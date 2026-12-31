# WSL

NotepadEX on Windows works with the files of WSL (Windows Subsystem for
Linux) distros the way VS Code and Zed do: the editor runs on Windows, and
the programs that need Linux (git, language servers, the shell) run inside
the distro.

## Opening files

* **From a WSL shell:** `nex .` opens the current folder as the project
  and `nex file.txt` a file, any options of Notepad++'s command line
  included (`nex` is short for `notepadex`; both are optional, a
  tick in the installer or in Preferences > MISC.). It adds
  `<install folder>\bin` to the user's Windows `PATH`, which WSL
  appends to every distro's `PATH`; the `bin\nex` script there turns
  Linux paths into Windows ones (`wslpath -w`) and starts NotepadEX without
  holding the shell. In cmd and PowerShell `nex` runs
  `bin\nex.cmd`; cmd has no current folder on `\\wsl.localhost`, so from
  there name the folder instead of `.`. With the portable `.zip`, turn the
  commands on in Preferences.
* **From Windows:** File > Open, Folder as Workspace and the command line
  take `\\wsl.localhost\<distro>\...` and `\\wsl$\<distro>\...` paths.
  These are on this computer, so the Network Path Warning is not shown for
  them.

Saving writes the file in place, so its owner and permissions (the
executable bit of a script) stay as they were. The line endings stay as the
file had them.

## Git

For a repository inside a distro the Git Panel, the margin's change marks
and the status bar's branch run the distro's own `git`
(`wsl.exe -d <distro> --cd <folder> git ...`), not Git for Windows. It sees
the Linux file modes and line endings, uses the distro's credentials and
config, and does not call the repository "dubious ownership".

In a distro whose default user is root, git runs as the user who owns the
repository (`wsl.exe -u <owner>`). Root's git would refuse it, and what root
commits could not be changed by its owner. In a distro with another default
user, git always runs as that user. When git refuses a repository there, the
Git Panel shows what it said and offers to trust the repository.

## Language servers

A file inside a distro gets the language servers installed **in that
distro**, started there with the `PATH` of your login shell (so
`~/.cargo/bin`, `~/go/bin` and nvm's Node are found). File names are
translated both ways: the server sees `file:///home/...` and
`file:///mnt/c/...`, the editor `\\wsl.localhost\<distro>\...` and `C:\...`.
When a server is missing, the status bar says which one to install in the
distro (NotepadEX's own downloads are Windows programs, so they are not
used there). Language servers of Zed extensions run on Windows and are not
started for WSL files. A `command` in `lsp.json` that is a Linux path
(`/usr/local/bin/clangd`) is used as it is.

## Debugging and tests

The debugger runs inside the distro for a project there: the debug adapters
of Zed extensions, the build task of a scenario and your program all start
in the distro, and breakpoints and stack frames are translated between its
paths and `\\wsl.localhost\<distro>\...`. The [Test Explorer](TESTS.md)
finds, runs, measures and debugs the project's tests with the tools
installed in the distro.

## Terminal

* View > Terminal > **New WSL Terminal** opens the default distro's shell
  in the current folder; the command palette lists **New WSL Terminal
  (<distro>)** for every installed distro.
* A terminal opened for a folder inside a distro (the document's folder,
  Folder as Workspace, a repository there) is that distro's shell, in that
  folder. In a folder you do not trust it runs in
  [Restricted Mode](TESTS.md#restricted-mode), inside the distro.
