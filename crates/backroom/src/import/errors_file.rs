//! The errors file an import offers as its run's artifact: one line per row error, with the
//! record's cells, so a fixed file can be imported again as it is.
//!
//! Cells of fields the requester may not read now are written empty and named in `_redacted`.
//! Lines are added a chunk at a time, after the chunk committed, so a retried chunk adds nothing
//! twice. The file stops below the panel's artifact size with a last "more errors" line.

use futures::StreamExt;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::mapping::{ERROR_COLUMNS, Fields, Header, MORE, Slot};
use super::rows::{Echo, Failed, echoes};
use crate::AdminContext;
use crate::context::{BackroomError, BackroomResult};
use crate::files::StagedArtifact;
use crate::wire::imports::ImportFormat;

/// The errors file being written.
pub(crate) struct ErrorsFile {
    format: ImportFormat,
    delimiter: u8,
    file: Option<tokio::fs::File>,
    size: u64,
    limit: u64,
    /// Errors left out past the size limit.
    more: u64,
    /// CSV: the header columns echoed (the errors file's own columns are written fresh).
    keep: Vec<usize>,
    head: Option<String>,
    /// The room the "more errors" line may need, its newline included.
    tail: u64,
}

impl ErrorsFile {
    /// An empty errors file for a file of `format`, at most `limit` bytes.
    pub(crate) fn new(format: ImportFormat, delimiter: u8, header: Option<&Header>, limit: u64) -> Self {
        let (keep, head) = match header {
            Some(header) => {
                let keep: Vec<usize> = (0..header.names.len())
                    .filter(|&at| !ERROR_COLUMNS.contains(&header.names[at].as_str()))
                    .collect();
                let names = ERROR_COLUMNS
                    .iter()
                    .map(|name| (*name).to_owned())
                    .chain(keep.iter().map(|&at| header.echo_names[at].clone()));
                let head = join(names.map(|name| cell(&name, delimiter)), delimiter);
                (keep, Some(head))
            }
            None => (Vec::new(), None),
        };
        // The header is written with the first line, so it counts from the start.
        let size = head.as_ref().map_or(0, |head| head.len() as u64 + 1);
        let mut file = Self {
            format,
            delimiter,
            file: None,
            size,
            limit,
            more: 0,
            keep,
            head,
            tail: 0,
        };
        file.tail = file.last(u64::MAX).len() as u64 + 1;
        file
    }

    /// The line of `failed`, redacted for `ctx`'s actor now.
    pub(crate) fn line(
        &self,
        ctx: &AdminContext,
        fields: &Fields<'_>,
        header: Option<&Header>,
        failed: &Failed,
    ) -> String {
        let error = &failed.error;
        match (self.format, header) {
            (ImportFormat::Csv, Some(header)) => {
                let mut redacted = Vec::new();
                let cells: Vec<String> = self
                    .keep
                    .iter()
                    .map(|&at| {
                        let raw = match &failed.echo {
                            Echo::Cells(cells) => cells.get(at).cloned().unwrap_or_default(),
                            _ => String::new(),
                        };
                        // An ignored column that is a field (one the actor may only read) is
                        // echoed under the same rule as a written one.
                        let field = match &header.slots[at] {
                            Slot::Field { name, .. } | Slot::Match { name } => Some(name.as_str()),
                            Slot::Key { .. } => Some(fields.key.as_str()),
                            Slot::Ignored(_) => fields.field(&header.names[at]).map(|field| field.name.as_str()),
                            Slot::Version | Slot::Refused(_) => None,
                        };
                        match field {
                            Some(name)
                                if !raw.is_empty()
                                    && (!echoes(ctx, fields.field(name))
                                        || !fields.echo_lookup(ctx, &header.names[at])) =>
                            {
                                redacted.push(name.to_owned());
                                String::new()
                            }
                            _ => raw,
                        }
                    })
                    .collect();
                let fixed = [
                    error.row.to_string(),
                    error.line.to_string(),
                    error.field.clone().unwrap_or_default(),
                    error.code.as_str().to_owned(),
                    error.message.clone(),
                    redacted.join(";"),
                ];
                join(
                    fixed
                        .iter()
                        .map(|text| cell(text, self.delimiter))
                        .chain(cells.iter().map(|text| cell(text, self.delimiter))),
                    self.delimiter,
                )
            }
            _ => {
                let mut out = Map::new();
                out.insert("_row".to_owned(), json!(error.row));
                out.insert("_line".to_owned(), json!(error.line));
                out.insert(
                    "_error".to_owned(),
                    json!({ "field": error.field, "code": error.code.as_str(), "message": error.message }),
                );
                let mut redacted = Vec::new();
                let mut rest = Map::new();
                if let Echo::Object(object) = &failed.echo {
                    for (key, value) in object {
                        if matches!(key.as_str(), "_row" | "_line" | "_error" | "_redacted" | "_more") {
                            continue;
                        }
                        let name = fields.renamed(key);
                        let filled = !(value.is_null() || value.as_str() == Some(""));
                        let shown = fields.echo_lookup(ctx, name)
                            && match fields.bind(key, filled) {
                                Slot::Field { name, .. } | Slot::Match { name } => echoes(ctx, fields.field(&name)),
                                Slot::Key { .. } => echoes(ctx, fields.field(&fields.key)),
                                Slot::Ignored(_) => fields.field(name).is_none_or(|field| echoes(ctx, Some(field))),
                                Slot::Version => true,
                                Slot::Refused(_) => false,
                            };
                        if shown {
                            rest.insert(key.clone(), value.clone());
                        } else {
                            redacted.push(key.clone());
                        }
                    }
                }
                out.insert("_redacted".to_owned(), json!(redacted));
                out.extend(rest);
                Value::Object(out).to_string()
            }
        }
    }

