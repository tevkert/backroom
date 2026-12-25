//! Resource screens: an extension element as the working body of a resource's list, record page,
//! create form or edit form, at the same URLs. The resource declares them (`o.screens(..)`), boot
//! checks them against its fields and extensions, and each actor's manifest carries only the
//! modes that actor can reach, with only the fields it may see.

use std::marker::PhantomData;

use serde_json::Value;

use crate::context::AdminContext;
use crate::model_resource::{IntoColumns, IntoListColumns};
use crate::resource::ErasedResource;
use crate::schema::{FieldDef, FieldType, ManyMode, RelationDerived};

/// Which body a screen replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScreenMode {
    Index,
    Detail,
    Create,
    Edit,
}

impl ScreenMode {
    pub(crate) const ALL: [Self; 4] = [Self::Index, Self::Detail, Self::Create, Self::Edit];

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Index => "index",
            Self::Detail => "detail",
            Self::Create => "create",
            Self::Edit => "edit",
        }
    }
}

/// An index screen as declared.
#[derive(Clone, Debug)]
pub(crate) struct IndexDecl {
    pub(crate) tag: String,
    pub(crate) required: Vec<&'static str>,
    pub(crate) optional: Vec<&'static str>,
    pub(crate) label: Option<String>,
}

/// A detail screen as declared.
#[derive(Clone, Debug)]
pub(crate) struct DetailDecl {
    pub(crate) tag: String,
    pub(crate) label: Option<String>,
}

/// A create or edit screen as declared: the fields it claims.
#[derive(Clone, Debug)]
pub(crate) struct FormDecl {
    pub(crate) tag: String,
    pub(crate) fields: Vec<&'static str>,
    pub(crate) label: Option<String>,
}

/// A resource's screens as declared, every declaration of a mode kept so boot can report a second
/// one.
#[derive(Clone, Debug, Default)]
#[doc(hidden)]
pub struct ScreenDecl {
    pub(crate) index: Vec<IndexDecl>,
    pub(crate) detail: Vec<DetailDecl>,
    pub(crate) create: Vec<FormDecl>,
    pub(crate) edit: Vec<FormDecl>,
}

/// No screens: what a resource that declares none answers.
pub(crate) static NONE: ScreenDecl = ScreenDecl {
    index: Vec::new(),
    detail: Vec::new(),
    create: Vec::new(),
    edit: Vec::new(),
};

impl ScreenDecl {
    pub(crate) fn is_empty(&self) -> bool {
        self.index.is_empty() && self.detail.is_empty() && self.create.is_empty() && self.edit.is_empty()
    }

    /// Each mode's tags, in declaration order.
    pub(crate) fn tags(&self, mode: ScreenMode) -> Vec<&str> {
        match mode {
            ScreenMode::Index => self.index.iter().map(|decl| decl.tag.as_str()).collect(),
            ScreenMode::Detail => self.detail.iter().map(|decl| decl.tag.as_str()).collect(),
            ScreenMode::Create => self.create.iter().map(|decl| decl.tag.as_str()).collect(),
            ScreenMode::Edit => self.edit.iter().map(|decl| decl.tag.as_str()).collect(),
        }
    }

    pub(crate) fn form(&self, mode: ScreenMode) -> Option<&FormDecl> {
        match mode {
            ScreenMode::Create => self.create.first(),
            ScreenMode::Edit => self.edit.first(),
            _ => None,
        }
    }

    /// The labels, for the catalog.
    pub(crate) fn labels(&self) -> impl Iterator<Item = &str> {
        let index = self.index.iter().filter_map(|decl| decl.label.as_deref());
        let detail = self.detail.iter().filter_map(|decl| decl.label.as_deref());
        let forms = self
            .create
            .iter()
            .chain(&self.edit)
            .filter_map(|decl| decl.label.as_deref());
        index.chain(detail).chain(forms)
    }
}

/// The builder [`Options::screens`](crate::model_resource::Options::screens) hands its closure:
/// one call per mode, each mode at most once.
pub struct Screens<M> {
    pub(crate) decl: ScreenDecl,
    _model: PhantomData<fn() -> M>,
}

