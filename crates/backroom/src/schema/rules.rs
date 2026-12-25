//! Field validation rules: one declaration that the kernel enforces and every surface's JSON
//! Schema publishes.

use std::cmp::Ordering;

use laravel::numeric::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Number, Value, json};

use crate::i18n::{Text, msg};

/// A CRUD write: rules and visibility can differ between the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteOp {
    /// Creating a record.
    Create,
    /// Updating a record.
    Update,
}

/// A validation rule from the closed v1 set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "rule", content = "value", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Rule {
    /// At most `n` characters.
    MaxLength(u64),
    /// At least `n` characters.
    MinLength(u64),
    /// A number of at least `n`. Decimal fields compare exactly.
    Min(Number),
    /// A number of at most `n`. Decimal fields compare exactly.
    Max(Number),
    /// One of the listed values.
    OneOf(Vec<Value>),
    /// A plain email shape: one `@`, non-empty parts, no whitespace.
    Email,
    /// No other record holds the value (checked in the write's transaction). `index` names the
    /// database index behind it; boot fills in laravel's `{table}_{column}_unique` when unset.
    Unique {
        /// The unique index's name.
        index: Option<String>,
        /// On a tenant-bound resource, unique across every tenant rather than within
        /// the record's own (`unique.across_tenants()`).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        across_tenants: bool,
    },
    /// No other record holds the value together with the same `columns` values.
    UniqueWithin {
        /// The columns the value is unique within, in declared order.
        columns: Vec<String>,
        /// The unique index's name (boot fills in `{table}_{columns}_{column}_unique`).
        index: Option<String>,
        /// As [`Rule::Unique`]'s.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        across_tenants: bool,
    },
    /// An absolute URL with a host, whose scheme is one of `schemes`.
    Url {
        /// The allowed schemes, lowercase.
        schemes: Vec<String>,
    },
    /// Matches the regular expression `source` (unanchored); `message` says what's expected.
    Pattern {
        /// The regular expression.
        source: String,
        /// What every surface shows when the value doesn't match.
        message: String,
    },
}

/// A number a rule accepts (`min(0)`, `max(9.5)`).
pub trait RuleNumber {
    /// The JSON number.
    fn into_number(self) -> Number;
}

macro_rules! rule_numbers {
    ($($int:ty),*) => { $(
        impl RuleNumber for $int {
            fn into_number(self) -> Number {
                Number::from(self)
            }
        }
    )* };
}

rule_numbers!(i8, i16, i32, i64, u8, u16, u32, u64);

impl RuleNumber for f64 {
    /// # Panics
    ///
    /// Panics on a non-finite bound (a programming error in the resource definition).
    fn into_number(self) -> Number {
        Number::from_f64(self).expect("backroom: rule bounds must be finite")
    }
}

impl Rule {
    /// At most `n` characters.
    pub const fn max_length(n: u64) -> Self {
        Self::MaxLength(n)
    }

    /// At least `n` characters.
    pub const fn min_length(n: u64) -> Self {
        Self::MinLength(n)
    }

    /// A number of at least `n`.
    pub fn min(n: impl RuleNumber) -> Self {
        Self::Min(n.into_number())
    }

    /// A number of at most `n`.
    pub fn max(n: impl RuleNumber) -> Self {
        Self::Max(n.into_number())
    }

    /// One of `values`.
    pub fn one_of<V: Into<Value>>(values: impl IntoIterator<Item = V>) -> Self {
        Self::OneOf(values.into_iter().map(Into::into).collect())
    }

    /// A plain email shape.
    pub const fn email() -> Self {
        Self::Email
    }

    /// No other record holds the value: `rules![unique]`, or `rules![unique.index("users_email_unique")]`
    /// to name the database index behind it.
    pub const fn unique() -> Self {
        Self::Unique {
            index: None,
            across_tenants: false,
        }
    }

    /// No other record holds the value together with the same values of `columns`:
    /// `rules![unique_within(Product::supplier_id)]`.
    pub fn unique_within<M>(columns: impl crate::model_resource::IntoColumns<M>) -> Self {
        Self::UniqueWithin {
            columns: columns.column_names().into_iter().map(str::to_owned).collect(),
            index: None,
            across_tenants: false,
        }
    }