    /// Appends the lines of a committed chunk (or of a check's chunk).
    ///
    /// # Errors
    ///
    /// `503` when the temporary file can't be written.
    pub(crate) async fn push(&mut self, lines: Vec<String>) -> BackroomResult<()> {
        for line in lines {
            let bytes = line.len() as u64 + 1;
            if self.more > 0 || self.size + bytes + self.tail > self.limit {
                self.more += 1;
                continue;
            }
            let file = match &mut self.file {
                Some(file) => file,
                None => {
                    let file = tokio::task::spawn_blocking(tempfile::tempfile)
                        .await
                        .map_err(|error| BackroomError::Internal(error.to_string()))?
                        .map_err(crate::files::ingest::no_temp_file)?;
                    let mut file = tokio::fs::File::from_std(file);
                    if let Some(head) = &self.head {
                        file.write_all(head.as_bytes())
                            .await
                            .map_err(crate::files::ingest::no_temp_file)?;
                        file.write_all(b"\n")
                            .await
                            .map_err(crate::files::ingest::no_temp_file)?;
                    }
                    self.file.insert(file)
                }
            };
            file.write_all(line.as_bytes())
                .await
                .map_err(crate::files::ingest::no_temp_file)?;
            file.write_all(b"\n")
                .await
                .map_err(crate::files::ingest::no_temp_file)?;
            self.size += bytes;
        }
        Ok(())
    }

    /// The "more errors" line for `more` left-out errors.
    fn last(&self, more: u64) -> String {
        match self.format {
            ImportFormat::Csv => {
                let mut cells = vec![String::new(); ERROR_COLUMNS.len() + self.keep.len()];
                cells[3] = MORE.to_owned();
                cells[4] = format!("… {more} more errors");
                join(cells.iter().map(|text| cell(text, self.delimiter)), self.delimiter)
            }
            _ => json!({ "_more": more }).to_string(),
        }
    }

    /// Whether the file stopped early.
    pub(crate) const fn truncated(&self) -> bool {
        self.more > 0
    }

    /// Stages the file as the run's artifact (`None` when no row failed).
    ///
    /// # Errors
    ///
    /// The staging's errors (the upload quota's `429` included); `503` when the file can't be read.
    pub(crate) async fn stage(mut self, ctx: &AdminContext) -> BackroomResult<Option<StagedArtifact>> {
        let Some(mut file) = self.file.take() else {
            return Ok(None);
        };
        if self.more > 0 {
            let last = self.last(self.more);
            file.write_all(last.as_bytes())
                .await
                .map_err(crate::files::ingest::no_temp_file)?;
            file.write_all(b"\n")
                .await
                .map_err(crate::files::ingest::no_temp_file)?;
        }
        file.flush().await.map_err(crate::files::ingest::no_temp_file)?;
        file.seek(std::io::SeekFrom::Start(0))
            .await
            .map_err(crate::files::ingest::no_temp_file)?;
        let (name, content_type) = match self.format {
            ImportFormat::Csv => ("errors.csv", "text/csv"),
            _ => ("errors.jsonl", "application/x-ndjson"),
        };
        let stream = futures::stream::unfold(Some(file), |file| async move {
            let mut file = file?;
            let mut buf = vec![0; 64 * 1024];
            match file.read(&mut buf).await {
                Ok(0) => None,
                Ok(read) => {
                    buf.truncate(read);
                    Some((Ok(bytes::Bytes::from(buf)), Some(file)))
                }
                Err(error) => Some((Err(crate::files::ingest::no_temp_file(error)), None)),
            }
        })
        .boxed();
        ctx.stage_artifact_stream(name, content_type, stream).await.map(Some)
    }
}

/// A cell as CSV writes it under `delimiter`: guarded against formulas, quoted when needed. A
/// cell read from the file with its guard (`'=x`) starts with `'`, so it isn't guarded twice, and
/// a re-import removes the one guard either way.
fn cell(text: &str, delimiter: u8) -> String {
    let text = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{text}")
    } else {
        text.to_owned()
    };
    quoted(text, delimiter)
}

fn quoted(text: String, delimiter: u8) -> String {
    if text.contains([char::from(delimiter), '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

fn join(cells: impl Iterator<Item = String>, delimiter: u8) -> String {
    cells.collect::<Vec<_>>().join(&char::from(delimiter).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::mapping::Slot;
    use crate::wire::imports::IgnoredReason;

    #[tokio::test]
    async fn the_file_stays_under_its_limit_with_a_wide_header_and_its_last_line() {
        // 256 columns: a 2.5 KB header and a "more errors" line longer than 256 bytes.
        let names: Vec<String> = (0..256).map(|n| format!("column{n:03}")).collect();
        let header = Header {
            slots: vec![Slot::Ignored(IgnoredReason::ReadOnly); names.len()],
            echo_names: names.clone(),
            names,
            columns: Vec::new(),
            ignored: Vec::new(),
            error_code: None,
        };
        let limit = 4096;
        let mut file = ErrorsFile::new(ImportFormat::Csv, b',', Some(&header), limit);
        file.push((0..200).map(|n| format!("{n},line of an error")).collect())
            .await
            .expect("written");
        assert!(file.truncated());
        let last = file.last(file.more);
        assert!(last.len() > 256, "{}", last.len());
        assert!(
            file.size + (last.len() as u64) < limit,
            "{} + {}",
            file.size,
            last.len()
        );
        let mut written = String::new();
        let mut handle = file.file.take().expect("a file");
        handle.seek(std::io::SeekFrom::Start(0)).await.expect("seek");
        handle.read_to_string(&mut written).await.expect("read");
        assert_eq!(written.len() as u64, file.size, "the size counts every byte written");
    }
}
