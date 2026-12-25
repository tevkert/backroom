//! The CSV decoder of an import: `csv-core`'s tokenizer, made strict.
//!
//! `csv-core` never fails: a quote inside an unquoted cell is kept as text, text after a closing
//! quote joins the cell, and a quote left open at the end of the file just ends the cell. An
//! import must not guess, so the decoder runs its own small quote state over exactly the bytes
//! `csv-core` consumed and turns those cases into a `parse` error for the record that holds them.
//! It also counts `\n` itself, so each record knows the physical line it started on.

/// What one call to [`Decoder::next`] found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Decoded {
    /// A whole record: its first physical line and its cells.
    Record { line: u64, cells: Vec<String> },
    /// A record the import refuses as a whole, read to its end.
    Bad { line: u64, code: BadCode },
    /// The input given is used up; call again with more, or with `eof` set.
    NeedInput,
    /// The file is done.
    End,
}

/// Why a record is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BadCode {
    /// A stray quote, text after a closing quote, or a quote left open at the end of the file.
    Parse,
    /// A cell or the whole record is longer than the caps allow.
    TooLong,
}

/// The decoder's caps, lowered by tests.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Caps {
    /// The longest cell, in bytes.
    pub(crate) cell: usize,
    /// The longest record, in decoded bytes.
    pub(crate) record: usize,
    /// More cells than this are kept only as a count (the header's own cap is checked by the
    /// caller); a record with more is refused by the field-count rule.
    pub(crate) cells: usize,
}

/// The quote state the decoder keeps next to `csv-core`'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quote {
    /// Between records: terminators are skipped (blank lines).
    StartRecord,
    /// At the start of a cell.
    StartField,
    /// Inside an unquoted cell: a quote here is an error.
    Unquoted,
    /// Inside a quoted cell.
    Quoted,
    /// Just after a quote inside a quoted cell: another quote is an escaped one, a delimiter or a
    /// terminator ends the cell, anything else is an error.
    Closing,
}

const BOM: &[u8] = b"\xef\xbb\xbf";

/// A push decoder: hand it the file's bytes in any slices, take records out.
pub(crate) struct Decoder {
    reader: csv_core::Reader,
    delimiter: u8,
    caps: Caps,
    state: Quote,
    started: bool,
    /// The physical line the next byte is on (1-based).
    line: u64,
    /// The line the record being read started on.
    record_line: u64,
    cells: Vec<String>,
    cell: Vec<u8>,
    record_bytes: usize,
    extra_cells: usize,
    bad: Option<BadCode>,
    scratch: Box<[u8]>,
    done: bool,
    /// How many bytes of a leading BOM were seen, while the file's start is still being matched.
    bom: Option<usize>,
}

impl Decoder {
    pub(crate) fn new(delimiter: u8, caps: Caps) -> Self {
        let reader = csv_core::ReaderBuilder::new()
            .delimiter(delimiter)
            .quote(b'"')
            .double_quote(true)
            .quoting(true)
            .build();
        Self {
            reader,
            delimiter,
            caps,
            state: Quote::StartRecord,
            started: false,
            line: 1,
            record_line: 1,
            cells: Vec::new(),
            cell: Vec::new(),
            record_bytes: 0,
            extra_cells: 0,
            bad: None,
            scratch: vec![0; 8 * 1024].into_boxed_slice(),
            done: false,
            bom: Some(0),
        }
    }

    /// Reads from `input` until one record is whole or `input` is used up. Returns what it found
    /// and how many bytes of `input` it used. With `eof`, `input` is the file's last bytes (often
    /// none) and the decoder finishes the last record.
    pub(crate) fn next(&mut self, input: &[u8], eof: bool) -> (Decoded, usize) {
        if self.done {
            return (Decoded::End, 0);
        }
        let mut used = self.strip_bom(input, eof);
        if self.bom.is_some() {
            return (Decoded::NeedInput, used);
        }
        loop {
            let rest = &input[used..];
            if rest.is_empty() && !eof {
                return (Decoded::NeedInput, used);
            }
            if rest.is_empty() && self.state == Quote::Quoted {
                // A quote left open at the end of the file.
                self.bad.get_or_insert(BadCode::Parse);
            }
            let (result, nin, nout) = self.reader.read_field(rest, &mut self.scratch);
            self.track(&rest[..nin]);
            used += nin;
            self.take(nout);
            match result {
                csv_core::ReadFieldResult::InputEmpty | csv_core::ReadFieldResult::OutputFull => {}
                csv_core::ReadFieldResult::Field { record_end } => {
                    self.end_cell();
                    if record_end {
                        return (self.end_record(), used);
                    }
                }
                csv_core::ReadFieldResult::End => {
                    self.done = true;
                    return (Decoded::End, used);
                }
            }
        }
    }

