//! Computed fields: `f.computed("customer_domain", (Order::customer_email,), |(email,)| ..)`.
//!
//! A computed value is derived per request from the state row the store already read, for the
//! fields asked for. It is never in a store row, so versions, approvals, previews, and audit rows
//! never see it, and a `now()`-based value never makes a record look changed.

use std::marker::PhantomData;
use std::sync::Arc;

use laravel::db::Value as DbValue;
use laravel::model::Column;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use super::config::{IntoColumns, ListState, Patch};
use crate::model_store::ComputeFn;
use crate::schema::FieldType;

/// A computed field declared in a resource file, before boot.
pub(crate) struct PendingComputed {
    pub(crate) patch: Patch,
    pub(crate) reads: Vec<&'static str>,
    pub(crate) kind: FieldType,
    pub(crate) nullable: bool,
    pub(crate) compute: ComputeFn,
    pub(crate) search_in: Vec<&'static str>,
}

/// The columns a computed field reads: a `Column<M, T>` (giving `T`) or a tuple of up to 12
/// (giving the tuple of their types). `Option<T>` columns give `Option<T>`.
pub trait ComputedReads<M> {
    /// The values the closure takes.
    type Values;
    /// The column names.
    fn read_names(&self) -> Vec<&'static str>;
    /// Decodes the values from a state row (`None` when one doesn't decode).
    fn decode(names: &[&'static str], row: &Map<String, Value>) -> Option<Self::Values>;
}

fn decode_one<T: DeserializeOwned>(row: &Map<String, Value>, name: &str) -> Option<T> {
    serde_json::from_value(row.get(name).cloned().unwrap_or(Value::Null)).ok()
}

impl<M, T: DeserializeOwned> ComputedReads<M> for Column<M, T> {
    type Values = T;

    fn read_names(&self) -> Vec<&'static str> {
        vec![self.name()]
    }

    fn decode(names: &[&'static str], row: &Map<String, Value>) -> Option<T> {
        decode_one(row, names.first()?)
    }
}

macro_rules! read_tuples {
    ($($index:tt: $ty:ident),+) => {
        impl<M, $($ty: DeserializeOwned),+> ComputedReads<M> for ($(Column<M, $ty>,)+) {
            type Values = ($($ty,)+);

            fn read_names(&self) -> Vec<&'static str> {
                vec![$(self.$index.name()),+]
            }

            fn decode(names: &[&'static str], row: &Map<String, Value>) -> Option<Self::Values> {
                Some(($(decode_one::<$ty>(row, names.get($index)?)?,)+))
            }
        }
    };
}

read_tuples!(0: A);
read_tuples!(0: A, 1: B);
read_tuples!(0: A, 1: B, 2: C);
read_tuples!(0: A, 1: B, 2: C, 3: D);
read_tuples!(0: A, 1: B, 2: C, 3: D, 4: E);
read_tuples!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F);
read_tuples!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G);
read_tuples!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G, 7: H);
read_tuples!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G, 7: H, 8: I);
read_tuples!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G, 7: H, 8: I, 9: J);
read_tuples!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G, 7: H, 8: I, 9: J, 10: K);
read_tuples!(0: A, 1: B, 2: C, 3: D, 4: E, 5: F, 6: G, 7: H, 8: I, 9: J, 10: K, 11: L);

/// A value a computed field returns: the column types backroom maps, and `Option` of them. It
/// gives the field's type and nullability, and reads like a column of that type.
#[diagnostic::on_unimplemented(
    message = "a computed field can't return `{Self}`",
    label = "the closure returns `{Self}` here",
    note = "return a `String` (or a `&'static str`), an integer, a float, a `bool`, a `Decimal`, a date or time type, a `Uuid` or a `serde_json::Value`, or an `Option` of one",
    note = "a borrowed string returns an owned one: `text.to_owned()`; a `Num` returns its value as one of these types"
)]
pub trait ComputedValue: Send + 'static {
    /// The field type.
    fn field_type() -> FieldType;
    /// Whether the value may be `null`.
    fn nullable() -> bool {
        false
    }
    /// The value as the projection writes a column of its type.
    fn into_json(self) -> Value;
}

