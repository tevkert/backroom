//! The boot rules of an import declaration, collected all at once and each naming the option or
//! the column at fault.

pub(crate) use super::binding::binding_problems;
use super::config::{CHECK, COMMIT, ImportConfig, ImportStage};
use crate::files::config::LARGEST_MAX_SIZE;
use crate::resource::ErasedResource;
use crate::schema::{FieldType, Rule};

/// Rows per second an import is expected to reach at worst, for the timeout warning.
const SLOWEST_ROWS_PER_SECOND: u64 = 200;

/// Every problem of `config` on `res`, each prefixed `import: `.
pub(crate) fn problems(config: &ImportConfig, res: &dyn ErasedResource) -> Vec<String> {
    let mut problems = Vec::new();
    let mut fail = |message: String| problems.push(format!("import: {message}"));
    let store = res.store();
    let capabilities = store.capabilities();
    let modes = config.modes;
    if modes.list().is_empty() {
        fail("declare at least one mode".to_owned());
    }
    if config.formats.list().is_empty() {
        fail("declare at least one format".to_owned());
    }
    // The store.
    if res.atomic_store().is_none() {
        fail("imports write through the locked write pipeline, which needs an atomic store (a model store)".to_owned());
    }
    if store.db_connection() != Some(None) {
        fail(
            "imports commit their rows, the run and the audit rows in one transaction, so the store must use \
             the default database connection"
                .to_owned(),
        );
    }
    if modes.creates() && !capabilities.create {
        fail("create and upsert need a store that can create".to_owned());
    }
    if modes.matches() && !(capabilities.update && capabilities.filterable && store.supports_filter_expr()) {
        fail("update and upsert need a store that can update and filter".to_owned());
    }
    // The columns.
    for column in config.columns.iter().flatten() {
        match res.field(column) {
            None => fail(format!("`columns` names `{column}`, which isn't a field")),
            Some(field) => {
                let why = if field.computed {
                    Some("computed")
                } else if field.is_relation_derived() {
                    Some("derived from a relation")
                } else if matches!(field.kind, FieldType::Many(_)) {
                    Some("a many field (its writes are relation deltas)")
                } else if matches!(field.kind, FieldType::File(_)) {
                    Some("a file field")
                } else if field.read_only {
                    Some("read-only")
                } else {
                    None
                };
                if let Some(why) = why {
                    fail(format!(
                        "`columns` names `{column}`, which is {why} and can't be imported"
                    ));
                }
            }
        }
    }
    // The match column.
    let key = res.id_field();
    let match_on = config.match_field(key);
    if modes.matches() {
        match res.field(match_on) {
            None => fail(format!("`match_on` names `{match_on}`, which isn't a field")),
            Some(field) if field.name != key => {
                let unique = field.rules.iter().any(|rule| matches!(rule.rule, Rule::Unique { .. }));
                if !field.filterable || !unique {
                    fail(format!(
                        "`match_on` names `{match_on}`, which must be the key or a filterable field with a \
                         `unique` rule (not `unique_within`)"
                    ));
                }
            }
            Some(_) => {}
        }
        // `columns` lists what the import writes: a match column it can't write (a generated
        // key) only matches, so it isn't listed.
        if let Some(columns) = &config.columns
            && !columns.iter().any(|column| column == match_on)
            && res.field(match_on).is_some_and(super::mapping::importable)
        {
            fail(format!("`columns` must include the match column `{match_on}`"));
        }
    } else if config.match_on.is_some() {
        fail("`match_on` is for update and upsert; this import only creates".to_owned());
    }
    // Approvals.
    if let Some((above, roles)) = &config.approval_above {
        if roles.is_empty() {
            fail("`approval_above` needs at least one approver role".to_owned());
        }
        if *above < 1 || *above > config.max_rows {
            fail(format!(
                "`approval_above({above}, ..)` must be 1 to `max_rows` ({})",
                config.max_rows
            ));
        }
    }
    // Agents.
    if !config.human_only {
        let hidden = |field: &crate::schema::FieldDef| field.is_agent_hidden();
        if let Some(field) = res.field(match_on).filter(|field| modes.matches() && hidden(field)) {
            fail(format!(
                "agents may import, but the match column `{}` is hidden from them; add `.human_only()` to the import, or match on another column",
                field.name
            ));
        }
        for column in config.columns.iter().flatten() {
            if res.field(column).is_some_and(hidden) {
                fail(format!(
                    "agents may import, but the column `{column}` is hidden from them; add `.human_only()` to the import, or leave the column out"
                ));
            }
        }
    }
    if let Some(rows) = config.agents_max_rows {
        if rows == 0 {
            fail("`agents_max_rows` is 0; use at least 1, or `.human_only()` to keep agents out".to_owned());
        }
        if rows > config.max_rows {
            fail(format!(
                "`agents_max_rows` ({rows}) is more than `max_rows` ({})",
                config.max_rows
            ));
        }
    }
    // Names.
    for name in ["import", "import_check"] {
        if res.action(name).is_some() {
            fail(format!(
                "the action `{name}` shares its name with a kernel import action; rename it"
            ));
        }
    }
    // Bounds.
    if !(1..=ImportConfig::MAX_ROWS).contains(&config.max_rows) {
        fail(format!(
            "`max_rows` is {}; use 1 to {}",
            config.max_rows,
            ImportConfig::MAX_ROWS
        ));
    }
    if !(1..=LARGEST_MAX_SIZE).contains(&config.max_size) {
        fail(format!(
            "`max_size` is {} bytes; use 1 byte to {LARGEST_MAX_SIZE}",
            config.max_size
        ));
    }
    if !ImportConfig::CHUNKS.contains(&config.chunk) {
        fail(format!("`chunk` is {}; use 10 to 1000", config.chunk));
    }
    if config.max_errors < 1 {
        fail("`max_errors` must be at least 1".to_owned());
    }
    if config.max_denied < 1 {
        fail("`max_denied` must be at least 1".to_owned());
    }
    if !ImportConfig::CHECK_TTLS.contains(&config.check_ttl) {
        fail(format!(
            "`check_ttl` is {} s; use 5 minutes to 7 days",
            config.check_ttl.as_secs()
        ));
    }
    if !ImportConfig::AFTER_IMPORT_TIMEOUTS.contains(&config.after_import_timeout) {
        fail(format!(
            "`after_import_timeout` is {} s; use 1 s to 30 minutes",
            config.after_import_timeout.as_secs()
        ));
    }
    // A custom resource appends the two kernel actions itself.
    for (name, stage) in [(CHECK, ImportStage::Check), (COMMIT, ImportStage::Commit)] {
        if !res
            .action(name)
            .is_some_and(|action| action.import_stage() == Some(stage))
        {
            fail(format!(
                "the resource declares an import but lacks the kernel action `{name}`; append \
                 `backroom::import::actions(&config)` to its actions"
            ));
        }
    }
    problems
}

/// A warning: a file of `max_rows` at the slowest expected rate outlasts the run's
/// timeout.
pub(crate) fn slow_warning(config: &ImportConfig) -> Option<String> {
    let timeout = config.queue_spec().timeout_seconds;
    let slowest = config.max_rows / SLOWEST_ROWS_PER_SECOND;
    (slowest > timeout).then(|| {
        format!(
            "import: {} rows at {SLOWEST_ROWS_PER_SECOND} rows/s take about {slowest} s, more than the run's \
             {timeout} s timeout; raise the queue timeout or lower `max_rows`",
            config.max_rows
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_import_is_a_warning() {
        let mut config = ImportConfig::new();
        config.max_rows(1_000_000);
        let warning = slow_warning(&config).expect("a million rows outlast the default timeout");
        assert!(warning.contains("1000000 rows"), "{warning}");
        assert!(
            warning.contains("raise the queue timeout or lower `max_rows`"),
            "{warning}"
        );
        config.max_rows(1_000);
        assert_eq!(slow_warning(&config), None);
    }
}
