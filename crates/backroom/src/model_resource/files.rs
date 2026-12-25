//! The file methods of [`FieldPatch`]. A child of `model_resource`, so it can use
//! `FieldPatch::with`.

use laravel::model::Column;

use super::config::{FieldPatch, Patch};
use crate::files::{FileDef, IntoAccepts};
use crate::schema::{FieldDef, FieldType, ReadGate, WriteOp};

mod sealed {
    pub trait Sealed {}
    impl Sealed for String {}
    impl Sealed for Option<String> {}

    pub trait SealedSize {}
    impl SealedSize for i64 {}
    impl SealedSize for Option<i64> {}
    impl SealedSize for i32 {}
    impl SealedSize for Option<i32> {}
    impl SealedSize for u32 {}
    impl SealedSize for Option<u32> {}
    impl SealedSize for u64 {}
    impl SealedSize for Option<u64> {}
}

/// A column that can hold a storage key: `String` or `Option<String>`. Any other column
/// type is a compile error for `.file(..)` / `.image()`.
pub trait FileColumn: sealed::Sealed {}

impl FileColumn for String {}
impl FileColumn for Option<String> {}

/// A column that can hold a file's size in bytes: an integer, or an optional one. Boot checks
/// that its range holds the field's `max_size`.
pub trait SizeColumn: sealed::SealedSize {}

impl SizeColumn for i64 {}
impl SizeColumn for Option<i64> {}
impl SizeColumn for i32 {}
impl SizeColumn for Option<i32> {}
impl SizeColumn for u32 {}
impl SizeColumn for Option<u32> {}
impl SizeColumn for u64 {}
impl SizeColumn for Option<u64> {}

/// The patch's file definition, created on first use (a setting before `.file(..)` /
/// `.image()` leaves it without `Accept`, which boot refuses).
fn def(patch: &mut Patch) -> &mut FileDef {
    patch.file.get_or_insert_with(|| FileDef::new(Vec::new()))
}

impl<M, T: FileColumn> FieldPatch<'_, M, T> {
    /// Makes the field a file field accepting `accept` (one [`Accept`](crate::files::Accept) or a
    /// list). There is no "anything" default.
    pub fn file(self, accept: impl IntoAccepts) -> Self {
        let accept = accept.into_accepts();
        self.with(|patch| def(patch).accept = accept)
    }

    /// Makes the field an image field: PNG, JPEG, GIF or WebP, shown as a picture.
    pub fn image(self) -> Self {
        self.with(|patch| {
            let def = def(patch);
            if def.accept.is_empty() {
                def.accept = FileDef::image().accept;
            }
            def.image = true;
        })
    }

    /// The disk (a name in `config.filesystems`); default: the panel's upload disk.
    pub fn disk(self, name: impl Into<String>) -> Self {
        let name = name.into();
        self.with(|patch| def(patch).disk = Some(name))
    }

    /// The key's directory under the managed namespace (default: none).
    pub fn directory(self, directory: impl Into<String>) -> Self {
        let directory = directory.into();
        self.with(|patch| def(patch).directory = directory)
    }

    /// The largest file, in bytes (default 10 MiB, at most 2 GiB).
    pub fn max_size(self, bytes: u64) -> Self {
        self.with(|patch| def(patch).max_size = bytes)
    }

    /// Replies carry the store's own URL: for images on a disk with a public origin only. Such a
    /// URL can't be revoked.
    pub fn public(self) -> Self {
        self.with(|patch| def(patch).public = true)
    }

    /// [`public`](Self::public) on a tenant-bound resource, where any tenant's file URL
    /// serves without a check; plain `.public()` there is a boot error.
    pub fn public_across_tenants(self) -> Self {
        self.with(|patch| {
            let file = def(patch);
            file.public = true;
            file.public_across_tenants = true;
        })
    }

    /// backroom never deletes this field's replaced, cleared or deleted files.
    pub fn keep_files(self) -> Self {
        self.with(|patch| def(patch).keep = true)
    }

    /// Stores the uploaded file's name in `column` (a string column of the model): its last
    /// path segment, without control characters, cut to the column's `max_length` rule (at most
    /// 255 characters) with the extension kept. A write that attaches a file sets it, a write
    /// that clears the file clears it, and nobody else writes it: the field is read-only, and
    /// reads it only where they read the file. A nullable file field needs a nullable column.
    pub fn store_original_name<N: FileColumn>(self, column: Column<M, N>) -> Self {
        self.with(|patch| patch.store_name = Some(column.name()))
    }

    /// Stores the uploaded file's size in bytes in `column` (an integer column of the model whose
    /// range holds `max_size`), as [`store_original_name`](Self::store_original_name) stores its
    /// name.
    pub fn store_size<S: SizeColumn>(self, column: Column<M, S>) -> Self {
        self.with(|patch| patch.store_size = Some(column.name()))
    }
}

