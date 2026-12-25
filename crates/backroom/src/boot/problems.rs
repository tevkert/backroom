//! The problems boot collects: where each one is, which check found it, and what is wrong.

use std::collections::HashSet;
use std::fmt;

/// One location segment of a boot problem's path.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PathPart {
    /// A panel. `occurrence` is `Some(n)` (2, 3, …) for the n-th declaration of a panel id that is
    /// declared more than once, and `None` otherwise.
    Panel {
        /// The panel id.
        id: String,
        /// Which declaration of a repeated id this is (`None` for the first, or the only one).
        occurrence: Option<usize>,
    },
    /// A resource, by slug.
    Resource(String),
    /// A page, by id.
    Page(String),
    /// An action, by name.
    Action(String),
    /// A field, by name.
    Field(String),
    /// A widget, by id.
    Widget(String),
    /// A metric, by name.
    Metric(String),
    /// An extension, by id.
    Extension(String),
    /// Free text, rendered as given.
    Other(String),
}

impl fmt::Display for PathPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Panel { id, occurrence: None } => write!(f, "backroom panel `{id}`"),
            Self::Panel {
                id,
                occurrence: Some(n),
            } => write!(f, "backroom panel `{id}` (#{n})"),
            Self::Resource(name) => write!(f, "resource `{name}`"),
            Self::Page(name) => write!(f, "page `{name}`"),
            Self::Action(name) => write!(f, "action `{name}`"),
            Self::Field(name) => write!(f, "field `{name}`"),
            Self::Widget(name) => write!(f, "widget `{name}`"),
            Self::Metric(name) => write!(f, "metric `{name}`"),
            Self::Extension(name) => write!(f, "extension `{name}`"),
            Self::Other(text) => f.write_str(text),
        }
    }
}

/// One configuration or environment problem found during boot.
///
/// `code` names the check that found it. backroom's own codes are: `builder`, `panel_id`,
/// `mount`, `discovery`, `page_action`, `tenancy`, `language`, `relation`, `extension`,
/// `extension_reference`, `panel_setting`, `nav_link`, `nav_group`, `menu_order`,
/// `personal_tokens`, `guardrails`, `assistant`, `oauth`, `impersonation`, `resource`, `field`, `resource_config`,
/// `model_config`, `list`, `relation_write`, `filter`, `store`, `related_list`, `action`,
/// `record_link`, `row_buttons`, `metric`, `aggregates`, `widget`, `page`, `record_widget`, `list_widget`,
/// `board`, `files`, `dashboard`, `tool_name`, `session_guard`, `file_owner`, `view_as`,
/// `mysql_settings`, `pivot`, `window_functions`, `stale_files`, `import`, `list_shape`, `inline` and `reorder`. An app's own checks
/// choose their own codes.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BootProblem {
    /// Where the problem is, outermost first.
    pub path: Vec<PathPart>,
    /// The check that found it (snake_case).
    pub code: &'static str,
    /// What is wrong, and usually how to fix it.
    pub message: String,
}

impl BootProblem {
    pub(crate) fn new(path: Vec<PathPart>, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            path,
            code,
            message: message.into(),
        }
    }

    /// Whether the problem belongs to a panel (its path starts with one).
    pub(crate) fn in_panel(&self) -> bool {
        matches!(self.path.first(), Some(PathPart::Panel { .. }))
    }
}

impl fmt::Display for BootProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for part in &self.path {
            write!(f, "{part}: ")?;
        }
        f.write_str(&self.message)
    }
}

/// The problems boot has found so far: ordered, deduplicated by `(path, code, message)`, with a
/// current scope that [`push`](Self::push) appends to.
#[derive(Clone, Debug, Default)]
pub struct Problems {
    problems: Vec<BootProblem>,
    seen: HashSet<(Vec<PathPart>, &'static str, String)>,
    scope: Vec<PathPart>,
}

impl Problems {
    /// An empty collector.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a problem at the current scope.
    pub fn push(&mut self, code: &'static str, message: impl Into<String>) {
        self.push_at(&[], code, message);
    }