macro_rules! computed_values {
    ($($ty:ty => $kind:expr, $variant:ident, $wrap:expr;)+) => {
        $(
            impl ComputedValue for $ty {
                fn field_type() -> FieldType {
                    $kind
                }

                fn into_json(self) -> Value {
                    #[allow(clippy::redundant_closure_call)]
                    crate::model_store::db_value_to_json(&DbValue::$variant(Some(($wrap)(self))))
                }
            }
        )+
    };
}

computed_values! {
    String => FieldType::String, Text, |value: String| value.into();
    &'static str => FieldType::String, Text, std::borrow::Cow::Borrowed;
    i8 => FieldType::Integer, SmallInteger, i16::from;
    u8 => FieldType::Integer, SmallInteger, i16::from;
    i16 => FieldType::Integer, SmallInteger, |value: i16| value;
    u16 => FieldType::Integer, Integer, i32::from;
    i32 => FieldType::Integer, Integer, |value: i32| value;
    i64 => FieldType::Integer, BigInteger, |value: i64| value;
    u32 => FieldType::Integer, BigInteger, i64::from;
    u64 => FieldType::Integer, UnsignedInteger, |value: u64| value;
    f32 => FieldType::Float, Real, |value: f32| value;
    f64 => FieldType::Float, Double, |value: f64| value;
    bool => FieldType::Bool, Boolean, |value: bool| value;
    laravel::numeric::Decimal => FieldType::Decimal, Decimal, std::borrow::Cow::Owned;
    laravel::time::Timestamp => FieldType::Timestamp, Timestamp, |value: laravel::time::Timestamp| value;
    laravel::time::civil::Date => FieldType::Date, Date, |value: laravel::time::civil::Date| value;
    laravel::time::civil::Time => FieldType::Time, Time, |value: laravel::time::civil::Time| value;
    laravel::time::civil::DateTime => FieldType::DateTime, DateTime, |value: laravel::time::civil::DateTime| value;
    uuid::Uuid => FieldType::Uuid, Uuid, |value: uuid::Uuid| value;
}

impl ComputedValue for Value {
    fn field_type() -> FieldType {
        FieldType::RawJson
    }

    fn nullable() -> bool {
        true
    }

    fn into_json(self) -> Value {
        self
    }
}

impl<T: ComputedValue> ComputedValue for Option<T> {
    fn field_type() -> FieldType {
        T::field_type()
    }

    fn nullable() -> bool {
        true
    }

    fn into_json(self) -> Value {
        self.map_or(Value::Null, T::into_json)
    }
}

/// Builds a pending computed field.
pub(crate) fn pending<M, R, V, F>(name: &'static str, reads: R, value: F) -> PendingComputed
where
    R: ComputedReads<M>,
    V: ComputedValue,
    F: Fn(R::Values) -> V + Send + Sync + 'static,
{
    let names = reads.read_names();
    let decode_names = names.clone();
    let compute: ComputeFn =
        Arc::new(move |row: &Map<String, Value>| R::decode(&decode_names, row).map(|values| value(values).into_json()));
    PendingComputed {
        patch: Patch {
            name,
            list: Some(ListState::Optional),
            ..Patch::default()
        },
        reads: names,
        kind: V::field_type(),
        nullable: V::nullable(),
        compute,
        search_in: Vec::new(),
    }
}

/// A patch to a computed field of model `M` with value type `V`: only what fits a derived value.
pub struct ComputedPatch<'a, M, V> {
    pub(crate) pending: &'a mut PendingComputed,
    pub(crate) _types: PhantomData<fn() -> (M, V)>,
}

