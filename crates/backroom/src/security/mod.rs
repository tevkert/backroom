//! The security kernel: operations, access decisions, the row-scope AST, and field permissions.
//!
//! Every surface goes through [`enforce`]; no handler touches a `ResourceStore` directly.

pub(crate) mod columns;
pub mod dry_run;
pub mod enforce;
mod export;
pub(crate) mod relative;
pub mod tokens;

use serde::{Deserialize, Serialize};

use crate::context::{Actor, ActorKind, BackroomError};
use crate::explain::{NoTrace, Trace};
use crate::schema::FieldDef;
use crate::wire::explain::{CheckKind, Verdict};

/// An operation an actor attempts on a resource.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Op {
    /// List / count records.
    List,
    /// Fetch one record.
    Get,
    /// Create a record.
    Create,
    /// Update a record.
    Update,
    /// Delete a record.
    Delete,
    /// Export records.
    Export,
    /// Restore trashed records (`@restore`).
    Restore,
    /// Delete trashed records permanently (`@force_delete`).
    ForceDelete,
    /// Run the named resource action.
    Action(String),
    /// Resolve the named widget.
    Widget(String),
}

impl Op {
    /// Whether the operation writes: CRUD and the record lifecycle (restore, delete permanently).
    /// Read-only actors may do none of them, nor see trash.
    pub const fn is_write(&self) -> bool {
        matches!(
            self,
            Self::Create | Self::Update | Self::Delete | Self::Restore | Self::ForceDelete
        )
    }
}

/// A resource policy decision.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Access {
    /// The operation is allowed on every row.
    Allow,
    /// The operation is denied.
    Deny,
    /// The operation is allowed only on rows matching the expression.
    Scope(FilterExpr),
}

/// A portable, parameterized row predicate.
///
/// On the wire it is internally tagged by `op`; `And` / `Or` carry their operands in `items`
/// (`{"op":"and","items":[…]}`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(into = "FilterExprRepr", try_from = "FilterExprRepr")]
#[non_exhaustive]
pub enum FilterExpr {
    /// `col = val`
    Eq {
        /// Column.
        col: String,
        /// Value.
        val: FilterValue,
    },
    /// `col <> val`
    Ne {
        /// Column.
        col: String,
        /// Value.
        val: FilterValue,
    },
    /// `col IN (vals)`
    In {
        /// Column.
        col: String,
        /// Values.
        vals: Vec<FilterValue>,
    },
    /// `col > val`
    Gt {
        /// Column.
        col: String,
        /// Value.
        val: FilterValue,
    },
    /// `col >= val`
    Gte {
        /// Column.
        col: String,
        /// Value.
        val: FilterValue,
    },
    /// `col < val`
    Lt {
        /// Column.
        col: String,
        /// Value.
        val: FilterValue,
    },
    /// `col <= val`
    Lte {
        /// Column.
        col: String,
        /// Value.
        val: FilterValue,
    },
    /// Case-insensitive substring match.
    Contains {
        /// Column.
        col: String,
        /// Substring.
        val: String,
    },
    /// `col IS NULL` / `col IS NOT NULL`
    IsNull {
        /// Column.
        col: String,
        /// `true` for `IS NULL`.
        is_null: bool,
    },
    /// Conjunction. Must not be empty.
    And(Vec<FilterExpr>),
    /// Disjunction. Must not be empty.
    Or(Vec<FilterExpr>),
    /// An opaque database condition with the columns it declares it reads (built with
    /// [`Clause::sql`](crate::policy::Clause::sql)). It serializes as `{"op":"sql","reads":[..]}` for
    /// `inspect`, and never deserializes, so no surface can produce one.
    Sql(SqlCondition),
    /// A relation predicate (built with [`Clause::has`](crate::policy::Clause::has),
    /// [`doesnt_have`](crate::policy::Clause::doesnt_have), [`related`](crate::policy::Clause::related)
    /// and [`not_related`](crate::policy::Clause::not_related), or a many field's `has` /
    /// `has_none`): rows with (`negate = false`) or without a related row the actor can see that
    /// matches `inner` (`None`: any row, [`Clause::all`](crate::policy::Clause::all)). It
    /// serializes for `inspect` (`{"op":"related","decl":..,"negate":..,"inner":..}`) and never
    /// deserializes. Its columns are the target's, so [`columns`](Self::columns) leaves them out.
    Related {
        /// The relation's declaration.
        decl: crate::relations::DeclId,
        /// `doesnt_have` / `has_none` / `not_related`.
        negate: bool,
        /// The clause on the related rows; `None` matches every one of them.
        inner: Option<Box<FilterExpr>>,
    },
    /// `left <op> right`: two stored columns of the same row (built with
    /// [`Clause::col_lt`](crate::policy::Clause::col_lt) and its siblings). A row where either is
    /// null never matches. On the wire: `{"op":"columns","left":..,"cmp":"lt","right":..}`.
    Columns {
        /// The left column.
        left: String,
        /// The comparison.
        op: ColumnOp,
        /// The right column.
        right: String,
    },
}

