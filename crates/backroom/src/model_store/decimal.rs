//! SQLite stores fractional decimals as doubles. Sum scaled integers only when
//! every term round-trips and the running total stays in range.
use super::*;
use laravel::numeric::Decimal;
use std::collections::BTreeSet;
use std::sync::Mutex;

fn scale(name: &str) -> Option<u32> {
    let (kind, args) = name.trim().strip_suffix(')')?.split_once('(')?;
    if !matches!(kind.trim().to_ascii_lowercase().as_str(), "decimal" | "numeric") {
        return None;
    }
    let (precision, scale) = args.split_once(',').unwrap_or((args, "0"));
    precision.trim().parse::<u32>().ok()?;
    scale.trim().parse::<u32>().ok().filter(|s| *s <= 15)
}

pub(super) struct Proof {
    column: String,
    factor: i64,
}

impl Proof {
    fn term(&self) -> String {
        let c = &self.column;
        let k = self.factor;
        let i = i64::MAX / k;
        let r = 1_000_000_000_000_000 / k;
        let rounded = format!("CAST(ROUND({c} * {k}) AS INTEGER)");
        // BETWEEN avoids ABS(i64::MIN). A real must have a unique scaled
        // integer below 10^15 and divide back to the original stored double.
        format!(
            "CASE WHEN typeof({c}) = 'integer' AND {c} BETWEEN -{i} AND {i} THEN {c} * {k} \
            WHEN typeof({c}) = 'real' AND {c} > -{r} AND {c} < {r} AND {rounded} / {k}.0 = {c} THEN {rounded} END"
        )
    }

    pub(super) fn select(&self) -> db::Raw {
        let t = self.term();
        let c = &self.column;
        crate::model_store_grouped::raw_sql(&format!(
            "typeof(SUM({t})), CAST(SUM({t}) AS TEXT), \
             COALESCE(SUM(CASE WHEN {c} IS NOT NULL AND ({t}) IS NULL THEN 1 ELSE 0 END), 0)"
        ))
    }

    // Only decode digits after checking the type. The inner None is a proven NULL.
    pub(super) fn value(&self, kind: &str, digits: Option<String>, bad: i64) -> Option<Option<Value>> {
        match (bad, kind) {
            (0, "null") => Some(None),
            (0, "integer") => {
                let scaled = Decimal::from(digits?.parse::<i64>().ok()?);
                Some(Some(Value::String(
                    (scaled / Decimal::from(self.factor)).normalized().to_string(),
                )))
            }
            _ => None,
        }
    }
}

impl<M: Model> ModelStore<M> {
    pub(super) async fn exact_sum<T>(
        &self,
        column: &'static str,
        probe: impl AsyncFnOnce(Proof) -> Option<T>,
    ) -> Option<T> {
        let connection = match M::META.connection {
            Some(name) => db::connection(name),
            None => db::default_connection(),
        }
        .ok()?;
        if connection.driver() != db::Driver::Sqlite {
            return None;
        }
        let table = M::META.table;
        let scales = self
            .scales
            .get_or_try_init(|| async {
                let columns = connection.schema().columns(table).await?;
                Ok::<_, laravel::Error>(columns.into_iter().map(|c| (c.name, scale(&c.type_name))).collect())
            })
            .await
            .ok();
        // An intermediate integer overflow aborts the probe even if later
        // terms would cancel it. Retry the original query on any failure.
        if let Some(&Some(s)) = scales.and_then(|m| m.get(column))
            && let Some(value) = probe(Proof {
                column: crate::relations::sql::quote(db::Driver::Sqlite, column),
                factor: 10_i64.pow(s),
            })
            .await
        {
            return Some(value);
        }
        static WARNED: Mutex<BTreeSet<(&str, &str)>> = Mutex::new(BTreeSet::new());
        if WARNED.lock().unwrap_or_else(|e| e.into_inner()).insert((table, column)) {
            tracing::warn!(
                "backroom: a decimal sum on {table}.{column} isn't provably exact on SQLite, using SQLite's native SUM"
            );
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_scale() {
        for (name, expected) in [
            ("DECIMAL(18, 2)", Some(2)),
            ("numeric (18)", Some(0)),
            ("NuMeRiC(20,15)", Some(15)),
            ("decimal(20,16)", None),
            ("decimal(18,-1)", None),
            ("decimal(,2)", None),
            ("decimal(10,2,1)", None),
            ("numeric", None),
            ("REAL", None),
        ] {
            assert_eq!(scale(name), expected, "{name}");
        }
    }
}

#[tokio::test]
async fn guarded_term() {
    use laravel::config::database::{ConnectionConfig, Database};
    let connection = db::DatabaseManager::new(&Database::default(), ".")
        .connect(ConnectionConfig::new("sqlite::memory:"))
        .unwrap();
    let t = Proof {
        column: "c".into(),
        factor: 100,
    }
    .term();
    for x in [
        "-9223372036854775808",
        "92233720368547759",
        "0.125",
        "10000000000000.5",
        "0.29",
    ] {
        let row = connection
            .query(db::AssertSqlSafe(format!(
                "SELECT typeof({t}), {t} FROM (SELECT {x} AS c)"
            )))
            .select_one_as::<(String, Option<i64>)>()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row,
            if x == "0.29" {
                ("integer".into(), Some(29))
            } else {
                ("null".into(), None)
            },
            "{x}"
        );
    }
}