    /// Drops one leading UTF-8 BOM, whatever slices it arrives in (`csv-core` drops it only when
    /// its first read holds all three bytes). Returns how many bytes of `input` it used.
    fn strip_bom(&mut self, input: &[u8], eof: bool) -> usize {
        let Some(mut seen) = self.bom else {
            return 0;
        };
        let mut used = 0;
        while seen < BOM.len() {
            match input.get(used) {
                Some(&byte) if byte == BOM[seen] => {
                    seen += 1;
                    used += 1;
                }
                Some(_) => break,
                None if eof => break,
                None => {
                    self.bom = Some(seen);
                    return used;
                }
            }
        }
        self.bom = None;
        if seen < BOM.len() && seen > 0 {
            // The file starts with bytes that only looked like a BOM: they are text.
            let (found, _) = self.feed(&BOM[..seen]);
            debug_assert_eq!(found, None, "two bytes that aren't a terminator end no record");
        }
        used
    }

    /// Hands `bytes` to the tokenizer outside the caller's input; returns a record it ended.
    fn feed(&mut self, bytes: &[u8]) -> (Option<Decoded>, usize) {
        let (result, nin, nout) = self.reader.read_field(bytes, &mut self.scratch);
        self.track(&bytes[..nin]);
        self.take(nout);
        if let csv_core::ReadFieldResult::Field { record_end } = result {
            self.end_cell();
            if record_end {
                return (Some(self.end_record()), nin);
            }
        }
        (None, nin)
    }

    /// Runs the decoder's own quote state over bytes `csv-core` consumed.
    fn track(&mut self, bytes: &[u8]) {
        let mut bytes = bytes;
        if !self.started {
            if !bytes.is_empty() {
                self.started = true;
            }
            // `csv-core` drops one leading BOM when its first read holds all three bytes.
            if bytes.len() >= 3 && bytes.starts_with(BOM) {
                bytes = &bytes[3..];
            }
        }
        for &byte in bytes {
            let terminator = byte == b'\n' || byte == b'\r';
            self.state = match self.state {
                Quote::StartRecord if terminator => Quote::StartRecord,
                Quote::StartRecord => {
                    self.record_line = self.line;
                    self.start_field(byte)
                }
                Quote::StartField => self.start_field(byte),
                Quote::Unquoted if byte == b'"' => {
                    self.bad.get_or_insert(BadCode::Parse);
                    Quote::Unquoted
                }
                Quote::Unquoted if byte == self.delimiter => Quote::StartField,
                Quote::Unquoted if terminator => Quote::StartRecord,
                Quote::Unquoted => Quote::Unquoted,
                Quote::Quoted if byte == b'"' => Quote::Closing,
                Quote::Quoted => Quote::Quoted,
                Quote::Closing if byte == b'"' => Quote::Quoted,
                Quote::Closing if byte == self.delimiter => Quote::StartField,
                Quote::Closing if terminator => Quote::StartRecord,
                Quote::Closing => {
                    // Text after a closing quote: `csv-core` joins it to the cell.
                    self.bad.get_or_insert(BadCode::Parse);
                    Quote::Unquoted
                }
            };
            if byte == b'\n' {
                self.line += 1;
            }
        }
    }

    fn start_field(&self, byte: u8) -> Quote {
        if byte == b'"' {
            Quote::Quoted
        } else if byte == self.delimiter {
            Quote::StartField
        } else if byte == b'\n' || byte == b'\r' {
            Quote::StartRecord
        } else {
            Quote::Unquoted
        }
    }

