//! Named filters: `Filter` and its definition, the input it takes and the clause it builds.

use super::*;

type BuildFn = Arc<dyn Fn(&Value) -> Result<FilterExpr, String> + Send + Sync>;

/// What a named filter takes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FilterInput {
    /// No input: on (`true`) or absent.
    Toggle,
    /// One value (or a list) of the profile schema `schema` (the published property schema),
    /// validated through the one-property `wrapper`.
    Value { schema: Value, wrapper: Value },
}

/// A named filter, erased.
#[derive(Clone)]
pub struct FilterDef {
    /// The name (`filter[name]=…`, MCP `filters.name`).
    pub name: String,
    /// The chip's label.
    pub label: String,
    /// The chip's tooltip and the schema's `description`.
    pub help: Option<String>,
    pub(crate) input: FilterInput,
    pub(crate) build: BuildFn,
    pub(crate) labels: Vec<(Value, String)>,
    pub(crate) default: Option<Value>,
    pub(crate) roles: Option<Vec<String>>,
    pub(crate) agent: bool,
    pub(crate) reads: Vec<String>,
    /// The columns the sample builds read (and `.reads`), recorded when the filter is declared.
    pub(crate) columns: Vec<String>,
    pub(crate) opaque: bool,
    pub(crate) error: Option<String>,
    /// The relation predicates a toggle's build returns (its outermost nodes, unbound),
    /// recorded when the filter is declared. Boot resolves them; availability plans them per actor.
    /// A value filter's are its reference's; a select's are every option's.
    pub(crate) related: Vec<FilterExpr>,
    /// A value filter with a relation predicate: its first sample build, whose whole
    /// tree every request's build must match (`same_shape`).
    pub(crate) reference: Option<FilterExpr>,
    /// Kernel-built (`related_eq`, `has_all`, ..): its shape is fixed by construction,
    /// and each relation node it builds matches one of the reference's (`has_all` repeats it).
    pub(crate) fixed: bool,
    /// A select's options, each with its own columns and relation nodes, gated alone.
    pub(crate) options: Vec<SelectOption>,
    /// `Filter::select`.
    pub(crate) select: bool,
    /// `.options_with(provider)`: the values the input takes, per request.
    pub(crate) options_with: Option<crate::provider::Provider>,
}

/// One option of a `Filter::select`, as its sample build recorded it.
#[derive(Clone, Debug)]
pub(crate) struct SelectOption {
    pub(crate) key: String,
    pub(crate) columns: Vec<String>,
    pub(crate) related: Vec<FilterExpr>,
}

impl std::fmt::Debug for FilterDef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FilterDef")
            .field("name", &self.name)
            .field("columns", &self.columns)
            .finish_non_exhaustive()
    }
}

/// A named filter over model `M`: `Filter::new("color", |color: String| ..)` or
/// `Filter::toggle("low_stock", || ..)`.
pub struct Filter<M> {
    def: FilterDef,
    _model: PhantomData<fn() -> M>,
}

/// The one-property wrapper a filter input's profile schema is generated through (the profile
/// needs an object root).
#[derive(JsonSchema)]
struct Wrap<T> {
    #[allow(dead_code)]
    value: T,
}

