//! The resource-file patches: the shape caps and `.raw_json()`, each typed so it only
//! compiles where it applies.

use std::collections::{BTreeMap, HashMap};

use super::config::{FieldPatch, Patch};
use crate::fields::shape;
use crate::schema::{FieldDef, FieldType};

mod sealed {
    pub trait Items {}
    pub trait Entries {}
    pub trait Json {}
}

/// A list column (`Json<Vec<T>>`, a direct `Vec<T: JsonElement>`, and their `Option`s):
/// `min_items` / `max_items` apply. `Vec<u8>` is binary, not a list.
pub trait ItemsColumn: sealed::Items {}

impl<T> sealed::Items for laravel::db::Json<Vec<T>> {}
impl<T> ItemsColumn for laravel::db::Json<Vec<T>> {}
impl<T: laravel::db::JsonElement> sealed::Items for Vec<T> {}
impl<T: laravel::db::JsonElement> ItemsColumn for Vec<T> {}
impl<T: ItemsColumn> sealed::Items for Option<T> {}
impl<T: ItemsColumn> ItemsColumn for Option<T> {}

/// A map column (`Json<BTreeMap<String, _>>`, `Json<HashMap<String, _>>`, and their `Option`s):
/// `min_entries` / `max_entries` apply.
pub trait EntriesColumn: sealed::Entries {}

impl<V> sealed::Entries for laravel::db::Json<BTreeMap<String, V>> {}
impl<V> EntriesColumn for laravel::db::Json<BTreeMap<String, V>> {}
impl<V, S> sealed::Entries for laravel::db::Json<HashMap<String, V, S>> {}
impl<V, S> EntriesColumn for laravel::db::Json<HashMap<String, V, S>> {}
impl<T: EntriesColumn> sealed::Entries for Option<T> {}
impl<T: EntriesColumn> EntriesColumn for Option<T> {}

/// Any laravel JSON column type (`Json<T>`, `Value`, direct `Vec<T>`s, `#[derive(db::Json)]`
/// types, and their `Option`s): `.raw_json()` applies.
pub trait JsonColumn: sealed::Json {}

impl<T: laravel::model::__Json> sealed::Json for T {}
impl<T: laravel::model::__Json> JsonColumn for T {}

impl<M, T: ItemsColumn> FieldPatch<'_, M, T> {
    /// At least `n` items (intersected with the type's `#[schemars(length(min))]`; the larger
    /// minimum wins).
    pub fn min_items(self, n: u32) -> Self {
        self.with(|patch| patch.caps.min_items = Some(n))
    }

    /// At most `n` items: 1–500 for tags and repeaters (defaults 100 and 50), at most the number
    /// of options for a multi-select (its default). The smaller of this and the type's
    /// `#[schemars(length(max))]` wins.
    pub fn max_items(self, n: u32) -> Self {
        self.with(|patch| patch.caps.max_items = Some(n))
    }
}

impl<M, T: EntriesColumn> FieldPatch<'_, M, T> {
    /// At least `n` entries.
    pub fn min_entries(self, n: u32) -> Self {
        self.with(|patch| patch.caps.min_entries = Some(n))
    }

    /// At most `n` entries: 1–200, default 50.
    pub fn max_entries(self, n: u32) -> Self {
        self.with(|patch| patch.caps.max_entries = Some(n))
    }
}

impl<M, T: JsonColumn> FieldPatch<'_, M, T> {
    /// Back to the raw JSON field (a JSON text editor, no shape checks), as older releases had it.
    pub fn raw_json(self) -> Self {
        self.with(|patch| patch.raw_json = true)
    }
}