/// How [`FilterExpr::Columns`] compares its two columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ColumnOp {
    /// `left = right`
    Eq,
    /// `left <> right`
    Ne,
    /// `left < right`
    Lt,
    /// `left <= right`
    Lte,
    /// `left > right`
    Gt,
    /// `left >= right`
    Gte,
}

impl ColumnOp {
    /// Whether the comparison orders values (`<`, `<=`, `>`, `>=`), not only equates them.
    pub fn orders(self) -> bool {
        matches!(self, Self::Lt | Self::Lte | Self::Gt | Self::Gte)
    }

    /// The SQL operator.
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::Ne => "<>",
            Self::Lt => "<",
            Self::Lte => "<=",
            Self::Gt => ">",
            Self::Gte => ">=",
        }
    }

    /// Whether `ordering` (left against right) satisfies the comparison.
    pub(crate) fn holds(self, ordering: std::cmp::Ordering) -> bool {
        use std::cmp::Ordering::{Equal, Greater, Less};
        match self {
            Self::Eq => ordering == Equal,
            Self::Ne => ordering != Equal,
            Self::Lt => ordering == Less,
            Self::Lte => ordering != Greater,
            Self::Gt => ordering == Greater,
            Self::Gte => ordering != Less,
        }
    }
}

/// An opaque condition: a `laravel::db::Condition` the kernel can't inspect, the declared columns of
/// this row it reads, and a debug name. Equality is identity.
#[derive(Clone)]
pub struct SqlCondition {
    condition: std::sync::Arc<laravel::db::Condition>,
    reads: Vec<String>,
    name: String,
    /// A hypothetical actor's dynamic rule, as `inspect` prints it. It matches no row.
    symbolic: Option<String>,
}

impl SqlCondition {
    /// An opaque condition over `reads` (which must not be empty).
    pub fn new(reads: Vec<String>, condition: laravel::db::Condition, name: impl Into<String>) -> Self {
        Self {
            condition: std::sync::Arc::new(condition),
            reads,
            name: name.into(),
            symbolic: None,
        }
    }

    /// A hypothetical actor's grant from a dynamic rule. It matches no
    /// row, so nothing that reads data under a hypothetical actor sees a real row through it, and
    /// `inspect` prints it as `rule` wherever it ends up in the decision.
    pub(crate) fn symbolic(reads: Vec<String>, rule: String) -> Self {
        Self {
            condition: std::sync::Arc::new(laravel::db::Condition::from(laravel::db::raw!("1 = 0"))),
            reads,
            name: rule.clone(),
            symbolic: Some(rule),
        }
    }

    /// The rule a hypothetical grant stands for.
    pub(crate) fn symbolic_rule(&self) -> Option<&str> {
        self.symbolic.as_deref()
    }

    /// The condition.
    pub fn condition(&self) -> &laravel::db::Condition {
        &self.condition
    }

