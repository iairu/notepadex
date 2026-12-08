# NotepadEX brand book

<!-- repo-only -->
![NotepadEX. The notepad, extended.](figures/banner.svg)

Version 0.2. The logo was approved on 8 Dec 2026: the lockup is the official NotepadEX logo. The rest of the book is still a proposal for review.

This book covers the name, the logo, colour, type, shape, voice and the rules for using them. The machine-readable values are in [`tokens.json`](tokens.json) and [`tokens.css`](tokens.css). The logo files are in [`logo/`](logo) and [`png/`](png).

<!-- /repo-only -->
## Brand core

NotepadEX is Notepad++ rebuilt in Rust, feature for feature, and then opened up to go further. EX stands for extended and extensible.

It is for people who already know their editor by heart. Nothing they rely on moves. What changes is underneath: one fast native codebase that can grow new features and reach new platforms.

Positioning line: **The notepad, extended.**

| Trait | What it means in practice |
| --- | --- |
| Faithful | Every menu, dialog and shortcut is where a Notepad++ user expects it. The brand never asks the interface to move. |
| Fast | Opens at once, stays out of the way. Copy is as short as the action it describes. |
| Exact | Says what happened, with the file name, the line and the count. No vague success messages. |
| Open | Built to be extended, in the open. Plugins, themes and ports are first-class, not afterthoughts. |

Taglines, for the website and release notes:

- The notepad, extended.
- Every feature. Then more.
- Familiar by default. Extensible by design.

## Name

Write **NotepadEX**: one word, capital N, capital E and X.

| Use | Form |
| --- | --- |
| Running text, titles, the About dialog | NotepadEX |
| Binary, package, repository, URLs | `notepadex` |
| Windows executable | `notepadex.exe` |
| Short form, only where space is tight | NEX |

- Do not write Notepad EX, NotepadEx, Notepad-EX, NotePadEX or Notepad++EX.
- Say it "notepad E X", with the two letters spelled out.
- EX is never expanded in the name itself. Explain it once in a sentence: "EX for extended and extensible."
- Do not add "++" or any other suffix to the name.

## Logo

### The official logo

The official NotepadEX logo is the lockup: the word "Notepad" followed by the EX sheet. Use it wherever the brand appears by name.

| Use the logo (the lockup) | Use the mark alone |
| --- | --- |
| Website header and footer | Application icon, taskbar and tray icon |
| README, documentation and release notes | Favicon and file-type icons |
| About dialog, splash image, installer | Social avatars and other square slots |
| Presentations, social images, print | Anywhere the logo would be under 20 px tall |

- The logo is one piece. Do not separate the wordmark from the sheet, change the gap between them or stack them.
- The mark alone is the short form of the logo, not a second logo. Where it stands alone, the full name or the logo appears somewhere on the same page or screen.
- The default version is `logo/lockup-on-dark.svg` on Void. Use the other colourways only when the ground calls for them.

### The idea

The mark, the sheet at the end of the logo, is a piece of paper that says EX.

- The sheet is a square with one corner clipped at 45 degrees. It is a page with its corner turned, drawn with a single straight cut.
- The E has no spine. It is three bars, the middle one short, so it reads as an E and as lines of text on the page.
- The X is the extension: the same weight as the bars, the only diagonals in the mark apart from the clip.

In the logo the mark takes the place of the letters EX, so it reads as the full name: "Notepad" in JetBrains Mono ExtraBold, then the sheet.

<!-- repo-only -->
![The official logo in its four colourways](figures/lockups.svg)

<!-- /repo-only -->
### Construction

The mark sits on a 32 unit grid. One unit is written 1u.

- Sheet: 32u by 32u. The top right corner is clipped by 8u on each side.
- Letters: cap height 20u, from 6u to 26u. Left and right margins 5u.
- E: bars 3.6u thick and 8.5u long. The middle bar is 2.5u shorter.
- X: 11.5u wide, strokes the same optical weight as the bars.
- In the lockup, "Notepad" shares the cap height and baseline of the E and X, and sits 3u to the left of the sheet.

<!-- repo-only -->
![Construction of the mark](figures/construction.svg)

<!-- /repo-only -->
### Which file to use

