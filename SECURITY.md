# Security policy

## Report a vulnerability

**Please do not report a vulnerability in an issue, a discussion or a pull request.** Everybody can read those before there is a fix.

[Report it privately on GitHub](https://github.com/iairu/notepadex/security/advisories/new) instead. You need a GitHub account, and only you and the maintainer can see the report. You can also get there from the repository's **Security** tab, with **Report a vulnerability**.

A useful report says:

- what somebody could do with it, and what they need for it (a file you open, a folder you trust, the same network, ...)
- the steps or a small sample file that show it
- the version of NotepadEX and the system: **? > Debug Info...** has both
- a fix, if you have an idea for one

Leave out passwords, keys and private text, your own and those of others.

## What happens then

NotepadEX is maintained by one person in their free time, so these are aims and not guarantees:

1. You get a first answer within 7 days.
2. You hear whether it is confirmed and, if it is, how serious it looks and what the plan is.
3. The fix goes out in a new release, and an advisory on GitHub says which versions are affected. Serious problems come before other work.
4. The advisory thanks you by name, unless you would rather not be named.

Please keep the details to yourself until the fix is released. If you hear nothing for 14 days, add a comment to your report. If there is no fix after 90 days, let us agree on a date to publish it.

There is no bug bounty.

## Supported versions

| Version | Security fixes |
| --- | --- |
| The [latest release](https://github.com/iairu/notepadex/releases/latest) | Yes |
| Older releases | No, please update |
| The web app on [notepadex.com](https://www.notepadex.com/app/) | Yes |

Fixes are not brought to older versions. **? > Update NotepadEX** gets the newest one.

## What counts

In scope are the desktop program, the web app, the installers and packages, the updater, the collaboration relay, the Web Clipper, notepadex.com, and the workflows in this repository that build releases. For example:

- a file, folder, project, link or picture that runs code, or reads or changes other files, without the question NotepadEX should ask first
- a plugin, extension, agent, MCP server or language server that gets past the limits NotepadEX sets for it
- a way into the MCP server, a shared session or a channel without the key or the owner's permission
- passwords, keys or encrypted text that can be read by somebody who should not be able to
- an update that installs without a valid signature

Not a vulnerability in NotepadEX:

- what happens after you allowed it, such as trusting a folder, turning on an unsafe agent option or installing a plugin that does harm, unless the question was misleading
- limits that the documentation names, such as those of [Program Access](docs/AGENT.md#what-programs-may-open)
- attacks by somebody who already controls your user account or computer
- the Windows warning about an unknown publisher: the packages have no Windows signature yet, see the [code signing policy](https://www.notepadex.com/code-signing-policy/)
- the result of a scanner without a way to use it against NotepadEX

A problem in Notepad++, Zed, a language server, a plugin or a library belongs to that project. If it puts users of NotepadEX at risk, tell us too. A crash or lost text without a security side is a [bug report](https://github.com/iairu/notepadex/issues/new/choose).

When you test, use your own computer, accounts and files. Do not try to reach the data of others, and do not overload notepadex.com or a relay. As long as you follow this policy, we see your research as welcome help and will not take legal action over it.

## What watches the repository

These are turned on for this repository, besides your reports:

- **Code scanning.** [CodeQL](.github/workflows/codeql.yml) looks for security mistakes in the Rust, JavaScript, TypeScript and Python code and in the workflows, on every push to `main` and once a week on `develop`.
- **Dependabot alerts** tell the maintainer when a package NotepadEX uses has a known vulnerability. The [package scan](.github/workflows/package-scan.yml) checks this again for every release, which is not published when it fails.
- **Secret scanning** looks for passwords and keys in the repository. A push that contains one GitHub recognizes is stopped.
- **Private vulnerability reporting** is the form linked at the top, and [security advisories](https://github.com/iairu/notepadex/security/advisories) list the problems that were made public after a fix.

If you find a leaked key or a vulnerable package that these missed, report it privately as well.

## Check a download

Get NotepadEX only from [notepadex.com](https://www.notepadex.com/downloads/latest/) or the [releases page](https://github.com/iairu/notepadex/releases). The [code signing policy](https://www.notepadex.com/code-signing-policy/) explains how to check a package with its checksum and signature. If a file claims to be NotepadEX and does not match, do not run it, and report it as above.
