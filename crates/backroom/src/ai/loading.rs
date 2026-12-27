//! Which of the agent's tools a step offers the model.
//!
//! A provider takes only so many tools, and every step sends all of them again. So the bridge of a
//! large panel starts with the panel's own tools and those of the screen the person is on, and the
//! model asks for the others by resource. Whole resources, since their tools name each other. What
//! was offered once stays, in the same order, so that a provider's cache of the tools holds.
//!
//! This decides what the model is shown, never what it may do: each call is authorized where it
//! always was. The SDK runs only what the provider was offered. A call of anything else fails, and
//! the next step has that tool.

use std::collections::HashMap;
use std::fmt::Write as _;

use laravel::ai::{PendingStep, ToolChoice, ToolDefinition};
use serde_json::{Value, json};

use crate::PanelRuntime;
use crate::context::{BackroomError, BackroomResult};
use crate::i18n::msg;
use crate::tools::{ToolOp, ToolSpec};

/// The tool that offers a resource's tools from the next step on.
pub(crate) const LOAD: &str = "load_resources";

/// A catalog with more tools, or more bytes of them, is offered in parts.
const MANY_TOOLS: usize = 40;
const MANY_BYTES: usize = 32 * 1024;

/// The most tools of a step, the application's own included: OpenAI refuses more than 128.
const MAX_TOOLS: usize = 110;

/// The most resources and pages of a run.
const MAX_OWNERS: usize = 8;

/// The most names in one call of [`LOAD`].
const MAX_ASKED: usize = 5;

/// A resource or a page with tools for this agent.
struct Owner {
    slug: String,
    /// `false` for a page, which has only its actions.
    resource: bool,
    tools: usize,
}

/// The agent's tools, by who they belong to. It holds only what the agent is offered, so nothing
/// built from it names a resource the agent may not see.
pub(super) struct Catalog {
    owners: Vec<Owner>,
    /// Each tool's place in the listing, and its owner: `None` for one of the panel's own, which is
    /// always offered.
    of: HashMap<String, (usize, Option<usize>)>,
    /// How many tools are the panel's own.
    panels: usize,
    large: bool,
    /// What [`LOAD`] says of itself. It never changes in a run: the provider caches it.
    description: String,
}

impl Catalog {
    pub(super) fn new(rt: &PanelRuntime, specs: &[ToolSpec]) -> Self {
        let mut owners: Vec<Owner> = Vec::new();
        let mut words: Vec<(Vec<&str>, Vec<&str>)> = Vec::new();
        let mut of = HashMap::with_capacity(specs.len());
        let mut bytes = 0;
        for (listed, spec) in specs.iter().enumerate() {
            bytes += spec.name.len() + spec.description.len() + spec.input_schema.to_string().len();
            let Some(tool) = rt.tools().get(&spec.name) else {
                of.insert(spec.name.clone(), (listed, None));
                continue;
            };
            let at = owners
                .iter()
                .position(|owner| owner.slug == tool.owner)
                .unwrap_or_else(|| {
                    owners.push(Owner {
                        slug: tool.owner.clone(),
                        resource: rt.resource(&tool.owner).is_some_and(|res| res.page_owner().is_none()),
                        tools: 0,
                    });
                    words.push((Vec::new(), Vec::new()));
                    owners.len() - 1
                });
            owners[at].tools += 1;
            of.insert(spec.name.clone(), (listed, Some(at)));
            // The rest of the tool's name, which a page's starts with `page_<page>` for `page.<page>`.
            let prefix = tool.owner.replacen("page.", "page_", 1);
            let word = spec
                .name
                .strip_prefix(&prefix)
                .unwrap_or(&spec.name)
                .trim_start_matches('_');
            let (operations, actions) = &mut words[at];
            match &tool.op {
                // Once: the action itself may be named `action_…`.
                ToolOp::Action(_) => actions.push(word.strip_prefix("action_").unwrap_or(word)),
                // Said with its action, where the agent has that too.
                ToolOp::PageOptions(action)
                    if rt
                        .tools()
                        .name(&tool.owner, ToolOp::Action(action))
                        .is_some_and(|name| specs.iter().any(|spec| spec.name == name)) => {}
                _ => operations.push(word),
            }
        }
        let mut description = format!(
            "Gives you the tools of more resources and pages of this panel, from your next step on. Pass one to \
             {MAX_ASKED} names of the list below as they stand between the backticks, only those the task needs. In the \
             answer, those in `budget_exceeded` don't fit into this run any more, though a smaller one still may; for \
             those in `not_available` there is nothing by that name for you. A \
             `page_<page>_action_<action>` tool that `pages_get` speaks of comes with its page: load `page.<page>`.\n\n"
        );
        for (owner, (operations, actions)) in owners.iter().zip(&words) {
            let label = rt.resource(&owner.slug).map_or("", |res| res.plural_label());
            let page = if owner.resource { "" } else { " page" };
            let mut has = operations.join(", ");
            if !actions.is_empty() {
                let more = if has.is_empty() { "" } else { ", " };
                let _ = write!(has, "{more}actions: {}", actions.join(", "));
            }
            let _ = writeln!(description, "- `{}` ({label}{page}): {has}", owner.slug);
        }
        description.truncate(description.trim_end().len());
        Self {
            large: specs.len() > MANY_TOOLS || bytes > MANY_BYTES,
            panels: of.values().filter(|(_, owner)| owner.is_none()).count(),
            owners,
            of,
            description,
        }
    }