    /// Names the database index behind a `unique` or `unique_within` rule (other rules ignore it).
    #[must_use]
    pub fn index(self, name: impl Into<String>) -> Self {
        match self {
            Self::Unique { across_tenants, .. } => Self::Unique {
                index: Some(name.into()),
                across_tenants,
            },
            Self::UniqueWithin {
                columns,
                across_tenants,
                ..
            } => Self::UniqueWithin {
                columns,
                index: Some(name.into()),
                across_tenants,
            },
            other => other,
        }
    }

    /// Keeps a `unique` or `unique_within` rule on a tenant-bound resource global,
    /// rather than within the record's tenant (other rules ignore it). Its refusal tells one tenant
    /// that the value exists in another.
    #[must_use]
    pub fn across_tenants(self) -> Self {
        match self {
            Self::Unique { index, .. } => Self::Unique {
                index,
                across_tenants: true,
            },
            Self::UniqueWithin { columns, index, .. } => Self::UniqueWithin {
                columns,
                index,
                across_tenants: true,
            },
            other => other,
        }
    }

    /// The tenant column a unique rule of field `field` on `res` also compares, if any.
    pub(crate) fn tenant_member(&self, res: &dyn crate::resource::ErasedResource, field: &str) -> Option<String> {
        let (within, across): (&[String], bool) = match self {
            Self::Unique { across_tenants, .. } => (&[], *across_tenants),
            Self::UniqueWithin {
                columns,
                across_tenants,
                ..
            } => (columns, *across_tenants),
            _ => return None,
        };
        let column = res.declared_tenancy().column()?.to_owned();
        (!across && column != field && !within.contains(&column)).then_some(column)
    }

    /// An absolute `http` or `https` URL with a host.
    pub fn url() -> Self {
        Self::url_schemes(["http", "https"])
    }

    /// An absolute URL with a host, whose scheme is one of `schemes`.
    pub fn url_schemes<S: Into<String>>(schemes: impl IntoIterator<Item = S>) -> Self {
        Self::Url {
            schemes: schemes.into_iter().map(Into::into).collect(),
        }
    }

    /// Matches the regular expression `source` (unanchored: add `^` and `$` to match the whole
    /// value). `message` is shown on every surface when it doesn't.
    pub fn pattern(source: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Pattern {
            source: source.into(),
            message: message.into(),
        }
    }

    /// Whether the rule needs other records (checked inside the write's transaction, not by
    /// `check`).
    pub const fn is_record_rule(&self) -> bool {
        matches!(self, Self::Unique { .. } | Self::UniqueWithin { .. })
    }

