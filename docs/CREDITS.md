# Credits and licenses

[README](../README.md) · [License](../LICENSE)

## Credits

The editing model follows [Scintilla](https://www.scintilla.org/) and Lexilla by Neil Hodgson.

Syntax highlighting uses [tree-sitter](https://tree-sitter.github.io/) and its grammars, with the highlight queries of [zedex](https://github.com/iairu/zedex) (from [Zed](https://zed.dev)) and, for a few languages, of [nvim-treesitter](https://github.com/nvim-treesitter/nvim-treesitter) (Apache-2.0); the colours come from the Style Configurator themes.

Recordings in notes are written with [opus-pure](https://crates.io/crates/opus-pure) (BSD-3-Clause), a Rust port of the [Opus](https://opus-codec.org/) codec.

In the web app, the code of Zed extensions runs through [jco](https://github.com/bytecodealliance/jco) (Apache-2.0 WITH LLVM-exception), and their npm programs through [Sucrase](https://github.com/alangpierce/sucrase) and other packages with permissive licenses. Their notices are in `app/ext/licenses.txt` of the web app.

Grammar and style are checked with the rules of [Harper](https://github.com/Automattic/harper) (Apache-2.0).

The default themes, Catppuccin Latte (light) and Catppuccin Frappé (dark), and their Macchiato and Mocha flavours come built in from [Catppuccin for Zed](https://github.com/catppuccin/zed) (MIT).

The default icons of files and folders, and the signs on the icons NotepadEX gives to files in Explorer and Finder ([docs/brand/file-icons](brand/file-icons)), are those of [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme), Copyright (c) 2025 Material Extensions (MIT), as in the [Zed extension](https://github.com/zed-extensions/material-icon-theme) of that name. Some of them build on [Material Design Icons](https://pictogrammers.com/library/mdi/) and [Material Symbols](https://fonts.google.com/icons) (Apache-2.0). The notice is in [crates/nex-ext/assets/material-icon-theme](../crates/nex-ext/assets/material-icon-theme/LICENSE).

## Licenses

NotepadEX is free software under the [GNU General Public License, version 3 or later](../LICENSE).

It derives from, and uses code from, two projects, and [LICENSE](../LICENSE) carries the terms of both:

- **Notepad++**, Copyright (C) Don HO and contributors, under the GNU GPL version 3 (with the clarifications of its COPYING file).
- **Zed**, through the [zedex](https://github.com/iairu/zedex) fork, Copyright Zed Industries, Inc., under GPL-3.0-or-later, with some library crates (such as `sum_tree`, `collections` and `gpui`) under the Apache License 2.0.

The diagrams are inspired by **[UMLet](https://www.umlet.com)**, 2001+, GNU GPL 3.0, by M. Auer and A. Fuernweger (former developers: T. Bretterbauer, J. Thöndel, E. Blümelhuber, J. Poelz, L. Meyer and T. Tschurtschenthaler). NotepadEX opens and saves its `.uxf` files with code of its own; none of UMLet's code is used.

The Excalidraw and draw.io editors contain code ported from **[Excalidraw](https://github.com/excalidraw/excalidraw)**, **[Rough.js](https://github.com/rough-stuff/rough)** and **[perfect-freehand](https://github.com/steveruizok/perfect-freehand)** (MIT) and from **[draw.io](https://github.com/jgraph/drawio)** (Apache-2.0), and use the Excalifont font (OFL-1.1). Their notices are in [crates/nex-diagram](../crates/nex-diagram). NotepadEX is not affiliated with them.

The symbols in the buttons and labels are glyphs of **[DejaVu Sans](https://dejavu-fonts.github.io/)** (Bitstream Vera licence), **[emoji-icon-font](http://jslegers.github.io/emoji-icon-font/)** (MIT) and **[Noto Emoji](https://github.com/googlefonts/noto-emoji)** (OFL-1.1). Their notices are in [crates/notepadex/fonts](../crates/notepadex/fonts).

The Apache License 2.0 is compatible with GPL version 3, so NotepadEX as a whole is distributed under the GPL; the Apache-licensed parts keep their own notices, and the full text of both licenses is in [LICENSE](../LICENSE).

The plugin SDK, `crates/nex-plugin` and `crates/nex-plugin-api`, is under the [MIT license](../crates/nex-plugin/LICENSE), so plugins can have any license.