    /// Keeps `nout` decoded bytes of the current cell, within the caps.
    fn take(&mut self, nout: usize) {
        if nout == 0 {
            return;
        }
        self.record_bytes = self.record_bytes.saturating_add(nout);
        if self.cell.len() + nout > self.caps.cell || self.record_bytes > self.caps.record {
            self.bad.get_or_insert(BadCode::TooLong);
        }
        if self.bad.is_none() {
            self.cell.extend_from_slice(&self.scratch[..nout]);
        }
    }

    fn end_cell(&mut self) {
        let cell = std::mem::take(&mut self.cell);
        if self.bad.is_some() {
            return;
        }
        if self.cells.len() >= self.caps.cells {
            self.extra_cells += 1;
            return;
        }
        // The upload was checked as UTF-8 and cells split only at ASCII bytes, so this holds; a
        // cell that still isn't text is refused rather than guessed at.
        match String::from_utf8(cell) {
            Ok(text) => self.cells.push(text),
            Err(_) => self.bad = Some(BadCode::Parse),
        }
    }

    fn end_record(&mut self) -> Decoded {
        let line = self.record_line;
        let cells = std::mem::take(&mut self.cells);
        self.record_bytes = 0;
        let extra = std::mem::take(&mut self.extra_cells);
        match self.bad.take() {
            Some(code) => Decoded::Bad { line, code },
            None if extra > 0 => Decoded::Record {
                line,
                // One cell past the cap is enough for the caller's field-count rule to refuse it.
                cells: cells.into_iter().chain(std::iter::once(String::new())).collect(),
            },
            None => Decoded::Record { line, cells },
        }
    }
}

