//! `GET /schema/index`: what the panel holds for this actor, by name. A client picks what it needs
//! here, then reads that resource or page alone.

use serde::Serialize;

use super::{Actor, HeaderAction, Manifest, PageManifest, PageSection, Panel, ResourceSchema, Tenancy, WidgetEntry};
use crate::import::CHECK;
use crate::lifecycle::{FORCE_DELETE, RESTORE};
use crate::security::enforce::Abilities;

/// `GET /schema/index`: the panel as this actor sees it, by name.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct SchemaIndex {
    /// The panel's settings.
    pub panel: Panel,
    /// Who the index was built for, and what they may do.
    pub actor: Actor,
    /// The identity this index was built for (its `ETag` varies with it).
    pub identity: String,
    /// Where the actor stands under tenancy (`null` without tenancy).
    pub tenancy: Option<Tenancy>,
    /// The resources the actor may list.
    pub resources: Vec<ResourceIndexEntry>,
    /// The pages the actor may see.
    pub pages: Vec<PageIndexEntry>,
    /// The widgets the actor may see.
    pub widgets: Vec<WidgetEntry>,
    /// Where each part of the schema is, under the API's base path.
    pub schema_paths: SchemaPaths,
}

/// One resource of the index.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ResourceIndexEntry {
    /// The slug.
    pub slug: String,
    /// The singular label.
    pub label: String,
    /// The plural label.
    pub plural_label: String,
    /// The navigation group.
    pub group: Option<String>,
    /// What the actor may do with its records, besides listing them.
    pub abilities: IndexAbilities,
    /// The names of the actions the actor may run.
    pub actions: Vec<String>,
    /// The names of its views.
    pub views: Vec<String>,
    /// The names of its metrics.
    pub metrics: Vec<String>,
}

/// What the actor may do with a resource of the index.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct IndexAbilities {
    /// The record operations.
    #[serde(flatten)]
    pub actions: Abilities,
    /// Put the records in order.
    pub reorder: bool,
    /// Aggregate the records.
    pub explore: bool,
    /// Import records from a file.
    pub import: bool,
    /// Restore records from trash.
    pub restore: bool,
    /// Delete records in trash for good.
    pub force_delete: bool,
}

/// One page of the index.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct PageIndexEntry {
    /// The page's id.
    pub id: String,
    /// Its title.
    pub title: String,
    /// Its navigation group.
    pub group: Option<String>,
    /// The ids of its tabs.
    pub tabs: Vec<String>,
    /// The actions it offers the actor: in its header, then in its sections.
    pub actions: Vec<PageIndexAction>,
    /// The ids of its record sections.
    pub sections: Vec<String>,
}

/// An action a page offers, with the resource it belongs to (`page.{page}` for the page's own).
#[derive(PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct PageIndexAction {
    /// The slug its route takes.
    pub resource: String,
    /// The action's name.
    pub action: String,
}

/// Where each part of the schema is.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct SchemaPaths {
    /// This index.
    pub index: &'static str,
    /// One resource, whole.
    pub resource: &'static str,
    /// One page, whole.
    pub page: &'static str,
    /// The whole schema, with the route map (`endpoints`) and the `conventions` its routes share.
    pub full: &'static str,
}

impl From<Manifest> for SchemaIndex {
    /// The index is read off the manifest, so it can't name anything the manifest doesn't.
    fn from(manifest: Manifest) -> Self {
        Self {
            resources: manifest.resources.iter().map(ResourceIndexEntry::from).collect(),
            pages: manifest.pages.iter().map(PageIndexEntry::from).collect(),
            panel: manifest.panel,
            actor: manifest.actor,
            identity: manifest.identity,
            tenancy: manifest.tenancy,
            widgets: manifest.widgets,
            schema_paths: SchemaPaths {
                index: "/schema/index",
                resource: "/schema/resources/{slug}",
                page: "/schema/pages/{page}",
                full: "/schema",
            },
        }
    }
}

impl From<&ResourceSchema> for ResourceIndexEntry {
    fn from(entry: &ResourceSchema) -> Self {
        let offers = |name: &str| entry.actions.iter().any(|action| action.name == name);
        Self {
            slug: entry.slug.clone(),
            label: entry.label.clone(),
            plural_label: entry.plural_label.clone(),
            group: entry.group.clone(),
            abilities: IndexAbilities {
                actions: entry.abilities.actions,
                reorder: entry.reorder.is_some(),
                explore: entry.abilities.explore.is_some(),
                import: offers(CHECK),
                restore: offers(RESTORE),
                force_delete: offers(FORCE_DELETE),
            },
            actions: entry.actions.iter().map(|action| action.name.to_owned()).collect(),
            views: entry.views.iter().map(|view| view.name.to_owned()).collect(),
            metrics: entry.metrics.iter().map(|metric| metric.name.to_owned()).collect(),
        }
    }
}

impl From<&PageManifest> for PageIndexEntry {
    fn from(page: &PageManifest) -> Self {
        let tabs = page.tabs.as_deref().unwrap_or_default();
        let mut actions = Vec::new();
        let mut offer = |header: &HeaderAction| {
            let action = PageIndexAction {
                resource: header.resource.clone(),
                action: header.action.clone(),
            };
            // The same button can stand in the header and in a section.
            if !actions.contains(&action) {
                actions.push(action);
            }
        };
        page.actions.iter().for_each(&mut offer);
        let mut sections = Vec::new();
        for section in page.sections.iter().chain(tabs.iter().flat_map(|tab| &tab.sections)) {
            match section {
                PageSection::Actions(group) => group.actions.iter().for_each(&mut offer),
                PageSection::Record(record) => sections.push(record.section.clone()),
                PageSection::Board(_) => {}
            }
        }
        Self {
            id: page.id.clone(),
            title: page.title.clone(),
            group: page.group.clone(),
            tabs: tabs.iter().map(|tab| tab.id.clone()).collect(),
            actions,
            sections,
        }
    }
}