impl<M> Screens<M> {
    pub(crate) fn new(decl: ScreenDecl) -> Self {
        Self {
            decl,
            _model: PhantomData,
        }
    }

    /// The list's body: element `tag` draws the current page's rows from `deps`, the fields it
    /// needs (columns or named list fields, which need not be visible columns). An actor who can't
    /// read one of them gets the table. Add fields the body can do without with `.optional(..)`.
    pub fn index(&mut self, tag: impl Into<String>, deps: impl IntoListColumns<M>) -> IndexScreenPatch<'_, M> {
        self.decl.index.push(IndexDecl {
            tag: tag.into(),
            required: deps.list_names(),
            optional: Vec::new(),
            label: None,
        });
        IndexScreenPatch {
            decl: self.decl.index.last_mut().expect("just pushed"),
            _model: PhantomData,
        }
    }

    /// The record page's Details tab: element `tag` draws the record the page reads, with what the
    /// native tab would show this actor.
    pub fn detail(&mut self, tag: impl Into<String>) -> DetailScreenPatch<'_> {
        self.decl.detail.push(DetailDecl {
            tag: tag.into(),
            label: None,
        });
        DetailScreenPatch {
            decl: self.decl.detail.last_mut().expect("just pushed"),
        }
    }

    /// The create form's body: element `tag` edits `fields` (a form element, `defineFormElement`);
    /// the form's other fields render below it as usual.
    pub fn create(&mut self, tag: impl Into<String>, fields: impl IntoColumns<M>) -> FormScreenPatch<'_> {
        Self::push_form(&mut self.decl.create, tag.into(), fields.column_names())
    }

    /// The edit form's body, as [`create`](Self::create) for the edit form.
    pub fn edit(&mut self, tag: impl Into<String>, fields: impl IntoColumns<M>) -> FormScreenPatch<'_> {
        Self::push_form(&mut self.decl.edit, tag.into(), fields.column_names())
    }

    /// A create or edit claim by name: for checks the typed builder can't write (no field, a
    /// derived one).
    #[cfg(test)]
    pub(crate) fn claim_names(&mut self, mode: ScreenMode, tag: &str, names: &[&'static str]) {
        let list = if mode == ScreenMode::Create {
            &mut self.decl.create
        } else {
            &mut self.decl.edit
        };
        Self::push_form(list, tag.to_owned(), names.to_vec());
    }

    fn push_form<'a>(list: &'a mut Vec<FormDecl>, tag: String, fields: Vec<&'static str>) -> FormScreenPatch<'a> {
        list.push(FormDecl {
            tag,
            fields,
            label: None,
        });
        FormScreenPatch {
            decl: list.last_mut().expect("just pushed"),
        }
    }
}

/// Chained on [`Screens::index`].
pub struct IndexScreenPatch<'a, M> {
    decl: &'a mut IndexDecl,
    _model: PhantomData<fn() -> M>,
}

impl<M> IndexScreenPatch<'_, M> {
    /// Fields the body draws when this actor may read them, and does without otherwise.
    pub fn optional(self, deps: impl IntoListColumns<M>) -> Self {
        self.decl.optional.extend(deps.list_names());
        self
    }

    /// The custom option's name in the list's Table switch (translated through the app catalog);
    /// "Custom view" without it.
    pub fn label(self, text: impl Into<String>) -> Self {
        self.decl.label = Some(text.into());
        self
    }
}

/// Chained on [`Screens::detail`].
pub struct DetailScreenPatch<'a> {
    decl: &'a mut DetailDecl,
}

impl DetailScreenPatch<'_> {
    /// The custom option's name in the Details tab's switch; "Custom view" without it.
    pub fn label(self, text: impl Into<String>) -> Self {
        self.decl.label = Some(text.into());
        self
    }
}

/// Chained on [`Screens::create`] and [`Screens::edit`].
pub struct FormScreenPatch<'a> {
    decl: &'a mut FormDecl,
}

impl FormScreenPatch<'_> {
    /// The screen's name (its region's label, and "Use standard fields for …"); the resource's
    /// label without it.
    pub fn label(self, text: impl Into<String>) -> Self {
        self.decl.label = Some(text.into());
        self
    }
}

// ── Boot ─────────────────────────────────────────────────────────────────────────────────────────

