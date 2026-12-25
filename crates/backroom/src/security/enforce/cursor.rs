//! List cursors: a list page hands out an opaque `next_cursor`, and the next request sends it back
//! as `cursor` to read the page after it by keyset instead of by offset.
//!
//! A cursor is the last row's key and sort value (and the page it leads to), sealed with
//! AES-256-GCM under a key derived from `APP_KEY` for this purpose only. The list it belongs to
//! (panel, resource, actor, sort, filter, search, view, trash mode, page size) isn't in the token:
//! it is the associated data, so a cursor sent to any other list fails to open like a tampered
//! one. The plaintext is padded to one fixed block, so every cursor has the same length and says
//! nothing about the row. A cursor carries no permission: every page runs the whole list pipeline.

use base64::Engine as _;

use super::*;
use crate::resource::Keyset;

/// The longest `cursor` a surface reads before refusing it unread.
pub(crate) const MAX_CURSOR: usize = 1024;
/// Every token's length: base64url of `FORMAT ‖ salt ‖ ciphertext ‖ tag` (289 bytes).
const TOKEN: usize = 386;
/// The padded plaintext's size: a two-byte length, the payload JSON, zeros.
const BLOCK: usize = 256;
const SALT: usize = 16;
const TAG: usize = 16;
const FORMAT: u8 = 1;
const PURPOSE: &[u8] = b"backroom:cursor:v1";

/// The cursor key: `HMAC-SHA256(APP_KEY, purpose)`, or `None` without an application key.
fn key() -> Option<[u8; 32]> {
    // Outside the application's context there's no key to read (and `config()` would panic).
    laravel::context::Context::current()?;
    let app = laravel::config().app.key.clone().filter(|key| !key.is_empty())?;
    Some(crate::crypto::hmac_sha256(app.as_bytes(), PURPOSE))
}

/// Whether a panel can hand out cursors at all (an application key is set).
pub(crate) fn available() -> bool {
    key().is_some()
}

/// Whether a list with this store, sort, grouping and relation side takes and gives cursors: a
/// keyset-capable, peeking, paginating store, no grouping, no relation-derived or title sort, and
/// a sort (or the key, without one) on a stored scalar column, without tie-breakers (a bound holds
/// one column's value).
pub(crate) fn eligible(res: &dyn ErasedResource, listed: &ListScope) -> bool {
    store_ready(res)
        && listed.group.is_none()
        && listed.relations.terms.sort.is_none()
        && listed.validated.query.then_sort.is_empty()
        && sorts_by_column(res, listed.validated.query.sort.as_ref())
        && available()
}

/// The store's half of [`eligible`]: keysets, peeking and pagination (no key check), and bounds
/// that compare exactly: the store gives its own ([`bound_form`](crate::resource::ResourceStore::bound_form))
/// or says its listed values are ones
/// ([`keyset_by_listed_values`](crate::resource::ResourceStore::keyset_by_listed_values)).
pub(crate) fn store_ready(res: &dyn ErasedResource) -> bool {
    let store = res.store();
    store.supports_keyset()
        && store.supports_peek()
        && store.capabilities().paginate
        && (store.bound_form().is_some() || store.keyset_by_listed_values())
}

fn sorts_by_column(res: &dyn ErasedResource, sort: Option<&Sort>) -> bool {
    let name = sort.map_or(res.id_field(), |sort| sort.field.as_str());
    res.field(name).is_some_and(|field| {
        !field.computed
            && !field.is_relation_derived()
            && !matches!(
                field.kind,
                FieldType::Many(_) | FieldType::File(_) | FieldType::Inline(_) | FieldType::Password
            )
            && !field.kind.is_json()
            && field.sort_order.is_empty()
            && field.sort_columns() == [field.name.as_str()]
    })
}

/// What a list that takes cursors needs to open the one it got and seal the next one.
#[derive(Clone)]
pub(crate) struct Minting {
    key: [u8; 32],
    /// The associated data: the purpose, then the digest of the list's binding.
    aad: Vec<u8>,
    /// The sort column, or `None` when the list sorts by the key.
    column: Option<String>,
    /// The key field.
    key_field: String,
    /// Whether the store reads a bound on a `NULL` sort value.
    null_keyset: bool,
    /// Whether the store's pages carry the bounds to seal (`ResourceStore::bound_form`).
    stored: bool,
}