| File | Use it for |
| --- | --- |
| `logo/lockup-on-dark.svg` | The official logo, default version. Paper wordmark, yellow sheet, on Void or any dark ground. |
| `logo/lockup-on-light.svg` | The official logo for light grounds. Ink wordmark, yellow sheet, on Paper or white. |
| `logo/lockup-ink.svg` | The logo in one colour, ink. On Signal Yellow, and for print and engraving. |
| `logo/lockup-paper.svg` | The logo in one colour, paper. On photographs and dark colours other than Void. |
| `logo/mark.svg` | The mark alone, 32 px and larger: the Windows and Linux application icon, avatars. |
| `logo/mark-ink.svg`, `logo/mark-paper.svg` | The mark in one colour. The letters are cut out of the sheet. |
| `logo/mark-small.svg` (and `-ink`, `-paper`) | The small cut, for 16 px and 24 px: heavier letters, a smaller clip. |
| `logo/app-icon.svg` | The sheet on a Void tile, for platforms that mask icons to their own shape (macOS, Android, iOS). |
| `logo/app-icon-glass.svg` | The home screen icon of the web app on iPhone and iPad, in the layered glass style of iOS 27. `logo/app-icon-glass-maskable.svg` is the same with a smaller sheet, for Android's round masks. |
| `logo/notepadex.ico`, `png/icon-*.png` | Raster exports from 16 px to 1024 px. 16 and 24 use the small cut. |

The yellow sheet with ink letters is the only two-colour version. The sheet is always Signal Yellow `#FCEE0A` and the letters always Void `#0D0D12`.

### The glass icon

On an iPhone or iPad home screen the icon follows the system's glass style, so it sits with the icons around it. It is the one place where the mark carries highlights and a shadow.

- Three layers, as iOS 27 builds its own icons: the Void tile, the yellow sheet as a slab of glass, the ink letters resting on it.
- Each layer has a thin highlight on its top edge and a fainter one on its bottom edge. The sheet casts a short shadow on the tile.
- The shape, the proportions and the two colours of the mark do not change. The sheet is 60% of the tile.
- Use it only as a home screen icon. Everywhere else the flat mark applies, with the rules below.

The files are drawn by `tools/glass_icon.py`.

### Clear space and size

- Keep 8u of empty space on every side of the logo, and 4u around the mark alone. 4u is one eighth of the sheet.
- Smallest logo: 20 px tall. Below that, use the mark. Smallest mark: 16 px, using the small cut.
- Below 32 px switch to the small cut. Do not scale the standard mark down.

<!-- repo-only -->
![Clear space](figures/clear-space.svg)

![Sizes](figures/sizes.svg)

<!-- /repo-only -->
### Do not

- Stretch, slant or rotate the logo.
- Recolour the sheet. It is yellow, ink or paper, nothing else.
- Round the corners or move the clip to another corner.
- Add a glow, shadow, outline, gradient or glitch effect.
- Retype the wordmark in another typeface, or set "EX" as plain letters next to the sheet.
- Place the yellow sheet on Arc Cyan, on Fault Red or on a busy photograph.

<!-- repo-only -->
![Four ways not to use the mark](figures/misuse.svg)

<!-- /repo-only -->
## Colour

The palette is the Cyberpunk theme of Dolisty, NotepadEX's sibling app, so the two products look related. The brand is dark first: yellow on near-black is how people should recognise it.

<!-- repo-only -->
![Colour palette](figures/palette.svg)

<!-- /repo-only -->
| Name | Hex | Token | Role |
| --- | --- | --- | --- |
| Signal Yellow | `#FCEE0A` | `signal` | The brand colour. The logo sheet, primary buttons, the active tab, the caret. |
| Arc Cyan | `#00F0FF` | `arc` | The second accent. Links, selection edges, focus, progress. |
| Fault Red | `#FF003C` | `fault` | Errors only. |
| Void | `#0D0D12` | `ground` | The background, and the ink on yellow. |
| Deck | `#15151E` | `panel` | Sidebars, panels, cards, dialogs. |
| Raise | `#1F1F2B` | `raised` | Hover rows, the current line, code blocks. |
| Line | `#2B2B3B` | `line` | Dividers and grid dots. |
| Haze | `#A8A8B8` | `muted` | Secondary text, comments. |
| Paper | `#F2F2F2` | `ink` | Text on dark, and the light ground. |
| Amber | `#D4A000` | `signal-press` | The pressed state of a yellow fill. |

