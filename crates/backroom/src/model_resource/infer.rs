//! Layer-0 inference: `Model::META` (runtime) joined with the derive's descriptor (compile time).

use std::any::TypeId;

use laravel::model::{KeySource, ModelKey};

use super::{AdminKind, AdminModel, RelationKind};
use crate::schema::{FieldDef, FieldType};

/// The inferred resource for a model, before the resource file's patches.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Inferred {
    /// The struct's name.
    pub name: &'static str,
    /// The module that defines it.
    pub module_path: &'static str,
    /// Kebab-case plural slug (`blog-posts`).
    pub slug: String,
    /// Singular label (`Blog post`).
    pub label: String,
    /// Plural label (`Blog posts`).
    pub plural_label: String,
    /// The key column.
    pub key: &'static str,
    /// The title field.
    pub title: Option<String>,
    /// The fields, in column order.
    pub fields: Vec<FieldDef>,
    /// Column name → Rust field name.
    pub rust_fields: Vec<(&'static str, &'static str)>,
    /// Belongs-to foreign-key columns and their target models.
    pub relations: Vec<(String, TypeId)>,
    /// Whether creates can work: every column a create must set is writable.
    pub creatable: bool,
    /// The columns a create must set, shown or not.
    pub create_requires: Vec<&'static str>,
    /// `PasswordHash` columns a resource file can opt in as write-only fields: (column, nullable).
    pub password_columns: Vec<(&'static str, bool)>,
    /// Whether the model lives on a named connection (writes are then disabled).
    pub named_connection: bool,
    /// Why creates can't work: one entry per column a create must set that nothing can fill.
    /// Empty exactly when `creatable` is true.
    pub create_blockers: Vec<CreateBlocker>,
    /// The named connection the model lives on, if any.
    pub connection: Option<&'static str>,
    /// The conventional list columns (key, title, enums, bools, relations, timestamps), in column
    /// order and uncapped: the resource fills six list slots from them after its patches.
    pub list_candidates: Vec<String>,
}

/// A column a create must set that nothing can fill, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CreateBlocker {
    /// The column.
    pub column: &'static str,
    /// Why nothing fills it.
    pub blocker: Blocker,
}

/// Why nothing fills a column a create must set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Blocker {
    /// The derive has no editable field type for the column.
    Unsupported,
    /// The column's values don't decode, so its field is read-only.
    NotDecodable,
    /// The model stamps the column (`created_at`, `updated_at`).
    Stamp,
    /// The database assigns the key.
    ServerKey,
    /// The resource file removed the column's field.
    NoField,
    /// The column's field is read-only.
    ReadOnlyField,
    /// The column's field is hidden on create.
    HiddenOnCreate,
}

impl Blocker {
    /// Why, as `inspect --explain` says it.
    pub fn why(self) -> &'static str {
        match self {
            Self::Unsupported => "its type isn't editable",
            Self::NotDecodable => "it doesn't decode",
            Self::Stamp => "the model stamps it",
            Self::ServerKey => "the database assigns it",
            Self::NoField => "the resource file removed its field",
            Self::ReadOnlyField => "its field is read-only",
            Self::HiddenOnCreate => "its field is hidden on create",
        }
    }
}

/// Why `.writable()` can't open `column`: the model's own reason to keep it read-only, which no
/// resource file overrides. `None` for a timestamp the model stamps (an omitted value is still
/// stamped) and for a column only a resource file made read-only.
pub(crate) fn writable_refusal<M: AdminModel>(column: &str) -> Option<&'static str> {
    let meta = &M::META;
    let Some(field) = meta.columns.iter().find(|field| field.name == column) else {
        return Some("it isn't a column of the model");
    };
    let descriptor = M::descriptor();
    let described = descriptor
        .fields
        .iter()
        .find(|described| described.name == field.field)?;
    let key_from_input = matches!(<M::Key as ModelKey>::source(), KeySource::Input);
    if described.password {
        return Some("it's a password column; `.password()` opts it in as a write-only field");
    }
    if !described.decodable {
        return Some("its values don't decode, so a write couldn't be checked");
    }
    if column == meta.key.name() && !key_from_input {
        return Some("the database assigns the key");
    }
    None
}

