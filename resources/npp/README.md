# Notepad++ resources

These files come unmodified from [Notepad++](https://github.com/notepad-plus-plus/notepad-plus-plus)
(`PowerEditor/src`), Copyright (C) Don HO and contributors, licensed under the
GNU General Public License v3 or later (see `LICENSE` in this directory).

NotepadEX reads them at build time and at startup:

- `*.rc` and their headers: every menu entry and every dialog template, so texts,
  command identifiers and dialog-unit coordinates match Notepad++ exactly.
- `icons/`: the toolbar icons, and the Function List's tree and toolbar icons.
- `functionList/`: the parser rules of the Function List (`PowerEditor/installer/functionList`),
  packed into the program by `build.rs` and read by `function_list.rs`.
- `APIs/`: the function lists of the auto-completion (`PowerEditor/installer/APIs`), packed into
  the program by `build.rs` and read by `api_list.rs`.
- `nativeLang/`: the translations of the user interface (`PowerEditor/installer/nativeLang`),
  packed into the program by `build.rs` and read by `native_lang.rs`.

Do not edit them by hand. To pick up a newer Notepad++, copy the files again and run
`tools/gen_tables.py <notepad-plus-plus>/PowerEditor/src`.