### Rules

- Use colour in roughly these shares on any page or screen: 80% Void, Deck and Raise, 15% Paper and Haze, 5% accent.
- `signal` leads. `arc` supports and never appears at the same size as `signal` in one composition.
- Text on `signal`, `arc`, `signal-press` and `fault` fills is always `on-signal` (Void). Never white.
- `fault` means an error and always comes with a word or an icon. It is never decoration.
- `line` is too faint to mark a control. Borders of inputs, checkboxes and unselected buttons use `line-strong`.
- The focus ring is 2px solid `focus` with a 2px offset.
- No gradients between brand colours.

### Day theme

The brand also works on a light ground, because many people keep their editor light. In Day, `ground` is Paper, `panel` is white and `ink` is Void.

- Yellow stays a fill: the logo sheet, primary buttons, highlight bars. It is never text or a thin line on a light ground. Its contrast against Paper is 1.1:1.
- For coloured text in Day use `signal-text` `#665B00`, `arc-text` `#00666E` and `fault-text` `#B8002B`.

### Contrast

Every text colour meets WCAG AA (4.5:1) on `ground`, `panel` and `raised` in both themes. The lowest ratios are listed here.

| Pair | Night | Day |
| --- | --- | --- |
| `ink` on `raised` | 14.6:1 | 15.6:1 |
| `muted` on `raised` | 7.0:1 | 5.8:1 |
| `signal-text` on `raised` | 13.5:1 | 5.5:1 |
| `arc-text` on `raised` | 11.6:1 | 5.4:1 |
| `fault-text` on `raised` | 5.5:1 | 5.5:1 |
| `line-strong` on `raised` | 3.3:1 | 3.1:1 |
| `on-signal` on `signal` | 16.0:1 | 16.0:1 |
| `on-signal` on `fault` | 4.9:1 | 4.9:1 |

<!-- repo-only -->
### Where the values come from

Dolisty defines its Cyberpunk theme twice, with slightly different values. This palette takes the native Rust definition as its base, because it is the one Dolisty's own website shows, and takes the red and the pressed yellow from the web definition.

| Value | Source in `iairu/dolisty` |
| --- | --- |
| `#0D0D12`, `#15151E`, `#1F1F2B`, `#2B2B3B`, `#F2F2F2`, `#A8A8B8`, `#FCEE0A`, `#00F0FF` | `Native/src/ui/theme.rs`, theme `cyberpunk` |
| `#FF003C`, `#D4A000`, zero corner radius, 2px borders, the yellow glow | `Web/src/styles/design-system.css`, `:root[data-theme="cyberpunk"]` |
| `#6E6E85`, `#FF5C7A` and every Day value | New in this book, chosen to meet the contrast rules above |

<!-- /repo-only -->
## Typography

Two families, each with one job.

| Family | Job | Stack |
| --- | --- | --- |
| JetBrains Mono | The brand's own voice: the wordmark, headings, labels, code, numbers. | `"JetBrains Mono", ui-monospace, "Cascadia Mono", Consolas, Menlo, monospace` |
| The system sans | Running text, and all text inside the application. | `"Segoe UI", system-ui, -apple-system, "Helvetica Neue", Arial, sans-serif` |

JetBrains Mono is free under the SIL Open Font License, so it can ship with the app and the website.

| Style | Family | Size / line | Weight | Use |
| --- | --- | --- | --- | --- |
| `display` | mono | 56 / 60 | 800 | One hero line per page. |
| `title` | mono | 32 / 40 | 800 | Page and chapter titles. |
| `heading` | mono | 20 / 28 | 700 | Section headings. |
| `label` | mono | 12 / 16 | 700 | Eyebrows, table heads, badges, key caps. Upper case, tracked 0.08em. |
| `code` | mono | 14 / 22 | 400 | Code, paths, shortcuts, version numbers. |
| `body` | sans | 15 / 24 | 400 | Running text. |
| `small` | sans | 13 / 20 | 400 | Captions and help text. |

- Headings are sentence case. Only `label` is upper case.
- Set text left aligned. Do not centre paragraphs or justify them.
- Do not use italics for emphasis in mono. Use weight 700 or `signal-text`.
- Keep running text in the sans. A full paragraph in mono is for code only.

