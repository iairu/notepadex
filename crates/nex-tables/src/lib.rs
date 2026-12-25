//! The parse tables of the tree-sitter grammars, packed.
//!
//! A grammar is C code: a small part that reads the text, and tables that
//! are up to 13 MB big. All of them together were a third of NotepadEX. The
//! build script of nex-syntax takes the tables out of the C code
//! ([`read::parser`]) and deflates them ([`pack`]) to a fourteenth. The
//! program inflates those of a language when it is first used ([`unpack`]).

pub mod read;

/// Deflates the tables of a grammar.
pub fn pack(tables: &[Vec<u8>]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec(&joined(tables), 9)
}

/// The tables one after the other, each at an address that a `uint32_t` can
/// have.
fn joined(tables: &[Vec<u8>]) -> Vec<u8> {
    let mut all = Vec::new();
    for table in tables {
        all.extend(table);
        all.resize(all.len().next_multiple_of(4), 0);
    }
    all
}

/// Inflates the tables of a grammar, which are `sizes` bytes big. Returns
/// them and where each of them starts, counted in `u32`.
pub fn unpack<const N: usize>(packed: &[u8], sizes: [usize; N]) -> (Vec<u32>, [usize; N]) {
    let mut words = 0;
    let starts = sizes.map(|size| {
        let start = words;
        words += size.div_ceil(4);
        start
    });
    let mut tables = vec![0u32; words];
    // SAFETY: the bytes of the vector; any bytes are valid as `u32`.
    let bytes = unsafe { std::slice::from_raw_parts_mut(tables.as_mut_ptr().cast(), words * 4) };
    let written = miniz_oxide::inflate::decompress_slice_iter_to_slice(
        bytes,
        std::iter::once(packed),
        false,
        true,
    );
    assert_eq!(written, Ok(words * 4), "the tables of a grammar");
    (tables, starts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARSER: &str = r#"
#include "tree_sitter/parser.h"

#define LANGUAGE_VERSION 14
#define STATE_COUNT 4
#define LARGE_STATE_COUNT 2
#define SYMBOL_COUNT 3

enum ts_symbol_identifiers {
  anon_sym_A = 1,
  sym_file = 2,
};

static const TSStateId ts_primary_state_ids[STATE_COUNT] = {
  [0] = 0,
  [1] = 1,
  [2] = 2,
  [3] = 2,
};

static const TSLexMode ts_lex_modes[STATE_COUNT] = {
  [0] = {.lex_state = 0, .external_lex_state = 1},
  [1] = {.lex_state = 7},
  [3] = {(TSStateId)(-1)},
};

static const uint16_t ts_parse_table[LARGE_STATE_COUNT][SYMBOL_COUNT] = {
  [0] = {
    [ts_builtin_sym_end] = ACTIONS(1),
    [sym_file] = STATE(3),
  },
  [STATE(1)] = {
    [anon_sym_A] = ACTIONS(5),
  },
};

static const uint16_t ts_small_parse_table[] = {
  [0] = 1,
    ACTIONS(3), 1,
      anon_sym_A,
  [4] = 1,
    ACTIONS(9), 1,
      ts_builtin_sym_end,
};

static const uint32_t ts_small_parse_table_map[] = {
  [SMALL_STATE(2)] = 0,
  [SMALL_STATE(3)] = 70000,
};

extern const TSLanguage *tree_sitter_small(void) {
  static const TSLanguage language = {
    .version = LANGUAGE_VERSION,
    .parse_table = &ts_parse_table[0][0],
    .small_parse_table = ts_small_parse_table,
    .small_parse_table_map = ts_small_parse_table_map,
    .lex_modes = ts_lex_modes,
    .lex_fn = ts_lex,
    .primary_state_ids = ts_primary_state_ids,
  };
  return &language;
}
"#;

    fn bytes(numbers: &[u16]) -> Vec<u8> {
        numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
    }

    #[test]
    fn tables_are_taken_out_of_the_code() {
        let parser = read::parser(PARSER).unwrap();
        assert_eq!(parser.function, "tree_sitter_small");
        let expected = [
            bytes(&[1, 0, 3, 0, 5, 0]),
            bytes(&[1, 3, 1, 1, 1, 9, 1, 0]),
            [0u32, 70000].iter().flat_map(|n| n.to_le_bytes()).collect(),
            bytes(&[0, 1, 7, 0, 0, 0, u16::MAX, 0]),
            bytes(&[0, 1, 2, 2]),
        ];
        assert_eq!(parser.tables, expected);
        assert!(!parser.code.contains("ts_parse_table"), "{}", parser.code);
        assert!(parser
            .code
            .contains("tree_sitter_small(const void *const *nex_tables) {"));
        assert!(parser.code.contains("language.lex_modes = nex_tables[3];"));
        assert!(parser.code.contains(".lex_fn = ts_lex,"));
    }

    #[test]
    fn an_unknown_form_is_an_error() {
        for (from, to) in [
            ("ACTIONS(5)", "OTHER(5)"),
            ("[sym_file] = STATE(3)", "[sym_other] = STATE(3)"),
            ("STATE(3),", "70000,"),
            ("  return &language;", ""),
        ] {
            assert!(read::parser(&PARSER.replacen(from, to, 1)).is_err(), "{to}");
        }
    }

    #[test]
    fn packed_tables_come_back() {
        let tables = [vec![1, 2], vec![], vec![3, 4, 5, 6], vec![7; 10]];
        let sizes = [2, 0, 4, 10];
        let (words, starts) = unpack(&pack(&tables), sizes);
        assert_eq!(starts, [0, 1, 1, 2]);
        let all: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        for (i, table) in tables.iter().enumerate() {
            assert_eq!(all[starts[i] * 4..][..sizes[i]], table[..]);
        }
    }
}