const TITLE_NAMES: [&str; 5] = ["name", "title", "label", "email", "slug"];
const TEXT_NAMES: [&str; 6] = ["body", "content", "description", "notes", "bio", "summary"];

/// Infers the resource for `M`.
///
/// # Errors
///
/// Fails for models the derive can't serve yet (`#[embed]` fields).
pub fn infer<M: AdminModel>() -> Result<Inferred, String> {
    let descriptor = M::descriptor();
    let meta = &M::META;
    let key = meta.key.name();
    let key_from_input = matches!(<M::Key as ModelKey>::source(), KeySource::Input);
    let stamps: Vec<&str> = [meta.created_at.as_ref(), meta.updated_at.as_ref()]
        .into_iter()
        .flatten()
        .map(|stamp| stamp.name)
        .collect();

    let mut fields = Vec::new();
    let mut rust_fields = Vec::new();
    let mut relations = Vec::new();
    let mut creatable = true;
    let mut create_blockers = Vec::new();
    let mut create_requires = Vec::new();
    let mut password_columns = Vec::new();
    for column in meta.columns {
        if meta.columns.iter().filter(|other| other.field == column.field).count() > 1 {
            return Err(format!(
                "`{}.{}` is an `#[embed]` field, which `#[derive(Admin)]` doesn't support yet; use the `Resource` trait",
                descriptor.name, column.field
            ));
        }
        rust_fields.push((column.name, column.field));
        let is_key = column.name == key;
        if column.required || (is_key && key_from_input) {
            create_requires.push(column.name);
        }
        let Some(described) = descriptor.fields.iter().find(|field| field.name == column.field) else {
            return Err(format!(
                "`{}.{}` is a column `#[derive(Admin)]` didn't see; put the derive below `#[model]`",
                descriptor.name, column.field
            ));
        };
        let kind = if described.excluded {
            AdminKind::Excluded
        } else {
            described.kind.clone()
        };
        if described.password {
            password_columns.push((column.name, described.nullable));
            continue;
        }
        let Some(mut field_type) = kind.field_type() else {
            creatable &= !column.required;
            if column.required {
                create_blockers.push(CreateBlocker {
                    column: column.name,
                    blocker: Blocker::Unsupported,
                });
            }
            continue;
        };
        if field_type == FieldType::String && (is_text(column.name) || is_text(column.field)) {
            field_type = FieldType::Text;
        }
        let read_only = (is_key && !key_from_input) || stamps.contains(&column.name) || !described.decodable;
        let required = !read_only && (column.required || (is_key && key_from_input));
        creatable &= !(column.required && read_only);
        if column.required && read_only {
            let blocker = if !described.decodable {
                Blocker::NotDecodable
            } else if stamps.contains(&column.name) {
                Blocker::Stamp
            } else {
                Blocker::ServerKey
            };
            create_blockers.push(CreateBlocker {
                column: column.name,
                blocker,
            });
        }

        let belongs_to = column.relations.iter().find_map(|relation| {
            descriptor
                .relations
                .iter()
                .find(|described| described.field == *relation && described.kind == RelationKind::BelongsTo)
        });
        let mut field = FieldDef::new(column.name, field_type);
        if let AdminKind::Enum(options) = &kind {
            field.option_labels = options
                .iter()
                .filter(|option| option.label.is_some() || option.description.is_some())
                .cloned()
                .collect();
        }
        // The kinds' payloads, and the shapes' default caps.
        match &kind {
            AdminKind::Integer { range } => field.int_range = *range,
            AdminKind::Float => field.single_precision = M::__is_f32(column.field),
            AdminKind::Json { reason } => {
                field.raw_json_reason = reason
                    .as_deref()
                    .map(|reason| crate::fields::shape::reason_for(column.name, reason));
                if let Some(reason) = &field.raw_json_reason {
                    tracing::info!(model = descriptor.name, column = column.name, %reason, "backroom: a JSON column stays raw JSON");
                }
            }
            AdminKind::MultiSelect(shape) => {
                field.option_labels = shape
                    .options()
                    .iter()
                    .filter(|option| option.label.is_some() || option.description.is_some())
                    .cloned()
                    .collect();
            }
            _ => {}
        }
        if let Some(shape) = field.kind.shape_mut() {
            // A declared range the defaults empty is reported when the resource is built, after
            // the resource file's caps.
            let _ = crate::fields::shape::finish(shape, &crate::fields::shape::Caps::default());
        }
        if belongs_to.is_some() || !column.relations.is_empty() {
            field.label = humanize(column.name.strip_suffix("_id").unwrap_or(column.name));
        }
        field.nullable = described.nullable;
        field.read_only = read_only;
        field.stamp = stamps.contains(&column.name);
        field.required = required;
        field.help = described.doc.map(str::to_owned);
        if is_key && key_from_input {
            field.hide_on_update = true;
        }
        if let Some(relation) = belongs_to {
            relations.push((column.name.to_owned(), relation.target));
            field.filterable = true;
        }
        fields.push(field);
    }

    let title = pick_title(&fields, &rust_fields);
    let list_candidates = apply_conventions(&mut fields, key, title.as_deref(), &relations);

    let words = words(descriptor.name);
    let plural_words = pluralize(&words);
    Ok(Inferred {
        name: descriptor.name,
        module_path: descriptor.module_path,
        slug: plural_words.join("-").to_lowercase(),
        label: sentence(&words),
        plural_label: sentence(&plural_words),
        key,
        title,
        fields,
        rust_fields,
        relations,
        creatable,
        create_requires,
        password_columns,
        named_connection: meta.connection.is_some(),
        create_blockers,
        connection: meta.connection,
        list_candidates,
    })
}

