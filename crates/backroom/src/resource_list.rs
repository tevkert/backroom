use crate::{
    AdminContext, FieldType, Op, PanelRuntime, Sort, filters, resource::ErasedResource, security::enforce,
    wire::manifest::ResourceListEntry,
};
use std::sync::Arc;

pub(crate) fn check_columns(res: &dyn ErasedResource, columns: &[String]) -> Result<(), String> {
    if columns.is_empty() {
        return Err("list columns cannot be empty".into());
    }
    for (i, name) in columns.iter().enumerate() {
        let field = res.field(name).ok_or_else(|| format!("unknown list column `{name}`"))?;
        if field.is_write_only() {
            return Err(format!("list column `{name}` is write-only"));
        }
        if columns[..i].contains(name) {
            return Err(format!("duplicate list column `{name}`"));
        }
    }
    Ok(())
}

/// A compact resource list below a dashboard or page grid. Every read uses the
/// actor's ordinary list permissions. Use a policy for restrictions on records.
#[derive(Clone, Debug)]
#[must_use]
pub struct ResourceList {
    id: String,
    resource: String,
    label: Option<String>,
    view: Option<String>,
    sort: Option<String>,
    conditions: Vec<(String, String, String)>,
    per_page: u64,
    columns: Option<Vec<String>>,
}

impl ResourceList {
    /// Show resource `slug` under an id unique on this board.
    pub fn new(id: &str, slug: &str) -> Self {
        Self {
            id: id.into(),
            resource: slug.into(),
            label: None,
            view: None,
            sort: None,
            conditions: Vec::new(),
            per_page: 5,
            columns: None,
        }
    }
    /// Override the resource's plural heading.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
    /// Start in the named preset view.
    pub fn view(mut self, view: &str) -> Self {
        self.view = Some(view.into());
        self
    }
    /// Order by a sortable field, prefixed with `-` for descending.
    pub fn sort(mut self, sort: &str) -> Self {
        self.sort = Some(sort.into());
        self
    }
    /// Add a literal list condition. Repeated calls narrow the result further.
    pub fn filter(mut self, field: &str, op: &str, value: impl ToString) -> Self {
        self.conditions.push((field.into(), op.into(), value.to_string()));
        self
    }
    /// Rows per page, from 1 to 50. Defaults to 5.
    pub const fn per_page(mut self, n: u64) -> Self {
        self.per_page = n;
        self
    }
    /// Override the preset or default columns in display order.
    pub fn columns(mut self, names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.columns = Some(names.into_iter().map(Into::into).collect());
        self
    }

    pub(crate) fn place(
        &self,
        entry: &crate::layout::Entry,
        lists: &mut Vec<Self>,
        resources: &[Arc<dyn ErasedResource>],
    ) -> Result<(), String> {
        let check = || {
            if entry.span.is_some() || entry.rows.is_some() {
                return Err("a resource list takes neither span nor rows".to_owned());
            }
            if self.id.is_empty() || lists.iter().any(|other| other.id == self.id) {
                return Err("expected a non-empty, unique id".to_owned());
            }
            if !(1..=50).contains(&self.per_page) {
                return Err("per_page must be between 1 and 50".into());
            }
            let res = resources
                .iter()
                .find(|r| r.slug() == self.resource)
                .ok_or_else(|| format!("unknown resource `{}`", self.resource))?
                .as_ref();
            if let Some(view) = &self.view
                && !res.views().iter().any(|v| v.name == *view)
            {
                return Err(format!("unknown view `{view}`"));
            }
            let intent = |name: &str| {
                res.relation_decls()
                    .iter()
                    .find(|decl| decl.field == name)
                    .map(|d| d.intent)
            };
            let caps = res.store().capabilities();
            if let Some(sort) = &self.sort
                && (!caps.sortable
                    || !Sort::parse(sort).and_then(|s| res.field(&s.field)).is_some_and(|f| {
                        f.sortable || f.by_title.title_sort() || intent(&f.name).is_some_and(|i| i.sortable)
                    }))
            {
                return Err(format!("cannot sort by `{sort}`"));
            }
            for (name, op, _) in &self.conditions {
                if !caps.filterable
                    || op == "within"
                    || !res.field(name).is_some_and(|f| {
                        (f.filterable || intent(name).is_some_and(|i| i.filterable))
                            && enforce::field_filter_operators(f).contains(&op.as_str())
                    })
                {
                    return Err(format!("cannot filter `{name}` with `{op}`"));
                }
            }
            if let Some(columns) = &self.columns {
                check_columns(res, columns)?;
            }
            Ok(())
        };
        check().map_err(|why| format!("resource list `{}`: {why}", self.id))?;
        lists.push(self.clone());
        Ok(())
    }

    async fn entry(&self, rt: &PanelRuntime, ctx: &AdminContext) -> Option<ResourceListEntry> {
        let res = rt.resource(&self.resource)?.as_ref();
        enforce::authorize(res, ctx, Op::List).await.ok()?;
        let availability = crate::relations::availability_or_none(rt, ctx, res).await;
        let actor = &ctx.actor;
        let mut query = form_urlencoded::Serializer::new(String::new());
        let mut columns = self.columns.as_ref();
        if let Some(name) = &self.view {
            let view = res.views().iter().find(|view| view.name == *name)?;
            if !matches!(
                filters::view_for(res, ctx, view, &availability),
                filters::ViewFor::Clause(_)
            ) {
                return None;
            }
            columns = columns.or(view.list_columns.as_ref());
            query.append_pair("view", name);
        }
        if let Some(sort) = &self.sort {
            if !availability.can_sort(res, actor, &Sort::parse(sort)?.field) {
                return None;
            }
            query.append_pair("sort", sort);
        }
        // Never omit an unavailable condition. That would silently broaden the list.
        for (name, op, value) in &self.conditions {
            let field = res.field(name)?;
            let usable = if matches!(field.kind, FieldType::Many(_)) {
                availability.filters(name)
            } else if field.is_relation_derived() {
                availability.via_filter(name).is_some()
            } else {
                enforce::usable_field(res, actor, name, |f| f.filterable, "filter").is_ok()
            };
            if !usable {
                return None;
            }
            query.append_pair(&format!("filter[{name}][{op}]"), value);
        }
        let columns = columns.map(|names| {
            names
                .iter()
                .filter(|name| {
                    enforce::readable_fields_with(res, actor, &availability).any(|field| field.name == **name)
                })
                .cloned()
                .collect::<Vec<_>>()
        });
        // A preset with no readable columns keeps its query and uses the
        // resource's default columns. An explicit list override must be useful.
        let columns = columns.filter(|names| !names.is_empty());
        if self.columns.is_some() && columns.is_none() {
            return None;
        }
        let search = res.store().capabilities().searchable
            && (enforce::readable_fields(res, actor).any(|field| availability.searches_own(field))
                || !availability.searched(res).is_empty());
        Some(ResourceListEntry {
            id: self.id.clone(),
            label: self.label.clone().unwrap_or_else(|| res.plural_label().to_owned()),
            resource: self.resource.clone(),
            query: query.finish(),
            per_page: self.per_page,
            search,
            columns,
        })
    }
}

pub(crate) async fn entries(rt: &PanelRuntime, ctx: &AdminContext, lists: &[ResourceList]) -> Vec<ResourceListEntry> {
    let mut entries = Vec::new();
    for list in lists {
        if let Some(entry) = list.entry(rt, ctx).await {
            entries.push(entry);
        }
    }
    entries
}
