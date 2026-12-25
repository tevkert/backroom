//! A file field's stored name and size: sibling columns of the model that the server fills from
//! the upload a write attaches (`.store_original_name(..)`, `.store_size(..)`), and clears with
//! the file. Nobody else writes them.

use serde_json::{Map, Value};

use crate::resource::ErasedResource;
use crate::schema::{FieldDef, FieldType, WriteOp};

/// The columns a file field fills with its upload's name and size.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileMeta {
    /// The column that holds the file's name.
    pub(crate) name: Option<String>,
    /// The column that holds its size in bytes.
    pub(crate) size: Option<String>,
    /// The most characters the name column takes on a create, then on an update.
    pub(crate) name_caps: [usize; 2],
}

impl FileMeta {
    /// Whether the field fills no column.
    pub(crate) fn is_empty(&self) -> bool {
        self.name.is_none() && self.size.is_none()
    }
}

/// The most characters a stored name keeps, whatever its column allows.
pub(crate) const NAME_CAP: usize = 255;

/// The stored form of a client's file name: its last path segment without control characters,
/// cut to `cap` characters with its extension kept where it fits; `"file"` when nothing is left.
pub(crate) fn stored_name(client: &str, cap: usize) -> String {
    let base = client.rsplit(['/', '\\']).next().unwrap_or(client);
    let cleaned: String = base.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return "file".chars().take(cap.max(1)).collect();
    }
    let length = cleaned.chars().count();
    if length <= cap {
        return cleaned.to_owned();
    }
    let extension = cleaned
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .filter(|extension| !extension.is_empty() && extension.chars().count() + 2 <= cap);
    match extension {
        Some(extension) => {
            let keep = cap - extension.chars().count() - 1;
            let stem: String = cleaned.chars().take(keep).collect();
            format!("{stem}.{extension}")
        }
        None => cleaned.chars().take(cap).collect(),
    }
}

/// Writes `field`'s stored name and size from an upload `(client name, bytes)`, or `NULL` into
/// both without one, into `write_data` and `effective`; returns the columns written.
pub(crate) fn fill(
    field: &FieldDef,
    op: WriteOp,
    upload: Option<(&str, i64)>,
    write_data: &mut Map<String, Value>,
    effective: &mut Map<String, Value>,
) -> Vec<String> {
    let meta = &field.file_meta;
    let mut written = Vec::new();
    let mut put = |column: &String, value: Value| {
        write_data.insert(column.clone(), value.clone());
        effective.insert(column.clone(), value);
        written.push(column.clone());
    };
    if let Some(column) = &meta.name {
        put(
            column,
            upload.map_or(Value::Null, |(name, _)| {
                let cap = meta.name_caps[usize::from(op == WriteOp::Update)];
                Value::from(stored_name(name, cap))
            }),
        );
    }
    if let Some(column) = &meta.size {
        put(column, upload.map_or(Value::Null, |(_, size)| Value::from(size)));
    }
    written
}

/// After the conditions: a file the write sets to `NULL` (sent, or cleared while hidden) takes its
/// stored name and size with it. Returns the columns written.
pub(crate) fn cleared(
    res: &dyn ErasedResource,
    write_data: &mut Map<String, Value>,
    effective: &mut Map<String, Value>,
) -> Vec<String> {
    let mut written = Vec::new();
    for field in res.fields() {
        if !matches!(field.kind, FieldType::File(_)) || field.file_meta.is_empty() {
            continue;
        }
        if write_data.get(&field.name).is_some_and(Value::is_null) {
            written.extend(fill(field, WriteOp::Update, None, write_data, effective));
        }
    }
    written
}

#[cfg(test)]
mod tests {
    use super::stored_name;

    #[test]
    fn a_stored_name_is_the_last_segment_cut_with_its_extension() {
        assert_eq!(stored_name("C:\\Users\\me\\report.pdf", 255), "report.pdf");
        assert_eq!(stored_name("a/b/\u{7}notes.txt", 255), "notes.txt");
        assert_eq!(stored_name("  ", 255), "file");
        assert_eq!(stored_name("abcdefghij.pdf", 10), "abcdef.pdf");
        assert_eq!(stored_name("abcdefghij", 4), "abcd");
        assert_eq!(stored_name("ab.verylongextension", 6), "ab.ver");
        assert_eq!(stored_name("ééééé.pdf", 7), "ééé.pdf");
    }
}
