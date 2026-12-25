//! Typed, resource-scoped actions.
//!
//! An action lives on its owning resource (`Resource::actions`). `backroom` never exposes shell
//! execution or a generic command runner to agents.

use std::sync::Arc;

use futures::future::BoxFuture;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::context::{ActorKind, AdminContext, BackroomError};
use crate::data::{IntoWidgetData, WidgetData};
use crate::resource::Row;
use crate::schema::profile::{self, ProfileError};
use crate::widget::Tone;

/// What an action runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "What an action runs on (`backroom::action::ActionTarget`).")
)]
#[non_exhaustive]
pub enum ActionTarget {
    /// Selected records: 1 to 100.
    #[cfg_attr(feature = "wire-contract", schemars(description = "Selected records."))]
    Records,
    /// Exactly one record.
    Single,
    /// No records (offered from the index header).
    #[cfg_attr(feature = "wire-contract", schemars(description = "No records."))]
    Standalone,
}

/// Where the SPA offers an action: a set of [`Placement::BULK`], [`Placement::ROW`],
/// [`Placement::DETAIL`], and [`Placement::INDEX`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement(u8);

impl Placement {
    /// The bulk bar over selected rows.
    pub const BULK: Self = Self(1);
    /// A row's "⋯" menu.
    pub const ROW: Self = Self(2);
    /// The record page.
    pub const DETAIL: Self = Self(4);
    /// The index header's "⋯" menu (standalone actions).
    pub const INDEX: Self = Self(8);

    /// Every placement `target` allows.
    pub const fn all_for(target: ActionTarget) -> Self {
        match target {
            ActionTarget::Records => Self(Self::BULK.0 | Self::ROW.0 | Self::DETAIL.0),
            ActionTarget::Single => Self(Self::ROW.0 | Self::DETAIL.0),
            ActionTarget::Standalone => Self::INDEX,
        }
    }

    /// Both sets.
    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether every placement in `other` is in `self`.
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The names, such as `["bulk", "row"]`.
    pub fn names(self) -> Vec<&'static str> {
        [
            (Self::BULK, "bulk"),
            (Self::ROW, "row"),
            (Self::DETAIL, "detail"),
            (Self::INDEX, "index"),
        ]
        .into_iter()
        .filter(|(flag, _)| self.contains(*flag))
        .map(|(_, name)| name)
        .collect()
    }
}

impl Serialize for Placement {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.names().serialize(serializer)
    }
}

/// A link to a record after an action, shown only to viewers who may open it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A record to open after an action (`backroom::Visit`).")
)]
#[non_exhaustive]
pub struct Visit {
    /// The resource's slug.
    pub resource: String,
    /// The record's key.
    pub id: String,
}

/// A file to fetch after an action: a same-origin path or an `https` URL the app serves.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "A file to fetch after an action (`backroom::Download`).")
)]
#[non_exhaustive]
pub struct Download {
    /// The file name to show.
    pub name: String,
    /// Where to fetch it.
    pub url: String,
}

/// What an action reports: a message in a tone, an optional record link or download, data, a
/// structured [`view`](Self::view), and a [`reveal`](Self::reveal)ed secret.
///
/// Not `Clone` or `PartialEq`: it may carry a [`Secret`], which moves once from the body to the
/// reply. Compare [`stored`](Self::stored) forms or fields instead.
#[derive(Debug, Serialize, Deserialize)]
pub struct ActionResponse {
    /// The message to show.
    pub message: Option<String>,
    /// The message's tone.
    pub tone: Tone,
    /// A record to open next.
    pub visit: Option<Visit>,
    /// A file to fetch.
    pub download: Option<Download>,
    /// Data for API and agent callers.
    pub data: Value,
    /// A link to open next (set with [`open`](Self::open)); the kernel checks it and sends it
    /// as `open`.
    #[serde(skip)]
    pub open: Option<crate::link::Link>,
    /// The checked link as this viewer may see it (set by the kernel).
    #[serde(rename = "open", default)]
    pub wire_open: Option<crate::link::WireLink>,
    /// A structured result (any widget data shape), set with [`view`](Self::view); the kernel validates
    /// it with the response.
    #[serde(skip)]
    pub view: Option<WidgetData>,
    /// The view as this viewer may see it: record cells projected (set by the kernel).
    #[serde(skip)]
    pub wire_view: Option<crate::view::ViewWire>,
    /// A secret for the person who ran the action, set with [`reveal`](Self::reveal) (only by an
    /// action that [`reveals`](Action::reveals)). Never serialized: the kernel's reply carries it
    /// once.
    #[serde(skip)]
    pub reveal: Option<Secret>,
    /// A file the body staged ([`AdminContext::stage_artifact`]), set with
    /// [`artifact`](Self::artifact). The kernel stores it after the action's work committed and
    /// replies with a download for the requester. Never serialized.
    #[serde(skip)]
    pub artifact: Option<crate::files::StagedArtifact>,
    /// The stored artifact as this viewer may see it, `{ name, type, size }` (set by the kernel,
    /// with [`download`](Self::download) when the surface can fetch it).
    #[serde(rename = "artifact", default, skip_serializing_if = "Option::is_none")]
    pub(crate) wire_artifact: Option<Value>,
    /// What happened to each target of an `on_refusal = skip_and_report` action: set by the
    /// kernel (whatever the action set is replaced), `None` for every other action.
    #[serde(skip)]
    pub outcomes: Option<crate::runs::TargetOutcomes>,
}

impl Default for ActionResponse {
    fn default() -> Self {
        Self {
            message: None,
            tone: Tone::Positive,
            visit: None,
            download: None,
            data: Value::Null,
            open: None,
            wire_open: None,
            view: None,
            wire_view: None,
            reveal: None,
            artifact: None,
            wire_artifact: None,
            outcomes: None,
        }
    }
}

impl ActionResponse {
    /// A message in the positive tone.
    pub fn message(message: impl Into<String>) -> Self {
        Self {
            message: Some(message.into()),
            ..Self::default()
        }
    }

    /// A message in the critical tone.
    pub fn danger(message: impl Into<String>) -> Self {
        Self {
            message: Some(message.into()),
            tone: Tone::Critical,
            ..Self::default()
        }
    }

    /// How many of the targets a bulk action changed: "Updated 3 of 5." (or "Updated 5." when it
    /// changed them all), positive when it changed all of them, a warning when only some, neutral
    /// when none, with data `{ "updated": n, "total": total }`.
    pub fn updated(n: u64, total: u64) -> Self {
        let message = if n == total {
            crate::i18n::msg!("action.updated_all", n = n)
        } else {
            crate::i18n::msg!("action.updated", n = n, total = total)
        };
        let tone = match n {
            0 => Tone::Neutral,
            n if n < total => Tone::Warning,
            _ => Tone::Positive,
        };
        Self {
            message: Some(message.to_string()),
            tone,
            data: serde_json::json!({ "updated": n, "total": total }),
            ..Self::default()
        }
    }

    /// Data only.
    pub fn data(data: Value) -> Self {
        Self {
            data,
            ..Self::default()
        }
    }

    /// Adds data.
    #[must_use]
    pub fn with_data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }

    /// Links a record of `resource` to open next.
    #[must_use]
    pub fn visit(mut self, resource: impl Into<String>, id: impl ToString) -> Self {
        self.visit = Some(Visit {
            resource: resource.into(),
            id: id.to_string(),
        });
        self
    }

    /// A link to open next: an `https` URL (a new tab), a path of the host app, or a record or
    /// filtered list in the panel. The kernel checks it in the action's transaction; external
    /// and path links are shown only to the requester and the approver whose decision ran it.
    #[must_use]
    pub fn open(mut self, link: crate::link::Link) -> Self {
        self.open = Some(link);
        self
    }

    /// Opens `M`'s list filtered by `clause` next (a conjunction of field comparisons).
    #[must_use]
    pub fn visit_list<M: 'static>(self, clause: crate::policy::Filter<M>) -> Self {
        self.open(crate::link::Link::list::<M>(clause))
    }

    /// Offers a file: a path starting with one `/`, or an `https` URL.
    #[must_use]
    pub fn download(mut self, name: impl Into<String>, url: impl Into<String>) -> Self {
        self.download = Some(Download {
            name: name.into(),
            url: url.into(),
        });
        self
    }

    /// Shows a structured result: a value, chart, progress, table, or key-value card (one per
    /// response). The kernel validates it with the response (an invalid one fails the action) and
    /// shows each viewer only the records it may open.
    #[must_use]
    pub fn view(mut self, view: impl IntoWidgetData) -> Self {
        self.view = Some(view.into_widget_data());
        self
    }

    /// Offers `staged` (from [`AdminContext::stage_artifact`]) to the requester as a
    /// download. Not with [`download`](Self::download), nor from an action that reveals a secret.
    #[must_use]
    pub fn artifact(mut self, staged: crate::files::StagedArtifact) -> Self {
        self.artifact = Some(staged);
        self
    }

    /// Hands `secret` to the person who ran the action, once (only from an action declared
    /// `reveals`). It is never stored, audited, or logged; a repeat of the request gets a
    /// [`WithheldReveal`].
    #[must_use]
    pub fn reveal(mut self, secret: Secret) -> Self {
        self.reveal = Some(secret);
        self
    }

    /// The response as it is kept: the message, tone, data, links, the view in its stored form,
    /// and a [`WithheldReveal`] in place of any secret. Never holds a secret's value.
    pub fn stored(&self) -> crate::view::StoredResult {
        crate::view::StoredResult {
            message: self.message.clone(),
            tone: self.tone,
            data: self.data.clone(),
            view: self.view.as_ref().map(crate::view::StoredView::encode),
            visit: self.visit.clone(),
            download: self.download.clone(),
            open: self.wire_open.as_ref().and_then(|open| serde_json::to_value(open).ok()),
            revealed: self
                .reveal
                .as_ref()
                .map(|secret| secret.withheld("It was shown once, when the action ran.")),
            artifact: self.artifact.as_ref().map(|staged| crate::files::StoredArtifact {
                id: staged.id().to_owned(),
                kind: "artifact".to_owned(),
                name: staged.name().to_owned(),
            }),
        }
    }
}