    /// The rule's name, as `x-admin.rules` publishes it.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::MaxLength(_) => "max_length",
            Self::MinLength(_) => "min_length",
            Self::Min(_) => "min",
            Self::Max(_) => "max",
            Self::OneOf(_) => "one_of",
            Self::Email => "email",
            Self::Unique { .. } => "unique",
            Self::UniqueWithin { .. } => "unique_within",
            Self::Url { .. } => "url",
            Self::Pattern { .. } => "pattern",
        }
    }

    /// Adds the rule's JSON Schema keyword to `schema`, combined with what is already there the
    /// way the kernel enforces both: the tighter bound wins, and `one_of` narrows an `enum`.
    pub(crate) fn apply(&self, schema: &mut Value) {
        fn tighter(schema: &mut Value, key: &str, bound: &Number, smaller: bool) {
            let value = bound.as_f64().unwrap_or(0.0);
            let current = schema.get(key).and_then(Value::as_f64);
            let keep = current.is_some_and(|current| if smaller { current <= value } else { current >= value });
            if !keep {
                schema[key] = Value::Number(bound.clone());
            }
        }
        match self {
            Self::MaxLength(n) => tighter(schema, "maxLength", &Number::from(*n), true),
            Self::MinLength(n) => tighter(schema, "minLength", &Number::from(*n), false),
            Self::Min(n) => tighter(schema, "minimum", n, false),
            Self::Max(n) => tighter(schema, "maximum", n, true),
            Self::OneOf(values) => {
                let narrowed: Vec<Value> = match schema.get("enum").and_then(Value::as_array) {
                    Some(current) => current.iter().filter(|value| values.contains(value)).cloned().collect(),
                    None => values.clone(),
                };
                schema["enum"] = json!(narrowed);
            }
            Self::Email => schema["format"] = json!("email"),
            Self::Url { .. } => schema["format"] = json!("uri"),
            Self::Pattern { source, .. } => {
                if is_portable(source) {
                    schema["pattern"] = json!(source);
                }
            }
            Self::Unique { .. } | Self::UniqueWithin { .. } => {}
        }
    }

    /// Checks a non-null value of a field; `decimal` says it's a `Decimal` field, whose values are
    /// strings that `min` / `max` compare exactly. Rules that don't apply to the value's type pass
    /// (the field's type check reports those), so text never compares as a number.
    pub(crate) fn check(&self, value: &Value, decimal: bool) -> Result<(), Text> {
        let ok = match self {
            Self::MaxLength(n) => value.as_str().is_none_or(|text| text.chars().count() as u64 <= *n),
            Self::MinLength(n) => value.as_str().is_none_or(|text| text.chars().count() as u64 >= *n),
            Self::Min(n) => compare(value, n, decimal).is_none_or(Ordering::is_ge),
            Self::Max(n) => compare(value, n, decimal).is_none_or(Ordering::is_le),
            Self::OneOf(values) => values.contains(value),
            Self::Email => value.as_str().is_none_or(is_email),
            Self::Url { schemes } => value.as_str().is_none_or(|text| is_url(text, schemes)),
            Self::Pattern { source, .. } => value
                .as_str()
                .is_none_or(|text| compiled(source).is_some_and(|regex| regex.is_match(text))),
            Self::Unique { .. } | Self::UniqueWithin { .. } => true,
        };
        if ok { Ok(()) } else { Err(self.message()) }
    }

    /// The message for a value that fails the rule.
    pub(crate) fn message(&self) -> Text {
        match self {
            Self::MaxLength(n) => msg!("rule.max_length", count = n),
            Self::MinLength(n) => msg!("rule.min_length", count = n),
            Self::Min(n) => msg!("rule.min", min = n),
            Self::Max(n) => msg!("rule.max", max = n),
            Self::OneOf(_) => msg!("rule.one_of"),
            Self::Email => msg!("rule.email"),
            Self::Unique { .. } | Self::UniqueWithin { .. } => taken(),
            Self::Url { schemes } => match schemes.as_slice() {
                [only] => msg!("rule.url_scheme", scheme = only),
                _ => msg!("rule.url"),
            },
            // App text: the SPA looks it up in the catalog's `app` map.
            Self::Pattern { message, .. } => Text::plain(message.clone()),
        }
    }

    /// The rule as `x-admin.rules` publishes it, for the SPA.
    fn admin_entry(&self) -> Option<crate::wire::manifest::AdminRule> {
        use crate::wire::manifest::AdminRule;
        Some(match self {
            Self::Unique { .. } => AdminRule::Unique,
            Self::UniqueWithin { columns, .. } => AdminRule::UniqueWithin {
                columns: columns.clone(),
            },
            Self::Url { schemes } => AdminRule::Url {
                schemes: schemes.clone(),
            },
            Self::Pattern { source, message } => AdminRule::Pattern {
                source: source.clone(),
                message: message.clone(),
                portable: is_portable(source),
            },
            _ => return None,
        })
    }

    /// The rule's sentence in a schema `description`, for rules no JSON Schema keyword says.
    fn description(&self) -> Option<String> {
        match self {
            Self::Unique { .. } => Some("Must be unique.".to_owned()),
            Self::UniqueWithin { columns, .. } => Some(format!(
                "Must be unique per {}.",
                columns
                    .iter()
                    .map(|column| column_label(column))
                    .collect::<Vec<_>>()
                    .join(" and ")
            )),
            Self::Url { schemes } if schemes.as_slice() != ["http", "https"] => Some(match schemes.as_slice() {
                [only] => format!("An {only} URL."),
                _ => format!("A URL ({}).", schemes.join(", ")),
            }),
            Self::Pattern { message, .. } => Some(message.clone()),
            _ => None,
        }
    }
}