impl<M: 'static> Filter<M> {
    /// A filter taking one value of `T`: `bool`, an integer, `f64`, `String`, `IsoDate`, or an
    /// enum, or a `Vec` of strings, integers, or an enum.
    pub fn new<T, C, F>(name: &str, build: F) -> Self
    where
        T: DeserializeOwned + JsonSchema + 'static,
        C: Into<Clause<M>>,
        F: Fn(T) -> C + Send + Sync + 'static,
    {
        let build: BuildFn = Arc::new(move |value: &Value| {
            let input: T = serde_json::from_value(value.clone()).map_err(|error| error.to_string())?;
            build(input).into().into_expr()
        });
        let (input, error) = match crate::schema::profile::input_schema::<Wrap<T>>() {
            Ok(wrapper) => {
                let schema = wrapper["properties"]["value"].clone();
                match input_shape(&schema) {
                    Ok(()) => (
                        FilterInput::Value {
                            schema: strip(&schema),
                            wrapper,
                        },
                        None,
                    ),
                    Err(error) => (FilterInput::Toggle, Some(error)),
                }
            }
            Err(_) => (
                FilterInput::Toggle,
                Some("struct inputs aren't supported yet; use one value or a list".to_owned()),
            ),
        };
        Self::declare(name, input, build, error)
    }

    /// A single-choice filter. `filter[name]=key` applies that option's clause; the
    /// manifest offers the keys as an enum titled with the labels. 1 to 24 options, keys
    /// `[a-z0-9_-]{1,40}` and unique (boot errors); an unknown key in a request is a `422`.
    ///
    /// ```ignore
    /// Filter::select("price", [
    ///     ("cheap", "Under 10", field(Product::price).lt(10)),
    ///     ("pricey", "100 and up", field(Product::price).ge(100)),
    /// ])
    /// ```
    pub fn select<K, L>(name: &str, options: impl IntoIterator<Item = (K, L, Clause<M>)>) -> Self
    where
        K: Into<String>,
        L: Into<String>,
    {
        let options: Vec<(String, String, Result<FilterExpr, String>)> = options
            .into_iter()
            .map(|(key, label, clause)| (key.into(), label.into(), clause.into_expr()))
            .collect();
        let valid_key = |key: &str| {
            (1..=40).contains(&key.len())
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-')
        };
        let twice = options.iter().enumerate().find_map(|(index, (key, ..))| {
            options[..index]
                .iter()
                .any(|(earlier, ..)| earlier == key)
                .then_some(key)
        });
        let error = if !(1..=24).contains(&options.len()) {
            Some(format!(
                "`Filter::select` takes 1 to 24 options, and it has {}",
                options.len()
            ))
        } else if let Some((key, ..)) = options.iter().find(|(key, ..)| !valid_key(key)) {
            Some(format!(
                "`Filter::select` option key `{key}` isn't 1 to 40 of `a-z`, `0-9`, `_` and `-`"
            ))
        } else {
            twice.map(|key| format!("`Filter::select` has the option key `{key}` twice"))
        };
        let keys: Vec<Value> = options.iter().map(|(key, ..)| Value::String(key.clone())).collect();
        let schema = json!({ "type": "string", "enum": keys });
        let wrapper = json!({
            "type": "object",
            "properties": { "value": schema.clone() },
            "required": ["value"],
        });
        let labels = options
            .iter()
            .map(|(key, label, _)| (Value::String(key.clone()), label.clone()))
            .collect();
        let clauses: Arc<Vec<(String, Result<FilterExpr, String>)>> =
            Arc::new(options.into_iter().map(|(key, _, clause)| (key, clause)).collect());
        let build: BuildFn = Arc::new(move |value: &Value| {
            let key = value
                .as_str()
                .ok_or_else(|| "a select filter takes one of its keys".to_owned())?;
            clauses.iter().find(|(candidate, _)| candidate == key).map_or_else(
                || Err(format!("`{key}` isn't one of the options")),
                |(_, clause)| clause.clone(),
            )
        });
        let mut filter = Self::declare_with(name, FilterInput::Value { schema, wrapper }, build, error, |def| {
            def.select = true;
        });
        filter.def.labels = labels;
        filter
    }

    /// A filter with no input: on (`filter[name]=true`) or absent.
    pub fn toggle<C, F>(name: &str, build: F) -> Self
    where
        C: Into<Clause<M>>,
        F: Fn() -> C + Send + Sync + 'static,
    {
        let build: BuildFn = Arc::new(move |_: &Value| build().into().into_expr());
        Self::declare(name, FilterInput::Toggle, build, None)
    }

    fn declare(name: &str, input: FilterInput, build: BuildFn, error: Option<String>) -> Self {
        Self::declare_with(name, input, build, error, |_| {})
    }

    /// [`declare`](Self::declare), with `setup` run on the definition before its sample builds.
    fn declare_with(
        name: &str,
        input: FilterInput,
        build: BuildFn,
        error: Option<String>,
        setup: impl FnOnce(&mut FilterDef),
    ) -> Self {
        let mut def = FilterDef {
            name: name.to_owned(),
            label: humanize(name),
            help: None,
            input,
            build,
            labels: Vec::new(),
            default: None,
            roles: None,
            agent: false,
            reads: Vec::new(),
            columns: Vec::new(),
            opaque: false,
            error,
            related: Vec::new(),
            reference: None,
            fixed: false,
            options: Vec::new(),
            select: false,
            options_with: None,
        };
        setup(&mut def);
        def.sample();
        Self {
            def,
            _model: PhantomData,
        }
    }

    /// The chip's label.
    #[must_use]
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.def.label = label.into();
        self
    }

    /// The chip's tooltip and the schema's `description`.
    #[must_use]
    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.def.help = Some(help.into());
        self
    }

    /// Labels for `bool` and enum input values: `.labels([(true, "In stock")])`.
    #[must_use]
    pub fn labels<V: serde::Serialize>(mut self, labels: impl IntoIterator<Item = (V, &'static str)>) -> Self {
        self.def.labels = labels
            .into_iter()
            .map(|(value, label)| (serde_json::to_value(value).unwrap_or(Value::Null), label.to_owned()))
            .collect();
        self
    }

    /// The value the panel's home link applies (never applied by the API, MCP, or the CLI).
    #[must_use]
    pub fn default<V: serde::Serialize>(mut self, value: V) -> Self {
        self.def.default = Some(serde_json::to_value(value).unwrap_or(Value::Null));
        self.def.sample();
        self
    }

    /// Only actors holding one of `roles` (of any kind) may use the filter.
    #[must_use]
    pub fn roles<S: Into<String>>(mut self, roles: impl IntoIterator<Item = S>) -> Self {
        self.def.roles = Some(roles.into_iter().map(Into::into).collect());
        self
    }

    /// Agents and services may use the filter (they still need to read its columns).
    #[must_use]
    pub const fn agent(mut self) -> Self {
        self.def.agent = true;
        self
    }

    /// Columns the filter depends on beyond those its clause names; the actor must read them.
    #[must_use]
    pub fn reads(mut self, columns: impl IntoColumns<M>) -> Self {
        self.def
            .reads
            .extend(columns.column_names().into_iter().map(str::to_owned));
        self.def.sample();
        self
    }

    /// The values the input takes, computed per request by `provider` (at most 200
    /// `(value, label)` pairs of the input's type, the element type for a list). A list request
    /// with another value is a `422` on `filter.<name>`; the options are at
    /// `GET /resources/{slug}/filters/{name}/options`. Not on a toggle, a select, or with
    /// `.labels` or an enum input (boot errors).
    #[must_use]
    pub fn options_with<T, P>(mut self, provider: P) -> Self
    where
        T: serde::Serialize + 'static,
        P: for<'a> crate::provider::OptionsProvider<'a, T>,
    {
        self.def.options_with = Some(crate::provider::Provider::of::<T, P>(provider));
        self
    }

    /// The erased definition.
    pub fn into_def(self) -> FilterDef {
        self.def
    }
}