/// The longest [`Secret`] label.
pub const SECRET_LABEL_MAX: usize = 80;
/// The longest [`Secret`] note.
pub const SECRET_NOTE_MAX: usize = 200;

/// A secret an action hands to a person, once: a label (at most [`SECRET_LABEL_MAX`]
/// characters), the value, and an optional note (at most [`SECRET_NOTE_MAX`]).
///
/// It is deliberately not `Clone`, `Serialize` or `Deserialize`: it moves, once, from the
/// action's body to the reply, and its value is wiped from memory when it drops. `Debug` and
/// `Display` print `Secret("<label>", ***)`; [`expose`](Self::expose) is the only way to read the
/// value. Every stored or replayed position holds a [`WithheldReveal`] instead.
pub struct Secret {
    label: String,
    value: zeroize::Zeroizing<String>,
    note: Option<String>,
}

impl Secret {
    /// A secret labelled `label` (shown beside the value) holding `value`.
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: zeroize::Zeroizing::new(value.into()),
            note: None,
        }
    }

    /// Adds a note shown under the value, such as where to paste it.
    #[must_use]
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// The value. The only accessor: never log, store, or serialize it.
    pub fn expose(&self) -> &str {
        &self.value
    }

    /// The label.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The note, if any.
    pub fn note_text(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Why the secret can't be shown: an empty or over-long label, or an over-long note. The
    /// kernel fails the action with it (an author's bug), before anything is delivered.
    pub(crate) fn problem(&self) -> Option<String> {
        let label = self.label.chars().count();
        if label == 0 || label > SECRET_LABEL_MAX {
            return Some(format!("a secret's label must be 1–{SECRET_LABEL_MAX} characters"));
        }
        if self
            .note
            .as_ref()
            .is_some_and(|note| note.chars().count() > SECRET_NOTE_MAX)
        {
            return Some(format!("a secret's note must be at most {SECRET_NOTE_MAX} characters"));
        }
        None
    }

    /// The value-free form that stored and replayed positions hold.
    pub fn withheld(&self, reason: impl Into<String>) -> WithheldReveal {
        WithheldReveal::new(self.label.clone(), reason)
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secret({:?}, ***)", self.label)
    }
}

impl std::fmt::Display for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self, f)
    }
}

/// A secret that isn't shown here: its label, `withheld: true`, and why. What stored results, the
/// `409 already_ran` body, and audit rows hold in place of a [`Secret`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WithheldReveal {
    /// The secret's label.
    pub label: String,
    /// Why the value isn't shown, in a sentence.
    pub reason: String,
}

impl WithheldReveal {
    /// A withheld secret labelled `label`, with `reason`.
    pub fn new(label: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            reason: reason.into(),
        }
    }
}

impl Serialize for WithheldReveal {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;

        let mut state = serializer.serialize_struct("WithheldReveal", 3)?;
        state.serialize_field("label", &self.label)?;
        state.serialize_field("withheld", &true)?;
        state.serialize_field("reason", &self.reason)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for WithheldReveal {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            label: String,
            withheld: bool,
            reason: String,
        }

        let wire = Wire::deserialize(deserializer)?;
        if !wire.withheld {
            return Err(serde::de::Error::custom("a withheld reveal has `withheld: true`"));
        }
        Ok(Self {
            label: wire.label,
            reason: wire.reason,
        })
    }
}

/// A stable request key for an external provider, derived from the reservation an action runs
/// under (an action argument, like `Targets<M>`).
///
/// [`stable`](Self::stable) hashes the panel, the resource, the action, the actor's kind and id,
/// the caller's idempotency key, and a `purpose`, so every attempt of one reservation sends the
/// provider the same key, and same-named actions on two resources never share one. Pass it to
/// providers that deduplicate on a request key, so a repeat can't act twice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallKey {
    panel: String,
    /// A panel other than `main` hashes in the `v2` domain with its id.
    panel_id: Option<String>,
    resource_slug: String,
    action: String,
    actor_kind: ActorKind,
    actor_id: String,
    idempotency_key: String,
}

impl CallKey {
    /// The call key of a reservation. The kernel builds it for a running action; tests may build
    /// one.
    pub fn new(
        panel: impl Into<String>,
        resource_slug: impl Into<String>,
        action: impl Into<String>,
        actor_kind: ActorKind,
        actor_id: impl Into<String>,
        idempotency_key: impl Into<String>,
    ) -> Self {
        Self {
            panel: panel.into(),
            panel_id: None,
            resource_slug: resource_slug.into(),
            action: action.into(),
            actor_kind,
            actor_id: actor_id.into(),
            idempotency_key: idempotency_key.into(),
        }
    }

    /// The kernel's call key in panel `rt`: `main` keeps the `v1` key on its name, so
    /// in-flight reservations of an upgraded app keep their keys; every other panel hashes in the
    /// `v2` domain on its id, so no name of `main` can produce another panel's key.
    pub(crate) fn in_panel(
        rt: &crate::PanelRuntime,
        resource_slug: &str,
        action: &str,
        actor_kind: ActorKind,
        actor_id: String,
        idempotency_key: &str,
    ) -> Self {
        let mut key = Self::new(rt.name(), resource_slug, action, actor_kind, actor_id, idempotency_key);
        if rt.id() != crate::panels::DEFAULT_ID {
            key.panel_id = Some(rt.id().to_owned());
        }
        key
    }

    /// A 64-character hex key for `purpose` (such as `"rotate-key"`), the same for every attempt
    /// of this reservation.
    pub fn stable(&self, purpose: &str) -> String {
        // A JSON array delimits the parts, so moving text between them changes the key.
        let (domain, panel) = match &self.panel_id {
            Some(id) => ("backroom.call_key.v2", id),
            None => ("backroom.call_key.v1", &self.panel),
        };
        crate::schema::canonical::canonical_hash(&serde_json::json!([
            domain,
            panel,
            self.resource_slug,
            self.action,
            self.actor_kind.as_str(),
            self.actor_id,
            self.idempotency_key,
            purpose,
        ]))
    }
}

macro_rules! text_inputs {
    ($($(#[$doc:meta])* $name:ident => $kind:literal),* $(,)?) => { $(
        $(#[$doc])*
        #[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl std::ops::Deref for $name {
            type Target = str;

            fn deref(&self) -> &str {
                &self.0
            }
        }

        impl From<&str> for $name {
            fn from(text: &str) -> Self {
                Self(text.to_owned())
            }
        }

        impl From<String> for $name {
            fn from(text: String) -> Self {
                Self(text)
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl JsonSchema for $name {
            fn inline_schema() -> bool {
                true
            }

            fn schema_name() -> std::borrow::Cow<'static, str> {
                std::borrow::Cow::Borrowed(stringify!($name))
            }

            fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                schemars::json_schema!({ "type": "string", "x-admin": { "kind": $kind } })
            }
        }
    )* };
}

text_inputs! {
    /// Markdown for an action input or a reply: the SPA shows the Markdown editor (Write /
    /// Preview) and renders it safely; agents see a string documented as Markdown.
    Markdown => "markdown",
}

text_inputs! {
    /// Long text for an action input: the SPA shows a multi-line text area; agents see a string.
    LongText => "text",
    /// Code or structured text for an action input (CSV, JSON, a query): the SPA shows a
    /// monospace text area that takes tabs; agents see a string.
    Code => "code",
}

/// One value a computed option input offers (`#[backroom::action(options(input = fn))]`): the
/// `value` a request sends and the `label` people see.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "One choice of a computed option input (`backroom::action::Choice`).")
)]
#[non_exhaustive]
pub struct Choice {
    /// What a request sends: a string, or an integer for an integer input.
    #[cfg_attr(feature = "wire-contract", schemars(with = "ChoiceValueSchema"))]
    pub value: Value,
    /// What people see.
    pub label: String,
}

impl Choice {
    /// A choice sending `value` (a string, or an integer for an integer input), shown as `label`.
    pub fn new(value: impl ChoiceValue, label: impl Into<String>) -> Self {
        Self {
            value: value.into_choice_value(),
            label: label.into(),
        }
    }

    /// The value as text: a string as it is, an integer in decimal (what an options search
    /// matches).
    pub(crate) fn value_text(&self) -> String {
        match &self.value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        }
    }
}

