//! The admin API's reply shapes that production builds as envelopes around its own types: one
//! type per shape, serialized by the handler and described by the workspace's wire contract crate
//! (through `__wire` and the `wire-contract` feature). A production type that already is a reply's
//! shape is its own DTO, in its own module, with the same feature-gated schema.

pub mod actions;
pub mod assistant;
pub mod bootstrap;
pub mod errors;
pub mod evaluation;
pub mod explain;
pub mod imports;
pub mod inbox;
pub mod items;
pub mod lookups;
pub mod manifest;
pub mod openapi;
pub mod oversight;
#[cfg(feature = "wire-contract")]
pub mod protocol;
pub mod records;
// The replies and visibility of each route are read by the contract bundle; a build without it
// (any app's) uses only the paths and the advertised descriptions.
#[cfg_attr(
    not(feature = "wire-contract"),
    allow(dead_code, reason = "the replies are read only with the wire contract")
)]
pub mod routes;
pub mod session;
pub mod tokens;

/// For a production type whose serde attributes are about reading it back (`default`,
/// `deny_unknown_fields`): drops the `default` of each property and the type's own
/// `additionalProperties`, so its schema describes the reply alone and is closed like every other
/// object.
#[cfg(feature = "wire-contract")]
pub(crate) fn as_reply(schema: &mut schemars::Schema) {
    if let Some(object) = schema.as_object_mut() {
        object.shift_remove("additionalProperties");
        if let Some(serde_json::Value::Object(properties)) = object.get_mut("properties") {
            for property in properties.values_mut() {
                if let Some(property) = property.as_object_mut() {
                    property.shift_remove("default");
                }
            }
        }
    }
}

/// The contract supplies a separate definition for the action placement bit set.
#[cfg(feature = "wire-contract")]
pub mod mirror {
    macro_rules! mirrors {
        ($($name:ident),* $(,)?) => {$(
            #[doc = concat!("The contract's `", stringify!($name), "`.")]
            pub struct $name;

            impl schemars::JsonSchema for $name {
                fn inline_schema() -> bool {
                    true
                }

                fn schema_name() -> std::borrow::Cow<'static, str> {
                    stringify!($name).into()
                }

                fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
                    schemars::json_schema!({ "$ref": concat!("#/$defs/", stringify!($name)) })
                }
            }
        )*};
    }

    mirrors!(ActionPlacement);
}