/// The message of a value another record already holds.
pub(crate) fn taken() -> Text {
    msg!("rule.taken")
}

/// A column named for people: `supplier_id` → `Supplier`.
pub(crate) fn column_label(column: &str) -> String {
    let name = column.strip_suffix("_id").unwrap_or(column).replace('_', " ");
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The rules of `field` for `op` that the SPA needs (`unique`, `url`, `pattern`).
pub(crate) fn admin_rules(field: &super::FieldDef, op: Option<WriteOp>) -> Vec<crate::wire::manifest::AdminRule> {
    field
        .rules
        .iter()
        .filter(|rule| rule.applies(op))
        .filter_map(|rule| rule.rule.admin_entry())
        .collect()
}

/// The sentences `field`'s rules for `op` add to its schema `description`.
pub(crate) fn describe_field(field: &super::FieldDef, op: Option<WriteOp>) -> Option<String> {
    let sentences: Vec<String> = field
        .rules
        .iter()
        .filter(|rule| rule.applies(op))
        .filter_map(|rule| rule.rule.description())
        .collect();
    (!sentences.is_empty()).then(|| sentences.join(" "))
}

/// Whether `text` is an absolute URL with a host and one of `schemes`, with no whitespace or
/// control characters.
fn is_url(text: &str, schemes: &[String]) -> bool {
    if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    url::Url::parse(text).is_ok_and(|url| {
        schemes.iter().any(|scheme| scheme == url.scheme())
            && url.host_str().is_some_and(|host| !host.is_empty())
            && url.username().is_empty()
            && url.password().is_none()
    })
}

/// `source`, compiled once per process (`None` when it doesn't compile; boot rejects those).
pub(crate) fn compiled(source: &str) -> Option<std::sync::Arc<regex::Regex>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};

    static CACHE: OnceLock<Mutex<HashMap<String, Arc<regex::Regex>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let mut cache = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(regex) = cache.get(source) {
        return Some(Arc::clone(regex));
    }
    let regex = Arc::new(regex::Regex::new(source).ok()?);
    cache.insert(source.to_owned(), Arc::clone(&regex));
    Some(regex)
}

/// The Unicode properties both Rust `regex` and JavaScript `RegExp(.., 'u')` name the same way.
const PORTABLE_PROPERTIES: [&str; 6] = ["L", "Lu", "Ll", "N", "Nd", "Alphabetic"];