    /// Records a problem at the current scope followed by `path` (for async checks, which can't
    /// hold a [`scoped`](Self::scoped) closure across an `.await`).
    pub fn push_at(&mut self, path: &[PathPart], code: &'static str, message: impl Into<String>) {
        let mut full = self.scope.clone();
        full.extend_from_slice(path);
        self.record(BootProblem::new(full, code, message));
    }

    /// Runs `f` with `part` appended to the scope, then restores it.
    pub fn scoped<T>(&mut self, part: PathPart, f: impl FnOnce(&mut Self) -> T) -> T {
        let depth = self.scope.len();
        self.scope.push(part);
        let result = f(self);
        self.scope.truncate(depth);
        result
    }

    /// Whether nothing has been recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.problems.is_empty()
    }

    /// How many problems have been recorded.
    #[must_use]
    pub fn len(&self) -> usize {
        self.problems.len()
    }

    /// The problems, in the order they were found.
    pub fn iter(&self) -> impl Iterator<Item = &BootProblem> {
        self.problems.iter()
    }

    /// Records `problem` with the current scope in front of its own path.
    pub(crate) fn push_problem(&mut self, problem: BootProblem) {
        let mut path = self.scope.clone();
        path.extend(problem.path);
        self.record(BootProblem::new(path, problem.code, problem.message));
    }

    /// Records `message` at the current scope, turning each location it starts with
    /// (``resource `x`: ``, ``field `f`: ``, …) into a path part. The rendering is the message
    /// itself, so a problem reads exactly as the check wrote it.
    pub(crate) fn push_parsed(&mut self, code: &'static str, message: impl Into<String>) {
        let (path, rest) = parse_location(&message.into());
        self.push_at(&path, code, rest);
    }

    /// Records every problem of `problems`, each under the current scope.
    pub(crate) fn extend(&mut self, problems: impl IntoIterator<Item = BootProblem>) {
        for problem in problems {
            self.push_problem(problem);
        }
    }

    /// Hands the problems back, in order.
    pub(crate) fn into_vec(self) -> Vec<BootProblem> {
        self.problems
    }

    fn record(&mut self, problem: BootProblem) {
        let key = (problem.path.clone(), problem.code, problem.message.clone());
        if self.seen.insert(key) {
            self.problems.push(problem);
        }
    }
}

/// A problem whose path is the locations `message` starts with (see [`Problems::push_parsed`]).
pub(crate) fn parsed(code: &'static str, message: &str) -> BootProblem {
    let (path, rest) = parse_location(message);
    BootProblem::new(path, code, rest)
}

/// Splits the locations a message starts with (``kind `name`: ``) from the rest.
pub(crate) fn parse_location(message: &str) -> (Vec<PathPart>, String) {
    const KINDS: [&str; 7] = ["resource", "page", "action", "field", "widget", "metric", "extension"];
    let mut path = Vec::new();
    let mut rest = message;
    'next: loop {
        for kind in KINDS {
            if let Some(after) = rest.strip_prefix(kind).and_then(|after| after.strip_prefix(" `"))
                && let Some(end) = after.find('`')
                && end > 0
                && let Some(tail) = after[end + 1..].strip_prefix(": ")
            {
                let name = after[..end].to_owned();
                path.push(match kind {
                    "resource" => PathPart::Resource(name),
                    "page" => PathPart::Page(name),
                    "action" => PathPart::Action(name),
                    "field" => PathPart::Field(name),
                    "widget" => PathPart::Widget(name),
                    "metric" => PathPart::Metric(name),
                    _ => PathPart::Extension(name),
                });
                rest = tail;
                continue 'next;
            }
        }
        break;
    }
    (path, rest.to_owned())
}

