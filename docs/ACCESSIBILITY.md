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
- **What is drawn on a line**: once the caret rests on a line, its errors and
  warnings, misspelt words, grammar mistakes and deceptive characters are
  announced, and its breakpoint, its bookmark, and that it was changed. A
  change over several lines is said once, where the caret enters it. An error
  that appears on the line of the caret is announced too, after a pause in
  typing. Preferences > MISC. > Line Under the Caret turns each of these off,
  and has sounds for them, which play without a screen reader too.
  (`line_notes.rs`)
- **Underlined text** on the screen is marked as such in the text: errors
  and misspelt words are parts of their own with a wavy underline in its
  colour, for screen readers that tell how a text looks. AccessKit's tree also
  has them as spelling and grammar errors, but its adapters for Windows, macOS
  and Linux (0.25) do not pass that on yet, so "spelling error" is said by the
  announcement and not by the screen reader itself.
- **Headings and functions**: <kbd>Alt+Page Down</kbd> and
  <kbd>Alt+Page Up</kbd> move the caret to the next and the previous one (what
  the Outline lists) and say its name and line. They are **Go: Next Heading or
  Function** and **Go: Previous Heading or Function** in the command palette
  and can be changed in the Shortcut Mapper.
- **The completion list** under the caret is announced while the keyboard
  stays in the editor ("pears, suggestion 1 of 3"). The rows of the **command
  palette** are read as the focused row. The document chosen in **Ctrl+Tab**'s
  list is announced.
- **Tables** (CSV files and workbooks) are grids: rows with their numbers,
  the header row, and cells. The cell that has the keyboard is read with its
  text, the header of its column and its place ("12.50, Price, B3"), and with
  what is selected or wrong in it. The cells around what is on the screen are
  there too, up to about 1,500.
- **PDFs** are one text to read: each page below a heading with its number,
  in the order it is read (header, then column by column), also where the file
  has another. <kbd>Ctrl+F7</kbd> turns the **text cursor** on and off: the arrow
  keys, Home, End and Ctrl go through the text as in the editor, and select
  with Shift. The command palette has it as **PDF: Text Cursor**. A page that
  is only a picture says that it has no text.
- **Boards and diagrams** (Canvas, UMLet, draw.io and Excalidraw) are a list:
  the shapes from top to bottom and left to right, what is in a frame after
  it, each with its kind, its frame and what it leads to, comes from or is
  connected with; and then the connections ("Arrow from Plan to Build:
  then"). <kbd>Alt+Page Down</kbd> and <kbd>Alt+Page Up</kbd> select the next
  and the previous item and bring it into view. Up to 2,000 items are listed;
  pen strokes are only counted.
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
  announced. An orange line over its caption shows it. A click anywhere in a
  panel gives it the keyboard as well. (`panel_keys.rs`)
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
  editor. While the keyboard stays in the Find dialog, the line that was found
  is announced.

[SCREEN-READER-TESTS.md](SCREEN-READER-TESTS.md) says how this is tested with
NVDA, Orca and VoiceOver.

## The web app

The web app draws on a canvas, of which a browser tells a screen reader
nothing, and a page cannot find out whether a screen reader is running. The
first thing on the page is therefore a button for screen readers and the Tab
key, **Turn on screen reader support**. The browser remembers it, and the same
place has the button that turns it off.

While it is on, the page has the same description as elements that are not
seen: buttons, lists, tables, fields and dialogs, and the document as lines of text.
Headings and functions are headings there, so the screen reader's own keys for
headings go through them too (H in NVDA and JAWS). A line on the screen with
an error or a misspelt word has `aria-invalid` and says what it is. Activating a line puts the
caret there. What the caret moves over, and what gets the keyboard, is said by
a live region. Of a document of more than 50,000 lines or 4 million characters
the page has that much around the caret.

The code is in `crates/notepadex/src/a11y_web.rs` and `platform/a11y.js`; the
text itself, for both, in `a11y_text.rs`.

Tables are in `csv_view/grid/spoken.rs`, PDFs in `pdf_view/spoken.rs` and
`pdf_view/order.rs`, and boards and diagrams in `a11y_board.rs`.

## Dialogs in the main window

NotepadEX shows its dialogs in windows of their own, as Notepad++ does. The
windowing library gives the screen reader only the main window, so while a
screen reader is running the dialogs are drawn inside the main window
instead, where it reads them. They look and work the same.