/// Input values an action suggests for one record (`#[backroom::action(prefill = path)]`): a
/// subset of its input's properties, which the person edits before running it.
///
/// ```ignore
/// async fn decide_prefill(_ctx: &AdminContext, request: Picked<'_, Refund>) -> backroom::Result<Prefill> {
///     Ok(Prefill::new().set("amount_cents", request.get(Refund::amount_cents)))
/// }
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Prefill {
    values: serde_json::Map<String, Value>,
}

impl Prefill {
    /// No values.
    pub fn new() -> Self {
        Self::default()
    }

    /// Suggests `value` for input `name` (a value that doesn't serialize is `null`).
    #[must_use]
    pub fn set(mut self, name: impl Into<String>, value: impl Serialize) -> Self {
        self.values
            .insert(name.into(), serde_json::to_value(value).unwrap_or(Value::Null));
        self
    }

    /// The values of `value`'s fields (a struct or a map).
    ///
    /// # Errors
    ///
    /// `500` when `value` doesn't serialize to a JSON object.
    pub fn of<T: Serialize>(value: &T) -> Result<Self, BackroomError> {
        match serde_json::to_value(value) {
            Ok(Value::Object(values)) => Ok(Self { values }),
            _ => Err(BackroomError::Internal(
                "a prefill's values must serialize to a JSON object".to_owned(),
            )),
        }
    }

    /// The suggested values, by input name.
    pub const fn values(&self) -> &serde_json::Map<String, Value> {
        &self.values
    }

    pub(crate) fn into_values(self) -> serde_json::Map<String, Value> {
        self.values
    }
}

/// A value a [`Choice`] sends: text for a `String` input, an integer for an `i64` one.
pub trait ChoiceValue {
    /// The value as JSON.
    fn into_choice_value(self) -> Value;
}

impl ChoiceValue for String {
    fn into_choice_value(self) -> Value {
        Value::String(self)
    }
}

impl ChoiceValue for &str {
    fn into_choice_value(self) -> Value {
        Value::String(self.to_owned())
    }
}

impl ChoiceValue for &String {
    fn into_choice_value(self) -> Value {
        Value::String(self.clone())
    }
}

macro_rules! integer_choice_values {
    ($($ty:ty),*) => { $(
        impl ChoiceValue for $ty {
            fn into_choice_value(self) -> Value {
                Value::from(self)
            }
        }
    )* };
}

integer_choice_values!(i64, i32, u32, u64);

/// A choice's value as the wire contract describes it: a string or an integer.
#[cfg(feature = "wire-contract")]
#[derive(schemars::JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
enum ChoiceValueSchema {
    Text(String),
    Integer(i64),
}

/// The most choices an option provider may return for one call; more is the author's bug (`500`).
pub const MAX_CHOICES: usize = 200;

impl From<Value> for ActionResponse {
    fn from(data: Value) -> Self {
        Self::data(data)
    }
}

/// Whether `url` is a same-origin path (one leading `/`, not `//` or `/\`) or an `https` URL with a
/// host, with no control characters or whitespace.
pub fn safe_download_url(url: &str) -> bool {
    crate::link::safe_url(url, crate::link::Allowed::Https)
}

/// Why an action can't run on a record ([`Action::can_run`]). The reason reaches the actor, in
/// their language when it is keyed text (the kernel's own reasons are).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal(crate::i18n::Text);

impl Refusal {
    /// A refusal with this reason.
    pub fn new(reason: impl Into<crate::i18n::Text>) -> Self {
        Self(reason.into())
    }

    /// The kernel's own reason, for a guard with nothing more to say: "This action isn't
    /// available for this record."
    pub fn unavailable() -> Self {
        Self(crate::i18n::msg!("refusal.unavailable"))
    }

    /// `None` when `allowed`, else [`Refusal::unavailable`]: `Refusal::unless(is_draft)`.
    pub fn unless(allowed: bool) -> Option<Self> {
        (!allowed).then(Self::unavailable)
    }

    /// The reason in English.
    pub fn message(&self) -> &str {
        self.0.english()
    }

    /// The reason as text, with its key when it has one.
    pub const fn text(&self) -> &crate::i18n::Text {
        &self.0
    }

    /// A record whose declared columns couldn't be read for the check.
    pub(crate) fn unchecked() -> Self {
        Self(crate::i18n::msg!("refusal.unchecked"))
    }
}

impl From<&str> for Refusal {
    fn from(reason: &str) -> Self {
        Self(reason.into())
    }
}

impl From<String> for Refusal {
    fn from(reason: String) -> Self {
        Self(reason.into())
    }
}

impl From<crate::i18n::Text> for Refusal {
    fn from(reason: crate::i18n::Text) -> Self {
        Self(reason)
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

/// What running an action does to data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, laravel::Enum)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "What running an action does to data (`backroom::SideEffect`).")
)]
#[non_exhaustive]
pub enum SideEffect {
    /// Reads only.
    ReadOnly,
    /// Changes data in a recoverable way.
    Mutating,
    /// Deletes or irreversibly changes data.
    Destructive,
}

impl SideEffect {
    /// The stored value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Mutating => "mutating",
            Self::Destructive => "destructive",
        }
    }
}

/// What an action on records does when some of its targets can't run
/// (`#[backroom::action(on_refusal = skip_and_report)]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "What an action does when some targets can't run (`backroom::OnRefusal`).")
)]
#[non_exhaustive]
pub enum OnRefusal {
    /// One target that can't run refuses the whole request (the default).
    #[default]
    FailAll,
    /// It runs on the targets that can and reports the others, each with why.
    SkipAndReport,
}

impl OnRefusal {
    /// The manifest's spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FailAll => "fail_all",
            Self::SkipAndReport => "skip_and_report",
        }
    }
}

/// Whether a caller must say which version of each target it read
/// (`#[backroom::action(freshness = required)]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
#[cfg_attr(
    feature = "wire-contract",
    schemars(description = "Whether agents must send each target's version (`backroom::Freshness`).")
)]
#[non_exhaustive]
pub enum Freshness {
    /// A caller may send `expected_versions`; a target it names that changed since is refused
    /// (the default).
    #[default]
    Optional,
    /// Agents and services must send the version of every target; people may.
    Required,
}

impl Freshness {
    /// The manifest's spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Optional => "optional",
            Self::Required => "required",
        }
    }
}

/// Whether running an action needs a human approval first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ApprovalPolicy {
    /// Runs immediately.
    None,
    /// Queues a pending approval that a human holding one of `approver_roles` must approve
    /// within `ttl_seconds`.
    Required {
        /// Roles that may approve.
        approver_roles: Vec<String>,
        /// Lifetime of the pending approval.
        ttl_seconds: u64,
    },
}

/// How a queued action runs (`#[backroom::action(queued(..))]`): in a worker, through
/// the `backroom.run` job, as its requester.
///
/// Side effects are the body's: external calls happen outside backroom's transactions, so a
/// timeout, a lost worker, a cancel, or a skip at a later chunk can stop a run after earlier calls
/// took effect, and backroom reports exactly what it committed. Make external calls idempotent,
/// with a stable request key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct QueueSpec {
    /// The queue connection (`None`: the default connection).
    pub connection: Option<&'static str>,
    /// The queue (`None`: the connection's own queue).
    pub queue: Option<&'static str>,
    /// How long the body may run, in seconds (1 s–24 h; default 10 minutes).
    pub timeout_seconds: u64,
    /// How long after it was queued a run may still start, in seconds (5 min–24 h; default 1 h).
    /// A run not started by then ends `failed` (`not_started`).
    pub start_within_seconds: u64,
}

impl QueueSpec {
    /// The shortest timeout, in seconds.
    pub const MIN_TIMEOUT: u64 = 1;
    /// The longest timeout and `start_within`, in seconds (24 hours).
    pub const MAX_SECONDS: u64 = 86_400;
    /// The shortest `start_within`, in seconds: it must outlast the first recovery (2 minutes
    /// plus a tick, plus the queue's 60 s lease).
    pub const MIN_START_WITHIN: u64 = 300;

    /// The default connection and queue, a 10-minute timeout, and 1 hour to start.
    pub const fn new() -> Self {
        Self {
            connection: None,
            queue: None,
            timeout_seconds: 600,
            start_within_seconds: 3600,
        }
    }

    /// On `connection`.
    #[must_use]
    pub const fn connection(mut self, connection: &'static str) -> Self {
        self.connection = Some(connection);
        self
    }

    /// On `queue`.
    #[must_use]
    pub const fn queue(mut self, queue: &'static str) -> Self {
        self.queue = Some(queue);
        self
    }

    /// With a body timeout of `seconds`.
    #[must_use]
    pub const fn timeout(mut self, seconds: u64) -> Self {
        self.timeout_seconds = seconds;
        self
    }

    /// Starting within `seconds` of being queued.
    #[must_use]
    pub const fn start_within(mut self, seconds: u64) -> Self {
        self.start_within_seconds = seconds;
        self
    }

    /// Why this spec can't boot, in a sentence (`None` when it can).
    pub(crate) fn problem(&self) -> Option<String> {
        if !(Self::MIN_TIMEOUT..=Self::MAX_SECONDS).contains(&self.timeout_seconds) {
            return Some(format!(
                "its `queued` timeout is {} s; use 1 s to 24 h",
                self.timeout_seconds
            ));
        }
        if !(Self::MIN_START_WITHIN..=Self::MAX_SECONDS).contains(&self.start_within_seconds) {
            return Some(format!(
                "its `queued` start_within is {} s; use 5 minutes to 24 h (it must outlast the first re-dispatch)",
                self.start_within_seconds
            ));
        }
        None
    }
}

