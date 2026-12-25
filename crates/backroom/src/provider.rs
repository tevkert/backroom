//! Option providers. `options_with(provider)` on a field, a named filter or a board
//! filter: an async function of the request's context returning at most 200 `(value, label)`
//! pairs. The kernel runs it only after the caller's gate passed, at most once per request and
//! name (memoised on the [`AdminContext`]), and checks values against it.

use std::future::Future;
use std::sync::Arc;

use futures::future::BoxFuture;
use serde::Serialize;
use serde_json::Value;

use crate::context::{AdminContext, BackroomError, BackroomResult};

/// The most choices a provider returns.
pub(crate) const MAX_CHOICES: usize = 200;

/// An async function of the request's context returning `(value, label)` pairs for values of
/// type `T`: `async fn warehouses(ctx: &AdminContext) -> backroom::Result<Vec<(String, String)>>`.
pub trait OptionsProvider<'a, T>: Send + Sync + 'static {
    /// The labels' type.
    type Label: Into<String>;
    /// The provider's future.
    type Future: Future<Output = BackroomResult<Vec<(T, Self::Label)>>> + Send + 'a;
    /// Runs the provider.
    fn provide(&self, ctx: &'a AdminContext) -> Self::Future;
}

impl<'a, F, Fut, T, L> OptionsProvider<'a, T> for F
where
    F: Fn(&'a AdminContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = BackroomResult<Vec<(T, L)>>> + Send + 'a,
    L: Into<String>,
{
    type Label = L;
    type Future = Fut;

    fn provide(&self, ctx: &'a AdminContext) -> Fut {
        self(ctx)
    }
}

/// An async function of the request's context returning a board filter's choices:
/// `async fn suppliers(ctx: &AdminContext) -> backroom::Result<Vec<Choice>>`.
pub trait ChoicesProvider<'a>: Send + Sync + 'static {
    /// The provider's future.
    type Future: Future<Output = BackroomResult<Vec<crate::action::Choice>>> + Send + 'a;
    /// Runs the provider.
    fn provide(&self, ctx: &'a AdminContext) -> Self::Future;
}

impl<'a, F, Fut> ChoicesProvider<'a> for F
where
    F: Fn(&'a AdminContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = BackroomResult<Vec<crate::action::Choice>>> + Send + 'a,
{
    type Future = Fut;

    fn provide(&self, ctx: &'a AdminContext) -> Fut {
        self(ctx)
    }
}

/// One offered value, as the options routes send it: `value` keeps its JSON type.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One offered value (`backroom::provider::Offered`).")
)]
#[non_exhaustive]
pub struct Offered {
    /// The value a request sends.
    #[cfg_attr(
        feature = "wire-contract",
        schemars(description = "The value a request sends, in its JSON type.")
    )]
    pub value: Value,
    /// What people see.
    pub label: String,
}

type ProvideFn = dyn for<'a> Fn(&'a AdminContext) -> BoxFuture<'a, BackroomResult<Vec<Offered>>> + Send + Sync;

/// A provider, erased: its name (for the logs) and the call.
#[derive(Clone)]
pub struct Provider {
    pub(crate) name: &'static str,
    call: Arc<ProvideFn>,
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Provider {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.call, &other.call)
    }
}

impl Eq for Provider {}

impl Provider {
    /// Erases `provider`, whose values serialize as `T`.
    pub(crate) fn of<T, P>(provider: P) -> Self
    where
        T: Serialize + 'static,
        P: for<'a> OptionsProvider<'a, T>,
    {
        let provider = Arc::new(provider);
        Self {
            name: std::any::type_name::<P>(),
            call: Arc::new(move |ctx| {
                let provider = provider.clone();
                Box::pin(async move {
                    let pairs = provider.provide(ctx).await?;
                    Ok(pairs
                        .into_iter()
                        .map(|(value, label)| Offered {
                            value: serde_json::to_value(value).unwrap_or(Value::Null),
                            label: label.into(),
                        })
                        .collect())
                })
            }),
        }
    }

    /// A board filter's provider of `Choice`s.
    pub(crate) fn of_choices<P>(provider: P) -> Self
    where
        P: for<'a> ChoicesProvider<'a>,
    {
        let provider = Arc::new(provider);
        Self {
            name: std::any::type_name::<P>(),
            call: Arc::new(move |ctx| {
                let provider = provider.clone();
                Box::pin(async move {
                    let choices = provider.provide(ctx).await?;
                    Ok(choices
                        .into_iter()
                        .map(|choice| Offered {
                            value: choice.value,
                            label: choice.label,
                        })
                        .collect())
                })
            }),
        }
    }