/// Whether Rust `regex` and JavaScript `new RegExp(source, 'u')` read `source` identically: only
/// literals, escaped syntax characters, `.`, bracket classes of literals, ranges and the portable
/// property classes (and their negation), `^`, `$`, plain and non-capturing groups, alternation,
/// and quantifiers. Everything else (`\d \w \s \b`, inline flags, named groups, script names,
/// short `\pL` forms, class set operations) is server-only.
pub fn is_portable(source: &str) -> bool {
    use regex_syntax::ast::{self, Ast};

    fn literal(lit: &ast::Literal, in_class: bool) -> bool {
        match lit.kind {
            ast::LiteralKind::Verbatim => in_class || !matches!(lit.c, ']' | '{' | '}'),
            ast::LiteralKind::Meta => {
                matches!(
                    lit.c,
                    '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$'
                ) || (in_class && lit.c == '-')
            }
            _ => false,
        }
    }
    fn property(class: &ast::ClassUnicode) -> bool {
        match &class.kind {
            ast::ClassUnicodeKind::Named(name) => PORTABLE_PROPERTIES.contains(&name.as_str()),
            _ => false,
        }
    }
    fn item(set_item: &ast::ClassSetItem) -> bool {
        match set_item {
            ast::ClassSetItem::Literal(lit) => literal(lit, true),
            ast::ClassSetItem::Range(range) => literal(&range.start, true) && literal(&range.end, true),
            ast::ClassSetItem::Unicode(class) => property(class),
            ast::ClassSetItem::Union(union) => !union.items.is_empty() && union.items.iter().all(item),
            _ => false,
        }
    }
    fn node(ast: &Ast) -> bool {
        match ast {
            // JavaScript's `.` also excludes `\r`, U+2028, and U+2029: not portable.
            Ast::Empty(_) => true,
            Ast::Dot(_) => false,
            Ast::Literal(lit) => literal(lit, false),
            Ast::Assertion(assertion) => {
                matches!(
                    assertion.kind,
                    ast::AssertionKind::StartLine | ast::AssertionKind::EndLine
                )
            }
            Ast::ClassUnicode(class) => property(class),
            Ast::ClassBracketed(class) => match &class.kind {
                ast::ClassSet::Item(set) => item(set),
                ast::ClassSet::BinaryOp(_) => false,
            },
            Ast::Repetition(repetition) => node(&repetition.ast),
            Ast::Group(group) => {
                let plain = match &group.kind {
                    ast::GroupKind::CaptureIndex(_) => true,
                    ast::GroupKind::NonCapturing(flags) => flags.items.is_empty(),
                    ast::GroupKind::CaptureName { .. } => false,
                };
                plain && node(&group.ast)
            }
            Ast::Alternation(alternation) => alternation.asts.iter().all(node),
            Ast::Concat(concat) => concat.asts.iter().all(node),
            Ast::Flags(_) | Ast::ClassPerl(_) => false,
        }
    }
    regex_syntax::ast::parse::Parser::new()
        .parse(source)
        .is_ok_and(|ast| node(&ast))
}

/// How `value` compares with a `min` / `max` bound, or `None` when it isn't a number. Numbers
/// compare as integers when both are, else as floats; a `Decimal` field's strings (`decimal`)
/// compare exactly, as decimals, with no float rounding.
fn compare(value: &Value, bound: &Number, decimal: bool) -> Option<Ordering> {
    match value {
        Value::String(text) if decimal => {
            let value = text.parse::<Decimal>().ok()?;
            Some(value.cmp(&decimal_bound(bound)?))
        }
        Value::Number(number) => match (number.as_i64(), bound.as_i64()) {
            (Some(value), Some(bound)) => Some(value.cmp(&bound)),
            _ => match (number.as_u64(), bound.as_u64()) {
                (Some(value), Some(bound)) => Some(value.cmp(&bound)),
                _ => number.as_f64()?.partial_cmp(&bound.as_f64()?),
            },
        },
        _ => None,
    }
}

/// A `min` / `max` bound as an exact decimal (its JSON text, so `0.1` is exactly 0.1).
pub(crate) fn decimal_bound(bound: &Number) -> Option<Decimal> {
    bound.to_string().parse().ok()
}

/// A rule and the write it applies to (`None`: create and update).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FieldRule {
    /// The rule.
    pub rule: Rule,
    /// The write it applies to; `None` for both.
    pub on: Option<WriteOp>,
}

impl FieldRule {
    /// Whether the rule applies to `op` (`None`: the read schema, which shows shared rules only).
    pub fn applies(&self, op: Option<WriteOp>) -> bool {
        self.on.is_none() || self.on == op
    }
}

fn is_email(text: &str) -> bool {
    let mut parts = text.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty() && !domain.is_empty() && !text.chars().any(char::is_whitespace)
}

