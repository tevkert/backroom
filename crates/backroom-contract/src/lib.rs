//! The HTTP API's wire contract.
//!
//! The production replies derive [`JsonSchema`] under the wire-contract feature. [`bundle`] turns them into one JSON Schema document (draft
//! 2020-12) with an `x-routes` table that maps each route and status to the shapes it may answer.
//! Both test suites check replies against that document: the Rust integration tests through a
//! middleware in `backroom-test-support`, and the SPA tests through their fetch mock. The checked-in
//! copy at `ui/src/api/contract.schema.json` is what the SPA reads and what its TypeScript wire
//! types are generated from.
//!
//! Only the contract consumes the schema overrides for custom serializers.

use schemars::generate::SchemaSettings;
use schemars::{JsonSchema, SchemaGenerator};
use serde_json::{Map, Value, json};

pub mod actions;
pub mod assistant;
pub mod bootstrap;
pub mod errors;
pub mod explain;
pub mod imports;
pub mod inbox;
pub mod items;
pub mod lookups;
pub mod manifest;
pub mod mirrors;
pub mod normalize;
pub mod oversight;
pub mod protocol;
pub mod records;
pub mod routes;
pub mod session;
pub mod tokens;

pub use routes::{Expect, Matched, Mount, MountRule, RouteEntry, Routes};

/// The marker a reply value carries until its route's shapes are written.
pub const UNCHECKED: &str = "unchecked";

/// The `$id` of the bundle. `.invalid` is reserved, so it never names a real host.
pub const BUNDLE_ID: &str = "https://backroom.invalid/contract.schema.json";

/// For `#[serde(skip_serializing_if = "omitted")]` on a DTO field that is either absent or a
/// value, never `null`. The DTOs only derive `JsonSchema`, which reads the attribute's presence
/// (the key isn't required) and never calls the function.
#[doc(hidden)]
pub fn omitted<T>(_: &T) -> bool {
    false
}

/// Adds `T` and everything it reaches to the generator's definitions.
fn add<T: JsonSchema>(generator: &mut SchemaGenerator) {
    let _ = generator.subschema_for::<T>();
}

/// Every top-level shape: the reply types the routes name, plus the bootstrap. Each reaches its
/// own parts.
fn defs(generator: &mut SchemaGenerator) {
    add::<errors::ErrorEnvelope>(generator);
    add::<errors::AlreadyRanEnvelope>(generator);
    add::<errors::IdentityChangedEnvelope>(generator);
    add::<errors::OAuthRefusal>(generator);
    add::<errors::OAuthBadRequest>(generator);
    add::<errors::UploadTooLarge>(generator);
    add::<errors::LaravelError>(generator);
    add::<lookups::RelationOptions>(generator);
    add::<lookups::FilterOptions>(generator);
    add::<lookups::ChoiceOptions>(generator);
    add::<lookups::ActionPrefill>(generator);
    add::<lookups::CountReply>(generator);
    add::<lookups::ViewCounts>(generator);
    add::<lookups::Badges>(generator);
    add::<lookups::SearchReply>(generator);
    add::<inbox::Inbox>(generator);
    add::<inbox::NoticePage>(generator);
    add::<inbox::NoticeCreated>(generator);
    add::<inbox::MarkedReply>(generator);
    add::<inbox::ReadAllReply>(generator);
    add::<inbox::BannerReply>(generator);
    add::<session::IdentityReply>(generator);
    add::<session::ImpersonationCrossPanel>(generator);
    add::<session::IdentityReturn>(generator);
    add::<session::UploadReceipt>(generator);
    add::<session::OAuthConsent>(generator);
    add::<session::OAuthRedirect>(generator);
    add::<items::ItemsReply>(generator);
    add::<items::ItemReply>(generator);
    add::<items::ItemErrorReply>(generator);
    add::<records::ListReply>(generator);
    add::<records::RelatedPage>(generator);
    add::<records::RecordReply>(generator);
    add::<records::Draft>(generator);
    add::<records::WrittenRecord>(generator);
    add::<records::SavedWithoutData>(generator);
    add::<records::ReorderReply>(generator);
    add::<records::ResourceDryRun>(generator);
    add::<backroom::__wire::evaluation::EvaluationReply>(generator);
    add::<records::ApprovalReceipt>(generator);
    add::<records::SectionReply>(generator);
    add::<records::SectionWritten>(generator);
    add::<actions::Completed>(generator);
    add::<actions::RunReceipt>(generator);
    add::<actions::ActionDryRun>(generator);
    // A run's `result.data` is open: the import's two results, checked by name.
    add::<imports::ImportReport>(generator);
    add::<imports::ImportSummary>(generator);
    // The inspector's explanations, checked by name.
    add::<explain::ExplainReport>(generator);
    add::<explain::SurfacesReport>(generator);
    add::<oversight::GovernanceReply>(generator);
    add::<oversight::AuditPage>(generator);
    add::<oversight::ApprovalList>(generator);
    add::<oversight::ApprovalInboxPage>(generator);
    add::<oversight::WaitingCount>(generator);
    add::<oversight::ApprovalOne>(generator);
    add::<oversight::RunsPage>(generator);
    add::<oversight::RunOne>(generator);
    add::<oversight::RunCancelled>(generator);
    add::<tokens::TokenList>(generator);
    add::<tokens::TokenMinted>(generator);
    add::<tokens::TokenRevoked>(generator);
    add::<tokens::TokenTripCleared>(generator);
    add::<tokens::TokenRestored>(generator);
    add::<assistant::AssistantEvent>(generator);
    add::<tokens::GuardrailsReply>(generator);
    add::<manifest::Manifest>(generator);
    add::<manifest::SchemaIndex>(generator);
    add::<manifest::ActionPlacement>(generator);
    add::<bootstrap::Bootstrap>(generator);
}