// Dependent fields.
impl<M, T> FieldPatch<'_, M, T> {
    /// Uses the field only while `when` holds on the record (a subset of the filter language, checked at boot):
    /// `.visible_when(field(Order::gift).eq(true))`. A value sent while it doesn't hold is a `422`;
    /// `.required(true)` means required while shown. Conditions read the record's columns, never
    /// SQL; for other cross-field checks, use `validate`.
    pub fn visible_when(self, when: crate::policy::Clause<M>) -> Self {
        let when = when.into_expr();
        self.with(|patch| patch.visible_when = Some(when))
    }

    /// The value can't change while `when` holds on the stored row (on create, on the
    /// new row: only the field's default goes in), such as
    /// `.readonly_when(field(Order::status).is_in(["shipped", "delivered"]))`. The same clauses as
    /// `visible_when`; sending the stored value unchanged passes.
    pub fn readonly_when(self, when: crate::policy::Clause<M>) -> Self {
        let when = when.into_expr();
        self.with(|patch| patch.readonly_when = Some(when))
    }

    /// The field needs a value while `when` holds on the row a write leaves, such as
    /// `.required_when(field(Order::status).eq("shipped"))`. Checked on create, and on an update
    /// that changes a controller or touches the field; not with `.required()`.
    pub fn required_when(self, when: crate::policy::Clause<M>) -> Self {
        let when = when.into_expr();
        self.with(|patch| patch.required_when = Some(when))
    }

    /// A belongs-to field's writable targets are only the related records `scope`
    /// matches, such as `.relatable_scope(field(Staff::active).eq(true))`: its picker lists them
    /// (`purpose=create|set`) and a write of any other key is `422`. `N` is the relation's target
    /// model (boot checks it).
    pub fn relatable_scope<N: laravel::model::Model>(self, scope: crate::policy::Clause<N>) -> Self {
        let model = crate::relations::ModelRef::of::<N>();
        let scope = scope.into_expr();
        self.with(|patch| set_scope(patch, model, scope))
    }

    /// A belongs-to field's targets are the related records whose `child` column equals
    /// this record's `parent` column: `f.field(Order::city_id).scoped_by(Order::country_id,
    /// City::country_id)`. The picker passes the form's `parent` value; a write checks the row it
    /// leaves; changing `parent` re-checks the kept key ("No longer fits ..").
    pub fn scoped_by<P, N, C>(self, parent: laravel::model::Column<M, P>, child: laravel::model::Column<N, C>) -> Self
    where
        P: OptionColumn,
        N: laravel::model::Model,
        C: OptionColumn<Value = P::Value>,
    {
        let scoped = crate::schema::ScopedBy {
            parent: parent.name().to_owned(),
            child: child.name().to_owned(),
            model: crate::relations::ModelRef::of::<N>(),
        };
        self.with(|patch| relatable(patch).scoped_by = Some(scoped))
    }

    /// A "New" button beside a belongs-to picker creates the related record in a
    /// dialog and selects it when the field may point at it.
    pub fn create_inline(self) -> Self {
        self.with(|patch| patch.create_inline = true)
    }
}

/// The patch's [`Relatable`](crate::schema::Relatable), started empty.
pub(super) fn relatable(patch: &mut Patch) -> &mut crate::schema::Relatable {
    patch.relatable.get_or_insert_with(|| crate::schema::Relatable {
        scope: None,
        scope_model: None,
        scoped_by: None,
        error: None,
    })
}

/// Records `.relatable_scope(..)`'s clause (or its error) on `patch`.
pub(super) fn set_scope(
    patch: &mut Patch,
    model: crate::relations::ModelRef,
    scope: Result<crate::security::FilterExpr, String>,
) {
    let relatable = relatable(patch);
    relatable.scope_model = Some(model);
    match scope {
        Ok(scope) => relatable.scope = Some(scope),
        Err(error) => relatable.error = Some(format!("`relatable_scope`: {error}")),
    }
}

impl<M, U> FieldPatch<'_, M, Option<U>> {
    /// A write that hides the field sets it to `null` (only on a nullable column, with
    /// `visible_when`, and with no default or server value).
    pub fn clear_when_hidden(self) -> Self {
        self.with(|patch| patch.clear_when_hidden = true)
    }
}

/// Applies `visible_when` and `clear_when_hidden` to `field`.
///
/// # Errors
///
/// The clause's own error (an array or object literal), naming the field.
pub(crate) fn apply_condition(patch: Option<&Patch>, field: &mut FieldDef) -> Result<(), String> {
    let Some(patch) = patch else {
        return Ok(());
    };
    if let Some(when) = &patch.visible_when {
        field.visible_when = Some(
            when.clone()
                .map_err(|error| format!("field `{}`: `visible_when`: {error}", field.name))?,
        );
    }
    if let Some(when) = &patch.readonly_when {
        field.readonly_when = Some(
            when.clone()
                .map_err(|error| format!("field `{}`: `readonly_when`: {error}", field.name))?,
        );
    }
    if let Some(when) = &patch.required_when {
        field.required_when = Some(
            when.clone()
                .map_err(|error| format!("field `{}`: `required_when`: {error}", field.name))?,
        );
    }
    field.clear_when_hidden |= patch.clear_when_hidden;
    Ok(())
}