    /// The declared columns.
    pub fn reads(&self) -> &[String] {
        &self.reads
    }

    /// The debug name.
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl PartialEq for SqlCondition {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.condition, &other.condition)
    }
}

impl std::fmt::Debug for SqlCondition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlCondition")
            .field("name", &self.name)
            .field("reads", &self.reads)
            .finish_non_exhaustive()
    }
}

/// The serde representation of [`FilterExpr`].
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum FilterExprRepr {
    Eq {
        col: String,
        val: FilterValue,
    },
    Ne {
        col: String,
        val: FilterValue,
    },
    In {
        col: String,
        vals: Vec<FilterValue>,
    },
    Gt {
        col: String,
        val: FilterValue,
    },
    Gte {
        col: String,
        val: FilterValue,
    },
    Lt {
        col: String,
        val: FilterValue,
    },
    Lte {
        col: String,
        val: FilterValue,
    },
    Contains {
        col: String,
        val: String,
    },
    IsNull {
        col: String,
        is_null: bool,
    },
    And {
        items: Vec<FilterExpr>,
    },
    Or {
        items: Vec<FilterExpr>,
    },
    Sql {
        reads: Vec<String>,
    },
    Related {
        decl: ReprDecl,
        negate: bool,
        inner: Option<Box<FilterExpr>>,
    },
    Columns {
        left: String,
        cmp: ColumnOp,
        right: String,
    },
}

/// A relation node's declaration on the wire: serialized as `"slug.field"` for `inspect`, never
/// deserialized.
struct ReprDecl(crate::relations::DeclId);

impl Serialize for ReprDecl {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ReprDecl {
    fn deserialize<D: serde::Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(serde::de::Error::custom("relation predicates can't be deserialized"))
    }
}

impl From<FilterExpr> for FilterExprRepr {
    fn from(expr: FilterExpr) -> Self {
        match expr {
            FilterExpr::Eq { col, val } => Self::Eq { col, val },
            FilterExpr::Ne { col, val } => Self::Ne { col, val },
            FilterExpr::In { col, vals } => Self::In { col, vals },
            FilterExpr::Gt { col, val } => Self::Gt { col, val },
            FilterExpr::Gte { col, val } => Self::Gte { col, val },
            FilterExpr::Lt { col, val } => Self::Lt { col, val },
            FilterExpr::Lte { col, val } => Self::Lte { col, val },
            FilterExpr::Contains { col, val } => Self::Contains { col, val },
            FilterExpr::IsNull { col, is_null } => Self::IsNull { col, is_null },
            FilterExpr::And(items) => Self::And { items },
            FilterExpr::Or(items) => Self::Or { items },
            FilterExpr::Sql(sql) => Self::Sql { reads: sql.reads },
            FilterExpr::Related { decl, negate, inner } => Self::Related {
                decl: ReprDecl(decl),
                negate,
                inner,
            },
            FilterExpr::Columns { left, op, right } => Self::Columns { left, cmp: op, right },
        }
    }
}

impl TryFrom<FilterExprRepr> for FilterExpr {
    type Error = String;

    fn try_from(repr: FilterExprRepr) -> Result<Self, String> {
        Ok(match repr {
            FilterExprRepr::Eq { col, val } => Self::Eq { col, val },
            FilterExprRepr::Ne { col, val } => Self::Ne { col, val },
            FilterExprRepr::In { col, vals } => Self::In { col, vals },
            FilterExprRepr::Gt { col, val } => Self::Gt { col, val },
            FilterExprRepr::Gte { col, val } => Self::Gte { col, val },
            FilterExprRepr::Lt { col, val } => Self::Lt { col, val },
            FilterExprRepr::Lte { col, val } => Self::Lte { col, val },
            FilterExprRepr::Contains { col, val } => Self::Contains { col, val },
            FilterExprRepr::IsNull { col, is_null } => Self::IsNull { col, is_null },
            FilterExprRepr::And { items } => Self::And(items),
            FilterExprRepr::Or { items } => Self::Or(items),
            FilterExprRepr::Sql { .. } => return Err("opaque `sql` conditions can't be deserialized".to_owned()),
            FilterExprRepr::Related { .. } => return Err("relation predicates can't be deserialized".to_owned()),
            FilterExprRepr::Columns { left, cmp, right } => Self::Columns { left, op: cmp, right },
        })
    }
}