/// The first of `name`, `title`, `label`, `email`, `slug` (by column or Rust field name) that is a
/// short text column.
pub(crate) fn pick_title(fields: &[FieldDef], rust_fields: &[(&'static str, &'static str)]) -> Option<String> {
    let rust_name = |column: &str| {
        rust_fields
            .iter()
            .find(|(name, _)| *name == column)
            .map(|(_, field)| *field)
    };
    TITLE_NAMES
        .iter()
        .find_map(|name| {
            fields.iter().find(|field| {
                (field.name == *name || rust_name(&field.name) == Some(*name)) && field.kind == FieldType::String
            })
        })
        .map(|field| field.name.clone())
}

/// Searchable, sortable, and filterable flags by convention; returns the conventional list columns
/// (uncapped, in column order). The key (an integer or a UUID) is searchable beside the title and
/// two more text fields, so pasting `42` finds record 42.
fn apply_conventions(
    fields: &mut [FieldDef],
    key: &str,
    title: Option<&str>,
    relations: &[(String, TypeId)],
) -> Vec<String> {
    let is_relation = |name: &str| relations.iter().any(|(column, _)| column == name);
    let mut searchable = 0;
    if let Some(field) = fields.iter_mut().find(|field| Some(field.name.as_str()) == title) {
        field.searchable = true;
        searchable += 1;
    }
    let mut candidates = Vec::new();
    for field in fields.iter_mut() {
        let name = field.name.as_str();
        let is_title = Some(name) == title;
        let dated = matches!(
            field.kind,
            FieldType::Date | FieldType::Timestamp | FieldType::Time | FieldType::DateTime
        );
        let choice = matches!(field.kind, FieldType::Enum(_) | FieldType::Bool);
        if field.kind == FieldType::String && !is_title && searchable < 3 {
            field.searchable = true;
            searchable += 1;
        }
        // A belongs-to key isn't sortable by inference: declared sortable, it sorts by its
        // target's title, which costs a subquery per row.
        field.sortable = name == key
            || is_title
            || dated
            || choice
            || (!is_relation(name) && matches!(field.kind, FieldType::Integer | FieldType::Float | FieldType::Decimal));
        field.filterable |= dated || choice;
        if name == key && matches!(field.kind, FieldType::Integer | FieldType::Uuid) {
            field.searchable = true;
        }
        let shown = (name == key || is_title || choice || is_relation(name) || field.kind == FieldType::Timestamp)
            && !matches!(field.kind, FieldType::Text | FieldType::RawJson)
            && !field.kind.is_shaped();
        field.show_in_list = shown;
        if shown {
            candidates.push(field.name.clone());
        }
    }
    candidates
}

