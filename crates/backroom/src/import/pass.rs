//! The passes over an import's copy of its file: the scan (header, row count, cap) and the rows,
//! a chunk at a time.

use super::mapping::{Fields, Header, Seen};
use super::rows::{Built, build};
use super::source::{Copy, Raw, Reader};
use crate::context::{BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::wire::imports::ImportFormat;

/// What the scan found.
pub(crate) struct Scan {
    /// The CSV header, classified (`None` for JSONL).
    pub(crate) header: Option<Header>,
    /// The data records.
    pub(crate) rows: u64,
    pub(super) bindings: super::evidence::Bindings,
}

/// Reads the whole copy once: the header (CSV), whether the key column holds a value, and the
/// number of data records, refused past `max_rows` before any row is checked.
///
/// # Errors
///
/// `422` for an unreadable or refused header, or more than `max_rows` rows; `503` when the copy
/// can't be read.
pub(crate) async fn scan(
    copy: &mut Copy,
    fields: &Fields<'_>,
    format: ImportFormat,
    delimiter: u8,
    max_rows: u64,
) -> BackroomResult<Scan> {
    let mut reader = copy.reader(format, delimiter).await?;
    let head = match format {
        ImportFormat::Csv => match reader.next().await? {
            Some(record) => match record.raw {
                Raw::Cells(cells) => Some(cells),
                Raw::Bad(code) => {
                    let message = match code {
                        crate::wire::imports::ImportErrorCode::TooLong => msg!("import.too_long"),
                        _ => msg!("import.parse"),
                    };
                    return Err(BackroomError::invalid_field("file", message));
                }
                Raw::Object(_) => None,
            },
            None => return Err(BackroomError::invalid_field("file", msg!("import.empty_header"))),
        },
        _ => None,
    };
    let names: Vec<String> = head
        .iter()
        .flatten()
        .map(|cell| fields.renamed(cell).to_owned())
        .collect();
    let key_at = names.iter().position(|name| *name == fields.key);
    let more_at = names.iter().position(|name| name == "_error_code");
    let mut bindings = super::evidence::Bindings::default();
    let mut rows = 0u64;
    let mut key_filled = false;
    while let Some(record) = reader.next().await? {
        match &record.raw {
            Raw::Cells(cells) => {
                if more_at
                    .and_then(|at| cells.get(at))
                    .is_some_and(|code| code == super::mapping::MORE)
                {
                    continue;
                }
                key_filled |= key_at.and_then(|at| cells.get(at)).is_some_and(|cell| !cell.is_empty());
            }
            Raw::Object(object) if object.contains_key("_more") && fields.field("_more").is_none() => continue,
            Raw::Object(object) if fields.config.mapped() => {
                let mut seen = std::collections::BTreeMap::new();
                for (key, value) in object {
                    let name = fields.renamed(key);
                    let filled = !(value.is_null() || value.as_str() == Some(""));
                    let slot = fields.bind(key, filled);
                    bindings.note(fields, key, &slot, filled)?;
                    // JSON objects already have distinct keys. Only accepted
                    // bindings may reveal that two keys name the same field.
                    if matches!(slot, super::mapping::Slot::Refused(_)) {
                        continue;
                    }
                    let dest = fields.destination(name);
                    let bound =
                        fields.alias(key) || fields.config.binding(name).is_some() || fields.renames.contains_key(key);
                    if let Some(previous) = seen.insert(dest, bound)
                        && (bound || previous)
                    {
                        return Err(BackroomError::invalid_field(key, msg!("import.duplicate_header")));
                    }
                }
            }
            _ => {}
        }
        rows += 1;
        if rows > max_rows {
            return Err(BackroomError::invalid_field(
                "file",
                msg!("import.too_many_rows", count = max_rows),
            ));
        }
    }
    let header = match head {
        Some(cells) => {
            let header = Header::classify(fields, &cells, key_filled)?;
            for (key, slot) in cells.iter().zip(&header.slots) {
                bindings.note(fields, key, slot, true)?;
            }
            Some(header)
        }
        None => None,
    };
    Ok(Scan { header, rows, bindings })
}

/// Reads the copy's rows a chunk at a time.
pub(crate) struct Rows<'r> {
    reader: Reader<'r>,
    /// The data rows read so far.
    pub(crate) row: u64,
    /// The JSONL keys seen so far.
    pub(crate) seen: Seen,
    done: bool,
}

impl<'r> Rows<'r> {
    /// The rows of `copy`, after its header.
    ///
    /// # Errors
    ///
    /// `503` when the copy can't be read.
    pub(crate) async fn of(copy: &'r mut Copy, format: ImportFormat, delimiter: u8) -> BackroomResult<Self> {
        let mut reader = copy.reader(format, delimiter).await?;
        if format == ImportFormat::Csv {
            reader.next().await?;
        }
        Ok(Self {
            reader,
            row: 0,
            seen: Seen::default(),
            done: false,
        })
    }

    /// The next chunk: at most `rows` rows and about `bytes` decoded bytes (empty at the end).
    ///
    /// # Errors
    ///
    /// `503` when the copy can't be read.
    pub(crate) async fn chunk(
        &mut self,
        fields: &Fields<'_>,
        header: Option<&Header>,
        rows: u64,
        bytes: usize,
    ) -> BackroomResult<Vec<Built>> {
        Ok(self
            .weighed(fields, header, rows, bytes)
            .await?
            .into_iter()
            .map(|(built, _)| built)
            .collect())
    }

    /// [`Rows::chunk`], with each row's decoded bytes (a skipped line's count toward the next row).
    ///
    /// # Errors
    ///
    /// `503` when the copy can't be read.
    pub(crate) async fn weighed(
        &mut self,
        fields: &Fields<'_>,
        header: Option<&Header>,
        rows: u64,
        bytes: usize,
    ) -> BackroomResult<Vec<(Built, usize)>> {
        let mut chunk = Vec::new();
        let mut weight = 0usize;
        let mut carried = 0usize;
        while !self.done && (chunk.len() as u64) < rows && weight < bytes {
            let Some(record) = self.reader.next().await? else {
                self.done = true;
                break;
            };
            let this = record.weight();
            weight += this;
            carried += this;
            let number = self.row + 1;
            match build(fields, header, &mut self.seen, number, record) {
                Built::Skip => {}
                built => {
                    self.row = number;
                    chunk.push((built, std::mem::take(&mut carried)));
                }
            }
        }
        Ok(chunk)
    }
}