/// A scalar bound in a [`FilterExpr`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum FilterValue {
    /// SQL NULL.
    Null,
    /// Boolean.
    Bool(bool),
    /// Integer.
    Int(i64),
    /// Float.
    Float(f64),
    /// Text.
    Str(String),
    /// A UUID bound as a native UUID. Policies build it in Rust; on the wire it is a string and
    /// reads back as [`Str`](Self::Str).
    Uuid(uuid::Uuid),
    /// A day relative to today, as the start of that day (built with
    /// [`FieldFilter::before`](crate::policy::FieldFilter::before) and its siblings). Only `Lt` and
    /// `Gte` carry one, and the kernel replaces it with the column's bound on the panel's clock
    /// before any store sees the clause. It serializes as `{"today": -7}` and never deserializes.
    #[serde(skip_deserializing)]
    Relative(crate::policy::RelativeDate),
}

impl From<uuid::Uuid> for FilterValue {
    fn from(value: uuid::Uuid) -> Self {
        Self::Uuid(value)
    }
}

impl From<&str> for FilterValue {
    fn from(value: &str) -> Self {
        Self::Str(value.to_owned())
    }
}

impl From<String> for FilterValue {
    fn from(value: String) -> Self {
        Self::Str(value)
    }
}

impl From<i64> for FilterValue {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<bool> for FilterValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<f64> for FilterValue {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl FilterExpr {
    /// The rules of the hypothetical grants in the expression: the placeholders a hypothetical
    /// actor's dynamic rules and tenancy leave, which match no row.
    pub(crate) fn symbolic_rules(&self) -> Vec<&str> {
        match self {
            Self::Sql(sql) => sql.symbolic_rule().into_iter().collect(),
            Self::And(items) | Self::Or(items) => items.iter().flat_map(Self::symbolic_rules).collect(),
            Self::Related { inner: Some(inner), .. } => inner.symbolic_rules(),
            _ => Vec::new(),
        }
    }

    /// `col = val`
    pub fn eq(col: impl Into<String>, val: impl Into<FilterValue>) -> Self {
        Self::Eq {
            col: col.into(),
            val: val.into(),
        }
    }

    /// `col <> val`
    pub fn ne(col: impl Into<String>, val: impl Into<FilterValue>) -> Self {
        Self::Ne {
            col: col.into(),
            val: val.into(),
        }
    }

    /// `col IN (vals)`
    pub fn is_in<V: Into<FilterValue>>(col: impl Into<String>, vals: impl IntoIterator<Item = V>) -> Self {
        Self::In {
            col: col.into(),
            vals: vals.into_iter().map(Into::into).collect(),
        }
    }

    /// Fails closed on empty `And([])` / `Or([])` anywhere in the tree (never a tautology), and
    /// on an empty `In` list.
    pub fn validate(&self) -> Result<(), BackroomError> {
        match self {
            Self::And(items) | Self::Or(items) => {
                if items.is_empty() {
                    return Err(BackroomError::Forbidden("Empty scope expressions are rejected.".into()));
                }
                items.iter().try_for_each(Self::validate)
            }
            Self::In { vals, .. } if vals.is_empty() => {
                Err(BackroomError::Forbidden("Empty `in` lists are rejected.".into()))
            }
            Self::Sql(sql) if sql.reads.is_empty() && sql.symbolic.is_none() => Err(BackroomError::Forbidden(
                "An opaque condition must declare the columns it reads."
                    .to_owned()
                    .into(),
            )),
            Self::Related { inner: Some(inner), .. } => inner.validate(),
            _ => Ok(()),
        }
    }