/// Whether `field` is a value backroom derives (computed, `via`, `count`, `sum`).
fn derived(field: &FieldDef) -> bool {
    field.computed
        || matches!(
            field.relation_derived,
            Some(RelationDerived::Via | RelationDerived::Count | RelationDerived::Sum)
        )
}

fn inline(field: &FieldDef) -> bool {
    matches!(field.kind, FieldType::Inline(_)) || field.relation_derived == Some(RelationDerived::Inline)
}

fn many_tab(field: &FieldDef) -> bool {
    matches!(&field.kind, FieldType::Many(many) if many.mode == ManyMode::Tab)
}

/// Why `field` isn't on the `mode` form of a resource keyed by `key`, if it isn't.
pub(crate) fn off_the_form(field: &FieldDef, mode: ScreenMode, key: &str) -> Option<&'static str> {
    if derived(field) {
        return Some("derived");
    }
    if many_tab(field) {
        return Some("a tab of related records");
    }
    match mode {
        ScreenMode::Create if field.hide_on_create => Some("hidden on create"),
        ScreenMode::Create if field.read_only => Some("read-only"),
        ScreenMode::Edit if field.hide_on_update => Some("hidden on edit"),
        ScreenMode::Edit if field.name == key => Some("the key"),
        _ => None,
    }
}

/// Why an index screen can't draw `field` from a list reply, if it can't.
fn unlistable(field: &FieldDef) -> Option<&'static str> {
    if field.is_write_only() {
        Some("a write-only field")
    } else if inline(field) {
        Some("an inline field")
    } else if many_tab(field) {
        Some("a tab of related records")
    } else {
        None
    }
}

/// The problems of `res`'s screen declarations that its fields alone decide (each mode's first
/// problem): a mode declared twice, unknown, repeated or unfit fields, and a partial claim of a
/// panel or group another form element edits.
pub(crate) fn problems(res: &dyn ErasedResource) -> Vec<(ScreenMode, String)> {
    check(res.screens(), res.slug(), res.fields(), &res.layout(), res.id_field())
}

/// [`problems`] for `decl` over a resource's `fields` and `layout`, keyed by `key`.
fn check(
    decl: &ScreenDecl,
    slug: &str,
    fields: &[FieldDef],
    layout: &crate::fields::layout::FormLayout,
    key: &str,
) -> Vec<(ScreenMode, String)> {
    let mut out = Vec::new();
    for mode in ScreenMode::ALL {
        let tags = decl.tags(mode);
        if tags.is_empty() {
            continue;
        }
        let site = crate::extension::Site::Screen {
            resource: slug.to_owned(),
            mode,
        };
        let problem = if tags.len() > 1 {
            Some(format!(
                "{site} is declared twice (`{}`, then `{}`); keep one `s.{}(..)`",
                tags[0],
                tags[1],
                mode.name()
            ))
        } else {
            match mode {
                ScreenMode::Index => index_problem(fields, &decl.index[0], &site),
                ScreenMode::Detail => None,
                ScreenMode::Create | ScreenMode::Edit => {
                    form_problem(fields, layout, key, decl.form(mode).expect("declared"), mode, &site)
                }
            }
        };
        if let Some(problem) = problem {
            out.push((mode, problem));
        }
    }
    out
}

fn repeated<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let mut seen: Vec<&str> = Vec::new();
    for name in names {
        if seen.contains(&name) {
            return Some(name);
        }
        seen.push(name);
    }
    None
}

fn named<'a>(fields: &'a [FieldDef], name: &str) -> Option<&'a FieldDef> {
    fields.iter().find(|field| field.name == name)
}

fn index_problem(fields: &[FieldDef], decl: &IndexDecl, site: &crate::extension::Site) -> Option<String> {
    if decl.required.is_empty() {
        return Some(format!(
            "{site} names no field; name the fields the screen draws (`.optional(..)` adds the ones it can do \
             without)"
        ));
    }
    if let Some(name) = repeated(decl.required.iter().chain(&decl.optional).copied()) {
        return Some(format!("{site} names `{name}` twice"));
    }
    for name in decl.required.iter().chain(&decl.optional) {
        let Some(field) = named(fields, name) else {
            return Some(format!("{site}: `{name}` isn't a field of the resource"));
        };
        if let Some(kind) = unlistable(field) {
            return Some(format!(
                "{site}: `{name}` is {kind}, which a list doesn't carry; draw it from the record page"
            ));
        }
    }
    None
}

