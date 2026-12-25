//! The import's copy of the uploaded file, and the records read back from it.
//!
//! The upload is read once, into a temporary file, while it is hashed. Every later pass reads that
//! copy, so the rows an import checks or commits are exactly the bytes it hashed, and the stored
//! object is never read twice.

use futures::StreamExt;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::csv::{BadCode, Decoded, Decoder};
use crate::context::{AdminContext, BackroomError, BackroomResult};
use crate::files::Upload;
use crate::wire::imports::{ImportErrorCode, ImportFormat};

/// The import's copy of its file.
pub(crate) struct Copy {
    file: tokio::fs::File,
    /// The SHA-256 of the bytes, in lowercase hex.
    pub(crate) sha256: String,
    /// How many bytes.
    pub(crate) size: u64,
}

impl Copy {
    /// Copies `upload` into a temporary file (removed when the copy drops), hashing it.
    ///
    /// # Errors
    ///
    /// The upload's errors (outside the run's binding, storage); `503` without a temporary file.
    pub(crate) async fn of(ctx: &AdminContext, upload: &Upload) -> BackroomResult<Self> {
        let mut stream = upload.open(ctx).await?;
        let file = tokio::task::spawn_blocking(tempfile::tempfile)
            .await
            .map_err(|error| BackroomError::Internal(error.to_string()))?
            .map_err(crate::files::ingest::no_temp_file)?;
        let mut file = tokio::fs::File::from_std(file);
        let mut hasher = Sha256::new();
        let mut size = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            hasher.update(&chunk);
            size += chunk.len() as u64;
            file.write_all(&chunk)
                .await
                .map_err(crate::files::ingest::no_temp_file)?;
        }
        file.flush().await.map_err(crate::files::ingest::no_temp_file)?;
        Ok(Self {
            file,
            sha256: hex(&hasher.finalize()),
            size,
        })
    }

    /// A reader from the copy's first byte.
    ///
    /// # Errors
    ///
    /// `503` when the copy can't be read.
    pub(crate) async fn reader(&mut self, format: ImportFormat, delimiter: u8) -> BackroomResult<Reader<'_>> {
        self.file
            .seek(std::io::SeekFrom::Start(0))
            .await
            .map_err(crate::files::ingest::no_temp_file)?;
        let caps = super::caps();
        let kind = match format {
            ImportFormat::Csv => Kind::Csv(Box::new(Decoder::new(
                delimiter,
                super::csv::Caps {
                    cell: caps.cell,
                    record: caps.record,
                    cells: super::MAX_COLUMNS,
                },
            ))),
            _ => Kind::Jsonl { line: 0, bom: true },
        };
        Ok(Reader {
            file: &mut self.file,
            buf: vec![0; 64 * 1024].into_boxed_slice(),
            start: 0,
            end: 0,
            eof: false,
            kind,
            record_cap: caps.record,
            pending: Vec::new(),
        })
    }
}

/// Scan a create file before a queued check reduces validation errors to the public run error.
///
/// # Errors
///
/// Returns resource, file and per-column validation errors.
#[cfg(feature = "testing")]
pub async fn import_scan(
    rt: &crate::PanelRuntime,
    ctx: &AdminContext,
    slug: &str,
    format: ImportFormat,
    columns: &std::collections::BTreeMap<String, String>,
    bytes: &[u8],
) -> BackroomResult<()> {
    use super::{ImportMode, mapping::Fields, pass, request};
    let res = crate::security::enforce::resource(rt, slug)?.as_ref();
    let config = request::config_of(res)?;
    let fields = Fields::of(rt, res, ctx, config, (ImportMode::Create, format), columns, None);
    let mut copy = Copy {
        file: tokio::fs::File::from_std(tempfile::tempfile().map_err(crate::files::ingest::no_temp_file)?),
        sha256: String::new(),
        size: bytes.len() as u64,
    };
    copy.file
        .write_all(bytes)
        .await
        .map_err(crate::files::ingest::no_temp_file)?;
    pass::scan(&mut copy, &fields, format, b',', config.rows_for(ctx))
        .await
        .map(|_| ())
}

pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(64), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// One record of the file, as decoded (before the header mapping).
#[derive(Debug)]
pub(crate) enum Raw {
    /// A CSV record's cells.
    Cells(Vec<String>),
    /// A JSONL line's object.
    Object(Map<String, Value>),
    /// A record refused whole: `parse` or `too_long`.
    Bad(ImportErrorCode),
}