## Shape and layout

- **Square corners.** `radius-0` everywhere: buttons, cards, inputs, images.
- **One clipped corner.** A container may clip its top right corner at 45 degrees, by `space-2` (8px) on small elements and `space-3` (16px) on cards. One clipped element per view is enough. The logo is the main one.
- **Rules, not shadows.** Separate things with a 1px `line` or a 2px `border-rule`. The only shadows are `glow-signal` and `glow-modal`, in Night, on the website.
- **A 4px grid.** All spacing comes from `space-1` to `space-6`.
- **The dot grid.** The brand's one pattern is a grid of 2px `line` dots at a 24px pitch, used behind hero areas.
- **Diagonals are 45 degrees.** Stripes and cuts follow the angle of the clip. No other angle.
- **No motion in the identity.** No glitch, scanline or flicker effects.

## Voice

NotepadEX talks like a good status bar: short, exact and calm.

- Lead with what happened or what to do. Then stop.
- Give the number, the file name, the line. "3 files" is better than "some files".
- Use the words Notepad++ users already know: Find in Files, Document Map, Function List, Macro, Session. Do not rename features.
- No exclamation marks, no emoji, no mascots, no jokes in error messages.
- Address the reader as "you". The app is "NotepadEX", never "we" or "I".
- Use sentence case for sentences and the original Notepad++ capitalisation for menu items and dialog titles.

| Write | Not |
| --- | --- |
| Replaced 14 occurrences in 3 files. | Success! Your replacements have been applied. |
| `settings.xml` changed on disk. Reload it? | Uh-oh, looks like something changed! |
| Can't save `notes.txt`. The file is read-only. | An unexpected error occurred. |
| NotepadEX is Notepad++ rebuilt in Rust. | The next-generation, blazingly fast editor of the future. |
| Every Notepad++ feature. Then more. | Supercharge your workflow. |

When writing about the project:

- Say what works today and what does not. A feature that is not ported yet is "not ported yet".
- Credit Notepad++ plainly. NotepadEX exists because Notepad++ is good.
- "Fast" needs a number next to it, or it stays out.

## In the application

The interface of NotepadEX matches Notepad++ exactly, so the brand stays out of its layout.

| The brand applies to | The brand does not change |
| --- | --- |
| The application icon and installer | Menu structure, wording and order |
| The About dialog and the splash image | Dialog layouts and control positions |
| The website, README, release notes, social images | Toolbar icons that Notepad++ users know |
| The bundled "NotepadEX Night" and "NotepadEX Day" editor themes | The default light look of a fresh install |

A starting point for the "NotepadEX Night" editor theme:

| Element | Token |
| --- | --- |
| Background | `ground` |
| Default text | `ink` |
| Current line | `raised` |
| Line numbers, comments | `muted` |
| Caret, keywords | `signal` |
| Strings, links | `arc` |
| Numbers, errors | `fault-text` |
| Selection | `signal` at 25% opacity |

## Other people's brands

- **Notepad++.** NotepadEX is an independent project and is not affiliated with Notepad++ or its author. Say "a Rust recreation of Notepad++" in text. Never use the Notepad++ logo, its chameleon, its green, or "++" in NotepadEX's own identity.
- **Cyberpunk.** The palette comes from Dolisty's theme of that name. Call it "the NotepadEX palette" in public. Do not use the name, typeface or glitch styling of any game or film.
- **Dolisty.** A sibling, not a parent. The two logos never merge into one lockup. Show them side by side, each with its own clear space.

<!-- repo-only -->
## Files

| Path | What |
| --- | --- |
| `tokens.json` | Every colour, type style, spacing step and shadow, with usage notes. |
| `tokens.css` | The same values as CSS custom properties and type classes. |
| `logo/` | SVG logos and `notepadex.ico`. |
| `png/` | Icon exports from 16 px to 1024 px, and the banner. |
| `figures/` | The diagrams in this book. |
| `tools/logo.py` | Regenerates every SVG. Needs Python 3, `fonttools` and the JetBrains Mono font files. |

## Open questions for review

1. Is the pronunciation "notepad E X" right?
2. Should a fresh install open in the Notepad++ light look (as proposed here) or in NotepadEX Night?
3. Is NEX acceptable as a short form?
<!-- /repo-only -->