    /// Whether any operand, at any depth, is a relation predicate ([`FilterExpr::Related`]).
    pub fn has_related(&self) -> bool {
        match self {
            Self::Related { .. } => true,
            Self::And(items) | Self::Or(items) => items.iter().any(Self::has_related),
            _ => false,
        }
    }

    /// How deep relation predicates nest: `0` without one, `1` for `has(..)`, `2` for a `has`
    /// inside another's inner clause.
    pub fn related_depth(&self) -> usize {
        match self {
            Self::Related { inner, .. } => 1 + inner.as_deref().map_or(0, Self::related_depth),
            Self::And(items) | Self::Or(items) => items.iter().map(Self::related_depth).max().unwrap_or(0),
            _ => 0,
        }
    }

    /// The outermost relation predicates of the expression (not those nested in another's inner
    /// clause), in pre-order.
    pub(crate) fn related_nodes(&self) -> Vec<&Self> {
        let mut nodes = Vec::new();
        self.collect_related(&mut nodes);
        nodes
    }

    fn collect_related<'a>(&'a self, nodes: &mut Vec<&'a Self>) {
        match self {
            Self::Related { .. } => nodes.push(self),
            Self::And(items) | Self::Or(items) => items.iter().for_each(|item| item.collect_related(nodes)),
            _ => {}
        }
    }

    /// Whether any operand, at any depth, is opaque ([`FilterExpr::Sql`]). A relation predicate's
    /// inner clause runs on the target's store, isolated, so it doesn't count.
    pub fn is_opaque(&self) -> bool {
        match self {
            Self::Sql(_) => true,
            Self::And(items) | Self::Or(items) => items.iter().any(Self::is_opaque),
            _ => false,
        }
    }

    /// [`is_opaque`](Self::is_opaque), relation predicates' inner clauses included.
    pub fn is_opaque_anywhere(&self) -> bool {
        match self {
            Self::Sql(_) => true,
            Self::And(items) | Self::Or(items) => items.iter().any(Self::is_opaque_anywhere),
            Self::Related { inner, .. } => inner.as_deref().is_some_and(Self::is_opaque_anywhere),
            _ => false,
        }
    }

    /// Every column the expression references: each transparent operand's column, and each opaque
    /// operand's declared reads. A relation predicate's inner columns belong to the target (whose read gate
    /// checks them per actor), so they aren't listed.
    pub fn columns(&self) -> Vec<&str> {
        let mut columns = Vec::new();
        self.collect_columns(&mut columns);
        columns
    }

    fn collect_columns<'a>(&'a self, columns: &mut Vec<&'a str>) {
        match self {
            Self::Eq { col, .. }
            | Self::Ne { col, .. }
            | Self::In { col, .. }
            | Self::Gt { col, .. }
            | Self::Gte { col, .. }
            | Self::Lt { col, .. }
            | Self::Lte { col, .. }
            | Self::Contains { col, .. }
            | Self::IsNull { col, .. } => columns.push(col),
            Self::And(items) | Self::Or(items) => items.iter().for_each(|item| item.collect_columns(columns)),
            Self::Sql(sql) => columns.extend(sql.reads.iter().map(String::as_str)),
            Self::Related { .. } => {}
            Self::Columns { left, right, .. } => {
                columns.push(left);
                columns.push(right);
            }
        }
    }

    /// Whether any operand, at any depth (relation predicates' inner clauses included), is a day
    /// relative to today that hasn't been resolved yet.
    pub(crate) fn has_relative(&self) -> bool {
        self.any_relative(&|_| true)
    }

    pub(crate) fn any_relative(&self, test: &impl Fn(crate::policy::RelativeDate) -> bool) -> bool {
        let matches = |val: &FilterValue| matches!(val, FilterValue::Relative(day) if test(*day));
        match self {
            Self::Eq { val, .. }
            | Self::Ne { val, .. }
            | Self::Gt { val, .. }
            | Self::Gte { val, .. }
            | Self::Lt { val, .. }
            | Self::Lte { val, .. } => matches(val),
            Self::In { vals, .. } => vals.iter().any(matches),
            Self::And(items) | Self::Or(items) => items.iter().any(|item| item.any_relative(test)),
            Self::Related { inner, .. } => inner.as_deref().is_some_and(|item| item.any_relative(test)),
            Self::Contains { .. } | Self::IsNull { .. } | Self::Sql(_) | Self::Columns { .. } => false,
        }
    }