    /// Whether it is offered in parts, when the bridge asks for that. The panel's own tools always
    /// are, so without a resource's or a page's there is nothing to leave out.
    pub(super) const fn is_large(&self) -> bool {
        self.large && !self.owners.is_empty()
    }

    pub(super) fn description(&self) -> &str {
        &self.description
    }

    /// Whether the agent has tools for resource `slug`.
    pub(super) fn has_resource(&self, slug: &str) -> bool {
        self.owner(slug).is_some_and(|at| self.owners[at].resource)
    }

    fn owner(&self, slug: &str) -> Option<usize> {
        self.owners.iter().position(|owner| owner.slug == slug)
    }

    /// The owner of tool `name`.
    fn owner_of(&self, name: &str) -> Option<usize> {
        self.of.get(name).and_then(|(_, owner)| *owner)
    }
}

/// What [`LOAD`] takes.
pub(super) fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "resources": {
                "type": "array",
                "items": { "type": "string" },
                "minItems": 1,
                "maxItems": MAX_ASKED,
                "description": "Names from this tool's list: a resource's, or `page.<page>`.",
            }
        },
        "required": ["resources"],
        "additionalProperties": false,
    })
}

/// The names in a call's `input`.
fn asked(input: &Value) -> BackroomResult<Vec<&str>> {
    let names = input
        .as_object()
        .filter(|args| args.len() == 1)
        .and_then(|args| args.get("resources"))
        .and_then(Value::as_array)
        .filter(|names| (1..=MAX_ASKED).contains(&names.len()))
        .and_then(|names| names.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
        .filter(|names| names.iter().all(|name| !name.trim().is_empty()));
    names.ok_or_else(|| BackroomError::invalid(msg!("ai.load_arguments", tool = LOAD, max = MAX_ASKED)))
}

/// What one run has been offered.
#[derive(Default)]
pub(super) struct Offered {
    /// The owners whose tools it has, in the order they came.
    owners: Vec<usize>,
    /// Whether the screen's resource was considered.
    began: bool,
    /// The most of the application's own tools that a request had.
    others: usize,
}

/// What became of an owner that was asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Loaded,
    Already,
    NoRoom,
}

impl Offered {
    pub(super) fn owners(&self) -> usize {
        self.owners.len()
    }

    /// Offers the tools of the owner at `at`, if they fit. Every tool of backroom's counts, also one
    /// that the application's `prepare_step` leaves out of this step: it may give the next one all
    /// of them, and that step must fit too.
    fn add(&mut self, catalog: &Catalog, at: usize) -> Outcome {
        if self.owners.contains(&at) {
            return Outcome::Already;
        }
        // The loader itself counts too.
        let now: usize =
            self.others + catalog.panels + 1 + self.owners.iter().map(|at| catalog.owners[*at].tools).sum::<usize>();
        if self.owners.len() >= MAX_OWNERS || now + catalog.owners[at].tools > MAX_TOOLS {
            return Outcome::NoRoom;
        }
        self.owners.push(at);
        Outcome::Loaded
    }

