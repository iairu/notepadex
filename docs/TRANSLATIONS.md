# Translations of the interface

The interface is complete in the languages of the website: Czech, German, Spanish, French, Indonesian, Italian, Hungarian, Dutch, Polish, Brazilian Portuguese, Romanian, Slovak, Swedish, Vietnamese, Turkish, Russian, Ukrainian, Hindi, Japanese, Korean, and Simplified and Traditional Chinese. They are at the top of **Preferences > General > Localization**. The languages below them come from Notepad++ and translate what Notepad++ has. The rest is in English there.

## Where a translation comes from

1. Notepad++'s own files, for its menus and dialogs (`resources/npp/nativeLang`).
2. `resources/notepadex/lang/<code>.json`, for everything else: the English text and its translation.

The source has only English. A text is looked up while it is drawn (`crates/notepadex/src/native_lang/texts.rs`), so a new button needs no key and no list:

```rust
ui.button("Open Folder")
```

`{…}` in a text is a place, as in `format!`. `"{n} files in {folder}"` is one text, and a translation may put the places in another order.

## When the program has to ask

The lookup never translates what may be the user's: a file name, a line of a document. A short text that is put together while the program runs could be one, so say that it is the program's:

| Text | Write |
|---|---|
| A literal in a widget | nothing more |
| A sentence from `format!` | nothing more (three words and ten letters are enough) |
| A short text from `format!` | `crate::said!("Open {name}")` |
| A literal that becomes a `String`, is painted by hand or is only for screen readers | `crate::native_lang::ui("Never")` |
| A list with names of the user's and texts of the program | `crate::native_lang::name(text)`, only the whole text |
| A name that must stay as it is | `RichText::new(name).as_is()` |

Do not translate what the program reads again: keys, commands, prompts for AI models, words the to-do list understands.

## New and changed texts

```sh
python3 tools/interface_texts.py              # what each language lacks
python3 tools/interface_texts.py --todo de    # the texts German lacks, as JSON
python3 tools/interface_texts.py --add de f   # takes {"English": "translation"} from f
python3 tools/interface_texts.py --prune      # forgets texts the program no longer has
python3 tools/interface_texts.py --check      # fails when a translation lost a place
```

A text without a translation is shown in English, so a feature can be merged first and translated later. The script finds the texts by how they look. One that it does not find is added to `EXTRA` in the script. For Preferences in the style of Zed and of VS Code it also reads `crates/notepadex/src/prefs_styles/settings.txt`, with the names and descriptions, and `words.txt` beside it, with the values in the lists. A new value goes into `words.txt`, and a test says when one is missing there.

- Keep `{…}`, spaces at the ends, line breaks and names of products.
- Use the words that the language already has: search its JSON file.
- `&` marks the letter for the keyboard. Chinese, Japanese and Korean have it in brackets at the end, `(&F)`.

## Tests

`python3 tools/test.py -p notepadex -- native_lang` checks the files. `python3 tools/test.py -p notepadex -- --include-ignored languages::` opens every menu entry in German and lists the texts that have a translation and are still in English. With `NOTEPADEX_UNTRANSLATED=file` it also writes down the texts that have none.