/// The most values `related_in`, `has_any`, `has_none` and `has_all` take.
const MAX_RELATED_VALUES: u64 = 10;
/// The most elements a `Filter::new` list input with a relation predicate takes.
const MAX_RELATION_LIST: u64 = 100;

/// The kernel-built relation filters. Each one's shape is fixed by construction.
impl<M: laravel::model::Model> Filter<M> {
    /// Rows whose belongs-to `fk` points at a row whose `target` column equals the input:
    /// `Filter::related_eq("supplier_country", Product::supplier_id, Supplier::country)`. The input
    /// is one value of the target column's type (never `null`).
    pub fn related_eq<K: 'static, N, T>(name: &str, fk: Column<M, K>, target: Column<N, T>) -> Self
    where
        N: laravel::model::Model,
        T: JsonSchema,
    {
        let col = target.name();
        Self::fixed(name, target_schema::<T>(), false, move |value: &Value| {
            Clause::<M>::related(
                fk,
                Clause::<N>::from_expr(FilterExpr::Eq {
                    col: col.to_owned(),
                    val: scalar(value)?,
                }),
            )
            .into_expr()
        })
    }

    /// [`related_eq`](Self::related_eq) over a list: the target column is any of 1 to 10 values.
    pub fn related_in<K: 'static, N, T>(name: &str, fk: Column<M, K>, target: Column<N, T>) -> Self
    where
        N: laravel::model::Model,
        T: JsonSchema,
    {
        let col = target.name();
        Self::fixed(name, target_schema::<T>(), true, move |value: &Value| {
            Clause::<M>::related(
                fk,
                Clause::<N>::from_expr(FilterExpr::In {
                    col: col.to_owned(),
                    vals: distinct(value)?,
                }),
            )
            .into_expr()
        })
    }

