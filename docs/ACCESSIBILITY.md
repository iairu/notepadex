# Screen readers

NotepadEX describes its window to screen readers through
[AccessKit](https://accesskit.dev/): UI Automation on Windows (NVDA, JAWS,
Narrator), NSAccessibility on macOS (VoiceOver) and AT-SPI on Linux (Orca).
Nothing needs to be turned on: the description is built only once a screen
reader asks for it, so it costs nothing otherwise.

## What is read

- **The editor** is a multi-line text field named after the document. The
  screen reader gets the lines on screen and the caret's line, with the
  caret and the selection in them, so it reads the character, word or line
  the caret moves over. It can also move the caret and select text itself,
  and dictation and braille keyboards type into it (not in read-only
  documents).
- **The completion list** under the caret and the rows of the **command
  palette** are read as the focused row while the keyboard stays in the
  editor or the palette's input. The document chosen in **Ctrl+Tab**'s list
  is announced.
- **Menus, the toolbar, the tabs** (with their Close and Pin buttons), the
  **breadcrumbs**, the panels (Document List, Function List, Explorer,
  Outline, Timeline, the dock buttons) and the **title bar's** buttons are
  named controls.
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

## Dialogs in the main window

NotepadEX shows its dialogs in windows of their own, as Notepad++ does. The
windowing library gives the screen reader only the main window, so while a
screen reader is running the dialogs are drawn inside the main window
instead, where it reads them. They look and work the same.
