//! `BackroomPanel::roles_from(User::role)`: panel roles from a column of the session user.

use laravel::db::col;
use laravel::model::{Column, Model};
use serde::Serialize;
use serde_json::Value;

use crate::ResolvedHuman;
use crate::model_shim;

/// A column value that names panel roles.
pub trait IntoRoles {
    /// The roles (empty means no panel access).
    fn roles(&self) -> Vec<String>;
}

impl IntoRoles for String {
    fn roles(&self) -> Vec<String> {
        vec![self.clone()]
    }
}

impl IntoRoles for Option<String> {
    fn roles(&self) -> Vec<String> {
        self.iter().cloned().collect()
    }
}

impl IntoRoles for Vec<String> {
    fn roles(&self) -> Vec<String> {
        self.clone()
    }
}

impl IntoRoles for laravel::db::Json<Vec<String>> {
    fn roles(&self) -> Vec<String> {
        self.0.clone()
    }
}

/// Serialized enum roles: a unit variant's serialized string is the role.
pub(crate) fn serialized_roles<T: Serialize>(value: &T) -> Vec<String> {
    match serde_json::to_value(value).unwrap_or(Value::Null) {
        Value::String(role) => vec![role],
        Value::Array(roles) => roles
            .into_iter()
            .filter_map(|role| role.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

/// Loads the session user `user_id` of model `M` and maps it to roles with `roles`; `None` (no
/// panel access) for an unknown user or an empty role list.
pub(crate) async fn resolve<M: Model, T>(
    user_id: Value,
    column: Column<M, T>,
    roles: fn(&T) -> Vec<String>,
) -> laravel::Result<Option<ResolvedHuman>> {
    let key = match serde_json::from_value::<M::Key>(user_id.clone()) {
        Ok(key) => key,
        Err(_) => match user_id.as_str().map(crate::model_store::parse_key::<M::Key>) {
            Some(Ok(key)) => key,
            _ => return Ok(None),
        },
    };
    let Some(user) = model_shim::query::<M>()
        .filter(col(M::META.key.name()).eq(key))
        .first()
        .await?
    else {
        return Ok(None);
    };
    let roles: Vec<String> = roles(column.get(&user))
        .into_iter()
        .filter(|role| !role.trim().is_empty())
        .collect();
    Ok((!roles.is_empty()).then(|| ResolvedHuman::new(roles)))
}

/// [`resolve`] for many session users in one query, keyed by actor id (`user:<id>`);
/// unknown users and empty role lists are left out.
pub(crate) async fn resolve_many<M: Model, T>(
    user_ids: Vec<Value>,
    column: Column<M, T>,
    roles: fn(&T) -> Vec<String>,
) -> laravel::Result<std::collections::HashMap<String, ResolvedHuman>> {
    let mut wanted = std::collections::HashMap::new();
    let mut keys = Vec::new();
    for user_id in user_ids {
        let key = match serde_json::from_value::<M::Key>(user_id.clone()) {
            Ok(key) => key,
            Err(_) => match user_id.as_str().map(crate::model_store::parse_key::<M::Key>) {
                Some(Ok(key)) => key,
                _ => continue,
            },
        };
        wanted.insert(key.to_string(), crate::human_actor_id(&user_id));
        keys.push(key);
    }
    if keys.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let users = model_shim::query::<M>()
        .filter(col(M::META.key.name()).is_in(keys))
        .get()
        .await?;
    Ok(users
        .iter()
        .filter_map(|user| {
            let actor_id = wanted.get(&M::META.key.get(user).to_string())?;
            let roles: Vec<String> = roles(column.get(user))
                .into_iter()
                .filter(|role| !role.trim().is_empty())
                .collect();
            (!roles.is_empty()).then(|| (actor_id.clone(), ResolvedHuman::new(roles)))
        })
        .collect())
}

/// The session user `user_id`'s language from `column` (one indexed read); `None` for
/// an unknown user or an empty value.
pub(crate) async fn locale<M: Model>(
    user_id: Value,
    column: Column<M, Option<String>>,
) -> laravel::Result<Option<String>> {
    let key = match serde_json::from_value::<M::Key>(user_id.clone()) {
        Ok(key) => key,
        Err(_) => match user_id.as_str().map(crate::model_store::parse_key::<M::Key>) {
            Some(Ok(key)) => key,
            _ => return Ok(None),
        },
    };
    let user = model_shim::query::<M>()
        .filter(col(M::META.key.name()).eq(key))
        .first()
        .await?;
    Ok(user
        .and_then(|user| column.get(&user).clone())
        .filter(|locale| !locale.trim().is_empty()))
}

/// A column value that names a person.
pub trait IntoName {
    /// The display name (`None` or blank means "use the id").
    fn name(&self) -> Option<String>;
}

impl IntoName for String {
    fn name(&self) -> Option<String> {
        Some(self.clone())
    }
}

impl IntoName for Option<String> {
    fn name(&self) -> Option<String> {
        self.clone()
    }
}

/// Display names of the session users `user_ids` of model `M` from `column`, in one query, keyed
/// by their actor ID (`user:<id>`). Unparseable and unknown IDs are left out.
pub(crate) async fn names<M: Model, T: IntoName>(
    user_ids: Vec<Value>,
    column: Column<M, T>,
) -> laravel::Result<std::collections::HashMap<String, String>> {
    let mut wanted = std::collections::HashMap::new();
    let mut keys = Vec::new();
    for user_id in user_ids {
        let key = match serde_json::from_value::<M::Key>(user_id.clone()) {
            Ok(key) => key,
            Err(_) => match user_id.as_str().map(crate::model_store::parse_key::<M::Key>) {
                Some(Ok(key)) => key,
                _ => continue,
            },
        };
        wanted.insert(key.to_string(), crate::human_actor_id(&user_id));
        keys.push(key);
    }
    if keys.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    let users = model_shim::query::<M>()
        .filter(col(M::META.key.name()).is_in(keys))
        .get()
        .await?;
    Ok(users
        .iter()
        .filter_map(|user| {
            let actor_id = wanted.get(&M::META.key.get(user).to_string())?;
            Some((actor_id.clone(), column.get(user).name()?))
        })
        .collect())
}