/// Undoes `csv_field`'s formula guard: a cell that starts with `'` followed by one of
/// `= + - @ \t \r` loses that one `'`. Text that really starts that way can't be told apart from
/// a guarded cell, so it loses its `'` too; that is the documented lossy case.
pub(crate) fn unguard(cell: String) -> String {
    let bytes = cell.as_bytes();
    if bytes.len() >= 2 && bytes[0] == b'\'' && matches!(bytes[1], b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r') {
        cell[1..].to_owned()
    } else {
        cell
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAPS: Caps = Caps {
        cell: 64 * 1024,
        record: 1024 * 1024,
        cells: 257,
    };

    /// Decodes `input` fed in slices of `step` bytes.
    fn decode_with(input: &[u8], delimiter: u8, caps: Caps, step: usize) -> Vec<Decoded> {
        let mut decoder = Decoder::new(delimiter, caps);
        let mut out = Vec::new();
        let mut at = 0;
        loop {
            let end = (at + step).min(input.len());
            let eof = end == input.len();
            let (found, used) = decoder.next(&input[at..end], eof);
            at += used;
            match found {
                Decoded::NeedInput => {}
                Decoded::End => return out,
                other => out.push(other),
            }
        }
    }

    fn decode(input: &str) -> Vec<Decoded> {
        let whole = decode_with(input.as_bytes(), b',', CAPS, usize::MAX / 2);
        // Every slicing gives the same records.
        for step in [1, 2, 3, 7] {
            assert_eq!(decode_with(input.as_bytes(), b',', CAPS, step), whole, "step {step}");
        }
        whole
    }

    fn record(line: u64, cells: &[&str]) -> Decoded {
        Decoded::Record {
            line,
            cells: cells.iter().map(|cell| (*cell).to_owned()).collect(),
        }
    }

    #[test]
    fn dialect() {
        assert_eq!(
            decode("\u{feff}a,b\r\n1,2\n\n\"x,\"\"y\"\"\nz\",3\r\n4,\n"),
            vec![
                record(1, &["a", "b"]),
                record(2, &["1", "2"]),
                record(4, &["x,\"y\"\nz", "3"]),
                record(6, &["4", ""]),
            ]
        );
        // No terminator after the last record, and a quoted empty cell.
        assert_eq!(decode("a\n\"\""), vec![record(1, &["a"]), record(2, &[""])]);
        // A BOM inside a cell is kept.
        assert_eq!(decode("a,\u{feff}b"), vec![record(1, &["a", "\u{feff}b"])]);
        // A start that only looks like a BOM is text (U+FEC0 is EF BB 80).
        assert_eq!(decode("\u{fec0}a,b"), vec![record(1, &["\u{fec0}a", "b"])]);
        assert_eq!(decode(""), vec![]);
        assert_eq!(decode("\n\r\n"), vec![]);
    }

    #[test]
    fn other_delimiters() {
        for delimiter in *b";\t" {
            let text = format!("a{0}\"b{0}c\"\n1{0}2\n", delimiter as char);
            assert_eq!(
                decode_with(text.as_bytes(), delimiter, CAPS, 3),
                vec![
                    record(1, &["a", &format!("b{}c", delimiter as char)]),
                    record(2, &["1", "2"])
                ]
            );
        }
        // A comma is just text with another delimiter.
        assert_eq!(decode_with(b"a,b;c\n", b';', CAPS, 4), vec![record(1, &["a,b", "c"])]);
    }

    #[test]
    fn stray_quotes_are_parse_errors() {
        assert_eq!(
            decode("a,b\nx\"y,1\n2,3\n"),
            vec![
                record(1, &["a", "b"]),
                Decoded::Bad {
                    line: 2,
                    code: BadCode::Parse,
                },
                record(3, &["2", "3"]),
            ]
        );
        // Text after a closing quote.
        assert_eq!(
            decode("\"a\"b,1\n2,3\n"),
            vec![
                Decoded::Bad {
                    line: 1,
                    code: BadCode::Parse,
                },
                record(2, &["2", "3"]),
            ]
        );
        // A quote left open swallows the rest of the file, and is refused at the line it opened.
        assert_eq!(
            decode("a\n\"b\nc\nd\n"),
            vec![
                record(1, &["a"]),
                Decoded::Bad {
                    line: 2,
                    code: BadCode::Parse,
                },
            ]
        );
    }

    #[test]
    fn lines_count_across_quoted_cells() {
        assert_eq!(
            decode("h\n\"1\n2\n3\"\n\nx\n"),
            vec![record(1, &["h"]), record(2, &["1\n2\n3"]), record(6, &["x"])]
        );
    }

    #[test]
    fn caps() {
        let caps = Caps {
            cell: 4,
            record: 10,
            cells: 3,
        };
        let input = b"abcd,e\nabcde,f\nabcd,abcd,abc\n1,2,3,4\nok\n";
        assert_eq!(
            decode_with(input, b',', caps, 2),
            vec![
                record(1, &["abcd", "e"]),
                Decoded::Bad {
                    line: 2,
                    code: BadCode::TooLong,
                },
                Decoded::Bad {
                    line: 3,
                    code: BadCode::TooLong,
                },
                // One cell past the cap is kept as an empty marker.
                record(4, &["1", "2", "3", ""]),
                record(5, &["ok"]),
            ]
        );
    }

    #[test]
    fn unguard_inverts_csv_field() {
        use crate::security::enforce::csv_field;
        use serde_json::json;
        // (An empty cell alone on its line is a blank line, which the dialect skips.)
        for text in [
            "=SUM(A1)",
            "-5",
            "+1",
            "@x",
            "\tx",
            "\rx",
            "plain",
            "'quoted",
            "a,\"b\"\nc",
        ] {
            let written = csv_field(json!(text));
            let decoded = decode_with(format!("{written}\n").as_bytes(), b',', CAPS, 3);
            let Decoded::Record { cells, .. } = &decoded[0] else {
                panic!("{decoded:?}")
            };
            assert_eq!(unguard(cells[0].clone()), text, "round trip of {text:?}");
        }
        // Negative numbers come back as numbers' text.
        assert_eq!(unguard(csv_field(json!(-5))), "-5");
        // The lossy case: text that really starts with `'=` loses its quote.
        assert_eq!(unguard("'=x".to_owned()), "=x");
        assert_eq!(unguard("'x".to_owned()), "'x");
    }
}