impl std::fmt::Debug for Minting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Minting")
            .field("column", &self.column)
            .field("key_field", &self.key_field)
            .finish_non_exhaustive()
    }
}

/// A list scope with its cursor handled: validated as the list validates it, its grouping gated,
/// then an incoming `cursor` opened into the store query's keyset bound, and the minting set up
/// when the list can hand out the next one. `list` and `list_labelled` both start here; no other
/// reader of a list query (counts, exports, actions) does, so they neither apply nor refuse one.
///
/// # Errors
///
/// As [`validate_list_query`] and the grouping gate, then `422` on `cursor`: with `page`, on a
/// list that can't take one, or a cursor that doesn't open for this list.
pub(crate) async fn listed(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    ctx: &AdminContext,
    request: ListRequest,
) -> BackroomResult<ListScope> {
    let cursor = request.cursor.clone();
    let page_sent = request.page.is_some() || request.page_sent;
    let group_by = request.group_by.clone();
    let mut listed = validate_list_query(rt, res, ctx, request).await?;
    // Gated after authorization: an actor who can't list learns nothing about the fields.
    listed.group = crate::list_shape::groups::gate(res, &listed.ctx.actor, group_by.as_deref())?;
    let minting = minting(res, &listed, listed.validated.view.as_deref());
    if let Some(token) = cursor {
        if page_sent {
            return Err(BackroomError::invalid_field("cursor", msg!("refusal.cursor_with_page")));
        }
        let Some(minting) = &minting else {
            return Err(BackroomError::invalid_field(
                "cursor",
                msg!("refusal.cursor_unavailable"),
            ));
        };
        let (after, page) = minting
            .open(&token)
            .ok_or_else(|| BackroomError::invalid_field("cursor", msg!("refusal.cursor_invalid")))?;
        listed.validated.query.after = Some(after);
        // A store reads a keyset bound from its start.
        listed.validated.query.page = 1;
        listed.cursor_page = Some(page);
    }
    listed.cursor = minting;
    Ok(listed)
}

/// Whether `key` can key a bound: a string or an integer.
fn is_key(key: &Value) -> bool {
    key.is_string() || key.is_i64() || key.is_u64()
}

/// The minting of an [`eligible`] list, bound to everything that decides which rows it lists and
/// in which order.
fn minting(res: &dyn ErasedResource, listed: &ListScope, view: Option<&str>) -> Option<Minting> {
    if !eligible(res, listed) {
        return None;
    }
    let key = key()?;
    let ctx = &listed.ctx;
    let query = &listed.validated.query;
    let actor = |actor: &crate::context::Actor| {
        serde_json::json!([serde_json::to_value(actor.kind).unwrap_or(Value::Null), actor.id])
    };
    let sort = query.sort.as_ref().map(|sort| {
        let field = res.field(&sort.field);
        let declared = match field.and_then(|field| field.nulls) {
            Some(crate::schema::Nulls::First) => "first",
            Some(crate::schema::Nulls::Last) => "last",
            None => "native",
        };
        let effective = field
            .and_then(|field| res.store().null_placement(field, sort.descending))
            .map(|first| if first { "first" } else { "last" });
        serde_json::json!([sort.spec(), sort.by_key, declared, effective])
    });
    let mut inputs = listed.validated.named_inputs.clone();
    inputs.sort_by(|a, b| a.0.cmp(&b.0));
    let search = query
        .search
        .as_ref()
        .map(|search| serde_json::json!([search.term, search.fields, listed.validated.related_search]));
    let trash = match ctx.trashed() {
        crate::context::Trashed::Without => "without",
        crate::context::Trashed::With => "with",
        crate::context::Trashed::Only => "only",
    };
    let binding = serde_json::json!({
        "panel": ctx.panel(),
        "resource": res.slug(),
        "actor": actor(&ctx.actor),
        "on_behalf_of": ctx.actor.on_behalf_of,
        "impersonator": ctx.impersonator().map(actor),
        "tenant": ctx.tenant_key(),
        "sort": sort,
        "filter": query.filter.as_ref().map(|filter| {
            crate::schema::canonical::canonical_hash(&serde_json::to_value(filter).unwrap_or(Value::Null))
        }),
        "inputs": inputs,
        "search": search,
        "view": view,
        "trash": trash,
        "per_page": query.per_page,
        // The form a stored bound is in: a cursor minted over one database's stored values never
        // reaches another's comparisons.
        "form": res.store().bound_form(),
    });
    let digest = {
        use sha2::{Digest, Sha256};
        Sha256::digest(crate::schema::canonical::canonical_json(&binding).as_bytes())
    };
    let mut aad = PURPOSE.to_vec();
    aad.push(0);
    aad.extend_from_slice(&digest);
    let column = query
        .sort
        .as_ref()
        .filter(|sort| sort.field != res.id_field())
        .map(|sort| sort.field.clone());
    Some(Minting {
        key,
        aad,
        column,
        key_field: res.id_field().to_owned(),
        null_keyset: res.store().supports_null_keyset(),
        stored: res.store().bound_form().is_some(),
    })
}