    /// Rows with at least one related row (through a many method or a child's belongs-to column)
    /// whose `target` column is any of 1 to 10 values: `Filter::has_any("tagged", Article::tags,
    /// Tag::slug)`.
    pub fn has_any<S, T>(name: &str, source: S, target: Column<S::Target, T>) -> Self
    where
        S: crate::relations::AggregateSource<M> + Copy + Send + Sync + 'static,
        T: JsonSchema,
    {
        let col = target.name();
        Self::fixed(name, target_schema::<T>(), true, move |value: &Value| {
            Clause::<M>::has(
                source,
                Clause::from_expr(FilterExpr::In {
                    col: col.to_owned(),
                    vals: distinct(value)?,
                }),
            )
            .into_expr()
        })
    }

    /// Rows with no related row whose `target` column is any of 1 to 10 values (`NOT EXISTS`).
    pub fn has_none<S, T>(name: &str, source: S, target: Column<S::Target, T>) -> Self
    where
        S: crate::relations::AggregateSource<M> + Copy + Send + Sync + 'static,
        T: JsonSchema,
    {
        let col = target.name();
        Self::fixed(name, target_schema::<T>(), true, move |value: &Value| {
            Clause::<M>::doesnt_have(
                source,
                Clause::from_expr(FilterExpr::In {
                    col: col.to_owned(),
                    vals: distinct(value)?,
                }),
            )
            .into_expr()
        })
    }