impl Default for QueueSpec {
    fn default() -> Self {
        Self::new()
    }
}

/// What an action's input is: a struct deriving `serde::Deserialize` and `schemars::JsonSchema`
/// (or an `#[input]` parameter's type). Every such type is one; nothing implements it by hand.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be an action input",
    label = "an action input needs `serde::Deserialize` and `schemars::JsonSchema`",
    note = "an input struct derives both: `#[derive(serde::Deserialize, schemars::JsonSchema)]`",
    note = "a type without a JSON Schema, such as `laravel::numeric::Decimal` or a timestamp, comes in as a `String` the handler parses (`text.trim().parse::<Decimal>()`, answering `BackroomError::invalid_field(..)` when it doesn't parse)"
)]
pub trait ActionInput: DeserializeOwned + JsonSchema + Send + Sync + 'static {}

impl<T: DeserializeOwned + JsonSchema + Send + Sync + 'static> ActionInput for T {}

/// A typed action on a resource's records.
pub trait Action: Send + Sync + 'static {
    /// The input, described by `schemars` and validated against the Admin Schema Profile.
    type Input: ActionInput;

    /// Unique (per resource) machine name.
    fn name(&self) -> &'static str;
    /// Human label.
    fn label(&self) -> &'static str;
    /// Static description. Never interpolate row data: it reaches LLM tool lists.
    fn description(&self) -> &'static str;
    /// What running the action does.
    fn side_effect(&self) -> SideEffect;
    /// The organization's approval a request needs, in every access mode; none by default. An agent
    /// in `standard` mode still asks the person it acts for before a destructive action.
    fn approval(&self, _ctx: &AdminContext) -> ApprovalPolicy {
        ApprovalPolicy::None
    }
    /// Whether a person's request may wait for approval, which keeps the panel's
    /// `Approvals` link in the navigation. `#[backroom::action(approval(by(..)))]` sets it; a
    /// hand-written [`approval`](Self::approval) that can require approval for people should return
    /// `true` here too (agents' approvals are covered by the panel's token surfaces).
    fn may_require_approval(&self) -> bool {
        false
    }
    /// Roles allowed to run (or request) the action. Empty denies everyone.
    fn allowed_roles(&self) -> &'static [&'static str];
    /// What the action runs on.
    fn target(&self) -> ActionTarget {
        ActionTarget::Records
    }
    /// Where the SPA offers it (by default everywhere its target allows).
    fn placement(&self) -> Placement {
        Placement::all_for(self.target())
    }
    /// The list views in which to offer this action, as in `show(row, view("awaiting_dispatch"))`.
    /// An empty slice keeps the ordinary placement.
    /// A direct POST or MCP call does not require the record to match the view.
    /// The view's filter, roles and agent setting never constrain execution.
    /// Guard records with [`can_run`](Self::can_run) or a transition's `from` for status moves.
    /// Use [`allowed_roles`](Self::allowed_roles) and [`human_only`](Self::human_only) to control
    /// who can run the action (`roles(..)` and `human_only` on the attribute).
    fn placement_views(&self) -> &'static [&'static str] {
        &[]
    }
    /// The confirmation's question. Static: it reaches tool lists.
    fn confirm_text(&self) -> Option<&'static str> {
        None
    }
    /// The confirming button's label (by default the action's label).
    fn confirm_button(&self) -> Option<&'static str> {
        None
    }
    /// Whether the record page shows it as a button (needs [`Placement::DETAIL`]).
    fn primary(&self) -> bool {
        false
    }
    /// The columns [`can_run`](Self::can_run) reads. An actor who can't read them all doesn't get
    /// the action.
    fn can_run_columns(&self) -> &'static [&'static str] {
        &[]
    }
    /// Why the action can't run on `row` (only the [`can_run_columns`](Self::can_run_columns) and
    /// the key), or `None` when it can. The reason reaches the actor; [`Refusal::unavailable`]
    /// says only that it isn't available.
    ///
    /// It must be free of side effects: the kernel calls it speculatively (dry runs, the SPA's
    /// record pages and list rows, approval checks, each chunk of a queued run), as often as it
    /// likes.
    fn can_run(&self, ctx: &AdminContext, row: &Row) -> Option<Refusal> {
        let _ = (ctx, row);
        None
    }
    /// Whether the SPA leaves the action out of menus where [`can_run`](Self::can_run) refuses
    /// the record, instead of showing it disabled with the reason
    /// (`#[backroom::action(hide_when_refused)]`).
    fn hide_when_refused(&self) -> bool {
        false
    }
    /// Whether the SPA runs it on one click on one record, without a dialog
    /// (`#[backroom::action(instant)]`). Boot refuses it on a destructive action and on one with
    /// inputs, a confirmation, a preview, a prefill or a secret.
    fn instant(&self) -> bool {
        false
    }
    /// Whether the SPA opens its form in the slide-over sheet instead of a centered dialog
    /// (`#[backroom::action(sheet)]`).
    fn sheet(&self) -> bool {
        false
    }
    /// Its icon, one of [`ACTION_ICONS`](crate::row_buttons::ACTION_ICONS)
    /// (`#[backroom::action(icon = "check")]`): beside its label in a row's menu, and on its row
    /// button when the list shows icons.
    fn icon(&self) -> Option<&'static str> {
        None
    }
    /// The columns [`preview`](Self::preview) may set (and reads): an approval stores planned
    /// changes only when the requester may read them all, and shows them only to viewers who may.
    fn preview_columns(&self) -> &'static [&'static str] {
        &[]
    }
    /// What the action will set on `row` (only the [`preview_columns`](Self::preview_columns) and
    /// the key), as a JSON object of planned values; `None` for no preview. `input` is the
    /// request's input.
    ///
    /// It must be free of side effects: the kernel calls it speculatively (every dry run, every
    /// approval request), and nothing it does is ever rolled back.
    fn preview(&self, ctx: &AdminContext, row: &Row, input: &Value) -> Option<Value> {
        let _ = (ctx, row, input);
        None
    }
    /// How the action runs in the background (`None`: during the request). A queued action
    /// answers `202` with a run receipt; its body runs in a worker as the requester and writes
    /// its targets only through [`Chunk::apply`] / [`Chunk::run`] (`models()` are unlocked
    /// snapshots there).
    fn queue(&self) -> Option<QueueSpec> {
        None
    }
    /// The most targets one request may name (1..=1,000; default 100). Above 100 the action
    /// also runs on every record a list query matches (`target_query`, "all matching"), which
    /// needs [`queue`](Self::queue), [`ActionTarget::Records`], and a store that selects keys
    /// ([`crate::StoreCapabilities::list_keys`]); boot checks all three.
    fn max_targets(&self) -> usize {
        crate::approvals::MAX_TARGETS
    }
    /// What the body means, starting at 1 (`#[backroom::action(revision = 2)]`). Work requested
    /// under one revision (a pending approval, a queued run) and decided or started under another
    /// ends `stale (contract_changed)` instead of running, and its requester asks again.
    ///
    /// Bump it when the body's meaning changes in a way an outstanding request shouldn't silently
    /// inherit: it writes other columns, other rows, or different values for the same input.
    /// Don't bump it for refactors or fixes that keep the meaning. Boot refuses 0.
    fn revision(&self) -> u32 {
        1
    }
    /// The input properties whose values come from [`options`](Self::options) (each a `String`,
    /// `Option<String>` or `Vec<String>` of the input; boot checks them). A request may only send
    /// values the provider offers its caller.
    fn option_inputs(&self) -> &'static [&'static str] {
        &[]
    }
    /// Each conditional input with the condition that shows it
    /// (`visible_when(detail, When::input("mode").eq("full"))`). Boot checks them.
    fn input_conditions(&self) -> Vec<(&'static str, crate::action_when::When)> {
        Vec::new()
    }
    /// The `Vec<String>` option inputs the SPA starts with every offered value
    /// selected (once, while the input is untouched). The server adds nothing: callers pass lists.
    fn default_all(&self) -> &'static [&'static str] {
        &[]
    }
    /// Each upload input (an `Upload`, `Option<Upload>`, `Vec<Upload>` or
    /// `Option<Vec<Upload>>` property) with its declaration. Boot checks them.
    fn upload_inputs(&self) -> Vec<(&'static str, crate::files::ActionUpload)> {
        Vec::new()
    }
    /// Each input property rendered by an extension element, with its tag
    /// (`elements(location = "geo-picker")` or `#[input(element = "geo-picker")]`). Boot checks
    /// that each names a property and a tag an extension on the panel declares.
    fn input_elements(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }
    /// The choices option input `input` offers `ctx`'s actor (at most [`MAX_CHOICES`]).
    ///
    /// It must be free of side effects: the kernel calls it speculatively (forms, dry runs, every
    /// request's checks, approvals, a run's start), as often as it likes.
    fn options<'a>(
        &'a self,
        input: &'a str,
        ctx: &'a AdminContext,
    ) -> BoxFuture<'a, Result<Vec<Choice>, BackroomError>> {
        let _ = (input, ctx);
        Box::pin(async { Err(BackroomError::NotFound) })
    }
    /// Whether the action hands a secret to a person ([`ActionResponse::reveal`]).
    /// The kernel then refuses, before the body runs, every invocation that couldn't deliver it
    /// (a non-human, an approval-gated call), requires an `idempotency_key`, and commits a
    /// reservation before the body. Can't be combined with [`queue`](Self::queue) (boot checks it).
    fn reveals(&self) -> bool {
        false
    }
    /// Whether [`prefill`](Self::prefill) suggests input values for one record
    /// (`#[backroom::action(prefill = path)]`).
    fn has_prefill(&self) -> bool {
        false
    }
    /// What happens when some targets can't run: the whole request is refused (the default), or
    /// it runs on the others and reports them (`#[backroom::action(on_refusal = skip_and_report)]`).
    fn on_refusal(&self) -> OnRefusal {
        OnRefusal::FailAll
    }
    /// Whether agents and services must send the version of every target they read
    /// (`#[backroom::action(freshness = required)]`).
    fn freshness(&self) -> Freshness {
        Freshness::Optional
    }
    /// Input values to start the form with when the action is opened on one record: `row` is the
    /// record as the caller may read it (a field they can't read is absent). The values are
    /// checked against the input schema (an unknown key, an upload input or a value that doesn't
    /// fit is a `500` naming the key). It runs outside any transaction and must not write.
    fn prefill<'a>(&'a self, ctx: &'a AdminContext, row: &'a Row) -> BoxFuture<'a, Result<Prefill, BackroomError>> {
        let _ = (ctx, row);
        Box::pin(async { Ok(Prefill::new()) })
    }
    /// Whether the action is for people: agents and services can't run it, whatever their roles
    /// (default: no). An action that [`reveals`](Self::reveals) is for people either way.
    fn human_only(&self) -> bool {
        false
    }
    /// How often one agent (or budgeted service) may call it
    /// (`#[backroom::action(budget = "10/hour")]`; default: no limit). Over it the call is
    /// `429 budget_exceeded`; [`ActionBudget::trips`](crate::ActionBudget::trips) also trips the
    /// token. People are never throttled. Boot refuses it on a read-only action.
    fn budget(&self) -> Option<crate::ActionBudget> {
        None
    }
    /// Runs the action on `target_ids`.
    fn run<'a>(
        &'a self,
        ctx: &'a AdminContext,
        target_ids: Vec<String>,
        input: Self::Input,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>>;
}