/// A record and the physical line it starts on.
#[derive(Debug)]
pub(crate) struct Record {
    pub(crate) line: u64,
    pub(crate) raw: Raw,
}

impl Record {
    /// The record's decoded size, for the chunk budget.
    pub(crate) fn weight(&self) -> usize {
        match &self.raw {
            Raw::Cells(cells) => cells.iter().map(|cell| cell.len() + 16).sum(),
            Raw::Object(object) => object
                .iter()
                .map(|(key, value)| key.len() + value.to_string().len() + 16)
                .sum(),
            Raw::Bad(_) => 16,
        }
    }
}

enum Kind {
    Csv(Box<Decoder>),
    Jsonl { line: u64, bom: bool },
}

/// Reads records from the copy.
pub(crate) struct Reader<'a> {
    file: &'a mut tokio::fs::File,
    buf: Box<[u8]>,
    start: usize,
    end: usize,
    eof: bool,
    kind: Kind,
    record_cap: usize,
    /// A JSONL line read so far (`None` once it passed the cap: the rest is skipped).
    pending: Vec<u8>,
}

impl Reader<'_> {
    /// The next record, `None` at the end of the file.
    ///
    /// # Errors
    ///
    /// `503` when the copy can't be read.
    pub(crate) async fn next(&mut self) -> BackroomResult<Option<Record>> {
        loop {
            if self.start == self.end && !self.eof {
                self.fill().await?;
            }
            let input = &self.buf[self.start..self.end];
            let found = match &mut self.kind {
                Kind::Csv(decoder) => {
                    let (decoded, used) = decoder.next(input, self.eof);
                    self.start += used;
                    match decoded {
                        Decoded::Record { line, cells } => Some(Some(Record {
                            line,
                            raw: Raw::Cells(cells),
                        })),
                        Decoded::Bad { line, code } => Some(Some(Record {
                            line,
                            raw: Raw::Bad(match code {
                                BadCode::Parse => ImportErrorCode::Parse,
                                BadCode::TooLong => ImportErrorCode::TooLong,
                            }),
                        })),
                        Decoded::NeedInput => None,
                        Decoded::End => Some(None),
                    }
                }
                Kind::Jsonl { line, bom } => {
                    let (found, used) = jsonl(input, self.eof, &mut self.pending, line, bom, self.record_cap);
                    self.start += used;
                    found
                }
            };
            if let Some(found) = found {
                return Ok(found);
            }
        }
    }

    async fn fill(&mut self) -> BackroomResult<()> {
        let read = self
            .file
            .read(&mut self.buf)
            .await
            .map_err(crate::files::ingest::no_temp_file)?;
        self.start = 0;
        self.end = read;
        self.eof = read == 0;
        Ok(())
    }
}