fn form_problem(
    fields: &[FieldDef],
    layout: &crate::fields::layout::FormLayout,
    key: &str,
    decl: &FormDecl,
    mode: ScreenMode,
    site: &crate::extension::Site,
) -> Option<String> {
    let verb = mode.name();
    if decl.fields.is_empty() {
        return Some(format!("{site} claims no field; name the fields the screen edits"));
    }
    if let Some(name) = repeated(decl.fields.iter().copied()) {
        return Some(format!("{site} names `{name}` twice"));
    }
    for name in &decl.fields {
        let Some(field) = named(fields, name) else {
            return Some(format!(
                "{site}: `{name}` isn't a field of the resource (unknown, or excluded with `#[admin(exclude)]`)"
            ));
        };
        if let Some(why) = off_the_form(field, mode, key) {
            return Some(format!(
                "{site}: `{name}` isn't on the {verb} form ({why}); drop it from the claim"
            ));
        }
        if let Some(why) = crate::extension::member_refusal(field) {
            return Some(format!(
                "{site}: field `{name}` is {why}; leave it out of the claim and it renders below the screen"
            ));
        }
        if field
            .panel
            .as_deref()
            .and_then(|panel| layout.panel(panel))
            .is_some_and(|panel| panel.aside)
        {
            return Some(format!(
                "{site}: `{name}` is in the aside, which shows read-only values beside the form; leave it out \
                 of the claim"
            ));
        }
    }
    // A panel or group another form element edits is claimed whole or not at all: the element's
    // choice of editor can't be split between two owners.
    for (panel, tag) in crate::extension::form_elements(layout) {
        let members: Vec<&FieldDef> = fields
            .iter()
            .filter(|field| {
                field.panel.as_deref() == Some(panel.name.as_str()) && off_the_form(field, mode, key).is_none()
            })
            .collect();
        let claimed = members.iter().find(|field| decl.fields.contains(&field.name.as_str()));
        let left = members.iter().find(|field| !decl.fields.contains(&field.name.as_str()));
        if let (Some(claimed), Some(left)) = (claimed, left) {
            let what = if panel.group {
                format!("group `{}`", panel.name)
            } else {
                format!("panel \"{}\"", panel.name)
            };
            return Some(format!(
                "{site} claims `{}` but not `{}` of the {what}, which `{tag}` edits; claim all of its fields or \
                 none",
                claimed.name, left.name
            ));
        }
    }
    None
}

// ── The manifest ─────────────────────────────────────────────────────────────────────────────────

/// The names of the `mode` form's fields in `fields` (the manifest's projected schemas), as the
/// SPA's resource form lists them: shown in that mode, not a tab of related records, and writable
/// in that mode, or (on edit) shown disabled, or (on create) a value with a default in an aside of
/// `layout`; never the key on edit.
pub(crate) fn form_fields(
    fields: &[crate::wire::manifest::FieldSchema],
    layout: &crate::fields::layout::FormLayout,
    mode: ScreenMode,
    id_field: &str,
) -> Vec<String> {
    let create = mode == ScreenMode::Create;
    fields
        .iter()
        .filter_map(|schema| {
            let hints = &schema.admin;
            let name = &hints.name;
            let hidden = if create {
                hints.hide_on_create
            } else {
                hints.hide_on_update
            };
            if hidden == Some(true)
                || hints
                    .many
                    .as_ref()
                    .is_some_and(|many| many.mode == crate::schema::ManyMode::Tab)
                || (!create && name == id_field)
            {
                return None;
            }
            let writable = if create {
                hints.writable_on_create
            } else {
                hints.writable_on_update
            };
            let in_aside = hints
                .panel
                .as_deref()
                .and_then(|name| layout.panel(name))
                .is_some_and(|panel| panel.aside);
            let readable = hints.write_only != Some(true);
            let shown = writable || (readable && (!create || (in_aside && schema.schema.contains_key("default"))));
            shown.then(|| name.to_owned())
        })
        .collect()
}

