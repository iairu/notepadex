# Screen readers

NotepadEX describes its window to screen readers through
[AccessKit](https://accesskit.dev/): UI Automation on Windows (NVDA, JAWS,
Narrator), NSAccessibility on macOS (VoiceOver) and AT-SPI on Linux (Orca).
Nothing needs to be turned on: the description is built only once a screen
reader asks for it, so it costs nothing otherwise.

## What is read

- **The editor** is a multi-line text field named after the document. The
  screen reader gets the whole document, with the caret and the selection in
  it, so it reads the character, word or line the caret moves over, and reads
  on through the file (Say All) past what is on the screen. It can also move
  the caret, select text and scroll, and dictation and braille keyboards type
  into it (not in read-only documents). Of a document of more than 200,000
  lines or 16 million characters it gets that much around the caret.
- **Headings and functions**: <kbd>Alt+Page Down</kbd> and
  <kbd>Alt+Page Up</kbd> move the caret to the next and the previous one (what
  the Outline lists) and say its name and line. They are **Go: Next Heading or
  Function** and **Go: Previous Heading or Function** in the command palette
  and can be changed in the Shortcut Mapper.
- **The completion list** under the caret and the rows of the **command
  palette** are read as the focused row while the keyboard stays in the
  editor or the palette's input. The document chosen in **Ctrl+Tab**'s list
  is announced.
- **Menus, the toolbar, the tabs** (with their Close and Pin buttons), the
  **breadcrumbs**, the panels (Document List, Function List, Explorer,
  Outline, Timeline, the dock buttons) and the **title bar's** buttons are
  named controls.
- **Tab** and Shift+Tab stop only at controls that can be seen and used, in the
  order in which they are read, and stay in the dialog. A list is one stop: the
  arrow keys go through its rows. What has the keyboard has a line around it,
  and is scrolled to. (`tab_order.rs`; `uitest/tab_order.rs` walks every
  dialog.)
- **The panels by keyboard**: F6 goes from the text to each panel and back,
  Ctrl+F6 moves and resizes the one that has the keyboard, and its name is
  announced. An orange line over its caption shows it. (`panel_keys.rs`)
- **The status bar**'s fields (position, selection, encoding, line ending,
  language) are texts, and its messages ("Find: Can't find the text ...",
  "Saved", the results of commands that show nothing else) are announced as
  they appear.
- **The terminal**'s screen is a read-only text with the cursor in it.
- **Dialogs** are named ("Find, dialog"), say whether they block the rest of
  the window, and open with the keyboard in their first field. Every field
  is named by the text before it ("Find what:"), and the controls whose
  text is an arrow or nothing at all have names of their own. A message box
  is read with its message. Closing a dialog gives the keyboard back to the
  editor.

## The web app

The web app draws on a canvas, of which a browser tells a screen reader
nothing, and a page cannot find out whether a screen reader is running. The
first thing on the page is therefore a button for screen readers and the Tab
key, **Turn on screen reader support**. The browser remembers it, and the same
place has the button that turns it off.

While it is on, the page has the same description as elements that are not
seen: buttons, lists, fields and dialogs, and the document as lines of text.
Headings and functions are headings there, so the screen reader's own keys for
headings go through them too (H in NVDA and JAWS). Activating a line puts the
caret there. What the caret moves over, and what gets the keyboard, is said by
a live region. Of a document of more than 50,000 lines or 4 million characters
the page has that much around the caret.

The code is in `crates/notepadex/src/a11y_web.rs` and `platform/a11y.js`; the
text itself, for both, in `a11y_text.rs`.

## Dialogs in the main window

NotepadEX shows its dialogs in windows of their own, as Notepad++ does. The
windowing library gives the screen reader only the main window, so while a
screen reader is running the dialogs are drawn inside the main window
instead, where it reads them. They look and work the same.