/// Every code backroom itself records (kept in step with [`BootProblem`]'s documentation).
pub(crate) mod codes {
    pub(crate) const BUILDER: &str = "builder";
    pub(crate) const PANEL_ID: &str = "panel_id";
    pub(crate) const MOUNT: &str = "mount";
    pub(crate) const DISCOVERY: &str = "discovery";
    pub(crate) const PAGE_ACTION: &str = "page_action";
    pub(crate) const TENANCY: &str = "tenancy";
    pub(crate) const LANGUAGE: &str = "language";
    pub(crate) const RELATION: &str = "relation";
    pub(crate) const EXTENSION: &str = "extension";
    pub(crate) const EXTENSION_REFERENCE: &str = "extension_reference";
    pub(crate) const PANEL_SETTING: &str = "panel_setting";
    pub(crate) const NAV_LINK: &str = "nav_link";
    pub(crate) const NAV_GROUP: &str = "nav_group";
    pub(crate) const MENU_ORDER: &str = "menu_order";
    pub(crate) const PERSONAL_TOKENS: &str = "personal_tokens";
    pub(crate) const GUARDRAILS: &str = "guardrails";
    #[cfg(any(test, feature = "ai"))]
    pub(crate) const ASSISTANT: &str = "assistant";
    pub(crate) const OAUTH: &str = "oauth";
    pub(crate) const IMPERSONATION: &str = "impersonation";
    pub(crate) const RESOURCE: &str = "resource";
    pub(crate) const FIELD: &str = "field";
    pub(crate) const RESOURCE_CONFIG: &str = "resource_config";
    pub(crate) const MODEL_CONFIG: &str = "model_config";
    pub(crate) const LIST: &str = "list";
    pub(crate) const RELATION_WRITE: &str = "relation_write";
    pub(crate) const FILTER: &str = "filter";
    pub(crate) const STORE: &str = "store";
    pub(crate) const RELATED_LIST: &str = "related_list";
    pub(crate) const ACTION: &str = "action";
    pub(crate) const RECORD_LINK: &str = "record_link";
    pub(crate) const ROW_BUTTONS: &str = "row_buttons";
    pub(crate) const METRIC: &str = "metric";
    pub(crate) const AGGREGATES: &str = "aggregates";
    pub(crate) const WIDGET: &str = "widget";
    pub(crate) const PAGE: &str = "page";
    pub(crate) const RECORD_WIDGET: &str = "record_widget";
    pub(crate) const LIST_WIDGET: &str = "list_widget";
    pub(crate) const BOARD: &str = "board";
    pub(crate) const FILES: &str = "files";
    pub(crate) const DASHBOARD: &str = "dashboard";
    pub(crate) const TOOL_NAME: &str = "tool_name";
    pub(crate) const SESSION_GUARD: &str = "session_guard";
    pub(crate) const FILE_OWNER: &str = "file_owner";
    pub(crate) const VIEW_AS: &str = "view_as";
    pub(crate) const MYSQL_SETTINGS: &str = "mysql_settings";
    pub(crate) const PIVOT: &str = "pivot";
    pub(crate) const WINDOW_FUNCTIONS: &str = "window_functions";
    pub(crate) const STALE_FILES: &str = "stale_files";
    pub(crate) const IMPORT: &str = "import";
    pub(crate) const LIST_SHAPE: &str = "list_shape";
    pub(crate) const INLINE: &str = "inline";
    pub(crate) const REORDER: &str = "reorder";

    #[cfg(test)]
    pub(crate) const ALL: &[&str] = &[
        BUILDER,
        PANEL_ID,
        MOUNT,
        DISCOVERY,
        PAGE_ACTION,
        TENANCY,
        LANGUAGE,
        RELATION,
        EXTENSION,
        EXTENSION_REFERENCE,
        PANEL_SETTING,
        NAV_LINK,
        NAV_GROUP,
        MENU_ORDER,
        PERSONAL_TOKENS,
        GUARDRAILS,
        ASSISTANT,
        OAUTH,
        IMPERSONATION,
        RESOURCE,
        FIELD,
        RESOURCE_CONFIG,
        MODEL_CONFIG,
        LIST,
        RELATION_WRITE,
        FILTER,
        STORE,
        RELATED_LIST,
        ACTION,
        RECORD_LINK,
        ROW_BUTTONS,
        METRIC,
        AGGREGATES,
        WIDGET,
        PAGE,
        RECORD_WIDGET,
        LIST_WIDGET,
        BOARD,
        FILES,
        DASHBOARD,
        TOOL_NAME,
        SESSION_GUARD,
        FILE_OWNER,
        VIEW_AS,
        MYSQL_SETTINGS,
        PIVOT,
        WINDOW_FUNCTIONS,
        STALE_FILES,
        IMPORT,
        LIST_SHAPE,
        INLINE,
        REORDER,
    ];
}

