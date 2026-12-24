# How release notes are written

`release.yml` publishes every release with GitHub's list of merged pull
requests (`.github/scripts/release-notes.sh`). Twice a day a scheduled Claude
task looks for a release whose notes still start with `## What's Changed`,
writes a summary of it to `v<version>.md` in this folder and merges it into
`develop`. `release-summaries.yml` then puts the file on the release and
rebuilds notepadex.com. To correct the notes of a release, change its file
here. The summary follows these rules.

## Layout

```markdown
One or two sentences on what the release is about.

## Critical fixes
- What was broken and works now (#12, #15)

## New features
- What people can do now that they could not before (#13)

## Improvements
- What got better in a feature that existed (#14)

## Thank you
Thank you to @name for what they did (#12). <the thanks to every contributor>

**Full Changelog**: <the link GitHub made, unchanged>
```

- Leave out a section that has nothing in it.
- Critical fixes are crashes, lost work, freezes, security, and things that
  did not work at all.
- One line per change that a user notices, at most about 15 per section. Put
  related pull requests on one line. Leave out CI, tests, lints, website,
  translations of the docs, version bumps and merges.
- Say what it does for the user, in plain words. Read the description of a
  pull request when its title does not tell. Claim nothing that is not there.
- Under Thank you, name first the people from outside who wrote a pull request
  in the release or reported an issue it fixed, and for what. Then keep the
  thanks to all contributors that the release came with. It is one line and
  starts with `Thank you to`.
- Leave notes alone that somebody already wrote or edited on GitHub.

The website shows the notes too (`notesToHtml` in `website/releases.mjs`). It
knows headings, paragraphs, lists, `#12`, `@name` and the changelog link, so
use no other Markdown.