/// Refuses a resource that names a column another resource over its table owns: a file whose
/// original name or size that resource stores, or a column it stores them in. The message names
/// both resources. Left unnamed, those columns are simply left out of this resource.
pub(super) fn refuse_owned<M>(
    owned: &[crate::discovery::OwnedColumns],
    options: &super::config::Options<M>,
    fields: &super::config::Fields<M>,
    filters: &[crate::filters::FilterDef],
    views: &[crate::filters::ViewDef],
) -> Result<(), String> {
    if owned.is_empty() {
        return Ok(());
    }
    // (what the resource does with the column, the column), in declaration order.
    let mut named: Vec<(&str, &str)> = Vec::new();
    for patch in &fields.patches {
        named.push(("declares the field", patch.name));
        named.extend(patch.store_name.map(|column| ("stores a file's name in", column)));
        named.extend(patch.store_size.map(|column| ("stores a file's size in", column)));
        for column in patch.sort_by.iter().flatten() {
            named.push(("sorts by", column));
        }
        named.extend(patch.sort_path.as_ref().map(|(column, _)| ("sorts by", *column)));
    }
    for computed in &fields.computed {
        named.push(("declares the field", computed.patch.name));
        named.extend(computed.reads.iter().map(|column| ("computes a field from", *column)));
        named.extend(computed.search_in.iter().map(|column| ("searches", *column)));
    }
    named.extend(fields.list.iter().flatten().map(|column| ("lists", *column)));
    named.extend(fields.export.iter().flatten().map(|column| ("exports", *column)));
    named.extend(fields.only.iter().flatten().map(|column| ("keeps", *column)));
    named.extend(
        fields
            .human_only_batch
            .iter()
            .map(|column| ("keeps to people", *column)),
    );
    named.extend(options.title.map(|column| ("titles its rows with", column)));
    named.extend(options.subtitle.map(|column| ("subtitles its rows with", column)));
    named.extend(options.search.iter().flatten().map(|column| ("searches", *column)));
    named.extend(options.sortable.iter().flatten().map(|column| ("sorts by", *column)));
    let sorts = options.default_sort.iter().chain(&options.then_sort);
    named.extend(sorts.map(|sort| ("sorts by", sort.field.as_str())));
    named.extend(
        options
            .quick_filters
            .iter()
            .flatten()
            .map(|column| ("filters by", *column)),
    );
    named.extend(options.duplicate.iter().flatten().map(|column| ("copies", *column)));
    named.extend(options.soft_deletes.map(|column| ("soft-deletes with", column)));
    named.extend(
        options
            .owned_by
            .as_ref()
            .map(|owner| ("keeps its rows' owner in", owner.column)),
    );
    for tenancy in &options.tenancy {
        if let crate::tenancy::ResourceTenancy::Column(column) = tenancy {
            named.push(("keeps its rows' tenant in", column));
        }
    }
    for reorder in &options.reorder {
        named.push(("orders rows by", reorder.column.as_str()));
        named.extend(reorder.within.as_deref().map(|column| ("orders rows within", column)));
    }
    if let Some(Ok(expr)) = &options.default_filters {
        named.extend(expr.columns().into_iter().map(|column| ("filters by", column)));
    }
    if let Some(import) = &options.import {
        named.extend(import.named_columns().into_iter().map(|column| ("imports", column)));
    }
    for filter in filters {
        let columns = filter.columns.iter().chain(&filter.reads);
        named.extend(columns.map(|column| ("filters by", column.as_str())));
    }
    for view in views {
        named.extend(view.sort.iter().map(|sort| ("sorts a view by", sort.field.as_str())));
        named.extend(
            view.list_columns
                .iter()
                .flatten()
                .map(|column| ("lists", column.as_str())),
        );
        match &view.clause {
            crate::filters::ViewClause::Static(Some(Ok(expr))) => {
                named.extend(expr.columns().into_iter().map(|column| ("filters a view by", column)));
            }
            crate::filters::ViewClause::Dynamic { reads, .. } => {
                named.extend(reads.iter().map(|column| ("filters a view by", column.as_str())));
            }
            crate::filters::ViewClause::Static(_) => {}
        }
    }
    for (what, column) in named {
        // A JSON path's column is the part before its path.
        let column = column.split_once("->").map_or(column, |(column, _)| column);
        if let Some(binding) = owned.iter().find(|binding| {
            binding
                .columns
                .iter()
                .any(|owned| owned.to_lowercase() == column.to_lowercase())
        }) {
            return Err(format!(
                "it {what} `{column}`, but `{owner}` owns that column: it stores the original name or \
                 size of its file `{file}`, so the file's column and the columns holding its name and \
                 size are `{owner}`'s alone, and other resources over the same table leave them out",
                owner = binding.owner,
                file = binding.file,
            ));
        }
    }
    Ok(())
}