/// An action after registration: object-safe and operating on JSON.
pub trait ErasedAction: Send + Sync + 'static {
    /// See [`Action::name`].
    fn name(&self) -> &'static str;
    /// See [`Action::label`].
    fn label(&self) -> &'static str;
    /// See [`Action::description`].
    fn description(&self) -> &'static str;
    /// See [`Action::side_effect`].
    fn side_effect(&self) -> SideEffect;
    /// See [`Action::approval`].
    fn approval(&self, ctx: &AdminContext) -> ApprovalPolicy;
    /// See [`Action::may_require_approval`].
    fn may_require_approval(&self) -> bool {
        false
    }
    /// See [`Action::allowed_roles`].
    fn allowed_roles(&self) -> &'static [&'static str];
    /// The canonical input schema, or why `Input` is outside the profile.
    fn input_schema(&self) -> Result<&Value, &ProfileError>;
    /// See [`Action::target`].
    fn target(&self) -> ActionTarget;
    /// See [`Action::placement`].
    fn placement(&self) -> Placement;
    /// See [`Action::placement_views`].
    fn placement_views(&self) -> &'static [&'static str] {
        &[]
    }
    /// See [`Action::confirm_text`].
    fn confirm_text(&self) -> Option<&'static str>;
    /// See [`Action::confirm_button`].
    fn confirm_button(&self) -> Option<&'static str>;
    /// See [`Action::primary`].
    fn primary(&self) -> bool;
    /// See [`Action::can_run_columns`].
    fn can_run_columns(&self) -> &'static [&'static str];
    /// See [`Action::can_run`].
    fn can_run(&self, ctx: &AdminContext, row: &Row) -> Option<Refusal>;
    /// See [`Action::hide_when_refused`].
    fn hide_when_refused(&self) -> bool {
        false
    }
    /// See [`Action::instant`].
    fn instant(&self) -> bool {
        false
    }
    /// See [`Action::sheet`].
    fn sheet(&self) -> bool {
        false
    }
    /// See [`Action::icon`].
    fn icon(&self) -> Option<&'static str> {
        None
    }
    /// See [`Action::preview_columns`].
    fn preview_columns(&self) -> &'static [&'static str];
    /// See [`Action::preview`].
    fn preview(&self, ctx: &AdminContext, row: &Row, input: &Value) -> Option<Value>;
    /// For a kernel operation exposed as an action (`@restore`, `@force_delete`): how the kernel runs
    /// it. User actions return `None`.
    fn builtin(&self) -> Option<crate::lifecycle::Builtin> {
        None
    }
    /// See [`Action::queue`].
    fn queue(&self) -> Option<QueueSpec> {
        None
    }
    /// Which kernel import action this is (`@import_check` or `@import`); `None` for every other
    /// action.
    fn import_stage(&self) -> Option<crate::import::ImportStage> {
        None
    }
    /// See [`Action::max_targets`].
    fn max_targets(&self) -> usize {
        crate::approvals::MAX_TARGETS
    }
    /// See [`Action::revision`].
    fn revision(&self) -> u32 {
        1
    }
    /// See [`Action::option_inputs`].
    fn option_inputs(&self) -> &'static [&'static str] {
        &[]
    }
    /// See [`Action::input_conditions`].
    fn input_conditions(&self) -> Vec<(&'static str, crate::action_when::When)> {
        Vec::new()
    }
    /// See [`Action::default_all`].
    fn default_all(&self) -> &'static [&'static str] {
        &[]
    }
    /// See [`Action::upload_inputs`].
    fn upload_inputs(&self) -> Vec<(&'static str, crate::files::ActionUpload)> {
        Vec::new()
    }
    /// See [`Action::input_elements`].
    fn input_elements(&self) -> &'static [(&'static str, &'static str)] {
        &[]
    }
    /// See [`Action::options`].
    fn options<'a>(
        &'a self,
        input: &'a str,
        ctx: &'a AdminContext,
    ) -> BoxFuture<'a, Result<Vec<Choice>, BackroomError>> {
        let _ = (input, ctx);
        Box::pin(async { Err(BackroomError::NotFound) })
    }
    /// See [`Action::reveals`].
    fn reveals(&self) -> bool {
        false
    }
    /// See [`Action::has_prefill`].
    fn has_prefill(&self) -> bool {
        false
    }
    /// See [`Action::on_refusal`].
    fn on_refusal(&self) -> OnRefusal {
        OnRefusal::FailAll
    }
    /// See [`Action::freshness`].
    fn freshness(&self) -> Freshness {
        Freshness::Optional
    }
    /// See [`Action::prefill`].
    fn prefill<'a>(&'a self, ctx: &'a AdminContext, row: &'a Row) -> BoxFuture<'a, Result<Prefill, BackroomError>> {
        let _ = (ctx, row);
        Box::pin(async { Ok(Prefill::new()) })
    }
    /// See [`Action::human_only`].
    fn human_only(&self) -> bool {
        false
    }
    /// See [`Action::budget`].
    fn budget(&self) -> Option<crate::ActionBudget> {
        None
    }
    /// The action's `Input` type (inline groups share one form).
    fn input_type(&self) -> std::any::TypeId {
        std::any::TypeId::of::<crate::NoInput>()
    }
    /// Validates `input` against the canonical schema, deserializes it, and runs the action.
    fn run_json<'a>(
        &'a self,
        ctx: &'a AdminContext,
        target_ids: Vec<String>,
        input: Value,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>>;
}

impl dyn ErasedAction {
    /// Whether `ctx`'s actor holds one of the action's roles.
    pub fn allows(&self, ctx: &AdminContext) -> bool {
        self.allowed_roles().iter().any(|role| ctx.actor.has_role(role))
    }

    /// Validates `input` against the canonical schema (`422` on mismatch).
    pub fn validate_input(&self, input: &Value) -> Result<(), BackroomError> {
        let schema = self
            .input_schema()
            .map_err(|error| BackroomError::Config(format!("action `{}`: {error}", self.name())))?;
        profile::validate(schema, input)
    }
}

struct Erased<A: Action> {
    inner: A,
    schema: Result<Value, ProfileError>,
}