/// The contract as a JSON Schema bundle: every DTO under `$defs` (sorted by name), the `x-routes`
/// table in registration order, and the bundle-wide error defaults in `x-errors`.
///
/// # Panics
///
/// When two DTOs share a `$def` name; schemars would otherwise suffix one of them silently.
pub fn bundle() -> Value {
    let mut generator = SchemaSettings::draft2020_12().for_serialize().into_generator();
    defs(&mut generator);
    let definitions = generator.take_definitions(true);
    let mut names: Vec<&String> = definitions.keys().collect();
    names.sort();
    for name in &names {
        assert!(
            !suffixed(name, &definitions),
            "two DTOs share the $def name of `{name}`: rename one with #[schemars(rename = \"..\")]"
        );
    }
    let mut sorted = Map::new();
    for name in names {
        sorted.insert(name.clone(), definitions[name].clone());
    }
    let mut bundle = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": BUNDLE_ID,
        "title": "BackroomWire",
        "x-errors": routes::default_errors(),
        "x-routes": routes::table(),
        "$defs": Value::Object(sorted),
    });
    normalize::normalize(&mut bundle);
    bundle
}

/// Whether `name` looks like schemars' suffix for a second type with another's name (`Foo2` next
/// to `Foo`).
fn suffixed(name: &str, definitions: &Map<String, Value>) -> bool {
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
    stem.len() < name.len() && definitions.contains_key(stem)
}

/// [`bundle`] as the checked-in file's text: pretty JSON with a trailing newline.
pub fn bundle_text() -> String {
    let mut text = serde_json::to_string_pretty(&bundle()).expect("a JSON value always serializes");
    text.push('\n');
    text
}

/// How many reply values in `x-routes` still say [`UNCHECKED`].
pub fn unchecked_count(bundle: &Value) -> usize {
    fn count(value: &Value) -> usize {
        match value {
            Value::String(text) => usize::from(text == UNCHECKED),
            Value::Object(map) => map.values().map(count).sum(),
            _ => 0,
        }
    }
    bundle["x-routes"].as_array().map_or(0, |routes| {
        routes
            .iter()
            .map(|route| count(&route["replies"]) + count(&route["session"]))
            .sum()
    })
}

/// The bundle's checked-in path, relative to this crate's manifest.
pub const GOLDEN_PATH: &str = "../../ui/src/api/contract.schema.json";

/// The `$id` of the distribution manifest's schema.
pub const DISTRIBUTION_SCHEMA_ID: &str = "https://backroom.invalid/distribution.schema.json";

/// The distribution manifest's schema's checked-in path, relative to this crate's manifest. The UI
/// build validates every `distribution.json` it writes against it. It isn't part of the reply
/// bundle.
pub const DISTRIBUTION_SCHEMA_PATH: &str = "../../ui/distribution.schema.json";

/// The JSON Schema of `distribution.json`, generated from backroom's own manifest type, so the
/// writer can't drift from what Rust reads. Every object is closed.
pub fn distribution_schema() -> Value {
    let generator = SchemaSettings::draft2020_12().into_generator();
    let schema = generator.into_root_schema_for::<backroom::__wire::distribution::Manifest>();
    let mut schema = serde_json::to_value(schema).expect("a schema always serializes");
    if let Some(map) = schema.as_object_mut() {
        map.insert("$id".to_owned(), Value::from(DISTRIBUTION_SCHEMA_ID));
        map.insert("title".to_owned(), Value::from("BackroomDistribution"));
    }
    schema
}

/// [`distribution_schema`] as the checked-in file's text: pretty JSON with a trailing newline.
pub fn distribution_schema_text() -> String {
    let mut text = serde_json::to_string_pretty(&distribution_schema()).expect("a JSON value always serializes");
    text.push('\n');
    text
}