    /// Whether any operand, at any depth (relation predicates' inner clauses included), compares
    /// two columns.
    pub(crate) fn has_columns(&self) -> bool {
        match self {
            Self::Columns { .. } => true,
            Self::And(items) | Self::Or(items) => items.iter().any(Self::has_columns),
            Self::Related { inner, .. } => inner.as_deref().is_some_and(Self::has_columns),
            _ => false,
        }
    }

    /// `self AND other`, flattening nested non-empty conjunctions. An empty group is kept as an
    /// operand so [`validate`](Self::validate) still rejects it.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        let mut items = Vec::new();
        for expr in [self, other] {
            match expr {
                Self::And(inner) if !inner.is_empty() => items.extend(inner),
                expr => items.push(expr),
            }
        }
        Self::And(items)
    }

    /// Conjunction of optional expressions; `None` when both are absent.
    pub fn and_opt(left: Option<Self>, right: Option<Self>) -> Option<Self> {
        match (left, right) {
            (Some(left), Some(right)) => Some(left.and(right)),
            (Some(expr), None) | (None, Some(expr)) => Some(expr),
            (None, None) => None,
        }
    }
}

/// Whether `actor` may read `field`.
///
/// Agents and services (every non-human actor) don't read a field that is
/// [`human_only`](FieldDef::human_only) or redacted; a non-empty `read_roles` list requires one of
/// its roles.
///
/// A computed field also needs every gate copied from the columns it reads
/// ([`FieldDef::read_gates`]).
pub fn can_read_field(actor: &Actor, field: &FieldDef) -> bool {
    can_read_field_traced(actor, field, &mut NoTrace)
}

/// [`can_read_field`], recording the gate that refused into `trace`.
pub(crate) fn can_read_field_traced<T: Trace>(actor: &Actor, field: &FieldDef, trace: &mut T) -> bool {
    if field.is_write_only() {
        trace.decides(CheckKind::Field, Verdict::Denied, || "write-only".to_owned());
        return false;
    }
    if !passes_gate(actor, field.is_agent_hidden(), &field.read_roles) {
        trace.decides(CheckKind::Field, Verdict::Denied, || {
            if !actor.is_human() && field.human_only {
                "human-only".to_owned()
            } else if !actor.is_human() && field.redact_in_audit {
                "redacted fields are human-only".to_owned()
            } else {
                format!("needs one of roles [{}] to read", field.read_roles.join(", "))
            }
        });
        return false;
    }
    for gate in &field.read_gates {
        if !passes_gate(actor, gate.human_only, &gate.read_roles) {
            trace.decides(CheckKind::Field, Verdict::Denied, || {
                let why = if !actor.is_human() && gate.human_only {
                    "is human-only".to_owned()
                } else {
                    format!("needs one of roles [{}]", gate.read_roles.join(", "))
                };
                format!("reads `{}`, which {why}", gate.column)
            });
            return false;
        }
    }
    trace.check(CheckKind::Field, Verdict::Allowed, || "readable".to_owned());
    true
}

/// One read gate: agents and services don't pass a `human_only` one, and a non-empty
/// `read_roles` needs one of its roles.
fn passes_gate(actor: &Actor, human_only: bool, read_roles: &[String]) -> bool {
    if !actor.is_human() && human_only {
        return false;
    }
    read_roles.is_empty() || actor.has_any_role(read_roles)
}

