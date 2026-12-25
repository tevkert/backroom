//! The kernel guide's custom store: the health store's scope translator keeps the rows a clause allows
//! and refuses a clause it doesn't translate.

use app::admin::in_scope;
use backroom::{BackroomError, FilterExpr, FilterValue};
use serde_json::json;

fn status(value: &str) -> FilterExpr {
    FilterExpr::Eq {
        col: "status".into(),
        val: FilterValue::Str(value.into()),
    }
}

#[test]
fn the_health_store_keeps_the_rows_inside_its_scope() {
    let ok = json!({ "id": "database", "status": "ok" });
    assert!(in_scope(&status("ok"), &ok).unwrap());
    assert!(!in_scope(&status("critical"), &ok).unwrap());
    assert!(in_scope(&FilterExpr::Or(vec![status("critical"), status("ok")]), &ok).unwrap());
    assert!(!in_scope(&FilterExpr::And(vec![status("critical"), status("ok")]), &ok).unwrap());
}

#[test]
fn a_row_with_a_null_column_is_outside_a_not_equal_scope() {
    let not_critical = FilterExpr::Ne {
        col: "status".into(),
        val: FilterValue::Str("critical".into()),
    };
    let not_null = FilterExpr::Ne {
        col: "status".into(),
        val: FilterValue::Null,
    };
    let ok = json!({ "id": "database", "status": "ok" });
    let unknown = json!({ "id": "queue", "status": null });
    assert!(in_scope(&not_critical, &ok).unwrap());
    assert!(
        !in_scope(&not_critical, &unknown).unwrap(),
        "SQL's `<>` drops a null column, and so does the store"
    );
    assert!(in_scope(&not_null, &ok).unwrap());
    assert!(!in_scope(&not_null, &unknown).unwrap());
    // A value the store can't compare refuses on a null row too, before the null check.
    let not_float = FilterExpr::Ne {
        col: "status".into(),
        val: FilterValue::Float(1.0),
    };
    assert!(matches!(
        in_scope(&not_float, &unknown),
        Err(BackroomError::Unsupported(_))
    ));
}

#[test]
fn a_clause_the_store_does_not_translate_refuses() {
    let row = json!({ "id": "uptime", "status": "ok" });
    let range = FilterExpr::Gt {
        col: "id".into(),
        val: FilterValue::Int(1),
    };
    assert!(matches!(in_scope(&range, &row), Err(BackroomError::Unsupported(_))));
    // Under a negation too: a value it can't compare refuses rather than letting the row through.
    let negated = FilterExpr::Ne {
        col: "id".into(),
        val: FilterValue::Float(1.0),
    };
    assert!(matches!(in_scope(&negated, &row), Err(BackroomError::Unsupported(_))));
    let nested = FilterExpr::And(vec![status("ok"), range]);
    assert!(matches!(in_scope(&nested, &row), Err(BackroomError::Unsupported(_))));
}