fn is_text(name: &str) -> bool {
    TEXT_NAMES.contains(&name) || name.ends_with("_notes") || name.ends_with("_text")
}

/// `author_id` → `Author id`.
fn humanize(name: &str) -> String {
    sentence(
        &name
            .split('_')
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>(),
    )
}

/// `BlogPost` → `["Blog", "Post"]`.
fn words(name: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for ch in name.chars() {
        if ch.is_uppercase() || words.is_empty() {
            words.push(String::new());
        }
        if let Some(word) = words.last_mut() {
            word.push(ch);
        }
    }
    words
}

/// Pluralizes the last word.
fn pluralize(words: &[String]) -> Vec<String> {
    let mut words = words.to_vec();
    if let Some(last) = words.last_mut() {
        let lower = last.to_lowercase();
        let vowel_y = ["ay", "ey", "iy", "oy", "uy"].iter().any(|end| lower.ends_with(end));
        let consonant_y = lower.ends_with('y') && !vowel_y;
        *last = if consonant_y {
            format!("{}ies", &last[..last.len() - 1])
        } else if ["s", "x", "z", "ch", "sh"].iter().any(|end| lower.ends_with(end)) {
            format!("{last}es")
        } else {
            format!("{last}s")
        };
    }
    words
}

/// `["Blog", "Post"]` → `Blog post`.
fn sentence(words: &[String]) -> String {
    let joined = words.join(" ").to_lowercase();
    let mut chars = joined.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Every column's kind as `#[derive(Admin)]` sees it, whether the resource declares it
/// as a field or not, serde-skipped or not, so a policy or filter on a hidden column still binds by
/// its kind. Columns of no kind the panel knows are left out.
pub(crate) fn column_kinds<M: AdminModel>() -> std::collections::BTreeMap<String, FieldType> {
    let descriptor = M::descriptor();
    M::META
        .columns
        .iter()
        .filter_map(|column| {
            let described = descriptor.fields.iter().find(|field| field.name == column.field)?;
            Some((column.name.to_owned(), described.column_kind.field_type()?))
        })
        .collect()
}

/// The columns whose Rust field isn't `Option<T>`. A model can't load a row holding `NULL` in such
/// a column, so a list sorted by it never has to place nulls.
pub(crate) fn not_null_columns<M: AdminModel>() -> std::collections::BTreeSet<&'static str> {
    let descriptor = M::descriptor();
    M::META
        .columns
        .iter()
        .filter(|column| {
            descriptor
                .fields
                .iter()
                .find(|field| field.name == column.field)
                .is_some_and(|described| !described.nullable)
        })
        .map(|column| column.name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let plural = |name: &str| pluralize(&words(name)).join("-").to_lowercase();
        assert_eq!(plural("Article"), "articles");
        assert_eq!(plural("BlogPost"), "blog-posts");
        assert_eq!(plural("Category"), "categories");
        assert_eq!(plural("Day"), "days");
        assert_eq!(plural("Box"), "boxes");
        assert_eq!(plural("Status"), "statuses");
        assert_eq!(plural("Match"), "matches");
        assert_eq!(sentence(&words("BlogPost")), "Blog post");
        assert_eq!(humanize("author_id"), "Author id");
        assert!(is_text("body") && is_text("internal_notes") && !is_text("title"));
    }
}