/// Applies `.raw_json()` and the caps to `field` (every shaped field gets its caps, configured or
/// default).
///
/// # Errors
///
/// Boot errors 1 and 2: caps on a raw JSON field, caps out of range or emptying the range.
pub(crate) fn apply_shape(patch: Option<&Patch>, field: &mut FieldDef) -> Result<(), String> {
    let name = field.name.clone();
    let caps = patch.map(|patch| patch.caps).unwrap_or_default();
    if patch.is_some_and(|patch| patch.raw_json) {
        if caps.any() {
            return Err(format!(
                "field `{name}`: `{}` and `.raw_json()` contradict each other; keep one",
                caps.first_method()
            ));
        }
        if field.kind.is_shaped() {
            field.kind = FieldType::RawJson;
            field.option_labels.clear();
        }
        return Ok(());
    }
    match field.kind.shape_mut() {
        Some(constraints) => shape::finish(constraints, &caps).map_err(|error| format!("field `{name}`: {error}")),
        None if caps.any() => {
            let why = field
                .raw_json_reason
                .as_deref()
                .map_or_else(String::new, |reason| format!(" ({reason})"));
            Err(format!(
                "field `{name}`: `{}` goes on a list or map field, and `{name}` is raw JSON{why}",
                caps.first_method()
            ))
        }
        None => Ok(()),
    }
}

// --- Markdown, the presence toggle, and layout ------------------------------------------------

mod sealed_forms {
    pub trait Stamp {}
    pub trait Prose {}
    pub trait Integer {}
    pub trait Offered {}
}

/// A string or integer column (or an `Option` of one): `.options_with(..)` applies, and its
/// provider returns values of [`OptionColumn::Value`] (the column's type without the `Option`).
pub trait OptionColumn: sealed_forms::Offered {
    /// What the provider offers.
    type Value: serde::Serialize + 'static;
}

macro_rules! option_columns {
    ($($ty:ty),*) => {$(
        impl sealed_forms::Offered for $ty {}
        impl OptionColumn for $ty {
            type Value = $ty;
        }
        impl sealed_forms::Offered for Option<$ty> {}
        impl OptionColumn for Option<$ty> {
            type Value = $ty;
        }
    )*};
}
option_columns!(String, i64, i32, i16, i8, u32, u16, u8);

/// An integer column (`i64`, `i32`, `i16`, `i8`, `u32`, `u16`, `u8` or an `Option` of one):
/// `.choices(..)` applies.
pub trait IntegerColumn: sealed_forms::Integer {}

macro_rules! integer_columns {
    ($($ty:ty),*) => {$(
        impl sealed_forms::Integer for $ty {}
        impl IntegerColumn for $ty {}
        impl sealed_forms::Integer for Option<$ty> {}
        impl IntegerColumn for Option<$ty> {}
    )*};
}
integer_columns!(i64, i32, i16, i8, u32, u16, u8);

impl<M, T: IntegerColumn> FieldPatch<'_, M, T> {
    /// A few fixed values with labels: `.choices([(0, "Low"), (1, "Normal"), (2,
    /// "High")])`. Forms show a select, lists the label, and writes take only these values. 1 to
    /// 100 unique values with non-empty labels (checked at boot); the labels are app text.
    pub fn choices(self, choices: impl IntoIterator<Item = (i64, &'static str)>) -> Self {
        let choices: Vec<(i64, String)> = choices
            .into_iter()
            .map(|(value, label)| (value, label.to_owned()))
            .collect();
        self.with(|patch| patch.choices = Some(choices))
    }
}

