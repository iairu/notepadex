//! LexHex: Motorola S-Record, Intel HEX and Tektronix extended HEX. Each
//! line is a record, coloured field by field, with byte counts and
//! checksums that do not add up shown as wrong.

use super::sce::*;
use super::*;

fn nibble(c: u8) -> Option<u32> {
    (c as char).to_digit(16)
}

fn byte_at(line: &[u8], i: usize) -> Option<u32> {
    Some(nibble(*line.get(i)?)? * 16 + nibble(*line.get(i + 1)?)?)
}

/// The sum of the bytes written in hex in `line[from..from + digits]`.
fn sum(line: &[u8], from: usize, digits: usize) -> Option<u32> {
    (from..from + digits)
        .step_by(2)
        .map(|i| byte_at(line, i))
        .sum()
}

/// Colours a record: its fields one after the other, then what is left
/// as garbage. A field the line is too short for ends the colouring.
fn paint(sc: &mut Sc, fields: &[(usize, u8)]) {
    let start = sc.pos;
    let end = sc.line_end_of(start);
    sc.colour_to(start, sc.state);
    let mut at = start;
    for &(len, style) in fields {
        if at >= end {
            break;
        }
        let to = (at + len).min(end);
        if style == SCE_HEX_DATA_ODD {
            // the data bytes alternate, two by two
            let mut i = at;
            let mut odd = true;
            while i < to {
                let e = (i + 2).min(to);
                sc.colour_to(
                    e,
                    if odd {
                        SCE_HEX_DATA_ODD
                    } else {
                        SCE_HEX_DATA_EVEN
                    },
                );
                odd = !odd;
                i = e;
            }
        } else {
            sc.colour_to(to, style);
        }
        at = to;
    }
    if at < end {
        sc.colour_to(end, SCE_HEX_GARBAGE);
    }
    while sc.pos < end {
        sc.forward();
    }
    sc.state = SCE_HEX_DEFAULT;
}

/// Lexes record by record: lines starting with `mark` with `record`.
fn records(sc: &mut Sc, mark: u8, record: fn(&mut Sc, &[u8])) {
    sc.state = SCE_HEX_DEFAULT;
    while sc.more() {
        if sc.at_line_start() && sc.ch() == mark {
            let end = sc.line_end_of(sc.pos);
            let text = sc.text;
            let line = &text[sc.pos..end];
            record(sc, line);
        }
        sc.forward();
    }
}

/// Motorola S-Record: `S` type count address data checksum.
pub fn srec(sc: &mut Sc, _kw: &Keywords) {
    records(sc, b'S', |sc, line| {
        let kind = line.get(1).copied().unwrap_or(0);
        let addr_size = match kind {
            b'0' | b'1' | b'5' | b'9' => 2,
            b'2' | b'6' | b'8' => 3,
            b'3' | b'7' => 4,
            _ => 0,
        };
        let addr_type = match kind {
            b'0' => SCE_HEX_NOADDRESS,
            b'1'..=b'3' => SCE_HEX_DATAADDRESS,
            b'5' | b'6' => SCE_HEX_RECCOUNT,
            b'7'..=b'9' => SCE_HEX_STARTADDRESS,
            _ => SCE_HEX_ADDRESSFIELD_UNKNOWN,
        };
        let data_type = match kind {
            b'0'..=b'3' => SCE_HEX_DATA_ODD,
            b'5'..=b'9' => SCE_HEX_DATA_EMPTY,
            _ => SCE_HEX_DATA_UNKNOWN,
        };
        let count = byte_at(line, 2).unwrap_or(0) as usize;
        let data_size = if matches!(kind, b'5'..=b'9') {
            0
        } else {
            count.saturating_sub(addr_size + 1)
        };
        let counted = line.len().saturating_sub(4).div_ceil(2);
        let count_ok = count == counted && count == addr_size + data_size + 1;
        let checksum_ok = match (sum(line, 2, count * 2), byte_at(line, 2 + count * 2)) {
            (Some(s), Some(cs)) => !s & 0xff == cs,
            _ => false,
        };
        paint(
            sc,
            &[
                (1, SCE_HEX_RECSTART),
                (
                    1,
                    if addr_type == SCE_HEX_ADDRESSFIELD_UNKNOWN {
                        SCE_HEX_RECTYPE_UNKNOWN
                    } else {
                        SCE_HEX_RECTYPE
                    },
                ),
                (
                    2,
                    if count_ok {
                        SCE_HEX_BYTECOUNT
                    } else {
                        SCE_HEX_BYTECOUNT_WRONG
                    },
                ),
                (addr_size * 2, addr_type),
                (data_size * 2, data_type),
                (
                    2,
                    if checksum_ok {
                        SCE_HEX_CHECKSUM
                    } else {
                        SCE_HEX_CHECKSUM_WRONG
                    },
                ),
            ],
        );
    });
}