    /// The choices for `ctx`, through the request's memo under `key` (`field:slug.name`,
    /// `filter:slug.name`, `board:name`): run once per request and actor, then checked (at most
    /// 200, no duplicate value; either is a logged `500` naming the provider).
    ///
    /// # Errors
    ///
    /// The provider's own error, or the caps' `500`.
    pub(crate) async fn choices(&self, ctx: &AdminContext, key: &str) -> BackroomResult<Arc<Vec<Offered>>> {
        ctx.provided(key, || async {
            let choices = (self.call)(ctx).await?;
            let broken = |problem: String| {
                tracing::error!(provider = self.name, key, %problem, "backroom: an option provider broke its contract");
                BackroomError::Internal(format!("option provider `{}` {problem}", self.name))
            };
            if choices.len() > MAX_CHOICES {
                return Err(broken(format!(
                    "returned {} choices; the most is {MAX_CHOICES}",
                    choices.len()
                )));
            }
            if let Some(twice) = choices.iter().enumerate().find_map(|(index, choice)| {
                choices[..index]
                    .iter()
                    .any(|earlier| earlier.value == choice.value)
                    .then_some(choice)
            }) {
                return Err(broken(format!("returned the value {} twice", twice.value)));
            }
            Ok(Arc::new(choices))
        })
        .await
    }
}

impl Provider {
    /// The choices this request already resolved under `key` (see [`Provider::choices`]).
    pub(crate) fn resolved(&self, ctx: &AdminContext, key: &str) -> Option<Arc<Vec<Offered>>> {
        ctx.provided_now(key)
    }
}

/// Whether `value` is among `choices` (numbers compare by value: `3` and `3.0` are one, and two
/// integers compare exactly, past 2^53 too).
pub(crate) fn offered(choices: &[Offered], value: &Value) -> bool {
    choices.iter().any(|choice| same_value(&choice.value, value))
}

/// Whether two option values are one: numbers by value (see [`offered`]), anything else exactly
/// (so the string `"7"` is never the number `7`).
pub(crate) fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => same_number(a, b),
        (a, b) => a == b,
    }
}

/// Two JSON numbers are one value: integers exactly, an integer and a float only when the float is
/// that integer, two floats as `f64`.
fn same_number(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    let integer = |n: &serde_json::Number| n.as_i64().map(i128::from).or_else(|| n.as_u64().map(i128::from));
    match (integer(a), integer(b)) {
        (Some(a), Some(b)) => a == b,
        (Some(int), None) => b.as_f64().is_some_and(|float| float_is(float, int)),
        (None, Some(int)) => a.as_f64().is_some_and(|float| float_is(float, int)),
        (None, None) => a.as_f64() == b.as_f64(),
    }
}

/// Whether `float` is exactly the integer `int`.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn float_is(float: f64, int: i128) -> bool {
    float.fract() == 0.0 && float.abs() < 1.7e38 && float as i128 == int
}

/// The choices whose label contains `q` (case-insensitive), at most `limit`.
pub(crate) fn searched(choices: &[Offered], q: Option<&str>, limit: usize) -> Vec<Offered> {
    let needle = q.map(str::to_lowercase).filter(|needle| !needle.is_empty());
    choices
        .iter()
        .filter(|choice| {
            needle
                .as_deref()
                .is_none_or(|needle| choice.label.to_lowercase().contains(needle))
        })
        .take(limit)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Offered, offered};

    fn choices(values: &[serde_json::Value]) -> Vec<Offered> {
        values
            .iter()
            .map(|value| Offered {
                value: value.clone(),
                label: value.to_string(),
            })
            .collect()
    }

    /// Integers compare exactly (two past 2^53 differ); an integer and an equal float are one.
    #[test]
    fn numbers_compare_exactly() {
        let big = choices(&[json!(9_007_199_254_740_992_i64)]);
        assert!(offered(&big, &json!(9_007_199_254_740_992_i64)));
        assert!(!offered(&big, &json!(9_007_199_254_740_993_i64)));
        let huge = choices(&[json!(u64::MAX)]);
        assert!(!offered(&huge, &json!(u64::MAX - 1)));
        let three = choices(&[json!(3)]);
        assert!(offered(&three, &json!(3.0)));
        assert!(!offered(&three, &json!(3.5)));
        assert!(offered(&choices(&[json!(2.5)]), &json!(2.5)));
        assert!(!offered(&three, &json!("3")));
    }
}
