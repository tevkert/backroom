//! Which owner and operation each resource and page tool name means: built once per panel from
//! its configuration, so every place that names, finds or classifies a tool reads the same answer
//! instead of formatting or parsing names again.
//!
//! Nothing here depends on who asks. Which tools an actor sees and may call is still decided per
//! request, where it was.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;

use crate::resource::ErasedResource;

use super::{BUILTIN_TOOLS, ToolOp, tool_names};

/// One tool name: its owner's slug (`page.<id>` for a page's actions) and operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ToolDescriptor {
    pub(crate) name: String,
    pub(crate) owner: String,
    pub(crate) op: ToolOp,
}

/// The panel's resource and page tools, in catalog order (resources, then page owners).
#[derive(Debug, Default)]
pub(crate) struct ToolRegistry {
    tools: Vec<ToolDescriptor>,
    /// The first owner of each name, as a scan in catalog order finds it.
    by_name: HashMap<String, usize>,
    by_owner: HashMap<String, Range<usize>>,
    /// The names boot refuses: too long, not a page tool's characters, or taken.
    problems: Vec<String>,
}

impl ToolRegistry {
    /// The registry of `resources` and `page_owners`, with the problems boot reports.
    pub(crate) fn build(resources: &[Arc<dyn ErasedResource>], page_owners: &[Arc<dyn ErasedResource>]) -> Self {
        let mut registry = Self::default();
        // Each message names the owner the name was last seen with, so three owners of one name
        // read as a chain: the second against the first, the third against the second.
        let mut seen: BTreeMap<String, String> = BUILTIN_TOOLS
            .iter()
            .map(|name| ((*name).to_owned(), "built-in tools".to_owned()))
            .collect();
        for res in resources.iter().chain(page_owners) {
            let start = registry.tools.len();
            // The same tool for the same operation twice comes from an action declared twice,
            // which is reported where it's declared. Two operations on one name still collide.
            let names = tool_names(res.as_ref());
            for (index, (name, op)) in names.iter().enumerate() {
                let op = *op;
                if names[..index]
                    .iter()
                    .any(|earlier| earlier.0 == *name && earlier.1 == op)
                {
                    continue;
                }
                // `{slug}_list_widgets` enters the catalog under MCP's rule.
                if op == ToolOp::ListWidgets && name.len() > 64 {
                    registry.problems.push(format!(
                        "MCP tool `{name}` of resource `{}` is over 64 characters; shorten the slug",
                        res.slug()
                    ));
                    continue;
                }
                // A page action's tool name, from a free action name.
                if res.page_owner().is_some()
                    && (name.is_empty()
                        || name.len() > 64
                        || !name
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')))
                {
                    registry.problems.push(format!(
                        "MCP tool `{name}` of page `{}` isn't 1 to 64 of `A-Z`, `a-z`, `0-9`, `_` and `-`; rename the page or the action",
                        res.page_owner().unwrap_or_default()
                    ));
                    continue;
                }
                if let Some(owner) = seen.insert(name.clone(), res.slug().to_owned()) {
                    registry.problems.push(format!(
                        "MCP tool `{name}` of resource `{}` collides with `{owner}`; rename a slug or action",
                        res.slug()
                    ));
                }
                let at = registry.tools.len();
                registry.by_name.entry(name.clone()).or_insert(at);
                registry.tools.push(ToolDescriptor {
                    name: name.clone(),
                    owner: res.slug().to_owned(),
                    op,
                });
            }
            registry
                .by_owner
                .insert(res.slug().to_owned(), start..registry.tools.len());
        }
        registry
    }

    /// The tool `name`, with its first owner.
    pub(crate) fn get(&self, name: &str) -> Option<&ToolDescriptor> {
        self.by_name.get(name).map(|at| &self.tools[*at])
    }

    /// `owner`'s tools, in the order its configuration produces them.
    pub(crate) fn of(&self, owner: &str) -> &[ToolDescriptor] {
        self.by_owner
            .get(owner)
            .map_or(&[][..], |range| &self.tools[range.clone()])
    }

    /// The name of `owner`'s tool for `op`.
    pub(crate) fn name(&self, owner: &str, op: ToolOp) -> Option<&str> {
        self.of(owner)
            .iter()
            .find(|tool| tool.op == op)
            .map(|tool| tool.name.as_str())
    }

    /// The tool of `owner`'s action `action`.
    pub(crate) fn action(&self, owner: &str, action: &str) -> Option<&str> {
        self.of(owner)
            .iter()
            .find(|tool| matches!(tool.op, ToolOp::Action(name) if name == action))
            .map(|tool| tool.name.as_str())
    }

    /// The tool names boot refuses.
    pub(crate) fn problems(&self) -> &[String] {
        &self.problems
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use futures::future::BoxFuture;

    use super::ToolRegistry;
    use crate::action::{Action, ActionResponse, SideEffect};
    use crate::context::{AdminContext, BackroomError};
    use crate::page_actions::{Admission, PageActions};
    use crate::resource::ErasedResource;
    use crate::tools::ToolOp;

    /// An action that is only its name.
    struct Named(&'static str);

    impl Action for Named {
        type Input = serde_json::Value;

        fn name(&self) -> &'static str {
            self.0
        }
        fn label(&self) -> &'static str {
            self.0
        }
        fn description(&self) -> &'static str {
            ""
        }
        fn side_effect(&self) -> SideEffect {
            SideEffect::ReadOnly
        }
        fn allowed_roles(&self) -> &'static [&'static str] {
            &[]
        }
        fn run<'a>(
            &'a self,
            _: &'a AdminContext,
            _: Vec<String>,
            _: Self::Input,
        ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
            Box::pin(async { Err(BackroomError::NotFound) })
        }
    }

    fn page(id: &str, action: &'static str) -> Arc<dyn ErasedResource> {
        let admission = Admission {
            roles: None,
            human_only: false,
        };
        Arc::new(PageActions::new(
            id,
            id,
            admission,
            vec![crate::action::erase(Named(action))],
        ))
    }

    const NAME: &str = "page_a_action_b_action_c_action_d";

    /// Three pages whose action tools are all `page_a_action_b_action_c_action_d`.
    fn three() -> ToolRegistry {
        ToolRegistry::build(
            &[],
            &[
                page("a", "b_action_c_action_d"),
                page("a_action_b", "c_action_d"),
                page("a_action_b_action_c", "d"),
            ],
        )
    }

    /// A call finds the first owner, as a scan in catalog order does; boot's messages chain each
    /// owner to the one seen just before it.
    #[test]
    fn a_name_three_owners_share_answers_the_first_and_reports_each_collision() {
        let registry = three();
        let tool = registry.get(NAME).expect("registered");
        assert_eq!(
            (tool.owner.as_str(), tool.op),
            ("page.a", ToolOp::Action("b_action_c_action_d"))
        );
        assert_eq!(
            registry.problems(),
            [
                format!(
                    "MCP tool `{NAME}` of resource `page.a_action_b` collides with `page.a`; rename a slug or action"
                ),
                format!(
                    "MCP tool `{NAME}` of resource `page.a_action_b_action_c` collides with `page.a_action_b`; rename a slug or action"
                ),
            ]
        );
    }

    /// Each owner still knows its own tool, under the name and operation its configuration gives.
    #[test]
    fn each_owner_lists_its_own_tools() {
        let registry = three();
        for (owner, action) in [
            ("page.a", "b_action_c_action_d"),
            ("page.a_action_b", "c_action_d"),
            ("page.a_action_b_action_c", "d"),
        ] {
            assert_eq!(registry.action(owner, action), Some(NAME), "{owner}");
            assert_eq!(registry.of(owner).len(), 1, "{owner}");
        }
        assert_eq!(registry.name("page.a", ToolOp::Get), None);
        assert!(registry.get("page_a_action_nope").is_none());
    }

    /// A name that isn't a page tool's characters is refused, and never dispatched.
    #[test]
    fn a_page_tool_outside_the_name_rule_is_a_problem_and_not_registered() {
        let registry = ToolRegistry::build(&[], &[page("ops", "two words")]);
        assert!(registry.get("page_ops_action_two words").is_none());
        assert_eq!(registry.problems().len(), 1, "{:?}", registry.problems());
    }
}