impl<M, T: OptionColumn> FieldPatch<'_, M, T> {
    /// Offer choices from the declared controller values. The provider must only
    /// perform scoped reads. Writes recheck the choice when any controller changes.
    pub fn options_depends_on<P: for<'a> crate::DependentOptionsProvider<'a, T::Value>>(
        self,
        reads: impl super::ComputedReads<M>,
        provider: P,
    ) -> Self {
        let dependent = crate::draft::Dependent::new::<T::Value, P>(reads.read_names(), provider);
        self.with(|patch| patch.dependent.push(dependent))
    }

    /// The values the field takes, computed per request by `provider` (an async
    /// function of the request's context returning at most 200 `(value, label)` pairs of the
    /// column's type, without its `Option`). Forms show a select; a create, or an update that
    /// changes the value, must pick an offered one (`422` "Pick one of the offered values."). On
    /// string and integer columns (another kind doesn't compile), without `.choices`, `.labels` or
    /// a relation (boot errors); the options route (`GET /resources/{slug}/options?field=..`)
    /// answers only callers who may write the field.
    pub fn options_with<P>(self, provider: P) -> Self
    where
        P: for<'a> crate::provider::OptionsProvider<'a, T::Value>,
    {
        let provider = crate::provider::Provider::of::<T::Value, P>(provider);
        self.with(|patch| patch.options_with = Some(provider))
    }
}

/// A nullable stamp column (`Option<Timestamp>`, `Option<Date>`, `Option<DateTime>`):
/// `.toggle()` applies.
pub trait StampColumn: sealed_forms::Stamp {}

impl sealed_forms::Stamp for Option<laravel::time::Timestamp> {}
impl StampColumn for Option<laravel::time::Timestamp> {}
impl sealed_forms::Stamp for Option<laravel::time::civil::Date> {}
impl StampColumn for Option<laravel::time::civil::Date> {}
impl sealed_forms::Stamp for Option<laravel::time::civil::DateTime> {}
impl StampColumn for Option<laravel::time::civil::DateTime> {}

/// A text column (`String`, `Option<String>`): `.markdown()` applies.
pub trait ProseColumn: sealed_forms::Prose {}

impl sealed_forms::Prose for String {}
impl ProseColumn for String {}
impl sealed_forms::Prose for Option<String> {}
impl ProseColumn for Option<String> {}

impl<M, T: ProseColumn> FieldPatch<'_, M, T> {
    /// Markdown source: a Write / Preview editor in the form, safely rendered on detail pages.
    /// Implies `.text()`. The kernel validates a string, so `max_length` and `pattern` apply to
    /// the source.
    pub fn markdown(self) -> Self {
        self.with(|patch| {
            patch.markdown = true;
            patch.text = true;
        })
    }
}

impl<M, T: StampColumn> FieldPatch<'_, M, T> {
    /// A switch in the form: on stamps the browser's now (or restores the stored stamp), off sends
    /// `null`. Presentation only: the kernel, the schemas and agents see the stamp.
    pub fn toggle(self) -> Self {
        self.with(|patch| patch.toggle = true)
    }
}

impl<M, T> FieldPatch<'_, M, T> {
    /// Spans `n` of its panel's columns (1 to the panel's `columns`; default 1, or the full width
    /// for long text, Markdown, code, raw JSON, structs, repeaters and key-value fields).
    pub fn span(self, n: u8) -> Self {
        self.with(|patch| patch.span = Some(crate::fields::layout::FieldSpan::Cols(n)))
    }

    /// Spans its panel's full width.
    pub fn span_full(self) -> Self {
        self.with(|patch| patch.span = Some(crate::fields::layout::FieldSpan::Full))
    }
}

impl<M> super::config::Fields<M> {
    /// Puts the fields and panels declared in `build` in the tab `name` (the form's and the
    /// detail page's). With tabs, a field outside every tab and aside joins the first tab.
    pub fn tab(&mut self, name: impl Into<String>, build: impl FnOnce(&mut Self)) {
        let name = name.into();
        if let Some(panel) = &self.panel {
            self.layout.errors.push(if self.in_group {
                format!("`f.tab(\"{name}\")` is inside `f.group(\"{panel}\")`; a tab holds groups, so move the tab out")
            } else {
                format!("`f.tab(\"{name}\")` is inside `f.panel(\"{panel}\")`; a tab holds panels, so move the tab out")
            });
        } else if self.row.is_some() {
            self.layout.errors.push(format!(
                "`f.tab(\"{name}\")` is inside a row; a tab holds rows, so move the tab out"
            ));
        }
        if let Some(outer) = &self.tab {
            self.layout.errors.push(format!(
                "`f.tab(\"{name}\")` is inside `f.tab(\"{outer}\")`; tabs don't nest, so move it out"
            ));
        }
        self.layout.tabs.push(name.clone());
        let outer = self.tab.replace(name);
        build(self);
        self.tab = outer;
    }