impl<A: Action> ErasedAction for Erased<A> {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn label(&self) -> &'static str {
        self.inner.label()
    }

    fn description(&self) -> &'static str {
        self.inner.description()
    }

    fn side_effect(&self) -> SideEffect {
        self.inner.side_effect()
    }

    fn approval(&self, ctx: &AdminContext) -> ApprovalPolicy {
        self.inner.approval(ctx)
    }

    fn may_require_approval(&self) -> bool {
        self.inner.may_require_approval()
    }

    fn allowed_roles(&self) -> &'static [&'static str] {
        self.inner.allowed_roles()
    }

    fn input_schema(&self) -> Result<&Value, &ProfileError> {
        self.schema.as_ref()
    }

    fn target(&self) -> ActionTarget {
        self.inner.target()
    }

    fn placement(&self) -> Placement {
        self.inner.placement()
    }
    fn placement_views(&self) -> &'static [&'static str] {
        self.inner.placement_views()
    }

    fn confirm_text(&self) -> Option<&'static str> {
        self.inner.confirm_text()
    }

    fn confirm_button(&self) -> Option<&'static str> {
        self.inner.confirm_button()
    }

    fn primary(&self) -> bool {
        self.inner.primary()
    }

    fn can_run_columns(&self) -> &'static [&'static str] {
        self.inner.can_run_columns()
    }

    fn can_run(&self, ctx: &AdminContext, row: &Row) -> Option<Refusal> {
        self.inner.can_run(ctx, row)
    }

    fn hide_when_refused(&self) -> bool {
        self.inner.hide_when_refused()
    }

    fn instant(&self) -> bool {
        self.inner.instant()
    }

    fn sheet(&self) -> bool {
        self.inner.sheet()
    }

    fn icon(&self) -> Option<&'static str> {
        self.inner.icon()
    }

    fn preview_columns(&self) -> &'static [&'static str] {
        self.inner.preview_columns()
    }

    fn preview(&self, ctx: &AdminContext, row: &Row, input: &Value) -> Option<Value> {
        self.inner.preview(ctx, row, input)
    }

    fn queue(&self) -> Option<QueueSpec> {
        self.inner.queue()
    }

    fn max_targets(&self) -> usize {
        self.inner.max_targets()
    }

    fn revision(&self) -> u32 {
        self.inner.revision()
    }

    fn option_inputs(&self) -> &'static [&'static str] {
        self.inner.option_inputs()
    }

    fn input_conditions(&self) -> Vec<(&'static str, crate::action_when::When)> {
        self.inner.input_conditions()
    }

    fn default_all(&self) -> &'static [&'static str] {
        self.inner.default_all()
    }

    fn upload_inputs(&self) -> Vec<(&'static str, crate::files::ActionUpload)> {
        self.inner.upload_inputs()
    }

    fn input_elements(&self) -> &'static [(&'static str, &'static str)] {
        self.inner.input_elements()
    }

    fn options<'a>(
        &'a self,
        input: &'a str,
        ctx: &'a AdminContext,
    ) -> BoxFuture<'a, Result<Vec<Choice>, BackroomError>> {
        self.inner.options(input, ctx)
    }

    fn reveals(&self) -> bool {
        self.inner.reveals()
    }

    fn has_prefill(&self) -> bool {
        self.inner.has_prefill()
    }

    fn on_refusal(&self) -> OnRefusal {
        self.inner.on_refusal()
    }

    fn freshness(&self) -> Freshness {
        self.inner.freshness()
    }

    fn prefill<'a>(&'a self, ctx: &'a AdminContext, row: &'a Row) -> BoxFuture<'a, Result<Prefill, BackroomError>> {
        self.inner.prefill(ctx, row)
    }

    fn human_only(&self) -> bool {
        self.inner.human_only()
    }

    fn budget(&self) -> Option<crate::ActionBudget> {
        self.inner.budget()
    }

    fn input_type(&self) -> std::any::TypeId {
        std::any::TypeId::of::<A::Input>()
    }

    fn run_json<'a>(
        &'a self,
        ctx: &'a AdminContext,
        target_ids: Vec<String>,
        input: Value,
    ) -> BoxFuture<'a, Result<ActionResponse, BackroomError>> {
        Box::pin(async move {
            // A body gets its upload inputs sealed (consumed by the kernel).
            crate::files::action_upload::validate_sealed(self, &input)?;
            let input: A::Input = serde_json::from_value(input)
                .map_err(|error| BackroomError::invalid(format!("Invalid input: {error}")))?;
            self.inner.run(ctx, target_ids, input).await
        })
    }
}

/// Erases an action for `Resource::actions`. Each option input's property is marked
/// `x-admin.options = "computed"` in the canonical schema: the input type alone can't
/// say its values come from the app.
pub fn erase<A: Action>(action: A) -> Arc<dyn ErasedAction> {
    let schema = profile::input_schema::<A::Input>().map(|mut schema| {
        mark_computed(&mut schema, action.option_inputs());
        mark_default_all(&mut schema, action.default_all());
        crate::files::action_upload::mark_uploads(&mut schema, action.name(), &action.upload_inputs());
        mark_elements(&mut schema, action.input_elements());
        crate::action_when::publish(&mut schema, &action.input_conditions());
        schema
    });
    Arc::new(Erased { schema, inner: action })
}

/// Marks each of `inputs` that is a property of `schema` as `x-admin.options = "computed"`, keeping
/// any other `x-admin` hint (boot reports names that aren't properties).
fn mark_computed(schema: &mut Value, inputs: &[&str]) {
    let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return;
    };
    for input in inputs {
        let Some(property) = properties.get_mut(*input).and_then(Value::as_object_mut) else {
            continue;
        };
        let admin = property
            .entry("x-admin")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Some(admin) = admin.as_object_mut() {
            admin.insert("options".to_owned(), Value::String("computed".to_owned()));
        }
    }
}

/// Marks each named input property `x-admin.element = tag`, on the property's own
/// `x-admin` (created when missing). For a list upload, that is the array's, never `items`,
/// where `mark_uploads` puts the file marker. Boot reports names that aren't properties.
fn mark_elements(schema: &mut Value, elements: &[(&str, &str)]) {
    let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return;
    };
    for (input, tag) in elements {
        let Some(property) = properties.get_mut(*input).and_then(Value::as_object_mut) else {
            continue;
        };
        let admin = property
            .entry("x-admin")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Some(admin) = admin.as_object_mut() {
            admin.insert("element".to_owned(), Value::String((*tag).to_owned()));
        }
    }
}

/// Marks each of `inputs` `x-admin.default_all = true` (boot checks the names).
fn mark_default_all(schema: &mut Value, inputs: &[&str]) {
    let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return;
    };
    for input in inputs {
        let Some(property) = properties.get_mut(*input).and_then(Value::as_object_mut) else {
            continue;
        };
        let admin = property
            .entry("x-admin")
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if let Some(admin) = admin.as_object_mut() {
            admin.insert("default_all".to_owned(), Value::Bool(true));
        }
    }
}

/// Why `action`'s option inputs can't boot, naming the input and the fix: an input
/// named twice, an action without input (`NoInput`), a name that isn't an input property, a
/// property that isn't `String`, `Option<String>` or `Vec<String>`, or one with a static `enum`.
pub(crate) fn options_problem(action: &dyn ErasedAction) -> Option<String> {
    let inputs = action.option_inputs();
    // `default_all` names `Vec<String>` option inputs.
    if let Some(name) = action.default_all().iter().find(|name| !inputs.contains(name)) {
        return Some(format!(
            "`default_all` names `{name}`, which takes no computed options; name a `Vec<String>` input listed in \
             `options(..)`"
        ));
    }
    if inputs.is_empty() {
        return None;
    }
    if let Ok(schema) = action.input_schema()
        && let Some(name) = action.default_all().iter().find(|name| {
            schema
                .pointer(&format!("/properties/{name}/type"))
                .is_none_or(|kind| kind != "array")
        })
    {
        return Some(format!(
            "`default_all` names `{name}`, which holds one value; it goes on a `Vec<String>` input"
        ));
    }
    let schema = action.input_schema().ok()?;
    let empty = serde_json::Map::new();
    let properties = schema.get("properties").and_then(Value::as_object).unwrap_or(&empty);
    for (index, input) in inputs.iter().enumerate() {
        if inputs[..index].contains(input) {
            return Some(format!(
                "`options` names the input `{input}` twice; name each input once"
            ));
        }
        if properties.is_empty() {
            return Some(format!(
                "`options` names `{input}`, but the action takes no input (`NoInput`); give it an input struct \
                 with a `{input}` property"
            ));
        }
        let Some(property) = properties.get(*input) else {
            return Some(format!(
                "`options` names `{input}`, which isn't an input property; name a `String`, `i64` or list \
                 property of the input"
            ));
        };
        let items = property.get("items");
        let has_enum = |schema: Option<&Value>| {
            schema.is_some_and(|schema| schema.get("enum").is_some() || schema.get("oneOf").is_some())
        };
        if has_enum(Some(property)) || has_enum(items) {
            return Some(format!(
                "the input `{input}` already has a static `enum`; drop it from `options` or make it a plain \
                 `String`"
            ));
        }
        let one = |schema: Option<&Value>| {
            schema.and_then(|schema| schema.get("type")).is_some_and(|kind| {
                ["string", "integer"]
                    .iter()
                    .any(|one| kind == one || *kind == serde_json::json!([one, "null"]))
            })
        };
        let list = property.get("type").is_some_and(|kind| kind == "array")
            && items
                .and_then(|items| items.get("type"))
                .is_some_and(|kind| kind == "string" || kind == "integer");
        if !one(Some(property)) && !list {
            return Some(format!(
                "the input `{input}` takes computed options, so it must be `String`, `Option<String>`, \
                 `Vec<String>`, `i64`, `Option<i64>` or `Vec<i64>`"
            ));
        }
    }
    None
}