impl Minting {
    /// The cursor for page `page`, which starts after `row` (the last state row of the page before
    /// it, before projection) by its listed values, or `None` when the row can't be one: its key
    /// isn't a string or an integer, its sort value is missing, structured, or a `NULL` the store
    /// can't bound by, the payload doesn't fit the block, or the system has no randomness to give.
    pub(crate) fn seal(&self, row: &Value, page: u64) -> Option<String> {
        let value = match &self.column {
            Some(column) => Some(row.get(column)?),
            None => None,
        };
        self.seal_bound(row.get(&self.key_field)?, value, page)
    }

    /// The cursor for page `page` after `row`, as [`seal`](Self::seal), carrying `bound` instead of
    /// the listed values when the store gives bounds: the key and sort value the database compared
    /// when it read the row, in the same statement. `None` when it gave none for the row.
    pub(crate) fn seal_after(&self, row: &Value, bound: Option<&Keyset>, page: u64) -> Option<String> {
        if !self.stored {
            return self.seal(row, page);
        }
        // The listed row must be one a bound can follow too.
        if !is_key(row.get(&self.key_field)?) || self.column.as_ref().is_some_and(|column| row.get(column).is_none()) {
            return None;
        }
        let bound = bound.filter(|bound| bound.value.is_some() == self.column.is_some())?;
        self.seal_bound(&bound.key, bound.value.as_ref(), page)
    }

