//! Preset views: `View` and its definition, and how a view narrows the rows.

use super::*;

type ViewFn = Arc<dyn Fn(&AdminContext) -> Option<Result<FilterExpr, String>> + Send + Sync>;

/// How a view narrows the rows.
#[derive(Clone)]
pub(crate) enum ViewClause {
    /// The same clause for everyone (`None`: the bare list).
    Static(Option<Result<FilterExpr, String>>),
    /// Built per viewer from declared reads; `None` hides the view.
    Dynamic { reads: Vec<String>, build: ViewFn },
}

/// A preset view, erased.
#[derive(Clone)]
pub struct ViewDef {
    /// The name (`view=…`).
    pub name: String,
    /// The tab's label.
    pub label: String,
    /// The tab's tooltip.
    pub help: Option<String>,
    pub(crate) clause: ViewClause,
    pub(crate) sort: Option<Sort>,
    pub(crate) list_columns: Option<Vec<String>>,
    pub(crate) badge: Option<Tone>,
    pub(crate) default: bool,
    pub(crate) count: bool,
    pub(crate) roles: Option<Vec<String>>,
    pub(crate) agent: bool,
    pub(crate) reads: Vec<String>,
}

impl std::fmt::Debug for ViewDef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ViewDef")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl ViewDef {
    /// The view's badge tone, if it is the resource's sidebar badge.
    pub const fn badge(&self) -> Option<Tone> {
        self.badge
    }

    /// Whether the view is built per viewer (`filter_with`).
    pub const fn is_dynamic(&self) -> bool {
        matches!(self.clause, ViewClause::Dynamic { .. })
    }

    /// The columns the view reads: the static clause's, or the declared reads, and `.reads`.
    pub(crate) fn columns(&self) -> Vec<String> {
        let mut columns = self.reads.clone();
        match &self.clause {
            ViewClause::Static(Some(Ok(expr))) => {
                columns.extend(expr.columns().into_iter().map(str::to_owned));
            }
            ViewClause::Dynamic { reads, .. } => columns.extend(reads.iter().cloned()),
            ViewClause::Static(_) => {}
        }
        columns
    }

    /// Whether the (static) clause is opaque.
    pub(crate) fn opaque(&self) -> bool {
        matches!(&self.clause, ViewClause::Static(Some(Ok(expr))) if expr.is_opaque())
    }
}

/// A preset view over model `M`: `View::new("unpaid", "Unpaid").filter(..)`.
pub struct View<M> {
    def: ViewDef,
    _model: PhantomData<fn() -> M>,
}

impl<M: 'static> View<M> {
    /// A view named `name` (a tab labelled `label`).
    pub fn new(name: &str, label: impl Into<String>) -> Self {
        Self {
            def: ViewDef {
                name: name.to_owned(),
                label: label.into(),
                help: None,
                clause: ViewClause::Static(None),
                sort: None,
                list_columns: None,
                badge: None,
                default: false,
                count: true,
                roles: None,
                agent: false,
                reads: Vec::new(),
            },
            _model: PhantomData,
        }
    }

    /// The columns the list shows while this view is active, in place of its defaults.
    /// Use model columns and computed field names in display order. Unreadable fields drop out.
    #[must_use]
    pub fn list_columns(mut self, columns: impl crate::model_resource::IntoListColumns<M>) -> Self {
        self.def.list_columns = Some(columns.list_names().into_iter().map(str::to_owned).collect());
        self
    }

    /// The rows the view shows (ANDed with the scope, the base clause, chips, and search).
    #[must_use]
    pub fn filter(mut self, clause: impl Into<Clause<M>>) -> Self {
        self.def.clause = ViewClause::Static(Some(clause.into().into_expr()));
        self
    }

    /// The rows the view shows, built per viewer from the columns `reads` declares (transparent
    /// clauses only); `None` hides the view from that viewer.
    #[must_use]
    pub fn filter_with<C, F>(mut self, reads: impl IntoColumns<M>, build: F) -> Self
    where
        C: Into<Clause<M>>,
        F: Fn(&AdminContext) -> Option<C> + Send + Sync + 'static,
    {
        let build: ViewFn = Arc::new(move |ctx: &AdminContext| build(ctx).map(|clause| clause.into().into_expr()));
        self.def.clause = ViewClause::Dynamic {
            reads: reads.column_names().into_iter().map(str::to_owned).collect(),
            build,
        };
        self
    }

    /// The rows whose `owner` column is the viewer's key (a delegated agent's is its
    /// owner's), decoded exactly as the column's type. A viewer without a usable key sees the view
    /// with no rows, never every row. The view reads `owner` and is per viewer in `inspect`.
    ///
    /// ```ignore
    /// View::owned("mine", "Assigned to me", Order::assignee_id)
    /// ```
    pub fn owned<K>(name: &str, label: impl Into<String>, owner: laravel::model::Column<M, K>) -> Self
    where
        K: DeserializeOwned + serde::Serialize + 'static,
    {
        let column = owner.name();
        let build: ViewFn =
            Arc::new(move |ctx: &AdminContext| Some(Ok(crate::policy::owned_expr::<K>(&ctx.actor, column))));
        let mut view = Self::new(name, label);
        view.def.clause = ViewClause::Dynamic {
            reads: vec![column.to_owned()],
            build,
        };
        view
    }

    /// The view's sort, when the request names none (and the viewer may sort by it).
    #[must_use]
    pub fn sort<T>(mut self, column: laravel::model::Column<M, T>, direction: crate::resource::Direction) -> Self {
        self.def.sort = Some(Sort {
            field: column.name().to_owned(),
            descending: direction == crate::resource::Direction::Desc,
            by_key: false,
        });
        self
    }

    /// The tab's tooltip.
    #[must_use]
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.def.help = Some(help.into());
        self
    }

    /// Makes the view's count the resource's sidebar badge.
    #[must_use]
    pub const fn badge(mut self, tone: Tone) -> Self {
        self.def.badge = Some(tone);
        self
    }

    /// The panel's home link opens on this view.
    #[must_use]
    pub const fn default(mut self) -> Self {
        self.def.default = true;
        self
    }

    /// Whether the tab shows a count (default `true`).
    #[must_use]
    pub const fn count(mut self, count: bool) -> Self {
        self.def.count = count;
        self
    }

    /// Only actors holding one of `roles` (of any kind) may use the view.
    #[must_use]
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.def.roles = Some(roles.into_iter().map(Into::into).collect());
        self
    }

    /// Agents and services may use the view.
    #[must_use]
    pub const fn agent(mut self) -> Self {
        self.def.agent = true;
        self
    }

    /// Columns the view depends on beyond its clause; the actor must read them.
    #[must_use]
    pub fn reads(mut self, columns: impl IntoColumns<M>) -> Self {
        self.def
            .reads
            .extend(columns.column_names().into_iter().map(str::to_owned));
        self
    }

    /// The erased definition.
    pub fn into_def(self) -> ViewDef {
        self.def
    }
}

/// A resource file's preset views over model `M`: `views![..]`.
pub struct Views<M> {
    pub(crate) list: Vec<ViewDef>,
    _model: PhantomData<fn() -> M>,
}

impl<M> Default for Views<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M> Views<M> {
    /// No views.
    pub const fn new() -> Self {
        Self {
            list: Vec::new(),
            _model: PhantomData,
        }
    }

    /// Adds a view.
    #[must_use]
    pub fn with(mut self, view: View<M>) -> Self {
        self.list.push(view.def);
        self
    }
}