    /// `tool` is wanted, by the prompt or by a model that called it without having been offered it:
    /// it comes with the rest of its owner's tools, if they fit.
    fn want(&mut self, catalog: &Catalog, tool: &str) {
        if let Some(at) = catalog.owner_of(tool) {
            self.add(catalog, at);
        }
    }

    /// What [`LOAD`] answers `input`.
    pub(super) fn load(&mut self, catalog: &Catalog, input: &Value) -> BackroomResult<Value> {
        let (mut loaded, mut already, mut no_room, mut unknown) = (vec![], vec![], vec![], vec![]);
        let mut names = asked(input)?;
        let mut seen = Vec::new();
        names.retain(|name| {
            let new = !seen.contains(name);
            seen.push(*name);
            new
        });
        for name in names {
            // One it may not see is no different from one that doesn't exist.
            let list = match catalog.owner(name).map(|at| self.add(catalog, at)) {
                Some(Outcome::Loaded) => &mut loaded,
                Some(Outcome::Already) => &mut already,
                Some(Outcome::NoRoom) => &mut no_room,
                None => &mut unknown,
            };
            list.push(name);
        }
        tracing::debug!(
            ?loaded,
            ?already,
            ?no_room,
            unknown = unknown.len(),
            "backroom: an AI agent loads tools"
        );
        Ok(json!({
            "loaded": loaded,
            "already_loaded": already,
            "budget_exceeded": no_room,
            "not_available": unknown,
        }))
    }

    /// `step` with the tools it offers: the application's own, the panel's and the loader, then each
    /// owner's in the order they came. It only leaves tools out, so one that the application's own
    /// `prepare_step` took away stays away.
    pub(super) fn prepare(
        &mut self,
        catalog: &Catalog,
        screen: Option<&str>,
        mut step: PendingStep,
    ) -> BackroomResult<PendingStep> {
        let ours = |tool: &ToolDefinition| tool.name() == LOAD || catalog.of.contains_key(tool.name());
        let others = step.tools.iter().filter(|tool| !ours(tool)).count();
        self.others = self.others.max(others);
        // Before the screen's, which can do without: a provider refuses a request that insists on a
        // tool it doesn't have.
        let forced = match &step.tool_choice {
            Some(ToolChoice::Tool(name)) if name == LOAD || catalog.of.contains_key(name) => Some(name.clone()),
            _ => None,
        };
        if let Some(name) = &forced {
            self.want(catalog, name);
        }
        if !std::mem::replace(&mut self.began, true)
            && let Some(at) = screen.and_then(|slug| catalog.owner(slug))
        {
            self.add(catalog, at);
        }
        // What the model called in the last step without having it.
        for call in step.steps.last().iter().flat_map(|last| &last.tool_calls) {
            self.want(catalog, &call.name);
        }
        // Backroom's keep the order of the listing within each part, whatever the application did to
        // it: a provider's cache holds only while the start of the list stays the same.
        let place = |tool: &ToolDefinition| match catalog.of.get(tool.name()) {
            None if tool.name() != LOAD => Some((0, 0)),
            None => Some((2, 0)),
            Some((listed, None)) => Some((1, *listed)),
            Some((listed, Some(owner))) => {
                let came = self.owners.iter().position(|at| at == owner)?;
                Some((3 + came, *listed))
            }
        };
        let mut tools: Vec<((usize, usize), ToolDefinition)> = std::mem::take(&mut step.tools)
            .into_iter()
            .filter_map(|tool| Some((place(&tool)?, tool)))
            .collect();
        // Stable: the application's own keep their order.
        tools.sort_by_key(|(place, _)| *place);
        if tools.len() > MAX_TOOLS {
            return Err(BackroomError::Config(format!(
                "a step of the agent has {} tools, and a provider may refuse more than {MAX_TOOLS}: {} are the \
                 application's own, so give it fewer of them, or narrow the panel's",
                tools.len(),
                others
            )));
        }
        if let Some(name) = forced
            && !tools.iter().any(|(_, tool)| tool.name() == name)
        {
            return Err(BackroomError::Config(format!(
                "a step of the agent must call `{name}`, which it isn't offered: there is no room for its resource's \
                 tools beside the others, or `prepare_step` left it out"
            )));
        }
        Ok(step.with_tools(tools.into_iter().map(|(_, tool)| tool).collect()))
    }
}