    /// The cursor for page `page` after the row keyed `key` whose sort value is `value`. A float
    /// travels as its bits (`f`), so reading it back never depends on how a JSON parser rounds a
    /// decimal.
    fn seal_bound(&self, key: &Value, value: Option<&Value>, page: u64) -> Option<String> {
        if !is_key(key) {
            return None;
        }
        let mut payload = serde_json::Map::new();
        payload.insert("p".to_owned(), Value::from(page));
        payload.insert("k".to_owned(), key.clone());
        if let Some(value) = value {
            if value.is_array() || value.is_object() || (value.is_null() && !self.null_keyset) {
                return None;
            }
            match value.as_number().filter(|number| !number.is_i64() && !number.is_u64()) {
                Some(float) => payload.insert("f".to_owned(), Value::from(float.as_f64()?.to_bits())),
                None => payload.insert("v".to_owned(), value.clone()),
            };
        }
        let json = serde_json::to_vec(&payload).ok()?;
        let len = u16::try_from(json.len())
            .ok()
            .filter(|len| usize::from(*len) <= BLOCK - 2)?;
        let mut block = [0_u8; BLOCK];
        block[..2].copy_from_slice(&len.to_be_bytes());
        block[2..2 + json.len()].copy_from_slice(&json);
        let mut salt = [0_u8; SALT];
        if let Err(error) = getrandom::fill(&mut salt) {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED
                .call_once(|| tracing::warn!(%error, "backroom: no randomness for list cursors; lists page by offset"));
            return None;
        }
        let tag = crate::crypto::seal_once(&self.token_key(&salt), &self.aad, &mut block);
        let mut token = Vec::with_capacity(1 + SALT + BLOCK + TAG);
        token.push(FORMAT);
        token.extend_from_slice(&salt);
        token.extend_from_slice(&block);
        token.extend_from_slice(&tag);
        Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(token))
    }

    /// The keyset bound and page number `token` holds, when it opens for this list and its payload
    /// has exactly the expected shape.
    fn open(&self, token: &str) -> Option<(Keyset, u64)> {
        if token.len() > MAX_CURSOR || token.len() != TOKEN {
            return None;
        }
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(token).ok()?;
        let (&format, rest) = bytes.split_first()?;
        if format != FORMAT || rest.len() != SALT + BLOCK + TAG {
            return None;
        }
        let (salt, rest) = rest.split_at(SALT);
        let (sealed, tag) = rest.split_at(BLOCK);
        let mut block: [u8; BLOCK] = sealed.try_into().ok()?;
        let tag: [u8; TAG] = tag.try_into().ok()?;
        let salt: [u8; SALT] = salt.try_into().ok()?;
        if !crate::crypto::open_once(&self.token_key(&salt), &self.aad, &mut block, &tag) {
            return None;
        }
        let len = usize::from(u16::from_be_bytes([block[0], block[1]]));
        if len > BLOCK - 2 || block[2 + len..].iter().any(|byte| *byte != 0) {
            return None;
        }
        let Value::Object(mut payload) = serde_json::from_slice::<Value>(&block[2..2 + len]).ok()? else {
            return None;
        };
        let page = payload.remove("p")?.as_u64().filter(|page| *page >= 2)?;
        let key = payload.remove("k").filter(is_key)?;
        // An absent `v` (a key sort) and `v: null` (a SQL `NULL`) are different bounds; `f` is a
        // float's bits in place of `v`.
        let value = match (payload.remove("v"), payload.remove("f")) {
            (Some(_), Some(_)) => return None,
            (value, None) => value,
            (None, Some(bits)) => Some(Value::Number(serde_json::Number::from_f64(f64::from_bits(
                bits.as_u64()?,
            ))?)),
        };
        if !payload.is_empty() || value.is_some() != self.column.is_some() {
            return None;
        }
        if let Some(value) = &value
            && (value.is_array() || value.is_object() || (value.is_null() && !self.null_keyset))
        {
            return None;
        }
        // A store that gives bounds minted it from one (its form is in the binding).
        Some((
            Keyset {
                value,
                key,
                stored: self.stored,
            },
            page,
        ))
    }

    /// The one-message key of the cursor salted with `salt`.
    fn token_key(&self, salt: &[u8; SALT]) -> [u8; 32] {
        crate::crypto::hmac_sha256(&self.key, salt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minting(column: Option<&str>, null_keyset: bool) -> Minting {
        Minting {
            key: [3; 32],
            aad: b"binding".to_vec(),
            column: column.map(str::to_owned),
            key_field: "id".to_owned(),
            null_keyset,
            stored: true,
        }
    }

    #[test]
    fn a_cursor_round_trips_at_one_fixed_length() {
        let by_rank = minting(Some("rank"), true);
        for (row, value) in [
            (serde_json::json!({"id": 7, "rank": 3}), Some(serde_json::json!(3))),
            (serde_json::json!({"id": "a-b", "rank": null}), Some(Value::Null)),
            (
                serde_json::json!({"id": 1, "rank": "x".repeat(200)}),
                Some(serde_json::json!("x".repeat(200))),
            ),
        ] {
            let token = by_rank.seal(&row, 4).expect("a cursor");
            assert_eq!(token.len(), TOKEN);
            let (after, page) = by_rank.open(&token).expect("it opens");
            assert_eq!(page, 4);
            assert_eq!(after.value, value);
            assert_eq!(&after.key, row.get("id").unwrap());
        }
        let by_key = minting(None, false);
        let token = by_key
            .seal(&serde_json::json!({"id": 9, "rank": null}), 2)
            .expect("a cursor");
        let (after, _) = by_key.open(&token).expect("it opens");
        assert_eq!(after.value, None);
    }

    #[test]
    fn rows_that_cant_be_a_bound_mint_nothing() {
        let by_rank = minting(Some("rank"), false);
        assert!(by_rank.seal(&serde_json::json!({"id": true, "rank": 1}), 2).is_none());
        assert!(by_rank.seal(&serde_json::json!({"id": null, "rank": 1}), 2).is_none());
        assert!(by_rank.seal(&serde_json::json!({"rank": 1}), 2).is_none());
        assert!(by_rank.seal(&serde_json::json!({"id": 1}), 2).is_none());
        assert!(by_rank.seal(&serde_json::json!({"id": 1, "rank": null}), 2).is_none());
        assert!(by_rank.seal(&serde_json::json!({"id": 1, "rank": [1]}), 2).is_none());
        assert!(
            by_rank
                .seal(&serde_json::json!({"id": 1, "rank": {"a": 1}}), 2)
                .is_none()
        );
        // The payload must fit the block.
        assert!(
            by_rank
                .seal(&serde_json::json!({"id": 1, "rank": "x".repeat(240)}), 2)
                .is_none()
        );
    }

    #[test]
    fn a_cursor_opens_only_for_its_own_list() {
        let by_rank = minting(Some("rank"), true);
        let token = by_rank.seal(&serde_json::json!({"id": 7, "rank": 3}), 2).unwrap();
        let mut other = minting(Some("rank"), true);
        other.aad = b"other".to_vec();
        assert!(other.open(&token).is_none());
        let mut rekeyed = minting(Some("rank"), true);
        rekeyed.key = [4; 32];
        assert!(rekeyed.open(&token).is_none());
        // A key sort's minting refuses a column sort's cursor, and the other way round.
        assert!(minting(None, true).open(&token).is_none());
        let by_key = minting(None, true).seal(&serde_json::json!({"id": 7}), 2).unwrap();
        assert!(by_rank.open(&by_key).is_none());
        // A `NULL` bound on a store that can't read one.
        let null = by_rank.seal(&serde_json::json!({"id": 7, "rank": null}), 2).unwrap();
        assert!(minting(Some("rank"), false).open(&null).is_none());
    }

    #[test]
    fn a_changed_or_malformed_token_is_refused() {
        let by_rank = minting(Some("rank"), true);
        let token = by_rank.seal(&serde_json::json!({"id": 7, "rank": 3}), 2).unwrap();
        let mut bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(&token).unwrap();
        for at in [0, 1, 20, 280, 288] {
            let mut changed = bytes.clone();
            changed[at] ^= 1;
            let changed = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(changed);
            assert!(by_rank.open(&changed).is_none(), "byte {at}");
        }
        bytes.push(0);
        let longer = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&bytes);
        assert!(by_rank.open(&longer).is_none());
        assert!(by_rank.open(&token[..TOKEN - 1]).is_none());
        assert!(by_rank.open(&"!".repeat(TOKEN)).is_none());
        assert!(by_rank.open(&"A".repeat(MAX_CURSOR + 1)).is_none());
        assert!(by_rank.open("").is_none());
    }

    /// Seals `payload` (raw JSON) as `minting` would, to test what an authentic but malformed
    /// payload opens to.
    fn sealed(minting: &Minting, json: &[u8], len: u16, tail: u8) -> String {
        let mut block = [0_u8; BLOCK];
        block[..2].copy_from_slice(&len.to_be_bytes());
        block[2..2 + json.len()].copy_from_slice(json);
        block[BLOCK - 1] = tail;
        let salt = [5_u8; SALT];
        let tag = crate::crypto::seal_once(&minting.token_key(&salt), &minting.aad, &mut block);
        let mut token = vec![FORMAT];
        token.extend_from_slice(&salt);
        token.extend_from_slice(&block);
        token.extend_from_slice(&tag);
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(token)
    }

    /// The payload `token` holds, as `minting` sealed it.
    fn payload(minting: &Minting, token: &str) -> Value {
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(token).unwrap();
        let salt: [u8; SALT] = bytes[1..1 + SALT].try_into().unwrap();
        let mut block: [u8; BLOCK] = bytes[1 + SALT..1 + SALT + BLOCK].try_into().unwrap();
        let tag: [u8; TAG] = bytes[1 + SALT + BLOCK..].try_into().unwrap();
        assert!(crate::crypto::open_once(
            &minting.token_key(&salt),
            &minting.aad,
            &mut block,
            &tag
        ));
        let len = usize::from(u16::from_be_bytes([block[0], block[1]]));
        serde_json::from_slice(&block[2..2 + len]).unwrap()
    }

    /// A float bound comes back bit for bit, and its payload holds no decimal for a JSON parser to
    /// round: every number in it is an integer, so the value never depends on serde_json's
    /// `float_roundtrip` feature (which only this crate's dev dependencies turn on, so a test that
    /// parsed the decimal would pass here and fail in an application).
    #[test]
    fn a_float_bound_travels_as_its_bits() {
        let by_rank = minting(Some("rank"), true);
        for float in [0.028_901_734_104_046_242_f64, 0.1, -1.5e-300, 1e300, 0.1_f32.into()] {
            let token = by_rank
                .seal(&serde_json::json!({"id": 7, "rank": float}), 2)
                .expect("a cursor");
            let sealed = payload(&by_rank, &token);
            let numbers = sealed
                .as_object()
                .unwrap()
                .values()
                .filter_map(Value::as_number)
                .collect::<Vec<_>>();
            assert!(
                numbers.iter().all(|number| number.is_u64() || number.is_i64()),
                "{sealed}"
            );
            let (after, _) = by_rank.open(&token).expect("opens");
            let back = after.value.as_ref().and_then(Value::as_f64).expect("a float");
            assert_eq!(back.to_bits(), float.to_bits(), "{float}");
        }
    }

    #[test]
    fn an_authentic_payload_of_the_wrong_shape_is_refused() {
        let by_rank = minting(Some("rank"), true);
        let opens = |json: &str| {
            let len = u16::try_from(json.len()).unwrap();
            by_rank.open(&sealed(&by_rank, json.as_bytes(), len, 0)).is_some()
        };
        assert!(opens(r#"{"p":2,"k":1,"v":3}"#));
        assert!(opens(r#"{"p":2,"k":"a","v":null}"#));
        assert!(opens(r#"{"p":2,"k":1,"v":true}"#));
        for bad in [
            r#"{"p":1,"k":1,"v":3}"#,
            r#"{"p":0,"k":1,"v":3}"#,
            r#"{"p":"2","k":1,"v":3}"#,
            r#"{"p":2.5,"k":1,"v":3}"#,
            r#"{"p":2,"k":true,"v":3}"#,
            r#"{"p":2,"k":null,"v":3}"#,
            r#"{"p":2,"k":[1],"v":3}"#,
            r#"{"p":2,"k":{"a":1},"v":3}"#,
            r#"{"p":2,"k":1}"#,
            r#"{"p":2,"k":1,"v":[3]}"#,
            r#"{"p":2,"k":1,"v":{"a":3}}"#,
            r#"{"p":2,"k":1,"v":3,"x":0}"#,
            r#"{"p":2,"k":1,"v":3,"f":3}"#,
            r#"{"p":2,"k":1,"f":"3"}"#,
            r#"{"p":2,"k":1,"f":-3}"#,
            r#"{"p":2,"k":1.5,"v":3}"#,
            r#"{"p":2,"k":1,"v":3,"s":true}"#,
            r#"[2,1,3]"#,
            r#"{"p":2,"k":1,"v":3"#,
        ] {
            assert!(!opens(bad), "{bad}");
        }
        // A float's bits open as that float; a store that gives bounds opens its own as such.
        let bits = 0.25_f64.to_bits();
        let float = format!(r#"{{"p":2,"k":1,"f":{bits}}}"#);
        let len = u16::try_from(float.len()).unwrap();
        let (after, _) = by_rank
            .open(&sealed(&by_rank, float.as_bytes(), len, 0))
            .expect("opens");
        assert_eq!(after.value, Some(serde_json::json!(0.25)));
        assert!(after.stored);
        let by_key = minting(None, true);
        assert!(
            by_key.open(&sealed(&by_key, float.as_bytes(), len, 0)).is_none(),
            "a value on a key sort"
        );
        let json = br#"{"p":2,"k":1,"v":3}"#;
        let len = u16::try_from(json.len()).unwrap();
        assert!(
            by_rank.open(&sealed(&by_rank, json, len, 1)).is_none(),
            "non-zero padding"
        );
        assert!(
            by_rank.open(&sealed(&by_rank, json, 255, 0)).is_none(),
            "a length past the block"
        );
        assert!(
            by_rank.open(&sealed(&by_rank, json, len - 1, 0)).is_none(),
            "a short length"
        );
    }
}