/// Binds each file field's stored name and size columns: both are fields of the resource, of the
/// right kind and range, owned by one file field, filled by nothing else (`claimed` names the
/// key, soft-delete, tenant and owner columns), nullable when the file is. The bound columns
/// become read-only, read only where the file is, and filled on create when the file is required.
pub(super) fn bind_meta(patches: &[Patch], fields: &mut [FieldDef], claimed: &[&str]) -> Result<(), String> {
    let mut owners: Vec<(&str, &str)> = Vec::new();
    for patch in patches
        .iter()
        .filter(|patch| patch.store_name.is_some() || patch.store_size.is_some())
    {
        let file = patch.name;
        let Some(source) = fields
            .iter()
            .find(|field| field.name == file && matches!(field.kind, FieldType::File(_)))
            .cloned()
        else {
            return Err(format!(
                "field `{file}`: `.store_original_name(..)` and `.store_size(..)` need it to be a file field of the resource"
            ));
        };
        let FieldType::File(def) = &source.kind else {
            unreachable!("matched above");
        };
        let mut meta = crate::files::meta::FileMeta {
            name_caps: [crate::files::meta::NAME_CAP; 2],
            ..Default::default()
        };
        // Attached by every create: required, unconditionally, with nothing to fill it otherwise.
        let always_attached = source.required
            && !source.nullable
            && source.default.is_none()
            && source.server.is_none()
            && !source.is_conditional()
            && !source.hide_on_create;
        for (column, size) in [(patch.store_name, false), (patch.store_size, true)] {
            let Some(column) = column else {
                continue;
            };
            let what = if size {
                "`.store_size(..)`"
            } else {
                "`.store_original_name(..)`"
            };
            let unfit = |why: String| Err(format!("field `{file}`: {what} can't store into `{column}`: {why}"));
            if column == file {
                return unfit("it is the file's own column".to_owned());
            }
            if let Some((_, owner)) = owners.iter().find(|(taken, _)| *taken == column) {
                return unfit(format!("`{owner}` already stores into it"));
            }
            owners.push((column, file));
            if claimed.contains(&column) {
                return unfit("it is the key, or a column the kernel stamps".to_owned());
            }
            let Some(target) = fields.iter_mut().find(|field| field.name == column) else {
                return unfit("it isn't a field of the resource (removed?)".to_owned());
            };
            let kind_fits = if size {
                target.kind == FieldType::Integer
            } else {
                matches!(target.kind, FieldType::String | FieldType::Text)
            };
            let why = if !kind_fits {
                Some(
                    if size {
                        "it isn't an integer column"
                    } else {
                        "it isn't a string column"
                    }
                    .to_owned(),
                )
            } else if target.computed || target.is_relation_derived() {
                Some("it is computed or relation-derived".to_owned())
            } else if target.server.is_some() || target.default.is_some() {
                Some("it has a default or a server value".to_owned())
            } else if target.is_conditional() || target.clear_when_hidden {
                Some("it has a condition".to_owned())
            } else if !always_attached && !target.nullable {
                Some(
                    "the file isn't attached by every create (it is nullable, optional, defaulted or \
                     conditional), so the column must be nullable"
                        .to_owned(),
                )
            } else if size && !target.rules.is_empty() {
                Some("it has rules, which could refuse the size only the server stores".to_owned())
            } else if !size
                && target
                    .rules
                    .iter()
                    .any(|rule| !matches!(rule.rule, crate::schema::Rule::MaxLength(cap) if cap > 0))
            {
                Some(
                    "its rules could refuse the name only the server stores; it takes only `max_length` (at least 1)"
                        .to_owned(),
                )
            } else if size
                && !target
                    .int_range
                    .is_some_and(|(low, high)| low <= 0 && u64::try_from(high).is_ok_and(|high| high >= def.max_size))
            {
                Some(format!(
                    "its range can't hold the field's `max_size` ({} bytes); use a wider integer",
                    def.max_size
                ))
            } else {
                None
            };
            if let Some(why) = why {
                return unfit(why);
            }
            if size {
                meta.size = Some(column.to_owned());
            } else {
                meta.name = Some(column.to_owned());
                // The tightest `max_length` each write applies, whatever order the rules came in.
                for (slot, op) in [(0, WriteOp::Create), (1, WriteOp::Update)] {
                    for rule in target.rules.iter().filter(|rule| rule.applies(Some(op))) {
                        if let crate::schema::Rule::MaxLength(cap) = rule.rule {
                            meta.name_caps[slot] = meta.name_caps[slot].min(usize::try_from(cap).unwrap_or(usize::MAX));
                        }
                    }
                }
            }
            target.read_only = true;
            target.required = false;
            target.hide_on_create = true;
            target.file_meta_of = Some(file.to_owned());
            target.file_meta_fills = always_attached;
            target.human_only |= source.human_only;
            // A redacted file's name and size are redacted with it, and lose an inferred sort as
            // `.redact()` would take it (an explicit `.sortable(true)` stays a boot error).
            if source.redact_in_audit {
                target.redact_in_audit = true;
                if patches
                    .iter()
                    .all(|patch| patch.name != column || patch.sortable.is_none())
                {
                    target.sortable = false;
                }
            }
            target.read_gates.push(ReadGate {
                column: file.to_owned(),
                human_only: source.is_agent_hidden(),
                read_roles: source.read_roles.clone(),
            });
            target.read_gates.extend(source.read_gates.iter().cloned());
        }
        if let Some(field) = fields.iter_mut().find(|field| field.name == file) {
            field.file_meta = meta;
        }
    }
    Ok(())
}