/// Whether `actor` may write `field` through `op`: [`can_write_field`], the field isn't
/// hidden on that write, and an update doesn't write a `read_only_on_update` field.
pub fn can_write_field_on(actor: &Actor, field: &FieldDef, op: crate::schema::WriteOp) -> bool {
    can_write_field_on_traced(actor, field, op, &mut NoTrace)
}

/// [`can_write_field_on`], recording the gate that refused into `trace`.
pub(crate) fn can_write_field_on_traced<T: Trace>(
    actor: &Actor,
    field: &FieldDef,
    op: crate::schema::WriteOp,
    trace: &mut T,
) -> bool {
    if !can_write_field_traced(actor, field, trace) {
        return false;
    }
    let on = || match op {
        crate::schema::WriteOp::Create => "create",
        crate::schema::WriteOp::Update => "update",
    };
    if field.hidden_on(op) {
        trace.decides(CheckKind::Field, Verdict::Denied, || format!("hidden on {}", on()));
        return false;
    }
    if op == crate::schema::WriteOp::Update && field.read_only_on_update {
        trace.decides(CheckKind::Field, Verdict::Denied, || {
            "written on create only".to_owned()
        });
        return false;
    }
    trace.check(CheckKind::Field, Verdict::Allowed, || format!("writable on {}", on()));
    true
}

/// Whether `actor` may write `field` (assuming the operation itself is authorized). Writing a
/// field needs reading it, so agents and services never write one hidden from them.
pub fn can_write_field(actor: &Actor, field: &FieldDef) -> bool {
    can_write_field_traced(actor, field, &mut NoTrace)
}