    /// Two or three stacks of panels and groups side by side, each `row.stack(weight, |f| ..)`
    /// taking `weight` (1–3) shares of the width. Where the row is too narrow for its narrowest
    /// stack, the stacks sit one under the other, in order. The row's panels join the current tab.
    ///
    /// ```ignore
    /// f.row(|row| {
    ///     row.stack(3, |f| {
    ///         f.panel("Pricing", |f| { f.field(Product::price); });
    ///     });
    ///     row.stack(2, |f| {
    ///         f.panel("Inventory", |f| { f.field(Product::stock); }).columns(1);
    ///     });
    /// });
    /// ```
    pub fn row(&mut self, build: impl FnOnce(&mut FormRow<'_, M>)) {
        if self.row.is_some() {
            self.layout
                .errors
                .push("`f.row` is inside another row's stack; rows don't nest, so move it out".to_owned());
        } else if let Some(panel) = &self.panel {
            let outer = if self.in_group { "group" } else { "panel" };
            self.layout.errors.push(format!(
                "`f.row` is inside `f.{outer}(\"{panel}\")`; a row holds panels, so move it out"
            ));
        }
        self.layout.rows += 1;
        let number = self.layout.rows;
        let outer = self.row.take();
        let mut row = FormRow {
            fields: self,
            number,
            stacks: 0,
        };
        build(&mut row);
        let stacks = row.stacks;
        self.row = outer;
        if !(2..=3).contains(&stacks) {
            let fix = if stacks < 2 {
                "add stacks, or use the panels without `f.row`"
            } else {
                "move a stack's panels into another stack"
            };
            self.layout
                .errors
                .push(format!("a row has 2 or 3 stacks, and this one has {stacks}; {fix}"));
        }
    }

    /// An untitled field grid with a stable `key` (lower-case letters, digits, `-` and `_`,
    /// starting with a letter): no heading, border or collapse, wherever a main panel can go. Its
    /// fields name the key as their panel; the key is never shown or translated.
    pub fn group(&mut self, key: impl Into<String>, build: impl FnOnce(&mut Self)) -> GroupPatch<'_, M> {
        let key = key.into();
        if let Some(outer) = &self.panel {
            let kind = if self.in_group { "group" } else { "panel" };
            self.layout.errors.push(format!(
                "`f.group(\"{key}\")` is inside `f.{kind}(\"{outer}\")`; groups and panels don't nest, so move it out"
            ));
        }
        if !crate::fields::layout::is_key(&key) {
            self.layout.errors.push(crate::fields::layout::not_a_key(&key));
        }
        let index = declare_panel(&mut self.layout, &key, self.tab.as_ref(), true, self.row);
        let outer = self.panel.replace(key);
        let outer_group = std::mem::replace(&mut self.in_group, true);
        build(self);
        self.panel = outer;
        self.in_group = outer_group;
        GroupPatch {
            decl: &mut self.layout.panels[index],
            _model: std::marker::PhantomData,
        }
    }
}

/// A row being declared (`f.row(|row| ..)`): its stacks, left to right.
pub struct FormRow<'a, M> {
    fields: &'a mut super::config::Fields<M>,
    /// The row's number over the resource, from 1.
    number: usize,
    /// The stacks declared so far.
    stacks: usize,
}

impl<M> FormRow<'_, M> {
    /// A stack of panels and groups (declared in `build` with `f.panel` and `f.group`) taking
    /// `weight` (1–3) shares of the row's width.
    pub fn stack(&mut self, weight: u8, build: impl FnOnce(&mut super::config::Fields<M>)) -> &mut Self {
        let stack = u8::try_from(self.stacks).unwrap_or(u8::MAX);
        self.stacks += 1;
        if !(1..=3).contains(&weight) {
            self.fields
                .layout
                .errors
                .push(format!("a row's stack has weight {weight}; a weight is 1 to 3"));
        }
        let outer = self.fields.row.replace((self.number, stack, weight));
        build(self.fields);
        self.fields.row = outer;
        let number = self.number;
        let holds = self
            .fields
            .layout
            .panels
            .iter()
            .any(|decl| decl.row.is_some_and(|(row, at, _)| row == number && at == stack));
        if !holds {
            self.fields.layout.errors.push(format!(
                "a row's stack {stack} (counted from 0) holds no panel or group; put one in it or drop the stack"
            ));
        }
        self
    }
}