/// An action on the records of model `M`. `#[backroom::action]` implements it from the
/// `Targets<M>` parameter, so [`Actions<M>`] only accepts actions for its own model.
pub trait ModelAction<M>: Action {}

/// A resource file's actions over model `M`: `actions![publish, archive]`.
pub struct Actions<M> {
    list: Vec<Arc<dyn ErasedAction>>,
    _model: std::marker::PhantomData<fn() -> M>,
}

impl<M> Default for Actions<M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M> Actions<M> {
    /// No actions.
    pub const fn new() -> Self {
        Self {
            list: Vec::new(),
            _model: std::marker::PhantomData,
        }
    }

    /// Adds an action for `M`.
    #[must_use]
    pub fn with<A: ModelAction<M>>(mut self, action: A) -> Self {
        self.list.push(erase(action));
        self
    }

    /// The erased actions.
    pub fn into_erased(self) -> Vec<Arc<dyn ErasedAction>> {
        self.list
    }
}

/// Builds a resource file's action list: `actions![publish, archive]`.
#[macro_export]
macro_rules! actions {
    ($($action:expr),* $(,)?) => {
        $crate::action::Actions::new()$(.with($action))*
    };
}

/// The records an action runs on, as keys of `M`. The kernel has already checked them against the
/// resource's scope and base clause: inside the action's transaction for a direct action, and at
/// the run's start for a queued one (whose writes go through [`Chunk::apply`] / [`Chunk::run`],
/// which check each target again).
pub struct Targets<M: laravel::model::Model> {
    keys: Vec<M::Key>,
    ids: Vec<String>,
    checked: Option<crate::resource::CheckedTargets>,
}

impl<M: laravel::model::Model> std::fmt::Debug for Targets<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(&self.keys).finish()
    }
}

impl<M: laravel::model::Model> Targets<M> {
    /// Parses target IDs (`404` for one that isn't a key of `M`). Targets parsed here carry no
    /// checked predicate, so [`models`](Self::models) refuses to load them: the kernel builds the
    /// targets an action runs on.
    ///
    /// # Errors
    ///
    /// Returns `NotFound` for an ID that doesn't parse as `M::Key`.
    pub fn parse(ids: Vec<String>) -> Result<Self, BackroomError> {
        let keys = ids
            .iter()
            .map(|id| crate::model_store::parse_key::<M::Key>(id))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            keys,
            ids,
            checked: None,
        })
    }

    /// The keys.
    pub fn keys(&self) -> Vec<M::Key> {
        self.keys.clone()
    }

    /// How many targets there are.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether there are none (never, for a running action).
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Loads the target models exactly as the kernel checked them: these keys (500 per
    /// statement) inside the scope, the base clause, and the trash slot, locked in a direct
    /// action. A target that changed since the check fails the action with `NotFound` (nothing
    /// ran; the transaction rolls back).
    ///
    /// In a queued body these are **unlocked snapshots** for reading and for external calls;
    /// write targets through [`chunks`](Self::chunks) and [`Chunk::apply`] / [`Chunk::run`]. An
    /// "all matching" run's loads also keep to its query in the requester's `List` scope as of
    /// each call.
    ///
    /// # Errors
    ///
    /// `Forbidden` for targets the kernel didn't check (built outside an action run, or on a store
    /// without typed targets), `NotFound` when a target changed, or the database error.
    pub async fn models(&self) -> Result<Vec<M>, BackroomError> {
        let checked = self.checked.as_ref().ok_or_else(unchecked)?;
        let models = crate::approvals::loadable(checked).await?.load::<M>(&self.keys).await?;
        if models.len() < self.keys.len() {
            return Err(BackroomError::NotFound);
        }
        Ok(models)
    }

    /// The targets in chunks of `size` (clamped to 1..=500), in key order: each chunk reads a
    /// snapshot ([`Chunk::models`]) and writes in one checked transaction ([`Chunk::apply`],
    /// [`Chunk::run`]).
    pub fn chunks(&self, size: usize) -> Vec<Chunk<M>> {
        let size = size.clamp(1, crate::resource::KEY_CHUNK);
        self.keys
            .chunks(size)
            .zip(self.ids.chunks(size))
            .map(|(keys, ids)| Chunk {
                keys: keys.to_vec(),
                ids: ids.to_vec(),
                checked: self.checked.clone(),
            })
            .collect()
    }

    /// The loop a database-only bulk action writes by hand: sets the progress total,
    /// runs `f` on each chunk of `size` in its own checked transaction ([`Chunk::run`]), and
    /// checkpoints after each (stopping when the run is cancelled or lost). Returns the summed
    /// changes. Work that calls out (HTTP, files) keeps the two-phase
    /// [`models`](Chunk::models) / [`apply`](Chunk::apply).
    ///
    /// `f` is called once per chunk and returns that chunk's future, which must be `Send` (a queued
    /// body runs on a worker). An `async` closure works when it captures nothing; one that uses
    /// state (the action's input, say) is a plain closure returning an `async move` block with its
    /// own copy:
    ///
    /// ```ignore
    /// let archived = orders
    ///     .for_each_chunk(200, &progress, async |rows: Vec<Order>| archive(rows).await)
    ///     .await?;
    /// let note = input.note;
    /// let noted = orders
    ///     .for_each_chunk(200, &progress, |rows: Vec<Order>| {
    ///         let note = note.clone();
    ///         async move { add_note(rows, &note).await }
    ///     })
    ///     .await?;
    /// ```
    ///
    /// # Errors
    ///
    /// `Cancelled` / `RunLost` from a checkpoint, or the first chunk's error.
    pub async fn for_each_chunk<E, F, Fut>(
        &self,
        size: usize,
        progress: &crate::runs::Progress,
        mut f: F,
    ) -> Result<u64, BackroomError>
    where
        E: Into<BackroomError>,
        F: FnMut(Vec<M>) -> Fut + Send,
        Fut: Future<Output = Result<u64, E>> + Send,
    {
        progress.total(self.len());
        let mut changed = 0;
        for chunk in self.chunks(size) {
            changed += chunk.run(|rows: Vec<M>| f(rows)).await?;
            progress.checkpoint().await?;
        }
        Ok(changed)
    }
}

/// Some of an action's targets ([`Targets::chunks`]): read them with [`models`](Self::models),
/// write them with [`apply`](Self::apply) or [`run`](Self::run).
///
/// In a queued body each `apply` / `run` is one transaction that first checks the run still owns
/// its targets (not cancelled, not lost), re-authorizes the requester, re-checks each target under
/// row locks (its current scope, `can_run`, and for an approved run whether it changed since
/// approval), and only then calls your code, once, never retried. Targets that fail the re-check
/// are skipped and never written; the chunk's progress commits with its writes. In a direct
/// action they run inside the action's own transaction, with row locks.
pub struct Chunk<M: laravel::model::Model> {
    keys: Vec<M::Key>,
    ids: Vec<String>,
    checked: Option<crate::resource::CheckedTargets>,
}

impl<M: laravel::model::Model> std::fmt::Debug for Chunk<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(&self.keys).finish()
    }
}

impl<M: laravel::model::Model> Chunk<M> {
    /// The keys.
    pub fn keys(&self) -> Vec<M::Key> {
        self.keys.clone()
    }

    /// How many targets the chunk has.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether the chunk is empty (never).
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// A snapshot of the chunk's targets as the run checked them: unlocked in a queued body, for
    /// reading and for external calls. Targets that left the checked set since are absent; in an
    /// "all matching" run, so are those outside the run's query in the requester's `List` scope
    /// as of this call.
    ///
    /// # Errors
    ///
    /// `Forbidden` for unchecked targets (or a requester who may no longer list them), or the
    /// database error.
    pub async fn models(&self) -> Result<Vec<M>, BackroomError> {
        let checked = self.checked.as_ref().ok_or_else(unchecked)?;
        crate::approvals::loadable(checked).await?.load::<M>(&self.keys).await
    }

    /// Writes results computed outside any transaction (the two-phase pattern): in one checked
    /// transaction, re-checks the keys of `results`, calls `f(row, value)` for each row that
    /// passed, commits, and then records those keys `done` and the keys that failed the re-check
    /// `skipped`. Chunk keys missing from `results` (failed in phase 1) are untouched. Returns how
    /// many rows `f` was called with.
    ///
    /// # Errors
    ///
    /// `Cancelled` or `RunLost` when the run must stop (nothing ran), `f`'s error (the chunk
    /// rolls back; `f` is never called twice), `Internal` for a key outside this chunk, or the
    /// database error.
    pub async fn apply<T, R, E, F>(&self, results: Vec<(M::Key, T)>, f: F) -> Result<usize, BackroomError>
    where
        T: Send,
        E: Into<BackroomError>,
        F: AsyncFnMut(M, T) -> Result<R, E> + Send,
    {
        let mut values: std::collections::HashMap<M::Key, T> = std::collections::HashMap::new();
        let mut ids = Vec::new();
        for (key, value) in results {
            let Some(index) = self.keys.iter().position(|candidate| *candidate == key) else {
                return Err(BackroomError::Internal(format!(
                    "chunk.apply got the key `{key}`, which isn't in this chunk"
                )));
            };
            if values.insert(key, value).is_none() {
                ids.push(self.ids[index].clone());
            }
        }
        if ids.is_empty() {
            return Ok(0);
        }
        let checked = self.checked.as_ref().ok_or_else(unchecked)?;
        let mut f = f;
        let applied = crate::runs::checked_write::<M, usize>(checked, ids, async move |rows: Vec<M>| {
            let mut applied = 0;
            for row in rows {
                let key = M::META.key.get(&row).clone();
                if let Some(value) = values.remove(&key) {
                    f(row, value).await.map_err(Into::into)?;
                    applied += 1;
                }
            }
            Ok(applied)
        })
        .await?;
        Ok(applied.unwrap_or(0))
    }