/// Why an actor gets no index screen, if it gets none.
fn index_omitted(
    res: &dyn ErasedResource,
    decl: &IndexDecl,
    ctx: &AdminContext,
    availability: &crate::relations::Availability,
) -> Option<String> {
    let reads = |name: &str| {
        res.field(name)
            .is_some_and(|field| availability.reads(&ctx.actor, field))
    };
    let key = res.id_field();
    if !reads(key) {
        return Some(format!("this actor can't read the key field `{key}`"));
    }
    decl.required
        .iter()
        .find(|name| !reads(name))
        .map(|name| format!("requires `{name}`, which this actor can't read"))
}

/// What `ctx`'s actor gets of `res`'s screens, before serialization: only the modes it can reach,
/// with only the fields it may see. Nothing on a panel without a web path, which has no pages to
/// draw them in.
pub(crate) fn project(
    runtime: &crate::PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    fields: &[crate::wire::manifest::FieldSchema],
    availability: &crate::relations::Availability,
    abilities: &crate::security::enforce::Abilities,
) -> Option<crate::wire::manifest::ResourceScreens> {
    use crate::wire::manifest::{DetailScreenEntry, FormScreenEntry, IndexScreenEntry, ResourceScreens};
    let decl = res.screens();
    if decl.is_empty() || runtime.web_path().is_none() {
        return None;
    }
    let reads = |name: &str| {
        res.field(name)
            .is_some_and(|field| availability.reads(&ctx.actor, field))
    };
    let index = decl.index.first().and_then(|decl| {
        if index_omitted(res, decl, ctx, availability).is_some() {
            return None;
        }
        let fields = decl
            .required
            .iter()
            .chain(decl.optional.iter().filter(|name| reads(name)))
            .map(|name| (*name).to_owned())
            .collect();
        Some(IndexScreenEntry {
            tag: decl.tag.clone(),
            label: decl.label.clone(),
            fields,
        })
    });
    let detail = decl
        .detail
        .first()
        .filter(|_| abilities.get)
        .map(|decl| DetailScreenEntry {
            tag: decl.tag.clone(),
            label: decl.label.clone(),
        });
    let layout = res.layout();
    let form = |mode: ScreenMode, allowed: bool| {
        let decl = decl.form(mode).filter(|_| allowed)?;
        let shown = form_fields(fields, &layout, mode, res.id_field());
        let claimed: Vec<String> = decl
            .fields
            .iter()
            .filter(|name| shown.iter().any(|shown| shown == *name))
            .map(|name| (*name).to_owned())
            .collect();
        (!claimed.is_empty()).then(|| FormScreenEntry {
            tag: decl.tag.clone(),
            label: decl.label.clone(),
            fields: claimed,
        })
    };
    let screens = ResourceScreens {
        index,
        detail,
        create: form(ScreenMode::Create, abilities.create),
        edit: form(ScreenMode::Edit, abilities.update),
    };
    let any = screens.index.is_some() || screens.detail.is_some() || screens.create.is_some() || screens.edit.is_some();
    any.then_some(screens)
}