/// A group's settings (`f.group(..)`'s return value): ignoring it keeps the defaults.
pub struct GroupPatch<'a, M> {
    decl: &'a mut crate::fields::layout::PanelDecl,
    _model: std::marker::PhantomData<fn() -> M>,
}

impl<M> GroupPatch<'_, M> {
    /// Grid columns, 1–4 (default 2). Under the small breakpoint, or in a narrow stack, everything
    /// is one column.
    pub fn columns(self, n: u8) -> Self {
        self.decl.columns = Some(n);
        self
    }

    /// Edited on the create and edit forms by the extension element `tag` (declared with
    /// `Extension::element` or `Extension::lazy_module`). The element gets the group's fields
    /// through a checked form object, and the standard fields take over when it isn't ready in
    /// time, declines or breaks. Boot refuses a field kind that keeps backroom's own editor.
    pub fn form_element(self, tag: impl Into<String>) -> Self {
        self.decl.bind(tag.into());
        self
    }
}

/// A panel's settings (`f.panel(..)`'s return value): ignoring it keeps the defaults.
pub struct PanelPatch<'a, M> {
    decl: &'a mut crate::fields::layout::PanelDecl,
    _model: std::marker::PhantomData<fn() -> M>,
}

impl<'a, M> PanelPatch<'a, M> {
    pub(super) const fn new(decl: &'a mut crate::fields::layout::PanelDecl) -> Self {
        Self {
            decl,
            _model: std::marker::PhantomData,
        }
    }

    /// Grid columns, 1–4 (default 2). Under the small breakpoint, everything is one column.
    pub fn columns(self, n: u8) -> Self {
        self.decl.columns = Some(n);
        self
    }

    /// In a right-hand column on every tab (top-level panels only).
    pub fn aside(self) -> Self {
        self.decl.aside = true;
        self
    }

    /// Starts closed; a panel holding an error opens.
    pub fn collapsed(self) -> Self {
        self.decl.collapsed = true;
        self
    }

    /// Starts open and can be closed (on forms and the record page).
    pub fn collapsible(self) -> Self {
        self.decl.collapsible = true;
        self
    }

    /// Text under the panel's heading.
    pub fn description(self, text: impl Into<String>) -> Self {
        self.decl.description = Some(text.into());
        self
    }

    /// Edited on the create and edit forms by the extension element `tag` (declared with
    /// `Extension::element` or `Extension::lazy_module`). The element gets the panel's fields
    /// through a checked form object, and the standard fields take over when it isn't ready in
    /// time, declines or breaks; the heading, description and collapse stay backroom's. Boot
    /// refuses an aside and a field kind that keeps backroom's own editor.
    ///
    /// ```ignore
    /// f.panel("Pricing", |f| {
    ///     f.field(Product::price);
    ///     f.field(Product::sale_price);
    /// })
    /// .form_element("shop-pricing");
    /// ```
    pub fn form_element(self, tag: impl Into<String>) -> Self {
        self.decl.bind(tag.into());
        self
    }
}

/// Records a panel or group `name` declared in `tab` at the row place `row`; returns its index.
/// Declaring a panel again (to add fields) reuses it where it was first declared: the same tab,
/// row and stack. A second panel in another tab outside rows is one that boot refuses; one
/// across a row's boundary, a group declared twice and a group named like a panel are mistakes
/// recorded here.
pub(crate) fn declare_panel(
    layout: &mut crate::fields::layout::LayoutDecl,
    name: &str,
    tab: Option<&String>,
    group: bool,
    row: Option<(usize, u8, u8)>,
) -> usize {
    let at = |row: Option<(usize, u8, u8)>| row.map(|(row, stack, _)| (row, stack));
    if let Some(index) = layout.panels.iter().position(|panel| {
        !group && !panel.group && panel.name == name && panel.tab.as_ref() == tab && at(panel.row) == at(row)
    }) {
        return index;
    }
    if let Some(earlier) = layout.panels.iter().find(|panel| panel.name == name) {
        let mistake = match (earlier.group, group) {
            (true, true) => Some(format!("the group \"{name}\" is declared twice; declare it once")),
            (true, false) | (false, true) => Some(format!(
                "the group \"{name}\" has the same name as the panel \"{name}\"; rename one"
            )),
            (false, false) if earlier.row.is_some() || row.is_some() => Some(format!(
                "the panel \"{name}\" is declared in a row and again outside its stack; declare it once"
            )),
            (false, false) => None,
        };
        if let Some(mistake) = mistake {
            layout.errors.push(mistake);
        }
    }
    layout
        .panels
        .push(crate::fields::layout::PanelDecl::new(name, tab, group, row));
    layout.panels.len() - 1
}