/// The JSONL decoder's step: `Some(Some(record))`, `Some(None)` at the end, `None` for more input.
fn jsonl(
    input: &[u8],
    eof: bool,
    pending: &mut Vec<u8>,
    line: &mut u64,
    bom: &mut bool,
    cap: usize,
) -> (Option<Option<Record>>, usize) {
    let mut used = 0;
    loop {
        let rest = &input[used..];
        let (piece, ended) = match rest.iter().position(|&byte| byte == b'\n') {
            Some(at) => (&rest[..at], true),
            None if eof => (rest, true),
            None => (rest, false),
        };
        used += piece.len() + usize::from(ended && piece.len() < rest.len());
        // Past the cap only the length is kept: the line's text is never held whole. The first
        // line's byte-order mark isn't the line's: it doesn't count toward the cap.
        let keep = cap + 1 + if *bom { 3 } else { 0 };
        if pending.len() < keep {
            pending.extend_from_slice(&piece[..piece.len().min(keep - pending.len())]);
        }
        if !ended {
            return (None, used);
        }
        if eof && pending.is_empty() && piece.is_empty() && rest.is_empty() {
            return (Some(None), used);
        }
        *line += 1;
        let mut text = std::mem::take(pending);
        if std::mem::take(bom) && text.starts_with(b"\xef\xbb\xbf") {
            text.drain(..3);
        }
        if text.last() == Some(&b'\r') {
            text.pop();
        }
        if text.len() > cap {
            return (
                Some(Some(Record {
                    line: *line,
                    raw: Raw::Bad(ImportErrorCode::TooLong),
                })),
                used,
            );
        }
        if text.iter().all(u8::is_ascii_whitespace) {
            if eof && used >= input.len() {
                return (Some(None), used);
            }
            continue;
        }
        // A line within the byte cap can still hold half a million values: past the request
        // budget it is too long, before a tree of it is built.
        if crate::http::json_budget::over_budget(&text) {
            return (
                Some(Some(Record {
                    line: *line,
                    raw: Raw::Bad(ImportErrorCode::TooLong),
                })),
                used,
            );
        }
        let raw = match serde_json::from_slice::<Value>(&text) {
            Ok(Value::Object(object)) => Raw::Object(object),
            _ => Raw::Bad(ImportErrorCode::Parse),
        };
        return (Some(Some(Record { line: *line, raw })), used);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &[u8], slice: usize, cap: usize) -> Vec<(u64, String)> {
        let mut out = Vec::new();
        let (mut pending, mut line, mut bom) = (Vec::new(), 0, true);
        let mut at = 0;
        loop {
            let end = (at + slice).min(text.len());
            let eof = end == text.len();
            let input = &text[at..end];
            let mut used = 0;
            loop {
                let (found, n) = jsonl(&input[used..], eof, &mut pending, &mut line, &mut bom, cap);
                used += n;
                match found {
                    Some(Some(record)) => out.push((
                        record.line,
                        match record.raw {
                            Raw::Object(object) => Value::Object(object).to_string(),
                            Raw::Bad(code) => code.as_str().to_owned(),
                            Raw::Cells(_) => unreachable!(),
                        },
                    )),
                    Some(None) => return out,
                    None => break,
                }
            }
            at = end;
        }
    }

    /// A line within the byte cap that holds more values than a request may is too long, and the
    /// lines around it read as usual.
    #[test]
    fn a_line_past_the_value_budget_is_too_long() {
        let dense = format!(r#"{{"a":[{}]}}"#, vec!["0"; 100_000].join(","));
        let at = format!(r#"{{"a":[{}]}}"#, vec!["0"; 99_998].join(","));
        let text = format!("{{\"b\":1}}\n{dense}\n{at}\n{{\"c\":2}}\n");
        let found = lines(text.as_bytes(), 64 * 1024, 1024 * 1024);
        assert_eq!(found.len(), 4);
        assert_eq!(found[0], (1, r#"{"b":1}"#.to_owned()));
        assert_eq!(found[1], (2, "too_long".to_owned()));
        assert!(found[2].1.starts_with(r#"{"a":[0,"#), "{}", &found[2].1[..40]);
        assert_eq!(found[3], (4, r#"{"c":2}"#.to_owned()));
    }

    #[test]
    fn jsonl_lines() {
        let text = b"\xef\xbb\xbf{\"a\":1}\r\n\n  \n[1]\nnot json\n{\"b\":\"x\"}";
        for slice in [1, 2, 3, 7, 1024] {
            assert_eq!(
                lines(text, slice, 1024),
                vec![
                    (1, r#"{"a":1}"#.to_owned()),
                    (4, "parse".to_owned()),
                    (5, "parse".to_owned()),
                    (6, r#"{"b":"x"}"#.to_owned()),
                ],
                "slice {slice}"
            );
        }
        let long = b"{\"a\":\"0123456789\"}\n{\"b\":1}\n";
        for slice in [1, 4, 1024] {
            assert_eq!(
                lines(long, slice, 8),
                vec![(1, "too_long".to_owned()), (2, r#"{"b":1}"#.to_owned())],
                "slice {slice}"
            );
        }
        // The byte-order mark and the `\r` don't count toward the cap.
        for slice in [1, 2, 1024] {
            assert_eq!(
                lines(b"\xef\xbb\xbf{\"a\":1}\r\n", slice, 7),
                vec![(1, r#"{"a":1}"#.to_owned())],
                "slice {slice}"
            );
            assert_eq!(
                lines(b"\xef\xbb\xbf{\"a\":12}\r\n", slice, 7),
                vec![(1, "too_long".to_owned())],
                "slice {slice}"
            );
        }
        assert_eq!(lines(b"", 4, 8), vec![]);
        assert_eq!(lines(b"{}\n", 4, 8), vec![(1, "{}".to_owned())]);
    }
}