    /// Rows with a related row for **each** of 1 to 10 distinct values of the `target` column.
    pub fn has_all<S, T>(name: &str, source: S, target: Column<S::Target, T>) -> Self
    where
        S: crate::relations::AggregateSource<M> + Copy + Send + Sync + 'static,
        T: JsonSchema,
    {
        let col = target.name();
        Self::fixed(name, target_schema::<T>(), true, move |value: &Value| {
            let mut nodes = distinct(value)?
                .into_iter()
                .map(|val| {
                    Clause::<M>::has(
                        source,
                        Clause::from_expr(FilterExpr::Eq {
                            col: col.to_owned(),
                            val,
                        }),
                    )
                    .into_expr()
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(if nodes.len() == 1 {
                nodes.remove(0)
            } else {
                FilterExpr::And(nodes)
            })
        })
    }

    /// A kernel-built filter over `item` (the target column's schema, or an error), as one value or
    /// a list of 1 to 10.
    fn fixed(
        name: &str,
        item: Result<Value, String>,
        list: bool,
        build: impl Fn(&Value) -> Result<FilterExpr, String> + Send + Sync + 'static,
    ) -> Self {
        let build: BuildFn = Arc::new(build);
        let (input, error) = match item {
            Ok(item) => {
                let schema = if list {
                    json!({ "type": "array", "items": item, "minItems": 1, "maxItems": MAX_RELATED_VALUES })
                } else {
                    item
                };
                let wrapper = json!({
                    "type": "object",
                    "properties": { "value": schema.clone() },
                    "required": ["value"],
                    "additionalProperties": false,
                });
                (FilterInput::Value { schema, wrapper }, None)
            }
            Err(error) => (FilterInput::Toggle, Some(error)),
        };
        Self::declare_with(name, input, build, error, |def| def.fixed = true)
    }
}

/// `expr` with every comparison turned into a presence test on its column (`IsNull`, not null),
/// relation predicates' inner clauses included: the columns and the nodes a value filter's plan
/// needs, without the sample operands.
fn neutral(expr: &FilterExpr) -> FilterExpr {
    match expr {
        FilterExpr::Eq { col, .. }
        | FilterExpr::Ne { col, .. }
        | FilterExpr::In { col, .. }
        | FilterExpr::Gt { col, .. }
        | FilterExpr::Gte { col, .. }
        | FilterExpr::Lt { col, .. }
        | FilterExpr::Lte { col, .. }
        | FilterExpr::Contains { col, .. } => FilterExpr::IsNull {
            col: col.clone(),
            is_null: false,
        },
        FilterExpr::And(items) => FilterExpr::And(items.iter().map(neutral).collect()),
        FilterExpr::Or(items) => FilterExpr::Or(items.iter().map(neutral).collect()),
        FilterExpr::Related { decl, negate, inner } => FilterExpr::Related {
            decl: decl.clone(),
            negate: *negate,
            inner: inner.as_deref().map(|inner| Box::new(neutral(inner))),
        },
        other => other.clone(),
    }
}

/// The input schema of a relation filter over a target column of type `T`: its profile schema
/// without `null` (a relation filter never compares with `null`), one scalar.
fn target_schema<T: JsonSchema>() -> Result<Value, String> {
    let wrapper = crate::schema::profile::input_schema::<Wrap<T>>()
        .map_err(|_| "the target column's type can't be a filter input".to_owned())?;
    let mut schema = strip(&wrapper["properties"]["value"]);
    if let Some(Value::Array(types)) = schema.get("type").cloned() {
        let types: Vec<Value> = types.into_iter().filter(|kind| kind != "null").collect();
        schema["type"] = if types.len() == 1 {
            types[0].clone()
        } else {
            Value::Array(types)
        };
    }
    if let Some(Value::Array(values)) = schema.get("enum").cloned() {
        schema["enum"] = Value::Array(values.into_iter().filter(|value| !value.is_null()).collect());
    }
    if let Some(Value::Array(branches)) = schema.get("oneOf").cloned() {
        schema["oneOf"] = Value::Array(
            branches
                .into_iter()
                .filter(|branch| {
                    branch.get("type") != Some(&json!("null")) && branch.get("const") != Some(&Value::Null)
                })
                .collect(),
        );
    }
    match schema.get("type").and_then(Value::as_str) {
        Some("boolean" | "integer" | "number" | "string") => Ok(schema),
        _ => Err(
            "the target column's type can't be a filter input; filter on a text, number, bool or enum column"
                .to_owned(),
        ),
    }
}

fn scalar(value: &Value) -> Result<crate::security::FilterValue, String> {
    crate::policy::to_filter_value(value.clone())
}

/// A list input's values, coerced, without duplicates (`["a", "a"]` is one value).
fn distinct(value: &Value) -> Result<Vec<crate::security::FilterValue>, String> {
    let items = value.as_array().ok_or_else(|| "this filter takes a list".to_owned())?;
    let mut out: Vec<crate::security::FilterValue> = Vec::new();
    for item in items {
        let item = scalar(item)?;
        if !out.contains(&item) {
            out.push(item);
        }
    }
    Ok(out)
}

impl FilterDef {
    /// Builds the sample set once and records the union of the columns it reads and its opacity
    /// (a failing sample build is a boot error).
    fn sample(&mut self) {
        if self.error.as_deref().is_some_and(|error| !error.starts_with("sample:")) {
            return;
        }
        self.error = None;
        let mut columns: Vec<String> = self.reads.clone();
        let mut opaque = false;
        let mut related: Vec<FilterExpr> = Vec::new();
        let select = self.is_select();
        let mut options: Vec<SelectOption> = Vec::new();
        self.reference = None;
        // A value filter whose clause has a relation predicate for one sample has one
        // for every sample (a local clause for another value would be refused when sent).
        let value_filter = !self.is_toggle() && !select;
        let mut plain = false;
        for sample in self.samples() {
            match (self.build)(&sample) {
                Ok(expr) => {
                    if value_filter {
                        plain |= !expr.has_related();
                        if plain && (expr.has_related() || self.reference.is_some()) {
                            self.error = Some(format!(
                                "sample: `{}` builds a different clause for different values; with a relation \
                                 predicate, build the same shape for every value",
                                self.name
                            ));
                            return;
                        }
                    }
                    // A select's options are each their own static clause.
                    if select && let Some(key) = sample.as_str() {
                        let mut own: Vec<String> = self.reads.clone();
                        for column in expr.columns() {
                            if !own.iter().any(|known| known == column) {
                                own.push(column.to_owned());
                            }
                        }
                        if !options.iter().any(|option| option.key == key) {
                            options.push(SelectOption {
                                key: key.to_owned(),
                                columns: own,
                                related: expr.related_nodes().into_iter().cloned().collect(),
                            });
                        }
                    }
                    // A value filter's relation predicates have one shape, its first
                    // sample's (the reference); a kernel-built one's is fixed by construction.
                    let nodes: Vec<FilterExpr> = if expr.has_related() && !self.is_toggle() && !select {
                        match &self.reference {
                            None => {
                                self.reference = Some(expr.clone());
                                // Planned and resolved without the sample's operands, which may not
                                // compile (`""` for a number); only the columns and nodes count.
                                expr.related_nodes().into_iter().map(neutral).collect()
                            }
                            Some(reference) if self.fixed || crate::relations::shape::same_shape(reference, &expr) => {
                                Vec::new()
                            }
                            Some(_) => {
                                self.error = Some(format!(
                                    "sample: `{}` builds a different clause for different values; with a relation \
                                     predicate, build the same shape for every value",
                                    self.name
                                ));
                                return;
                            }
                        }
                    } else {
                        expr.related_nodes().into_iter().cloned().collect()
                    };
                    for node in nodes {
                        if !related.contains(&node) {
                            related.push(node);
                        }
                    }
                    opaque |= expr.is_opaque();
                    for column in expr.columns() {
                        if !columns.iter().any(|known| known == column) {
                            columns.push(column.to_owned());
                        }
                    }
                }
                Err(error) => {
                    self.error = Some(format!("sample: the sample input {sample} fails to build: {error}"));
                    return;
                }
            }
        }
        self.columns = columns;
        self.opaque = opaque;
        self.related = related;
        self.options = options;
        // A relation-bearing list input takes 1 to 100 elements (an empty `IN` can't
        // bind); a kernel-built one keeps its own 1 to 10.
        if self.reference.is_some()
            && !self.fixed
            && let FilterInput::Value { schema, wrapper } = &mut self.input
            && schema.get("type") == Some(&json!("array"))
        {
            for target in [schema, &mut wrapper["properties"]["value"]] {
                let min = target.get("minItems").and_then(Value::as_u64).unwrap_or(0).max(1);
                let max = target
                    .get("maxItems")
                    .and_then(Value::as_u64)
                    .map_or(MAX_RELATION_LIST, |max| max.min(MAX_RELATION_LIST));
                target["minItems"] = min.into();
                target["maxItems"] = max.into();
            }
        }
    }

    /// Whether the filter is a `Filter::select` (its options are gated one by one).
    pub(crate) const fn is_select(&self) -> bool {
        self.select
    }

    /// The sample inputs: both booleans, every enum value, the minimum (else `0`) for numbers, `""`
    /// for strings, today for dates, a one-element list for lists, and the default.
    fn samples(&self) -> Vec<Value> {
        let mut samples = match &self.input {
            FilterInput::Toggle => vec![Value::Bool(true)],
            FilterInput::Value { schema, .. } => samples_of(schema),
        };
        if let Some(default) = &self.default
            && !samples.contains(default)
            && self.accepts(default)
        {
            samples.push(default.clone());
        }
        samples
    }

    /// Whether `value` passes the input profile (a toggle takes `true`).
    pub(super) fn accepts(&self, value: &Value) -> bool {
        match &self.input {
            FilterInput::Toggle => value == &Value::Bool(true),
            FilterInput::Value { wrapper, .. } => {
                crate::schema::profile::validate(wrapper, &json!({ "value": value })).is_ok()
            }
        }
    }

    /// The input's published schema: `{"type": "boolean", "const": true}` for a toggle.
    pub fn input_schema(&self) -> Value {
        let mut schema = match &self.input {
            FilterInput::Toggle => json!({ "type": "boolean", "const": true }),
            FilterInput::Value { schema, .. } => schema.clone(),
        };
        if !self.labels.is_empty() {
            label_values(&mut schema, &self.labels);
        }
        schema["title"] = self.label.clone().into();
        if let Some(help) = &self.help {
            schema["description"] = help.clone().into();
        }
        schema
    }

    /// Whether the filter's clause has an opaque operand.
    pub const fn is_opaque(&self) -> bool {
        self.opaque
    }

    /// Every column the filter reads (its sample builds' and `.reads`), sorted.
    pub fn reads_declared(&self) -> Vec<String> {
        let mut columns = self.columns.clone();
        columns.sort();
        columns
    }

    /// Whether the input is a toggle.
    pub const fn is_toggle(&self) -> bool {
        matches!(self.input, FilterInput::Toggle)
    }
}

/// Labels for an input's values: a `oneOf` over **every** value (both booleans, or every enum
/// value; of a list's items for a list), keeping the type's own titles and descriptions, with the
/// `.labels` overrides on top, so `enum` / `type` and `oneOf` accept the same set.
fn label_values(schema: &mut Value, labels: &[(Value, String)]) {
    if schema.get("type").and_then(Value::as_str) == Some("array") {
        if let Some(items) = schema.get_mut("items") {
            label_values(items, labels);
        }
        return;
    }
    let values: Vec<Value> = match schema.get("enum").and_then(Value::as_array) {
        Some(values) => values.iter().filter(|value| !value.is_null()).cloned().collect(),
        None if schema.get("type").and_then(Value::as_str) == Some("boolean") => vec![json!(true), json!(false)],
        None => return,
    };
    let existing = schema
        .get("oneOf")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let branches: Vec<Value> = values
        .iter()
        .map(|value| {
            let mut branch = existing
                .iter()
                .find(|branch| branch.get("const") == Some(value))
                .cloned()
                .unwrap_or_else(|| json!({ "const": value }));
            if let Some((_, label)) = labels.iter().find(|(labelled, _)| labelled == value) {
                branch["title"] = label.clone().into();
            }
            branch
        })
        .collect();
    schema["oneOf"] = Value::Array(branches);
}

fn samples_of(schema: &Value) -> Vec<Value> {
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        return values.iter().filter(|value| !value.is_null()).cloned().collect();
    }
    match schema.get("type").and_then(Value::as_str) {
        Some("boolean") => vec![json!(true), json!(false)],
        Some("integer" | "number") => vec![schema.get("minimum").cloned().unwrap_or_else(|| json!(0))],
        Some("string") if schema.get("format").and_then(Value::as_str) == Some("date") => {
            vec![Value::String(crate::clock::now().date().to_string())]
        }
        Some("string") => vec![json!("")],
        Some("array") => schema
            .get("items")
            .map(samples_of)
            .and_then(|items| items.into_iter().next())
            .map(|item| vec![json!([item])])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// One value or a list of them: booleans, integers, numbers, strings, dates, enums.
fn input_shape(schema: &Value) -> Result<(), String> {
    let refused = || Err("struct inputs aren't supported yet; use one value or a list".to_owned());
    match schema.get("type") {
        Some(Value::String(kind)) => match kind.as_str() {
            "boolean" | "integer" | "number" | "string" => Ok(()),
            "array" => match schema["items"].get("type").and_then(Value::as_str) {
                Some("string" | "integer") => Ok(()),
                _ => refused(),
            },
            _ => refused(),
        },
        _ => Err("a filter takes one non-null value or a list; drop the `Option`".to_owned()),
    }
}

/// The published input schema: the profile schema without `title` / `description` (set per filter).
fn strip(schema: &Value) -> Value {
    let mut schema = schema.clone();
    if let Some(object) = schema.as_object_mut() {
        object.remove("title");
        object.remove("description");
    }
    schema
}

fn humanize(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut chars = spaced.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A resource file's named filters over model `M`: `filters![..]`.
pub struct Filters<M> {
    pub(crate) list: Vec<FilterDef>,
    _model: PhantomData<fn() -> M>,
}

impl<M> Default for Filters<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M> Filters<M> {
    /// No named filters.
    pub const fn new() -> Self {
        Self {
            list: Vec::new(),
            _model: PhantomData,
        }
    }

    /// Adds a filter.
    #[must_use]
    pub fn with(mut self, filter: Filter<M>) -> Self {
        self.list.push(filter.def);
        self
    }
}
