//! Import declaration validation and the stable identities used for deferred work.
use super::{ImportConfig, mapping};
use crate::relations::writable;
use crate::resource::ErasedResource;
use crate::schema::{FieldDef, FieldType, WriteOp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(super) struct Resolver {
    pub fk: String,
    pub lookup: String,
    pub header: String,
    pub model: std::any::TypeId,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Declaration {
    pub fk: String,
    pub lookup: String,
    pub target: String,
    pub table: String,
    pub key: String,
    pub parent: Option<String>,
    child: Option<String>,
    types: [String; 2],
}

pub(super) fn normalized(name: &str) -> String {
    name.trim().to_lowercase()
}

impl ImportConfig {
    pub(super) fn mapped(&self) -> bool {
        !self.aliases.is_empty() || !self.resolvers.is_empty()
    }

    pub(super) fn preferred<'a>(&'a self, name: &'a str) -> &'a str {
        self.aliases
            .iter()
            .find(|(dest, _)| dest == name)
            .and_then(|(_, aliases)| aliases.first())
            .map_or(name, String::as_str)
    }

    pub(super) fn binding(&self, name: &str) -> Option<usize> {
        self.resolvers.iter().position(|r| r.header == name)
    }
}

impl Resolver {
    pub fn target<'a>(&self, rt: &'a crate::PanelRuntime, res: &dyn ErasedResource) -> Option<&'a dyn ErasedResource> {
        let relation = res.field(&self.fk)?.relation()?;
        rt.resource(&relation.target_resource).map(AsRef::as_ref)
    }

    pub fn declaration(&self, res: &dyn ErasedResource, target: &dyn ErasedResource) -> Option<Declaration> {
        let field = res.field(&self.fk)?;
        let lookup = target.field(&self.lookup)?;
        let key = target.field(target.id_field())?;
        let scoped = field.relatable.as_ref().and_then(|r| r.scoped_by.as_ref());
        Some(Declaration {
            fk: self.fk.clone(),
            lookup: self.lookup.clone(),
            target: target.slug().to_owned(),
            key: key.name.clone(),
            table: target.store().table_identity()?,
            parent: writable::parent(field).map(str::to_owned),
            child: scoped.map(|s| s.child.clone()),
            types: [
                serde_json::to_string(&key.kind).ok()?,
                serde_json::to_string(&lookup.kind).ok()?,
            ],
        })
    }
}

fn scalar(field: &FieldDef) -> bool {
    !field.computed
        && !field.is_write_only()
        && !field.is_relation_derived()
        && matches!(
            field.kind,
            FieldType::Integer | FieldType::String | FieldType::Text | FieldType::Enum(_) | FieldType::Uuid
        )
}

pub(crate) fn binding_problems(
    config: &ImportConfig,
    res: &dyn ErasedResource,
    get: &dyn Fn(&str) -> Option<Arc<dyn ErasedResource>>,
) -> Vec<String> {
    if !config.mapped() {
        return vec![];
    }
    let mut problems = Vec::new();
    let mut fail = |why: String| problems.push(format!("import: {why}"));
    let key = res.id_field();
    let allowed = |field: &FieldDef| {
        mapping::importable(field) && config.columns.as_ref().is_none_or(|a| a.contains(&field.name))
    };
    let mut reserved: BTreeSet<_> = res.fields().iter().map(|f| normalized(&f.name)).collect();
    reserved.extend(
        mapping::ERROR_COLUMNS
            .iter()
            .chain(mapping::ERROR_KEYS.iter())
            .chain([&"_version"])
            .map(|n| normalized(n)),
    );
    let special = |n: &str| {
        let bare = n.trim_start_matches('_');
        (n.starts_with('_') && bare == "labels")
            || res.fields().iter().any(|f| match f.kind {
                FieldType::Relation(_) => bare == format!("{}_label", normalized(&f.name).trim_start_matches('_')),
                FieldType::Many(_) => n == format!("{}_truncated", normalized(&f.name)),
                _ => false,
            })
    };
    let mut fks = BTreeSet::new();
    let mut declarations = Vec::new();
    for r in &config.resolvers {
        let name = &r.fk;
        let header = normalized(&r.header);
        if !fks.insert(name) || !reserved.insert(header.clone()) || special(&header) {
            fail(format!("duplicate or reserved resolver `{}`", r.header));
        }
        let Some(field) = res
            .field(name)
            .filter(|f| allowed(f) && name != key && name != config.match_field(key))
        else {
            fail(format!(
                "resolve `{name}` needs an importable foreign key distinct from the match and key"
            ));
            continue;
        };
        if let Some(parent) = writable::parent(field)
            && (res.has_before_save()
                || res.kernel_stamped_tenant() == Some(parent)
                || config.resolvers.iter().any(|other| other.fk == parent)
                || res
                    .field(parent)
                    .is_none_or(|p| p.filled_by_server(WriteOp::Create) || p.is_conditional()))
        {
            fail(format!(
                "resolve `{name}` needs a plain submitted or stored controller `{parent}` without before_save, generation, conditions or another resolver"
            ));
        }
        let Some(target) = field.relation().and_then(|rel| get(&rel.target_resource)) else {
            fail(format!("resolve `{name}` needs a registered belongs-to target"));
            continue;
        };
        let store = target.store();
        if store.db_connection() != Some(None)
            || store.model_type() != Some(r.model)
            || !store.supports_filter_expr()
            || !store.supports_keyset()
            || !store.capabilities().filterable
            || !target.field(&r.lookup).is_some_and(scalar)
            || !target.field(target.id_field()).is_some_and(scalar)
        {
            fail(format!(
                "resolve `{}` needs the related model on the default connection, keyset filters and stored scalar columns",
                r.header
            ));
        }
        if let Some(d) = r.declaration(res, target.as_ref()) {
            declarations.push(d);
        } else {
            fail(format!("resolve `{name}` requires stable target table and key"));
        }
    }
    let mut seen = BTreeSet::new();
    for (dest, names) in &config.aliases {
        if names.is_empty()
            || !(config.binding(dest).is_some()
                || dest == key
                || dest == config.match_field(key)
                || res.field(dest).is_some_and(allowed))
        {
            fail(format!(
                "alias `{dest}` requires an import column, key, match or declared lookup and at least one spelling"
            ));
        }
        for alias in names {
            let n = normalized(alias);
            let self_key = dest == key
                && n == normalized(key)
                && !res.fields().iter().any(|f| f.name != key && normalized(&f.name) == n);
            if n.is_empty()
                || alias.chars().count() > 256
                || alias.chars().any(char::is_control)
                || n.starts_with(['=', '+', '-', '@'])
                || !seen.insert(n.clone())
                || special(&n)
                || (reserved.contains(&n) && !self_key)
            {
                fail(format!("invalid, duplicate or reserved alias `{alias}` for `{dest}`"));
            }
        }
    }
    let names = res
        .fields()
        .iter()
        .map(|field| field.name.as_str())
        .chain(config.resolvers.iter().map(|r| r.header.as_str()))
        .filter(|_| config.formats.contains(super::ImportFormats::JSONL));
    if !super::evidence::fits(&declarations, names) {
        fail("resolver declarations and possible refused bindings exceed the sealed import input budget".to_owned());
    }
    problems
}