/// Where a field is being declared: its tab, its panel or group, and whether that is in a row's
/// stack.
pub(crate) struct Here<'a> {
    pub(crate) tab: Option<&'a String>,
    pub(crate) panel: Option<&'a String>,
    /// `panel` is a group.
    pub(crate) group: bool,
    /// Inside `row.stack(..)`.
    pub(crate) stack: bool,
}

/// Places a patch in the tab and panel or group being declared. A repeated patch outside any
/// keeps its place; one inside another tab, panel or group is the `display_twice` mistake. A
/// field directly in a row's stack has no card to sit in, which is recorded in `errors`.
pub(crate) fn place(here: &Here<'_>, errors: &mut Vec<String>, patch: &mut Patch) {
    if here.stack && here.panel.is_none() {
        errors.push(format!(
            "field `{}` is in a row's stack outside any panel or group; put it in `f.panel(..)` or `f.group(..)`",
            patch.name
        ));
    }
    if here.tab.is_none() && here.panel.is_none() {
        return;
    }
    let now = (
        here.tab.cloned(),
        here.panel.cloned(),
        here.group && here.panel.is_some(),
    );
    match &patch.placed {
        Some(there) if *there != now => {
            let at = |(tab, panel, group): &(Option<String>, Option<String>, bool)| match (tab, panel) {
                (_, Some(panel)) if *group => format!("the group \"{panel}\""),
                (_, Some(panel)) => format!("the panel \"{panel}\""),
                (Some(tab), None) => format!("the tab \"{tab}\""),
                (None, None) => "the top level".to_owned(),
            };
            patch.placed_twice.get_or_insert(format!(
                "field `{}` is declared in {} and again in {} (`display_twice`); declare it in one place, and \
                 patch it elsewhere outside any tab or panel",
                patch.name,
                at(there),
                at(&now)
            ));
        }
        Some(_) => {}
        None => {
            patch.tab = here.tab.cloned();
            patch.panel = here.panel.cloned();
            patch.placed = Some(now);
        }
    }
}

/// Applies `.markdown()`, `.toggle()`, the span and the tab to `field`.
///
/// # Errors
///
/// Two displays, and the `display_twice` check.
pub(crate) fn apply_forms(patch: Option<&Patch>, field: &mut FieldDef) -> Result<(), String> {
    use crate::schema::Display;

    let Some(patch) = patch else {
        return Ok(());
    };
    if let Some(message) = &patch.placed_twice {
        return Err(message.clone());
    }
    if patch.markdown {
        // Every other display is a second one (they were overwritten).
        let other = match &patch.display {
            Some(Display::Code) => Some("`.code()`"),
            Some(Display::Email) => Some("`.email()`"),
            Some(Display::Url) => Some("`.url()`"),
            Some(Display::Currency { .. }) => Some("`.currency(..)`"),
            Some(Display::Badge { .. }) => Some("`.badge(..)`"),
            Some(Display::ImageUrl) => Some("`.image_url()`"),
            Some(Display::Bytes) => Some("`.bytes()`"),
            Some(Display::Compact) => Some("`.compact()`"),
            Some(Display::Relative) => Some("`.relative()`"),
            Some(Display::Progress { .. }) => Some("`.progress(..)`"),
            Some(Display::Color) => Some("`.color()`"),
            Some(Display::Markdown) | None => None,
        };
        if let Some(other) = other {
            return Err(format!(
                "field `{}`: `.markdown()` and {other} are two displays, and a field has one; keep one",
                field.name
            ));
        }
        field.display = Some(Display::Markdown);
    }
    field.toggle |= patch.toggle;
    field.editable_on_index |= patch.editable_on_index;
    if patch.span.is_some() {
        field.span = patch.span;
    }
    if let Some(tab) = &patch.tab {
        field.tab = Some(crate::fields::layout::slug(tab));
    }
    Ok(())
}