/// `inspect`'s view of `res`'s screens for `ctx`'s actor: each declared mode's effective
/// descriptor, or why it is omitted, with the optional fields dropped and a form's native
/// remainder.
pub(crate) async fn inspect(
    runtime: &crate::PanelRuntime,
    ctx: &AdminContext,
    res: &dyn ErasedResource,
    availability: &crate::relations::Availability,
) -> Option<Value> {
    use serde_json::json;
    let decl = res.screens();
    if decl.is_empty() {
        return None;
    }
    let fields = crate::schema::record_fields(runtime, ctx, res, availability).await;
    let abilities = crate::security::enforce::abilities(res, ctx).await;
    let projected = project(runtime, ctx, res, &fields, availability, &abilities);
    let headless = runtime.web_path().is_none();
    let omitted = |why: String| json!({ "omitted": why });
    let mut out = serde_json::Map::new();
    if let Some(index) = decl.index.first() {
        let value = match projected.as_ref().and_then(|screens| screens.index.as_ref()) {
            Some(entry) => {
                let dropped: Vec<&str> = index
                    .optional
                    .iter()
                    .copied()
                    .filter(|name| !entry.fields.iter().any(|kept| kept == name))
                    .collect();
                let mut value = json!({ "tag": entry.tag, "fields": entry.fields });
                if let Some(label) = &entry.label {
                    value["label"] = json!(label);
                }
                if !dropped.is_empty() {
                    value["dropped"] = json!(dropped);
                }
                value
            }
            None if headless => omitted("headless panel".to_owned()),
            None => omitted(
                index_omitted(res, index, ctx, availability).unwrap_or_else(|| "this actor gets the table".to_owned()),
            ),
        };
        out.insert("index".to_owned(), value);
    }
    if !decl.detail.is_empty() {
        let value = match projected.as_ref().and_then(|screens| screens.detail.as_ref()) {
            Some(entry) => {
                let mut value = json!({ "tag": entry.tag });
                if let Some(label) = &entry.label {
                    value["label"] = json!(label);
                }
                value
            }
            None if headless => omitted("headless panel".to_owned()),
            None => omitted("this actor may not open records".to_owned()),
        };
        out.insert("detail".to_owned(), value);
    }
    for (mode, entry, allowed) in [
        (
            ScreenMode::Create,
            projected.as_ref().and_then(|screens| screens.create.as_ref()),
            abilities.create,
        ),
        (
            ScreenMode::Edit,
            projected.as_ref().and_then(|screens| screens.edit.as_ref()),
            abilities.update,
        ),
    ] {
        if decl.form(mode).is_none() {
            continue;
        }
        let value = match entry {
            Some(entry) => {
                let native: Vec<String> = form_fields(&fields, &res.layout(), mode, res.id_field())
                    .into_iter()
                    .filter(|name| !entry.fields.contains(name))
                    .collect();
                let mut value = json!({ "tag": entry.tag, "fields": entry.fields, "native": native });
                if let Some(label) = &entry.label {
                    value["label"] = json!(label);
                }
                value
            }
            None if headless => omitted("headless panel".to_owned()),
            None if !allowed => omitted(format!(
                "this actor may not {}",
                if mode == ScreenMode::Create { "create" } else { "update" }
            )),
            None => omitted(format!("no claimed field is on this actor's {} form", mode.name())),
        };
        out.insert(mode.name().to_owned(), value);
    }
    Some(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::layout::{FormLayout, FormPanel};
    use crate::schema::{FieldType, ManyDef};

    struct Model;

    fn field(name: &str) -> FieldDef {
        FieldDef::new(name, FieldType::String)
    }

    fn in_panel(name: &str, panel: &str) -> FieldDef {
        let mut field = field(name);
        field.panel = Some(panel.to_owned());
        field
    }

    fn fields() -> Vec<FieldDef> {
        let secret = FieldDef::new("secret", FieldType::Password);
        let mut lines = field("lines");
        lines.relation_derived = Some(RelationDerived::Inline);
        let mut tags = FieldDef::new(
            "tags",
            FieldType::Many(ManyDef {
                target_resource: "tags".to_owned(),
                display_field: "name".to_owned(),
                mode: ManyMode::Tab,
                max_items: 10,
                pivot: Vec::new(),
                columns: Vec::new(),
            }),
        );
        tags.hide_on_create = true;
        let mut shout = field("shout");
        shout.computed = true;
        let mut made = field("made");
        made.hide_on_create = true;
        let mut stamp = field("stamp");
        stamp.read_only = true;
        let mut kept = field("kept");
        kept.hide_on_update = true;
        let mut sale = in_panel("sale", "Pricing");
        sale.hide_on_create = true;
        vec![
            field("id"),
            field("title"),
            field("status"),
            secret,
            lines,
            tags,
            shout,
            made,
            stamp,
            kept,
            in_panel("side", "Side"),
            in_panel("price", "Pricing"),
            sale,
            in_panel("code", "meta"),
            in_panel("region", "meta"),
        ]
    }

    fn layout() -> FormLayout {
        FormLayout::new(
            Vec::new(),
            vec![
                FormPanel::new("Side").aside(true),
                FormPanel::new("Pricing").form_element("ext-pricing"),
                FormPanel::group("meta").form_element("ext-meta"),
            ],
        )
    }

    fn problems_of(build: impl FnOnce(&mut Screens<Model>)) -> Vec<String> {
        let mut screens = Screens::<Model>::new(ScreenDecl::default());
        build(&mut screens);
        check(&screens.decl, "rows", &fields(), &layout(), "id")
            .into_iter()
            .map(|(_, problem)| problem)
            .collect()
    }

    fn index(screens: &mut Screens<Model>, required: &[&'static str], optional: &[&'static str]) {
        screens.decl.index.push(IndexDecl {
            tag: "ext-board".to_owned(),
            required: required.to_vec(),
            optional: optional.to_vec(),
            label: None,
        });
    }

    #[test]
    fn index_fields_must_be_fields_a_list_carries() {
        assert!(problems_of(|s| index(s, &["title", "shout"], &["status"])).is_empty());
        let site = "index screen of resource `rows`";
        for (required, optional, problem) in [
            (
                &[][..],
                &[][..],
                format!("{site} names no field; name the fields the screen draws"),
            ),
            (&["title"], &["title"], format!("{site} names `title` twice")),
            (&["title", "title"], &[], format!("{site} names `title` twice")),
            (
                &["title"],
                &["nope"],
                format!("{site}: `nope` isn't a field of the resource"),
            ),
            (
                &["secret"],
                &[],
                format!(
                    "{site}: `secret` is a write-only field, which a list doesn't carry; draw it from the record page"
                ),
            ),
            (
                &["lines"],
                &[],
                format!("{site}: `lines` is an inline field, which a list doesn't carry"),
            ),
            (
                &["tags"],
                &[],
                format!("{site}: `tags` is a tab of related records, which a list doesn't carry"),
            ),
        ] {
            let found = problems_of(|s| index(s, required, optional));
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].starts_with(&problem), "{problem} in {found:?}");
        }
    }

    #[test]
    fn a_mode_declared_twice_is_one_problem() {
        let found = problems_of(|s| {
            s.detail("ext-a");
            s.detail("ext-b");
        });
        assert_eq!(
            found,
            ["detail screen of resource `rows` is declared twice (`ext-a`, then `ext-b`); keep one `s.detail(..)`"]
        );
    }

    #[test]
    fn claims_are_form_fields_of_their_mode() {
        let create = "create screen of resource `rows`";
        let edit = "edit screen of resource `rows`";
        assert!(problems_of(|s| s.claim_names(ScreenMode::Create, "ext-c", &["title", "status", "kept"])).is_empty());
        assert!(problems_of(|s| s.claim_names(ScreenMode::Edit, "ext-c", &["title", "made", "stamp"])).is_empty());
        for (mode, names, problem) in [
            (
                ScreenMode::Create,
                &[][..],
                format!("{create} claims no field; name the fields the screen edits"),
            ),
            (
                ScreenMode::Create,
                &["title", "title"],
                format!("{create} names `title` twice"),
            ),
            (
                ScreenMode::Create,
                &["nope"],
                format!(
                    "{create}: `nope` isn't a field of the resource (unknown, or excluded with `#[admin(exclude)]`)"
                ),
            ),
            (
                ScreenMode::Create,
                &["made"],
                format!("{create}: `made` isn't on the create form (hidden on create); drop it from the claim"),
            ),
            (
                ScreenMode::Create,
                &["stamp"],
                format!("{create}: `stamp` isn't on the create form (read-only)"),
            ),
            (
                ScreenMode::Create,
                &["shout"],
                format!("{create}: `shout` isn't on the create form (derived)"),
            ),
            (
                ScreenMode::Edit,
                &["id"],
                format!("{edit}: `id` isn't on the edit form (the key)"),
            ),
            (
                ScreenMode::Edit,
                &["kept"],
                format!("{edit}: `kept` isn't on the edit form (hidden on edit)"),
            ),
            (
                ScreenMode::Edit,
                &["tags"],
                format!("{edit}: `tags` isn't on the edit form (a tab of related records)"),
            ),
            (
                ScreenMode::Edit,
                &["secret"],
                format!(
                    "{edit}: field `secret` is a password, which keeps backroom's write-only input; leave it out of the \
                     claim and it renders below the screen"
                ),
            ),
            (
                ScreenMode::Edit,
                &["lines"],
                format!("{edit}: field `lines` is an inline field, whose rows keep their editor"),
            ),
            (
                ScreenMode::Edit,
                &["side"],
                format!("{edit}: `side` is in the aside, which shows read-only values"),
            ),
        ] {
            let found = problems_of(|s| s.claim_names(mode, "ext-c", names));
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].starts_with(&problem), "{problem} in {found:?}");
        }
    }

    #[test]
    fn a_bound_panel_or_group_is_claimed_whole_or_not_at_all() {
        // On create, `sale` isn't on the form, so `price` is the whole panel.
        assert!(problems_of(|s| s.claim_names(ScreenMode::Create, "ext-c", &["price"])).is_empty());
        assert!(
            problems_of(|s| s.claim_names(ScreenMode::Edit, "ext-c", &["price", "sale", "code", "region"])).is_empty()
        );
        assert_eq!(
            problems_of(|s| s.claim_names(ScreenMode::Edit, "ext-c", &["price"])),
            [
                "edit screen of resource `rows` claims `price` but not `sale` of the panel \"Pricing\", which \
                 `ext-pricing` edits; claim all of its fields or none"
            ]
        );
        assert_eq!(
            problems_of(|s| s.claim_names(ScreenMode::Create, "ext-c", &["region"])),
            [
                "create screen of resource `rows` claims `region` but not `code` of the group `meta`, which \
                 `ext-meta` edits; claim all of its fields or none"
            ]
        );
    }

    fn schema(name: &str, admin: Value) -> crate::wire::manifest::FieldSchema {
        use crate::wire::manifest::{AdminHints, FieldKind, FieldSchema, ManyHints};
        let mut hints = AdminHints::new(FieldKind::String);
        hints.project(name);
        hints.writable = admin["writable"] == true;
        hints.writable_on_create = admin["writable_on_create"].as_bool().unwrap_or(hints.writable);
        hints.writable_on_update = admin["writable_on_update"].as_bool().unwrap_or(hints.writable);
        hints.hide_on_create(admin["hide_on_create"].as_bool());
        hints.hide_on_update(admin["hide_on_update"].as_bool());
        hints.write_only(admin["write_only"].as_bool());
        hints.panel(admin["panel"].as_str().map(str::to_owned));
        if admin["many"]["mode"] == "tab" {
            hints.many(Some(ManyHints {
                mode: crate::schema::ManyMode::Tab,
                max_items: 10,
                target: "tags".into(),
                pivot: vec![],
                detach_needs_approval_for_bots: false,
                columns: None,
            }));
        }
        FieldSchema::new(Default::default(), 0, name.into(), hints)
    }

    #[test]
    fn form_fields_follow_the_resource_form() {
        use serde_json::json;
        let fields = [
            schema("id", json!({ "writable": false })),
            schema("title", json!({ "writable": true })),
            schema("made", json!({ "writable": true, "hide_on_create": true })),
            schema("kept", json!({ "writable": true, "hide_on_update": true })),
            schema("frozen", json!({ "writable": true, "writable_on_update": false })),
            schema("later", json!({ "writable": false, "writable_on_create": true })),
            schema("secret", json!({ "writable": false, "write_only": true })),
            schema("tags", json!({ "writable": true, "many": { "mode": "tab" } })),
            schema("stamp", json!({ "writable": false, "panel": "Side" })),
            {
                let mut seeded = schema("seed", json!({ "writable": false, "panel": "Side" }));
                seeded.schema.insert("default".into(), json!("S"));
                seeded
            },
            {
                let mut seeded = schema("main_seed", json!({ "writable": false }));
                seeded.schema.insert("default".into(), json!("M"));
                seeded
            },
        ];
        let layout = layout();
        // On create, a read-only field shows only as an aside value with a default.
        assert_eq!(
            form_fields(&fields, &layout, ScreenMode::Create, "id"),
            ["title", "kept", "frozen", "later", "seed"]
        );
        assert_eq!(
            form_fields(&fields, &layout, ScreenMode::Edit, "id"),
            ["title", "made", "frozen", "later", "stamp", "seed", "main_seed"]
        );
    }
}
