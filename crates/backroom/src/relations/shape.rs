//! The structural verifier. Two filter trees have the same shape when they differ only
//! in their operands: the same combinators with the same arity and order, the same leaf variants on
//! the same columns, and the same relation predicates by full identity.
//!
//! A per-actor relation aggregate filter (`AggregatePatch::filter_with`) is checked against its
//! declared reference shape with it on every request; compound and 2-hop filters reuse it.
//! It compares the whole tree and never [`FilterExpr::related_nodes`], which drops the
//! `And` / `Or` structure.

use crate::security::FilterExpr;

/// Whether `actual` has the shape of `reference`:
/// - the same combinator at every node (`And`, `Or`), with the same arity and order;
/// - the same leaf variant on the same column, and for `IsNull` the same `is_null`;
/// - the same relation predicate by full identity (its declaration together with the predicate's
///   model and path, since [`DeclId`](super::DeclId)'s equality compares names only), the same
///   `negate`, and the same shape inside;
/// - any operands: a comparison's value and an `In` list (of any length).
///
/// An opaque operand (`Sql`) never matches, even itself.
pub(crate) fn same_shape(reference: &FilterExpr, actual: &FilterExpr) -> bool {
    use FilterExpr as F;
    match (reference, actual) {
        (F::And(reference), F::And(actual)) | (F::Or(reference), F::Or(actual)) => {
            reference.len() == actual.len()
                && reference
                    .iter()
                    .zip(actual)
                    .all(|(reference, actual)| same_shape(reference, actual))
        }
        (F::Eq { col: a, .. }, F::Eq { col: b, .. })
        | (F::Ne { col: a, .. }, F::Ne { col: b, .. })
        | (F::In { col: a, .. }, F::In { col: b, .. })
        | (F::Gt { col: a, .. }, F::Gt { col: b, .. })
        | (F::Gte { col: a, .. }, F::Gte { col: b, .. })
        | (F::Lt { col: a, .. }, F::Lt { col: b, .. })
        | (F::Lte { col: a, .. }, F::Lte { col: b, .. })
        | (F::Contains { col: a, .. }, F::Contains { col: b, .. }) => a == b,
        (F::IsNull { col: a, is_null: x }, F::IsNull { col: b, is_null: y }) => a == b && x == y,
        (
            F::Related {
                decl: a,
                negate: x,
                inner: i,
            },
            F::Related {
                decl: b,
                negate: y,
                inner: j,
            },
        ) => {
            a == b
                && a.predicate() == b.predicate()
                && x == y
                && match (i.as_deref(), j.as_deref()) {
                    (None, None) => true,
                    (Some(i), Some(j)) => same_shape(i, j),
                    _ => false,
                }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;

    use super::same_shape;
    use crate::relations::{ColumnRef, DeclId, ModelRef, Predicate, PredicateKind};
    use crate::security::{FilterExpr, SqlCondition};

    fn model<T: 'static>(name: &'static str, table: &'static str) -> ModelRef {
        ModelRef {
            id: TypeId::of::<T>(),
            name,
            table,
            key: "id",
            connection: None,
            integer_key: true,
        }
    }

    fn orders() -> ModelRef {
        model::<u8>("Order", "orders")
    }

    /// `Clause::related(Order::customer_id, inner)` to `target`.
    fn related(target: ModelRef, negate: bool, inner: Option<FilterExpr>) -> FilterExpr {
        FilterExpr::Related {
            decl: DeclId::unbound(Predicate {
                source: orders(),
                kind: PredicateKind::BelongsTo {
                    fk: ColumnRef {
                        model: orders(),
                        column: "customer_id",
                    },
                    target,
                },
            }),
            negate,
            inner: inner.map(Box::new),
        }
    }

    fn customers() -> ModelRef {
        model::<u16>("Customer", "customers")
    }

    fn mine(owner: &str) -> FilterExpr {
        FilterExpr::eq("created_by", owner).and(FilterExpr::ne("status", "shipped"))
    }

    #[test]
    fn operands_are_wildcards() {
        assert!(same_shape(&mine(""), &mine("user:7")));
        assert!(same_shape(
            &FilterExpr::is_in("status", ["a"]),
            &FilterExpr::is_in("status", ["b", "c", "d"])
        ));
        assert!(same_shape(&FilterExpr::eq("qty", 1), &FilterExpr::eq("qty", "text")));
        let contains = |val: &str| FilterExpr::Contains {
            col: "title".into(),
            val: val.into(),
        };
        assert!(same_shape(&contains(""), &contains("x")));
        assert!(same_shape(
            &related(customers(), false, Some(FilterExpr::eq("region", ""))),
            &related(customers(), false, Some(FilterExpr::eq("region", "north")))
        ));
    }

    #[test]
    fn combinators_must_match_in_kind_arity_and_order() {
        let reference = mine("");
        // An extra `And` arm.
        let extra = mine("x").and(FilterExpr::eq("region", "north"));
        assert!(!same_shape(&reference, &extra));
        // `Or` for `And`.
        let or = FilterExpr::Or(vec![FilterExpr::eq("created_by", "x"), FilterExpr::ne("status", "s")]);
        assert!(!same_shape(&reference, &or));
        // The arms swapped.
        let swapped = FilterExpr::ne("status", "s").and(FilterExpr::eq("created_by", "x"));
        assert!(!same_shape(&reference, &swapped));
        // A missing arm, and a leaf for a group.
        assert!(!same_shape(
            &reference,
            &FilterExpr::And(vec![FilterExpr::eq("created_by", "x")])
        ));
        assert!(!same_shape(&reference, &FilterExpr::eq("created_by", "x")));
        // Nested groups compare recursively.
        let nested = |val: &str| {
            FilterExpr::Or(vec![
                FilterExpr::eq("created_by", val),
                FilterExpr::And(vec![FilterExpr::eq("a", val), FilterExpr::eq("b", val)]),
            ])
        };
        assert!(same_shape(&nested(""), &nested("x")));
        let flat = FilterExpr::Or(vec![FilterExpr::eq("created_by", "x"), FilterExpr::eq("a", "x")]);
        assert!(!same_shape(&nested(""), &flat));
    }

    #[test]
    fn leaves_must_match_in_variant_and_column() {
        // Another column.
        assert!(!same_shape(
            &mine(""),
            &FilterExpr::eq("updated_by", "x").and(FilterExpr::ne("status", "s"))
        ));
        // Another operator on the same column.
        assert!(!same_shape(
            &mine(""),
            &FilterExpr::ne("created_by", "x").and(FilterExpr::ne("status", "s"))
        ));
        assert!(!same_shape(&FilterExpr::eq("qty", 1), &FilterExpr::is_in("qty", [1])));
        let ordered = [
            FilterExpr::Gt {
                col: "qty".into(),
                val: 1.into(),
            },
            FilterExpr::Gte {
                col: "qty".into(),
                val: 1.into(),
            },
            FilterExpr::Lt {
                col: "qty".into(),
                val: 1.into(),
            },
            FilterExpr::Lte {
                col: "qty".into(),
                val: 1.into(),
            },
        ];
        for (i, a) in ordered.iter().enumerate() {
            for (j, b) in ordered.iter().enumerate() {
                assert_eq!(same_shape(a, b), i == j, "{a:?} / {b:?}");
            }
        }
    }

    #[test]
    fn is_null_is_part_of_the_shape() {
        let null = |is_null: bool| FilterExpr::IsNull {
            col: "shipped_at".into(),
            is_null,
        };
        assert!(same_shape(&null(true), &null(true)));
        assert!(same_shape(&null(false), &null(false)));
        assert!(!same_shape(&null(true), &null(false)));
        assert!(!same_shape(&null(false), &null(true)));
    }

    #[test]
    fn relation_predicates_match_by_full_identity() {
        let inner = || Some(FilterExpr::eq("region", "north"));
        let reference = related(customers(), false, inner());
        assert!(same_shape(&reference, &related(customers(), false, inner())));
        // `negate` flipped.
        assert!(!same_shape(&reference, &related(customers(), true, inner())));
        // The inner clause's shape, and its absence.
        assert!(!same_shape(
            &reference,
            &related(customers(), false, Some(FilterExpr::eq("name", "north")))
        ));
        assert!(!same_shape(&reference, &related(customers(), false, None)));
        assert!(!same_shape(&related(customers(), false, None), &reference));
        // Another relation with the same field name: the same belongs-to column to another model,
        // which `DeclId`'s equality alone can't tell apart.
        let other = related(model::<u32>("Supplier", "suppliers"), false, inner());
        let (FilterExpr::Related { decl: a, .. }, FilterExpr::Related { decl: b, .. }) = (&reference, &other) else {
            unreachable!()
        };
        assert_eq!(a, b, "the two ids compare equal by name");
        assert!(!same_shape(&reference, &other));
        // A relation predicate for a leaf, and the other way round.
        assert!(!same_shape(&reference, &FilterExpr::eq("customer_id", 1)));
        assert!(!same_shape(&FilterExpr::eq("customer_id", 1), &reference));
        // Bound to another resource.
        let bound = |slug: &str| FilterExpr::Related {
            decl: DeclId::new(slug, "customer_id"),
            negate: false,
            inner: None,
        };
        assert!(same_shape(&bound("orders"), &bound("orders")));
        assert!(!same_shape(&bound("orders"), &bound("archived-orders")));
    }

    #[test]
    fn opaque_operands_never_match() {
        let sql = FilterExpr::Sql(SqlCondition::new(
            vec!["specs".into()],
            laravel::db::Condition::from(laravel::db::raw!("1 = 1")),
            "specs",
        ));
        assert!(!same_shape(&sql, &sql));
        assert!(!same_shape(
            &sql.clone().and(FilterExpr::eq("a", 1)),
            &sql.and(FilterExpr::eq("a", 1))
        ));
    }
}