/// Builds a rule list: `rules![max_length(200), email, unique.index("users_email_unique")]`.
#[macro_export]
macro_rules! rules {
    ($($name:ident $(( $($arg:expr),* $(,)? ))? $(. $method:ident ( $($marg:expr),* $(,)? ))*),* $(,)?) => {
        ::std::vec![$($crate::schema::rules::Rule::$name($($($arg),*)?)$(.$method($($marg),*))*),*]
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Rule {
        /// [`check`](Self::check) on a non-decimal field.
        fn check_text(&self, value: &Value) -> Result<(), Text> {
            self.check(value, false)
        }

        /// [`check`](Self::check) on a `Decimal` field.
        fn check_decimal(&self, value: &Value) -> Result<(), Text> {
            self.check(value, true)
        }
    }

    #[test]
    fn rules_check_and_publish() {
        let rules = rules![max_length(3), min(1), one_of(["a", "b"]), email];
        assert_eq!(rules.len(), 4);
        assert!(Rule::max_length(3).check_text(&json!("abcd")).is_err());
        assert!(Rule::max_length(3).check_text(&json!("абв")).is_ok());
        assert!(Rule::min(1).check_text(&json!(0)).is_err());
        assert!(Rule::max(9.5).check_text(&json!(9.5)).is_ok());
        assert!(Rule::one_of(["a"]).check_text(&json!("b")).is_err());
        for bad in ["a", "a@", "@b", "a b@c", "a@b@c"] {
            assert!(Rule::email().check_text(&json!(bad)).is_err(), "{bad}");
        }
        assert!(Rule::email().check_text(&json!("a@b.c")).is_ok());
        let mut schema = json!({ "type": "string" });
        Rule::max_length(3).apply(&mut schema);
        Rule::email().apply(&mut schema);
        assert_eq!(schema, json!({ "type": "string", "maxLength": 3, "format": "email" }));

        let mut schema = json!({ "type": "string", "enum": ["a", "b", "c"] });
        for rule in rules![
            max_length(20),
            max_length(50),
            min_length(1),
            min_length(0),
            one_of(["b", "c", "d"])
        ] {
            rule.apply(&mut schema);
        }
        assert_eq!(
            schema,
            json!({ "type": "string", "enum": ["b", "c"], "maxLength": 20, "minLength": 1 }),
            "combined bounds match what the kernel enforces"
        );
        let mut number = json!({ "type": "number" });
        Rule::min(2.5).apply(&mut number);
        Rule::min(1).apply(&mut number);
        assert_eq!(number["minimum"], 2.5);
        let mut big = json!({ "type": "integer" });
        Rule::min(9_007_199_254_740_993_i64).apply(&mut big);
        assert_eq!(
            big["minimum"],
            json!(9_007_199_254_740_993_i64),
            "integer bounds stay exact"
        );
    }

    #[test]
    fn decimal_strings_meet_bounds_exactly() {
        assert!(Rule::min(0).check_decimal(&json!("-0.01")).is_err());
        assert!(Rule::min(0).check_decimal(&json!("0.00")).is_ok());
        assert!(Rule::max(1000).check_decimal(&json!("1000.01")).is_err());
        assert!(Rule::max(1000).check_decimal(&json!("1000")).is_ok());
        assert!(Rule::max(9.5).check_decimal(&json!("9.50")).is_ok());
        assert!(Rule::max(9.5).check_decimal(&json!("9.51")).is_err());
        // As floats these round to the bound; as decimals they are on the wrong side of it.
        assert!(
            Rule::min(0.1)
                .check_decimal(&json!("0.0999999999999999999999"))
                .is_err()
        );
        assert!(
            Rule::max(0.1)
                .check_decimal(&json!("0.1000000000000000000001"))
                .is_err()
        );
        assert!(
            Rule::max(9_007_199_254_740_993_i64)
                .check_decimal(&json!("9007199254740994"))
                .is_err()
        );
        // Scientific notation and a leading `+` are decimals too, on either side of a bound.
        assert!(Rule::min(-1).check_decimal(&json!("-1e0")).is_ok());
        assert!(Rule::min(-1).check_decimal(&json!("-1.1e0")).is_err());
        assert!(Rule::max(1000).check_decimal(&json!("1e4")).is_err());
        assert!(Rule::max(1000).check_decimal(&json!("1e3")).is_ok());
        assert!(Rule::max(1000).check_decimal(&json!("+1000.01")).is_err());
        assert!(Rule::min(0).check_decimal(&json!("+0.5")).is_ok());
        // Text that isn't a decimal (whitespace included) is the type check's to report.
        assert!(Rule::min(0).check_decimal(&json!("lots")).is_ok());
        assert!(" 5".parse::<Decimal>().is_err() && "5 ".parse::<Decimal>().is_err());
    }

    #[test]
    fn urls_need_a_listed_scheme_and_a_host() {
        let url = Rule::url();
        for good in [
            "https://example.com",
            "http://example.com/a?b#c",
            "https://例え.jp/パス",
        ] {
            assert!(url.check_text(&json!(good)).is_ok(), "{good}");
        }
        for bad in [
            "https://good.example@evil.example",
            "https://user:pass@example.com",
            "javascript:alert(1)",
            "//example.com",
            "example.com",
            "https://",
            "https://exa mple.com",
            " https://example.com",
            "https://example.com\n",
            "mailto:a@b.c",
            "data:text/html,x",
        ] {
            assert!(url.check_text(&json!(bad)).is_err(), "{bad}");
        }
        let https = Rule::url_schemes(["https"]);
        assert_eq!(
            https.check_text(&json!("http://example.com")),
            Err(msg!("rule.url_scheme", scheme = "https"))
        );
        assert_eq!(
            https.check_text(&json!("http://example.com")).unwrap_err(),
            "Must be an https URL."
        );
        let mut schema = json!({ "type": "string" });
        https.apply(&mut schema);
        assert_eq!(schema["format"], "uri");
    }

    #[test]
    fn patterns_are_unanchored_and_say_their_message() {
        let digits = Rule::pattern(r"\d{3}", "Three digits.");
        assert!(digits.check_text(&json!("ab123cd")).is_ok(), "unanchored");
        assert_eq!(digits.check_text(&json!("ab12")), Err("Three digits.".into()));
        let mut schema = json!({ "type": "string" });
        digits.apply(&mut schema);
        assert!(schema.get("pattern").is_none(), "`\\d` is server-only");
        let letters = Rule::pattern(r"^\p{L}+$", "Letters only.");
        letters.apply(&mut schema);
        assert_eq!(schema["pattern"], r"^\p{L}+$");
    }

    #[test]
    fn portable_patterns_are_an_explicit_subset() {
        for portable in [
            r"\p{L}+",
            r"[^\p{N}]",
            r"\p{Lu}\p{Ll}*",
            r"^[\p{Alphabetic}\p{N}]+(?:-[\p{Alphabetic}\p{N}]+)*$",
            r"^[A-Z]{3}-[0-9]{4}$",
            r"^ab?c*d+e{2}f{2,}g{2,3}?$",
            r"(ab|cd)\.\$",
            r"[a\-z]",
            r"\P{L}",
        ] {
            assert!(is_portable(portable), "{portable}");
        }
        for server_only in [
            r"\p{Greek}",
            r"\d",
            r"\w+",
            r"\s",
            r"\bword\b",
            r"(?i)abc",
            r"(?<n>a)",
            r"(?P<n>a)",
            r"\pL",
            r"[\w&&\d]",
            r"[[:alpha:]]",
            r"a]",
            r"\-",
            r"\A",
            r"(",
            r"a.b",
        ] {
            assert!(!is_portable(server_only), "{server_only}");
        }
    }

    #[test]
    fn unique_takes_an_index_name_in_the_macro() {
        let rules = rules![unique, unique.index("users_email_unique"), max_length(3)];
        assert_eq!(rules[0], Rule::unique());
        assert_eq!(rules[1], Rule::unique().index("users_email_unique"));
        assert_eq!(
            rules[1].clone().across_tenants(),
            Rule::Unique {
                index: Some("users_email_unique".into()),
                across_tenants: true,
            }
        );
        assert!(rules[0].is_record_rule() && !rules[2].is_record_rule());
        assert!(
            rules[0].check_text(&json!("x")).is_ok(),
            "record rules aren't value checks"
        );
        assert_eq!(column_label("supplier_id"), "Supplier");
    }

    #[test]
    fn text_never_compares_as_a_number() {
        assert!(Rule::min(5).check_text(&json!("3")).is_ok());
        assert!(Rule::max(5).check_text(&json!("1e9")).is_ok());
        assert!(Rule::min(5).check_text(&json!(3)).is_err(), "numbers still do");
    }
}