/// Intel HEX: `:` count address type data checksum.
pub fn ihex(sc: &mut Sc, _kw: &Keywords) {
    records(sc, b':', |sc, line| {
        let count = byte_at(line, 1).unwrap_or(0) as usize;
        let kind = byte_at(line, 7);
        let addr_type = match kind {
            _ if line.len() < 9 => SCE_HEX_ADDRESSFIELD_UNKNOWN,
            Some(0) => SCE_HEX_DATAADDRESS,
            Some(1..=5) => SCE_HEX_NOADDRESS,
            _ => SCE_HEX_ADDRESSFIELD_UNKNOWN,
        };
        let data_type = match kind {
            Some(0) => SCE_HEX_DATA_ODD,
            Some(1) => SCE_HEX_DATA_EMPTY,
            Some(2) | Some(4) => SCE_HEX_EXTENDEDADDRESS,
            Some(3) | Some(5) => SCE_HEX_STARTADDRESS,
            _ => SCE_HEX_DATA_UNKNOWN,
        };
        let data_size = match kind {
            Some(1) => 0,
            Some(2) | Some(4) => 2,
            Some(3) | Some(5) => 4,
            _ => count,
        };
        let counted = line.len().saturating_sub(11).div_ceil(2);
        let count_ok = line.len() >= 11 && count == counted && count == data_size;
        let checksum_ok = match (sum(line, 1, 8 + count * 2), byte_at(line, 9 + count * 2)) {
            (Some(s), Some(cs)) => s.wrapping_neg() & 0xff == cs,
            _ => false,
        };
        paint(
            sc,
            &[
                (1, SCE_HEX_RECSTART),
                (
                    2,
                    if count_ok {
                        SCE_HEX_BYTECOUNT
                    } else {
                        SCE_HEX_BYTECOUNT_WRONG
                    },
                ),
                (4, addr_type),
                (
                    2,
                    if addr_type == SCE_HEX_ADDRESSFIELD_UNKNOWN {
                        SCE_HEX_RECTYPE_UNKNOWN
                    } else {
                        SCE_HEX_RECTYPE
                    },
                ),
                (data_size * 2, data_type),
                (
                    2,
                    if checksum_ok {
                        SCE_HEX_CHECKSUM
                    } else {
                        SCE_HEX_CHECKSUM_WRONG
                    },
                ),
            ],
        );
    });
}

/// Tektronix extended HEX: `%` length type checksum address data.
pub fn tehex(sc: &mut Sc, _kw: &Keywords) {
    records(sc, b'%', |sc, line| {
        let digits = byte_at(line, 1).unwrap_or(0) as usize;
        let count_ok = digits == line.len().saturating_sub(1);
        let addr_type = match line.get(3) {
            Some(b'6') => SCE_HEX_DATAADDRESS,
            Some(b'8') => SCE_HEX_STARTADDRESS,
            _ => SCE_HEX_ADDRESSFIELD_UNKNOWN,
        };
        let checksum = || -> Option<u32> {
            let mut cs = nibble(*line.get(1)?)? + nibble(*line.get(2)?)? + nibble(*line.get(3)?)?;
            for &d in line
                .iter()
                .take(digits.min(line.len().saturating_sub(1)) + 1)
                .skip(6)
            {
                cs += nibble(d)?;
            }
            Some(cs & 0xff)
        };
        let checksum_ok = matches!((checksum(), byte_at(line, 4)), (Some(a), Some(b)) if a == b);
        paint(
            sc,
            &[
                (1, SCE_HEX_RECSTART),
                (
                    2,
                    if count_ok {
                        SCE_HEX_BYTECOUNT
                    } else {
                        SCE_HEX_BYTECOUNT_WRONG
                    },
                ),
                (
                    1,
                    if addr_type == SCE_HEX_ADDRESSFIELD_UNKNOWN {
                        SCE_HEX_RECTYPE_UNKNOWN
                    } else {
                        SCE_HEX_RECTYPE
                    },
                ),
                (
                    2,
                    if checksum_ok {
                        SCE_HEX_CHECKSUM
                    } else {
                        SCE_HEX_CHECKSUM_WRONG
                    },
                ),
                (9, addr_type),
                (digits.saturating_sub(14), SCE_HEX_DATA_ODD),
            ],
        );
    });
}