/// What boot's error says: one problem reads as it always has, several are numbered under a
/// header. A panel's problem is rendered with its panel; an application-wide one after `backroom: `.
pub(crate) fn render_boot(problems: &[BootProblem]) -> String {
    let line = |problem: &BootProblem| {
        if problem.in_panel() {
            problem.to_string()
        } else {
            format!("backroom: {problem}")
        }
    };
    match problems {
        [one] => line(one),
        many => {
            let mut out = format!("backroom boot failed with {} configuration problems:", many.len());
            for (index, problem) in many.iter().enumerate() {
                out.push_str(&format!("\n  {}. {}", index + 1, line(problem)));
            }
            out
        }
    }
}

/// What `validate_schemas` (one panel) says: like boot, without the panel or a `backroom` prefix.
pub(crate) fn render_panel(problems: &[BootProblem]) -> String {
    let line = |problem: &BootProblem| {
        let rest = match problem.path.first() {
            Some(PathPart::Panel { .. }) => &problem.path[1..],
            _ => &problem.path[..],
        };
        BootProblem::new(rest.to_vec(), problem.code, problem.message.clone()).to_string()
    };
    match problems {
        [one] => line(one),
        many => {
            let mut out = format!("{} configuration problems:", many.len());
            for (index, problem) in many.iter().enumerate() {
                out.push_str(&format!("\n  {}. {}", index + 1, line(problem)));
            }
            out
        }
    }
}

/// What an extension's boot check sees of its panel (read-only).
#[derive(Debug)]
pub struct ExtensionCheckContext<'a> {
    pub(crate) panel: &'a str,
    pub(crate) extension: &'a str,
    pub(crate) resources: Vec<&'a str>,
    pub(crate) pages: Vec<&'a str>,
    pub(crate) widgets: Vec<&'a str>,
}