    /// One checked transaction for database-only work: `f(rows)` gets the chunk's rows that
    /// passed the re-check (it isn't called when none did) and returns how many it changed. The
    /// rows that passed are recorded `done`, the others `skipped`.
    ///
    /// # Errors
    ///
    /// As [`apply`](Self::apply).
    pub async fn run<E, F>(&self, f: F) -> Result<u64, BackroomError>
    where
        E: Into<BackroomError>,
        F: AsyncFnOnce(Vec<M>) -> Result<u64, E> + Send,
    {
        let checked = self.checked.as_ref().ok_or_else(unchecked)?;
        let changed = crate::runs::checked_write::<M, u64>(checked, self.ids.clone(), async move |rows: Vec<M>| {
            f(rows).await.map_err(Into::into)
        })
        .await?;
        Ok(changed.unwrap_or(0))
    }
}

/// The one record a single-record action runs on, as a key of `M`. The kernel has already checked
/// it against the resource's scope and base clause (see [`Targets`]).
pub struct One<M: laravel::model::Model> {
    key: M::Key,
    id: String,
    checked: Option<crate::resource::CheckedTargets>,
}

impl<M: laravel::model::Model> std::fmt::Debug for One<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.key.fmt(f)
    }
}

impl<M: laravel::model::Model> One<M> {
    /// Parses the one target ID (`404` for one that isn't a key of `M`, `422` for any other
    /// count). Like [`Targets::parse`], it carries no checked predicate.
    ///
    /// # Errors
    ///
    /// Returns `NotFound` for an ID that doesn't parse as `M::Key`.
    pub fn parse(ids: Vec<String>) -> Result<Self, BackroomError> {
        let [id] = <[String; 1]>::try_from(ids)
            .map_err(|_| BackroomError::invalid_field("target_ids", "Give exactly one record."))?;
        Ok(Self {
            key: crate::model_store::parse_key::<M::Key>(&id)?,
            id,
            checked: None,
        })
    }

    /// The key.
    pub fn key(&self) -> M::Key {
        self.key.clone()
    }

    /// Loads the model exactly as the kernel checked it (see [`Targets::models`]; an unlocked
    /// snapshot in a queued body).
    ///
    /// # Errors
    ///
    /// `Forbidden` for an unchecked target, `NotFound` when it changed or is gone, or the database
    /// error.
    pub async fn model(&self) -> Result<M, BackroomError> {
        let checked = self.checked.as_ref().ok_or_else(unchecked)?;
        crate::approvals::loadable(checked)
            .await?
            .load::<M>(std::slice::from_ref(&self.key))
            .await?
            .into_iter()
            .next()
            .ok_or(BackroomError::NotFound)
    }

    /// [`Chunk::apply`] for the one record: `f(row, value)` in one checked transaction. `None`
    /// when the record failed the re-check (it is recorded `skipped`).
    ///
    /// # Errors
    ///
    /// As [`Chunk::apply`].
    pub async fn apply<T, R, E, F>(&self, value: T, f: F) -> Result<Option<R>, BackroomError>
    where
        T: Send,
        R: Send,
        E: Into<BackroomError>,
        F: AsyncFnOnce(M, T) -> Result<R, E> + Send,
    {
        let checked = self.checked.as_ref().ok_or_else(unchecked)?;
        crate::runs::checked_write::<M, R>(checked, vec![self.id.clone()], async move |rows: Vec<M>| {
            let row = rows.into_iter().next().ok_or(BackroomError::NotFound)?;
            f(row, value).await.map_err(Into::into)
        })
        .await
    }

    /// [`Chunk::run`] for the one record: `f(row)` in one checked transaction. `None` when the
    /// record failed the re-check (it is recorded `skipped`).
    ///
    /// # Errors
    ///
    /// As [`Chunk::apply`].
    pub async fn run<R, E, F>(&self, f: F) -> Result<Option<R>, BackroomError>
    where
        R: Send,
        E: Into<BackroomError>,
        F: AsyncFnOnce(M) -> Result<R, E> + Send,
    {
        self.apply((), async move |row: M, ()| f(row).await).await
    }
}

fn unchecked() -> BackroomError {
    BackroomError::Forbidden(
        "These targets weren't checked by an action run; load them through the kernel."
            .to_owned()
            .into(),
    )
}

/// `Targets<M>` for a running action, carrying the predicate the kernel checked (macro support).
///
/// # Errors
///
/// `NotFound` for an ID that isn't a key of `M`.
#[doc(hidden)]
pub fn targets_from<M: laravel::model::Model>(
    ctx: &AdminContext,
    ids: Vec<String>,
) -> Result<Targets<M>, BackroomError> {
    let mut targets = Targets::parse(ids)?;
    targets.checked = ctx.action_targets().cloned();
    Ok(targets)
}

/// `One<M>` for a running action, carrying the predicate the kernel checked (macro support).
///
/// # Errors
///
/// As [`One::parse`].
#[doc(hidden)]
pub fn one_from<M: laravel::model::Model>(ctx: &AdminContext, ids: Vec<String>) -> Result<One<M>, BackroomError> {
    let mut one = One::parse(ids)?;
    one.checked = ctx.action_targets().cloned();
    Ok(one)
}

/// The [`CallKey`] of the reservation the running action runs under (macro support).
///
/// # Errors
///
/// `Forbidden` outside an action run by the kernel.
#[doc(hidden)]
pub fn call_key_from(ctx: &AdminContext) -> Result<CallKey, BackroomError> {
    ctx.call_key().cloned().ok_or_else(|| {
        BackroomError::Forbidden(
            "A CallKey is only available while the kernel runs an action."
                .to_owned()
                .into(),
        )
    })
}

/// The running queued action's [`Progress`](crate::runs::Progress) (macro support).
///
/// # Errors
///
/// `Forbidden` outside a queued run (a direct call of the action's body).
#[doc(hidden)]
pub fn progress_from(ctx: &AdminContext) -> Result<crate::runs::Progress, BackroomError> {
    ctx.run_handle().map(crate::runs::Progress::of).ok_or_else(|| {
        BackroomError::Forbidden(
            "Progress is only available while a queued action runs."
                .to_owned()
                .into(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(panel: &str, panel_id: Option<&str>) -> CallKey {
        let mut key = CallKey::new(panel, "orders", "refund", ActorKind::Agent, "agent:bot", "k-1");
        key.panel_id = panel_id.map(str::to_owned);
        key
    }

    /// `main` keeps the legacy unscoped key format, so an upgraded app's in-flight reservations keep
    /// theirs.
    #[test]
    fn mains_call_key_is_unchanged() {
        let before_m26 = crate::schema::canonical::canonical_hash(&serde_json::json!([
            "backroom.call_key.v1",
            "Ops",
            "orders",
            "refund",
            "agent",
            "agent:bot",
            "k-1",
            "reserve",
        ]));
        assert_eq!(key("Ops", None).stable("reserve"), before_m26);
        assert_eq!(
            key("Ops", None).stable("reserve"),
            "98185a9c16443a86d5b329a9414eb19e3238ca5b2a1d12d085dbe5987f6aa6a3"
        );
    }

    /// A `main` panel named `id:support` and a panel `support` get different keys.
    #[test]
    fn other_panels_hash_in_their_own_domain() {
        let support = key("Support desk", Some("support")).stable("reserve");
        assert_ne!(support, key("id:support", None).stable("reserve"));
        assert_ne!(support, key("support", None).stable("reserve"));
        assert_ne!(support, key("Support desk", None).stable("reserve"));
        assert_eq!(
            support,
            key("Renamed", Some("support")).stable("reserve"),
            "the id, not the name"
        );
    }

    #[test]
    fn a_secrets_debug_and_display_hide_the_value() {
        let secret = Secret::new("Portal API key", "pk_live_123");
        assert_eq!(format!("{secret:?}"), "Secret(\"Portal API key\", ***)");
        assert_eq!(secret.to_string(), "Secret(\"Portal API key\", ***)");
        assert!(!format!("{secret:?}{secret}").contains("pk_live"));
        assert_eq!(secret.expose(), "pk_live_123");
    }

    #[test]
    fn secret_limits_are_checked() {
        assert_eq!(Secret::new("Key", "v").note("n").problem(), None);
        assert!(Secret::new("", "v").problem().is_some());
        assert!(Secret::new("k".repeat(SECRET_LABEL_MAX + 1), "v").problem().is_some());
        assert_eq!(Secret::new("k".repeat(SECRET_LABEL_MAX), "v").problem(), None);
        assert!(
            Secret::new("Key", "v")
                .note("n".repeat(SECRET_NOTE_MAX + 1))
                .problem()
                .is_some()
        );
    }
}