impl<M, V> ComputedPatch<'_, M, V> {
    fn with(self, change: impl FnOnce(&mut PendingComputed)) -> Self {
        change(self.pending);
        self
    }

    /// The label.
    pub fn label(self, label: impl Into<String>) -> Self {
        let label = label.into();
        self.with(|pending| pending.patch.label = Some(label))
    }

    /// Help text (also the schema's `description`).
    pub fn help(self, help: impl Into<String>) -> Self {
        let help = help.into();
        self.with(|pending| pending.patch.help = Some(help))
    }

    /// Renders the value with extension element `tag` on the record page.
    pub fn element(self, tag: impl Into<String>) -> Self {
        let tag = tag.into();
        self.with(|pending| pending.patch.element = Some(tag))
    }

    /// Renders the value with extension element `display` (a tag declared with
    /// `Extension::element`, or a [`DisplayElement`](crate::DisplayElement) with the index
    /// column's sizing) in list cells, related cells, on the record page, in the peek sheet and in
    /// edit form asides. On the record page it wins over [`element`](Self::element). The value,
    /// its reads and its gates don't change.
    pub fn display_element(self, display: impl Into<crate::schema::DisplayElement>) -> Self {
        let display = display.into();
        self.with(|pending| pending.patch.display_element = Some(display))
    }

    /// Renders the value as a `mailto:` link.
    pub fn email(self) -> Self {
        self.with(|pending| pending.patch.display = Some(crate::schema::Display::Email))
    }

    /// Renders the value as an external link.
    pub fn url(self) -> Self {
        self.with(|pending| pending.patch.display = Some(crate::schema::Display::Url))
    }

    /// Renders the number as money in `code`.
    pub fn currency(self, code: impl Into<String>) -> Self {
        let code = code.into();
        self.with(|pending| {
            pending.patch.display = Some(crate::schema::Display::Currency {
                code,
                minor_units: false,
            });
        })
    }

    /// Renders an integer counting minor units as money in `code`.
    pub fn currency_minor_units(self, code: impl Into<String>) -> Self {
        let code = code.into();
        self.with(|pending| {
            pending.patch.display = Some(crate::schema::Display::Currency {
                code,
                minor_units: true,
            });
        })
    }

    /// Monospace.
    pub fn code(self) -> Self {
        self.with(|pending| pending.patch.display = Some(crate::schema::Display::Code))
    }

    super::config::presentation!(image_url, pending => pending.patch);
    super::config::presentation!(numbers, pending => pending.patch);
    super::config::presentation!(relative, pending => pending.patch);
    super::config::presentation!(text_hints, pending => pending.patch);
    super::config::presentation!(link_label, pending => pending.patch);
    super::config::presentation!(code_lang, pending => pending.patch);
    super::config::presentation!(badge, pending => pending.patch);
    super::config::presentation!(link, pending => pending.patch);
    super::config::presentation!(tooltip, pending => pending.patch);

    /// Shown in index tables (computed fields are otherwise in the Columns menu, off).
    pub fn show_on_index(self) -> Self {
        self.with(|pending| pending.patch.list = Some(ListState::Shown))
    }

    /// Offered in the Columns menu, off by default (the default for computed fields).
    pub fn optional_on_index(self) -> Self {
        self.with(|pending| pending.patch.list = Some(ListState::Optional))
    }

    /// Never in the table or the Columns menu.
    pub fn hide_on_index(self) -> Self {
        self.with(|pending| pending.patch.list = Some(ListState::Hidden))
    }

    /// Hidden on the detail page.
    pub fn hide_on_detail(self) -> Self {
        self.with(|pending| pending.patch.hide_on_detail = Some(true))
    }

    /// Off the edit form, even in an `.aside()` panel (derived fields are never on the
    /// create form).
    pub fn hide_on_update(self) -> Self {
        self.with(|pending| pending.patch.hide_on_update = Some(true))
    }

    /// Off both forms, even in an `.aside()` panel.
    pub fn except_on_forms(self) -> Self {
        self.with(|pending| {
            pending.patch.hide_on_create = Some(true);
            pending.patch.hide_on_update = Some(true);
        })
    }

    /// Only these roles read the field (on top of every gate of the columns it reads).
    pub fn read_roles<S: Into<String>>(self, roles: impl IntoIterator<Item = S>) -> Self {
        let roles = roles.into_iter().map(Into::into).collect();
        self.with(|pending| pending.patch.read_roles = Some(roles))
    }

    /// Keeps the field to people. Without it, agents and services read the field when they can
    /// read every column it reads.
    pub fn human_only(self) -> Self {
        self.with(|pending| pending.patch.human_only = true)
    }

    /// Sorts by these columns (a subset of the reads).
    pub fn sort_by(self, columns: impl IntoColumns<M>) -> Self {
        let columns = columns.column_names();
        self.with(|pending| pending.patch.sort_by = Some(columns))
    }

    /// Sorts by a path into a JSON column the field reads (`specs`, `color`).
    pub fn sort_by_path<J>(self, column: Column<M, J>, path: impl Into<String>) -> Self {
        let path = path.into();
        self.with(|pending| pending.patch.sort_path = Some((column.name(), path)))
    }

    /// Free-text search matches these columns (a subset of the reads, each with its own field's
    /// search mode).
    pub fn search_in(self, columns: impl IntoColumns<M>) -> Self {
        let columns = columns.column_names();
        self.with(|pending| pending.search_in = columns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_value_kind_reads_like_its_column() {
        let decimal: laravel::numeric::Decimal = "12.50".parse().expect("decimal");
        let at: laravel::time::Timestamp = "2026-12-03T10:00:00Z".parse().expect("timestamp");
        let day: laravel::time::civil::Date = "2026-12-03".parse().expect("date");
        let uuid: uuid::Uuid = "67e55044-10b1-426f-9247-bb680e5fe0c8".parse().expect("uuid");
        assert_eq!("x".to_owned().into_json(), json!("x"));
        assert_eq!(7_i32.into_json(), json!(7));
        assert_eq!(true.into_json(), json!(true));
        assert_eq!(decimal.into_json(), json!("12.50"));
        assert_eq!(
            at.into_json(),
            crate::model_store::db_value_to_json(&DbValue::Timestamp(Some(at)))
        );
        assert_eq!(day.into_json(), json!("2026-12-03"));
        assert_eq!(uuid.into_json(), json!("67e55044-10b1-426f-9247-bb680e5fe0c8"));
        assert_eq!(Option::<i64>::None.into_json(), Value::Null);
        assert_eq!(<Option<String>>::field_type(), FieldType::String);
        assert!(<Option<String>>::nullable() && !<String>::nullable());
        assert_eq!(<laravel::numeric::Decimal>::field_type(), FieldType::Decimal);
    }

    /// A label picked from literals, and the small integer widths, need no conversion.
    #[test]
    fn literals_and_small_integers_are_values() {
        let pick = |paid: bool| if paid { "Paid" } else { "Open" };
        assert_eq!(pick(true).into_json(), json!("Paid"));
        assert_eq!(<&'static str>::field_type(), FieldType::String);
        assert_eq!(Some("x").into_json(), json!("x"));
        assert_eq!(<Option<&'static str>>::field_type(), FieldType::String);
        assert_eq!(200_u8.into_json(), json!(200));
        assert_eq!((-3_i8).into_json(), json!(-3));
        assert_eq!(65_535_u16.into_json(), json!(65_535));
        assert_eq!(<u16>::field_type(), FieldType::Integer);
    }

    #[test]
    fn reads_decode_with_serde_from_the_state_row() {
        let row = json!({
            "price": "12.50",
            "at": "2026-12-03T10:00:00Z",
            "on": "2026-12-03",
            "ref": "67e55044-10b1-426f-9247-bb680e5fe0c8",
            "notes": null,
            "stock": 3,
        });
        let row = row.as_object().expect("row");
        assert_eq!(
            decode_one::<laravel::numeric::Decimal>(row, "price").map(|d| d.to_string()),
            Some("12.50".to_owned())
        );
        assert!(decode_one::<laravel::time::Timestamp>(row, "at").is_some());
        assert!(decode_one::<laravel::time::civil::Date>(row, "on").is_some());
        assert!(decode_one::<uuid::Uuid>(row, "ref").is_some());
        assert_eq!(decode_one::<Option<String>>(row, "notes"), Some(None));
        assert_eq!(decode_one::<i64>(row, "stock"), Some(3));
        assert_eq!(
            decode_one::<String>(row, "stock"),
            None,
            "a mismatched read doesn't decode"
        );
    }
}