/// [`can_write_field`], recording the gate that refused into `trace`.
fn can_write_field_traced<T: Trace>(actor: &Actor, field: &FieldDef, trace: &mut T) -> bool {
    // `set_on_create` / `set_on_save` fields are the server's: nobody writes them.
    if actor.is_read_only() {
        trace.decides(CheckKind::ActorMode, Verdict::Denied, || {
            "the actor is read-only".to_owned()
        });
        return false;
    }
    if field.read_only {
        trace.decides(CheckKind::Field, Verdict::Denied, || "read-only".to_owned());
        return false;
    }
    if field.is_stamped() {
        trace.decides(CheckKind::Field, Verdict::Denied, || {
            let server = field
                .server
                .as_ref()
                .and_then(|server| serde_json::to_value(server).ok())
                .and_then(|value| value.get("kind").and_then(|kind| kind.as_str()).map(str::to_owned))
                .unwrap_or_default();
            format!("the server sets it (`{server}`)")
        });
        return false;
    }
    if field.is_write_only() {
        if actor.kind != ActorKind::Human {
            trace.decides(CheckKind::Field, Verdict::Denied, || {
                "write-only fields are written by people".to_owned()
            });
            return false;
        }
        if !(field.write_roles.is_empty() || actor.has_any_role(&field.write_roles)) {
            trace.decides(CheckKind::Field, Verdict::Denied, || {
                format!("needs one of roles [{}] to write", field.write_roles.join(", "))
            });
            return false;
        }
        return true;
    }
    // A field the actor can't read isn't theirs to write: the read gate that refused decides.
    if !can_read_field_traced(actor, field, trace) {
        return false;
    }
    if !(field.write_roles.is_empty() || actor.has_any_role(&field.write_roles)) {
        trace.decides(CheckKind::Field, Verdict::Denied, || {
            format!("needs one of roles [{}] to write", field.write_roles.join(", "))
        });
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::FieldType;

    fn actor(kind: ActorKind, roles: &[&str]) -> Actor {
        Actor {
            id: "x".into(),
            kind,
            roles: roles.iter().map(|role| (*role).to_owned()).collect(),
            token_id: None,
            on_behalf_of: None,
            access_mode: crate::AccessMode::Full,
            claims: Default::default(),
        }
    }

    #[test]
    fn empty_boolean_groups_fail_closed() {
        assert!(FilterExpr::And(vec![]).validate().is_err());
        assert!(FilterExpr::Or(vec![]).validate().is_err());
        assert!(
            FilterExpr::And(vec![FilterExpr::eq("a", 1), FilterExpr::Or(vec![])])
                .validate()
                .is_err()
        );
        assert!(FilterExpr::is_in("a", Vec::<i64>::new()).validate().is_err());
        assert!(FilterExpr::eq("a", 1).validate().is_ok());
    }

    #[test]
    fn composing_never_erases_an_empty_group() {
        assert!(
            FilterExpr::And(vec![])
                .and(FilterExpr::eq("tenant_id", 7))
                .validate()
                .is_err()
        );
        assert!(
            FilterExpr::eq("tenant_id", 7)
                .and(FilterExpr::And(vec![]))
                .validate()
                .is_err()
        );
        assert!(
            FilterExpr::and_opt(Some(FilterExpr::And(vec![])), Some(FilterExpr::eq("a", 1)))
                .unwrap()
                .validate()
                .is_err()
        );
    }

    #[test]
    fn filter_exprs_round_trip_through_json() {
        let expr = FilterExpr::And(vec![FilterExpr::ne("status", "published"), FilterExpr::eq("n", 3)]);
        let json = serde_json::to_value(&expr).unwrap();
        assert_eq!(json["op"], "and");
        assert_eq!(
            json["items"][0],
            serde_json::json!({ "op": "ne", "col": "status", "val": "published" })
        );
        assert_eq!(serde_json::from_value::<FilterExpr>(json).unwrap(), expr);
    }

    #[test]
    fn field_permissions() {
        let notes = FieldDef::new("notes", FieldType::Text).read_roles(["admin"]);
        let title = FieldDef::new("title", FieldType::String);
        let status = FieldDef::new("status", FieldType::String).write_roles(["editor"]);

        let admin = actor(ActorKind::Human, &["admin"]);
        let editor = actor(ActorKind::Human, &["editor"]);
        let agent = actor(ActorKind::Agent, &["admin"]);

        assert!(can_read_field(&admin, &notes));
        assert!(!can_read_field(&editor, &notes));
        assert!(
            can_read_field(&agent, &notes),
            "an agent's roles count as a person's do"
        );
        assert!(can_write_field(&agent, &title));
        assert!(can_read_field(&agent, &status));
        assert!(!can_write_field(&agent, &status));

        let mut read_only = admin;
        read_only.access_mode = crate::AccessMode::from_read_only(true);
        assert!(!can_write_field(&read_only, &title));
    }

    #[test]
    fn agents_and_services_get_every_field_but_the_human_only_ones() {
        let plain = FieldDef::new("notes", FieldType::Text);
        let private = FieldDef::new("private", FieldType::Text).human_only();
        let redacted = FieldDef::new("iban", FieldType::String).redact_in_audit();
        let password = FieldDef::new("password", FieldType::Password);
        let person = actor(ActorKind::Human, &["admin"]);
        for kind in [ActorKind::Agent, ActorKind::Service] {
            let bot = actor(kind, &["admin"]);
            assert!(can_read_field(&bot, &plain) && can_write_field(&bot, &plain));
            for hidden in [&private, &redacted, &password] {
                assert!(!can_read_field(&bot, hidden), "{kind:?} reads {}", hidden.name);
                assert!(!can_write_field(&bot, hidden), "{kind:?} writes {}", hidden.name);
            }
        }
        for field in [&private, &redacted] {
            assert!(can_read_field(&person, field) && can_write_field(&person, field));
        }
        assert!(!can_read_field(&person, &password) && can_write_field(&person, &password));
    }

    #[test]
    fn a_human_only_gate_closes_the_field_that_reads_it() {
        let mut derived = FieldDef::new("margin", FieldType::Integer);
        derived.read_gates.push(crate::schema::ReadGate {
            column: "cost".to_owned(),
            human_only: true,
            read_roles: Vec::new(),
        });
        assert!(can_read_field(&actor(ActorKind::Human, &[]), &derived));
        assert!(!can_read_field(&actor(ActorKind::Agent, &["admin"]), &derived));
    }
}