/// Applies the patch's file definition to its inferred field: the kind becomes
/// [`FieldType::File`]. A file field is never sortable, filterable or searchable by inference
/// (a declared one is a boot error).
pub(super) fn apply(patch: &Patch, field: &mut FieldDef) {
    let Some(def) = &patch.file else {
        return;
    };
    if !matches!(field.kind, FieldType::String | FieldType::Text) {
        // A hand-built column type the macro let through: boot refuses it.
        field.kind = FieldType::File(FileDef {
            accept: Vec::new(),
            ..def.clone()
        });
        return;
    }
    field.kind = FieldType::File(def.clone());
    if patch.sortable.is_none() {
        field.sortable = false;
    }
    if patch.filterable.is_none() {
        field.filterable = false;
    }
    if patch.searchable.is_none() {
        field.searchable = false;
    }
}

/// Whether `name` is a file field of `fields` (title inference skips it).
pub(super) fn is_file(fields: &[FieldDef], name: &str) -> bool {
    fields
        .iter()
        .any(|field| field.name == name && matches!(field.kind, FieldType::File(_)))
}

/// Refuses `o.search(..)` / `o.sortable(..)` naming a file field: a file value is
/// never searched or sorted.
pub(super) fn check_options(
    fields: &[FieldDef],
    search: Option<&[&'static str]>,
    sortable: Option<&[&'static str]>,
) -> Result<(), String> {
    let is_file = |name: &&&str| {
        fields
            .iter()
            .any(|field| field.name == **name && matches!(field.kind, FieldType::File(_)))
    };
    if let Some(name) = search.into_iter().flatten().find(is_file) {
        return Err(format!(
            "`o.search(..)` names the file field `{name}`; a file field isn't searchable"
        ));
    }
    if let Some(name) = sortable.into_iter().flatten().find(is_file) {
        return Err(format!(
            "`o.sortable(..)` names the file field `{name}`; a file field isn't sortable"
        ));
    }
    Ok(())
}