impl ExtensionCheckContext<'_> {
    /// The panel id.
    #[must_use]
    pub fn panel(&self) -> &str {
        self.panel
    }

    /// This extension's id.
    #[must_use]
    pub fn extension(&self) -> &str {
        self.extension
    }

    /// The panel's resource slugs, in registry order.
    #[must_use]
    pub fn resources(&self) -> &[&str] {
        &self.resources
    }

    /// The panel's page ids, in declaration order.
    #[must_use]
    pub fn pages(&self) -> &[&str] {
        &self.pages
    }

    /// The panel's widget ids (`.widget(..)` and the dashboard's `d.widget(..)`).
    #[must_use]
    pub fn widgets(&self) -> &[&str] {
        &self.widgets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(id: &str) -> PathPart {
        PathPart::Panel {
            id: id.to_owned(),
            occurrence: None,
        }
    }

    #[test]
    fn problems_keep_order_and_dedup_by_the_whole_triple() {
        let mut problems = Problems::new();
        problems.scoped(panel("main"), |p| {
            p.scoped(PathPart::Resource("orders".into()), |p| {
                p.push_at(&[PathPart::Field("a".into())], "field", "same");
                p.push_at(&[PathPart::Field("b".into())], "field", "same");
                p.push_at(&[PathPart::Field("a".into())], "field", "same");
                p.push_at(&[PathPart::Field("a".into())], "other", "same");
            });
        });
        let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
        assert_eq!(
            lines,
            [
                "backroom panel `main`: resource `orders`: field `a`: same",
                "backroom panel `main`: resource `orders`: field `b`: same",
                "backroom panel `main`: resource `orders`: field `a`: same",
            ]
        );
        assert_eq!(problems.len(), 3);
        assert_eq!(problems.iter().nth(2).map(|p| p.code), Some("other"));
    }

    #[test]
    fn problems_scoped_restores_the_scope() {
        let mut problems = Problems::new();
        let depth = problems.scoped(panel("main"), |p| {
            p.scoped(PathPart::Resource("x".into()), |p| p.scope.len())
        });
        assert_eq!(depth, 2);
        problems.push("panel_id", "top");
        assert_eq!(problems.iter().next().map(|p| p.path.len()), Some(0));
    }

    #[test]
    fn renders_every_path_part() {
        let parts = [
            (panel("a"), "backroom panel `a`"),
            (
                PathPart::Panel {
                    id: "a".into(),
                    occurrence: Some(2),
                },
                "backroom panel `a` (#2)",
            ),
            (PathPart::Resource("r".into()), "resource `r`"),
            (PathPart::Page("p".into()), "page `p`"),
            (PathPart::Action("x".into()), "action `x`"),
            (PathPart::Field("f".into()), "field `f`"),
            (PathPart::Widget("w".into()), "widget `w`"),
            (PathPart::Metric("m".into()), "metric `m`"),
            (PathPart::Extension("e".into()), "extension `e`"),
            (PathPart::Other("free text".into()), "free text"),
        ];
        for (part, rendered) in parts {
            assert_eq!(part.to_string(), rendered);
        }
        assert_eq!(BootProblem::new(Vec::new(), "x", "alone").to_string(), "alone");
    }

    #[test]
    fn renders_one_and_many() {
        let one = vec![BootProblem::new(vec![panel("main")], "panel_setting", "bad")];
        assert_eq!(render_boot(&one), "backroom panel `main`: bad");
        assert_eq!(render_panel(&one), "bad");
        let app = vec![BootProblem::new(Vec::new(), "mount", "clash")];
        assert_eq!(render_boot(&app), "backroom: clash");
        let two = vec![one[0].clone(), app[0].clone()];
        assert_eq!(
            render_boot(&two),
            "backroom boot failed with 2 configuration problems:\n  1. backroom panel `main`: bad\n  2. backroom: clash"
        );
        assert_eq!(render_panel(&two), "2 configuration problems:\n  1. bad\n  2. clash");
    }

    #[test]
    fn parsed_locations_render_as_written() {
        for message in [
            "resource `orders`: field `gift`: why",
            "page `p`: widget `w`: why",
            "field `x` of resource `y`: why",
            "resource `o`: file field `doc`: why",
            "plain",
            "extension `geo` is registered twice",
        ] {
            let (path, rest) = parse_location(message);
            assert_eq!(BootProblem::new(path, "x", rest).to_string(), message);
        }
        let (path, rest) = parse_location("resource `orders`: action `refund`: why");
        assert_eq!(
            path,
            [PathPart::Resource("orders".into()), PathPart::Action("refund".into())]
        );
        assert_eq!(rest, "why");
    }

    #[test]
    fn codes_are_listed() {
        let docs = include_str!("problems.rs");
        let start = docs.find("backroom's own codes are:").expect("the code list");
        let list = &docs[start..start + 900];
        for code in codes::ALL {
            assert!(
                list.contains(&format!("`{code}`")),
                "`{code}` isn't in BootProblem's docs"
            );
        }
        // Every code the module declares is in `ALL`, once.
        let module = &docs[docs.find("pub(crate) mod codes").expect("the codes")..];
        let module = &module[..module.find("pub(crate) const ALL").expect("ALL")];
        let mut declared: Vec<&str> = module
            .lines()
            .filter_map(|line| line.trim().strip_prefix("pub(crate) const "))
            .filter_map(|line| line.split('"').nth(1))
            .collect();
        let mut all = codes::ALL.to_vec();
        all.sort_unstable();
        declared.sort_unstable();
        assert_eq!(all, declared, "`ALL` lists every code once");
    }
}
