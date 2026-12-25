//! Relation, option, tab and condition boot refusals: each case lives in
//! its own module, which its panel discovers alone.

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

/// A resource over `m28b_tickets`' columns whose `fields` is the case's body.
macro_rules! case {
    ($module:ident, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use backroom::prelude::*;
            use laravel::model::model;

            #[model(table = "m28b_tickets")]
            #[derive(Admin)]
            pub struct Row {
                pub id: i64,
                pub title: String,
                pub priority: i64,
                pub warehouse: Option<String>,
                pub owner_id: Option<i64>,
            }

            #[backroom::resource]
            impl ModelResource for Row {
                fn fields($f: &mut Fields<Self>) $fields
            }
        }
    };
}

case!(r12_twice, |f| {
    f.field(Row::priority).choices([(0, "Low"), (0, "Again")]);
});
case!(r12_blank, |f| {
    f.field(Row::priority).choices([(0, " ")]);
});
case!(r12_empty, |f| {
    f.field(Row::priority).choices(Vec::<(i64, &'static str)>::new());
});
case!(r12_many, |f| {
    let labels: Vec<(i64, &'static str)> = (0..101).map(|value| (value, "A")).collect();
    f.field(Row::priority).choices(labels);
});
mod r12_key {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

    #[model(table = "m28b_jobs")]
    #[derive(Admin)]
    pub struct Owner {
        pub id: i64,
        pub title: String,
    }

    #[backroom::resource]
    impl ModelResource for Owner {}

    #[model(table = "m28b_tickets")]
    #[derive(Admin)]
    pub struct Row {
        pub id: i64,
        pub title: String,
        pub owner_id: Option<i64>,
        #[belongs_to]
        pub owner: BelongsTo<Option<Owner>>,
    }

    #[backroom::resource]
    impl ModelResource for Row {
        fn fields(f: &mut Fields<Self>) {
            f.field(Row::owner_id).choices([(1, "One")]);
        }
    }
}

async fn int_choices(_: &AdminContext) -> backroom::Result<Vec<(i64, &'static str)>> {
    Ok(vec![(1, "One")])
}

async fn text_choices(_: &AdminContext) -> backroom::Result<Vec<(String, &'static str)>> {
    Ok(vec![("a".to_owned(), "A")])
}

async fn board_choices(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
    Ok(vec![Choice::new("a", "A")])
}

case!(r9_choices, |f| {
    f.field(Row::priority)
        .choices([(0, "Low")])
        .options_with(super::int_choices);
});
mod r9_relation {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

    #[model(table = "m28b_jobs")]
    #[derive(Admin)]
    pub struct Owner {
        pub id: i64,
        pub title: String,
    }

    #[backroom::resource]
    impl ModelResource for Owner {}

    #[model(table = "m28b_tickets")]
    #[derive(Admin)]
    pub struct Row {
        pub id: i64,
        pub title: String,
        pub owner_id: Option<i64>,
        #[belongs_to]
        pub owner: BelongsTo<Option<Owner>>,
    }

    #[backroom::resource]
    impl ModelResource for Row {
        fn fields(f: &mut Fields<Self>) {
            f.field(Row::owner_id).options_with(super::int_choices);
        }
    }
}

/// An action over `m28b_jobs` whose `#[backroom::action(..)]` arguments are the case's.
macro_rules! action_case {
    ($module:ident, [$($args:tt)*]) => {
        mod $module {
            use backroom::prelude::*;
            use laravel::model::model;

            #[model(table = "m28b_jobs")]
            #[derive(Admin)]
            pub struct Row {
                pub id: i64,
                pub title: String,
            }

            #[derive(serde::Deserialize, schemars::JsonSchema)]
            #[serde(rename_all = "snake_case")]
            pub enum Mode {
                Summary,
                Full,
            }

            #[derive(serde::Deserialize, schemars::JsonSchema)]
            #[allow(dead_code)]
            pub struct Input {
                pub mode: Mode,
                pub note: String,
                pub detail: Option<String>,
                pub other: Option<String>,
                pub urgent: Option<bool>,
                #[serde(default)]
                pub tags: Vec<String>,
                pub one: Option<String>,
            }

            #[allow(dead_code)]
            async fn picks(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
                Ok(Vec::new())
            }

            #[backroom::action(read_only, roles("admin"), $($args)*)]
            async fn act(rows: Targets<Row>, input: Input) -> backroom::Result<ActionResponse> {
                let _ = (rows, input);
                Ok(ActionResponse::message("ok"))
            }

            #[backroom::resource]
            impl ModelResource for Row {
                fn actions() -> Actions<Self> {
                    actions![act]
                }
            }
        }
    };
}

action_case!(r32_required, [visible_when(note, When::input("mode").eq("full"))]);
action_case!(r32_string, [visible_when(detail, When::input("note").eq("x"))]);
action_case!(r32_value, [visible_when(detail, When::input("mode").eq("partial"))]);
action_case!(r32_bool, [visible_when(detail, When::input("urgent").eq("yes"))]);
action_case!(r32_self, [visible_when(detail, When::input("detail").is_null())]);
action_case!(r32_unknown, [visible_when(nope, When::input("mode").eq("full"))]);
action_case!(r32_reads_unknown, [visible_when(detail, When::input("nope").is_null())]);
action_case!(
    r32_chain,
    [
        visible_when(detail, When::input("mode").eq("full")),
        visible_when(other, When::input("detail").is_null())
    ]
);
action_case!(
    r32_empty_in,
    [visible_when(detail, When::input("mode").is_in(Vec::<&str>::new()))]
);
action_case!(
    r32_wide,
    [visible_when(
        detail,
        When::input("urgent").eq(true).or(When::input("urgent").eq(false).and(
            When::input("mode")
                .eq("full")
                .or(When::input("mode").eq("summary").and(When::input("urgent").is_null()))
        ))
    )]
);
action_case!(r35_plain, [default_all(tags)]);
action_case!(r35_single, [options(one = picks), default_all(one)]);

/// Suppliers, tags and products over the shared test tables, with the case's product filters and fields.
macro_rules! filter_case {
    ($module:ident, |$f:ident| $fields:block, [$($filter:expr),* $(,)?]) => {
        mod $module {
            #[allow(unused_imports)]
            use backroom::prelude::*;
            use laravel::model::{BelongsTo, model};

            #[model(table = "m28b_suppliers")]
            #[derive(Admin)]
            pub struct Supplier {
                pub id: i64,
                pub country: String,
            }

            #[backroom::resource]
            impl ModelResource for Supplier {}

            #[model(table = "m28b_tags")]
            #[derive(Admin)]
            pub struct Tag {
                pub id: i64,
                pub slug: String,
            }

            #[backroom::resource]
            impl ModelResource for Tag {}

            #[model(table = "m28b_products")]
            #[derive(Admin)]
            pub struct Product {
                pub id: i64,
                pub supplier_id: Option<i64>,
                #[belongs_to]
                pub supplier: BelongsTo<Option<Supplier>>,
            }

            #[backroom::resource]
            impl ModelResource for Product {
                fn fields($f: &mut Fields<Self>) $fields

                fn filters() -> Filters<Self> {
                    filters![$($filter),*]
                }
            }

            #[model(table = "m28b_orders")]
            #[derive(Admin)]
            pub struct Order {
                pub id: i64,
                pub product_id: Option<i64>,
                #[belongs_to]
                pub product: BelongsTo<Option<Product>>,
            }

            #[backroom::resource]
            impl ModelResource for Order {
                fn fields(f: &mut Fields<Self>) {
                    if stringify!($module) == "r8_two_hops" {
                        f.via("country", (Order::product_id, Product::supplier_id), Supplier::country)
                            .filterable(true);
                    }
                }
            }
        }
    };
}

filter_case!(
    r1_shape,
    |_f| {},
    [Filter::new("flip", |on: bool| {
        if on {
            Clause::related(Product::supplier_id, field(Supplier::country).eq("FR"))
        } else {
            Clause::not_related(Product::supplier_id, field(Supplier::country).eq("FR"))
        }
    })]
);
// A relation predicate for one value and a local comparison for the other, in either order.
filter_case!(
    r1_mixed,
    |_f| {},
    [Filter::new("mixed", |on: bool| {
        if on {
            Clause::related(Product::supplier_id, field(Supplier::country).eq("FR"))
        } else {
            field(Product::supplier_id).eq(1)
        }
    })]
);
filter_case!(
    r1_mixed_late,
    |_f| {},
    [Filter::new("mixed", |on: bool| {
        if on {
            field(Product::supplier_id).eq(1)
        } else {
            Clause::related(Product::supplier_id, field(Supplier::country).eq("FR"))
        }
    })]
);
filter_case!(
    r5_target,
    |_f| {},
    [Filter::related_eq("slug", Product::supplier_id, Tag::slug)]
);
filter_case!(r8_two_hops, |_f| {}, []);
filter_case!(
    r9_toggle,
    |_f| {},
    [Filter::toggle("listed", || field(Product::supplier_id).is_not_null()).options_with(super::text_choices)]
);
filter_case!(
    r9_select,
    |_f| {},
    [
        Filter::select("pick", [("none", "None", field(Product::supplier_id).is_null())])
            .options_with(super::text_choices)
    ]
);
filter_case!(
    r9_labels,
    |_f| {},
    [Filter::new("key", |key: i64| field(Product::supplier_id).eq(key))
        .labels([(1, "One")])
        .options_with(super::int_choices)]
);

/// Orders with refunds and notes (the shared test tables), plus a text-keyed parent, with the case's order
/// and slug options and note fields.
macro_rules! tab_case {
    ($module:ident, |$o:ident| $options:block, |$s:ident| $slug:block, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use backroom::prelude::*;
            use laravel::model::{BelongsTo, model};

            #[model(table = "m28b_orders")]
            #[derive(Admin)]
            pub struct Order {
                pub id: i64,
                pub r#ref: String,
            }

            #[backroom::resource]
            impl ModelResource for Order {
                fn options($o: &mut Options<Self>) $options
            }

            #[model(table = "m28b_notes")]
            #[derive(Admin)]
            pub struct Note {
                pub id: i64,
                pub subject_type: String,
                pub subject_id: String,
                pub body: String,
            }

            #[backroom::resource]
            impl ModelResource for Note {
                fn fields($f: &mut Fields<Self>) $fields
            }

            #[model(table = "m28b_refunds")]
            #[derive(Admin)]
            pub struct Refund {
                pub id: i64,
                pub order_id: Option<i64>,
                #[belongs_to]
                pub order: BelongsTo<Option<Order>>,
                pub status: String,
                pub seq: i64,
            }

            #[backroom::resource]
            impl ModelResource for Refund {}

            #[model(table = "m17_slugs")]
            #[derive(Admin)]
            pub struct Slug {
                pub id: String,
                pub name: String,
            }

            #[backroom::resource]
            impl ModelResource for Slug {
                fn options($s: &mut Options<Self>) $slug
            }
        }
    };
}

tab_case!(
    r14_twice,
    |o| {
        o.related_morph("notes", Note::subject_type, "order", Note::subject_id);
        o.related_morph("notes", Note::subject_type, "other", Note::subject_id);
    },
    |_s| {},
    |_f| {}
);
tab_case!(
    r14_named_twice,
    |o| {
        o.related(Refund::order_id);
        o.related(Refund::order_id).name("refunds");
    },
    |_s| {},
    |_f| {}
);
tab_case!(
    r14_text_key,
    |_o| {},
    |s| {
        s.related_morph("refunds", Refund::status, "slug", Refund::seq);
    },
    |_f| {}
);
tab_case!(
    r14_undeclared,
    |o| {
        o.related_morph("notes", Note::subject_type, "order", Note::subject_id);
    },
    |_s| {},
    |f| {
        f.remove(Note::subject_type);
    }
);
tab_case!(
    r14_redacted,
    |o| {
        o.related_morph("notes", Note::subject_type, "order", Note::subject_id);
    },
    |_s| {},
    |f| {
        f.field(Note::subject_type).redact();
    }
);
tab_case!(
    r14_sql,
    |o| {
        o.related(Refund::order_id)
            .filter(Clause::sql((Refund::status,), Refund::status.eq("open")));
    },
    |_s| {},
    |_f| {}
);
tab_case!(
    r14_model,
    |o| {
        o.related(Refund::order_id).filter(field(Note::body).eq("x"));
    },
    |_s| {},
    |_f| {}
);

/// A resource over `m28b_shipments`' columns whose `fields` is the case's body.
macro_rules! condition_case {
    ($module:ident, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use backroom::prelude::*;
            #[allow(unused_imports)]
            use backroom::prelude::field;
            use laravel::model::model;

            #[model(table = "m28b_shipments")]
            #[derive(Admin)]
            pub struct Row {
                pub id: i64,
                pub title: String,
                pub tenant_id: i64,
                pub status: String,
                pub signed: bool,
                pub shipping_note: Option<String>,
                pub tracking: Option<String>,
                pub signature: Option<String>,
            }

            #[backroom::resource]
            impl ModelResource for Row {
                fn fields($f: &mut Fields<Self>) $fields
            }
        }
    };
}

condition_case!(r22_both, |f| {
    f.field(Row::tracking)
        .required(true)
        .required_when(field(Row::signed).eq(true));
});
condition_case!(r22_server, |f| {
    f.field(Row::title).default_with(|_| "x".to_owned());
    f.field(Row::shipping_note)
        .readonly_when(field(Row::title).is_not_null());
});
condition_case!(r22_chain, |f| {
    f.field(Row::tracking).required_when(field(Row::signed).eq(true));
    f.field(Row::signature)
        .readonly_when(field(Row::tracking).is_not_null());
});
condition_case!(r22_self, |f| {
    f.field(Row::tracking).readonly_when(field(Row::tracking).is_not_null());
});
condition_case!(r22_text, |f| {
    f.field(Row::tracking).required_when(field(Row::status).eq("shipped"));
});
condition_case!(r22_coverage, |f| {
    f.field(Row::signed).read_roles(["admin"]);
    f.field(Row::tracking).required_when(field(Row::signed).eq(true));
});
condition_case!(r22_readonly_coverage, |f| {
    f.field(Row::shipping_note).read_roles(["admin"]);
    f.field(Row::shipping_note).readonly_when(field(Row::signed).eq(true));
});
condition_case!(r22_hidden_form, |f| {
    f.field(Row::tracking)
        .read_only()
        .required_when(field(Row::signed).eq(true));
});

/// Deliveries with a city and a supplier, whose `fields` is the case's body.
macro_rules! eligibility_case {
    ($module:ident, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use backroom::prelude::*;
            #[allow(unused_imports)]
            use backroom::prelude::field;
            use laravel::model::{BelongsTo, model};

            #[model(table = "m28b_cities")]
            #[derive(Admin)]
            pub struct City {
                pub id: i64,
                pub name: String,
                pub country_id: i64,
            }

            #[model(table = "m28b_suppliers")]
            #[derive(Admin)]
            pub struct Supplier {
                pub id: i64,
                pub name: String,
                pub active: bool,
            }

            #[model(table = "m28b_deliveries")]
            #[derive(Admin)]
            pub struct Delivery {
                pub id: i64,
                pub r#ref: String,
                pub country_id: Option<i64>,
                pub city_id: Option<i64>,
                #[belongs_to]
                pub city: BelongsTo<Option<City>>,
                pub supplier_id: Option<i64>,
                #[belongs_to]
                pub supplier: BelongsTo<Option<Supplier>>,
            }

            #[backroom::resource]
            impl ModelResource for City {}

            #[backroom::resource]
            impl ModelResource for Supplier {}

            #[backroom::resource]
            impl ModelResource for Delivery {
                fn fields($f: &mut Fields<Self>) $fields
            }
        }
    };
}

eligibility_case!(r24_model, |f| {
    f.field(Delivery::supplier_id)
        .relatable_scope(field(City::name).eq("x"));
});
eligibility_case!(r24_child_model, |f| {
    f.field(Delivery::supplier_id)
        .scoped_by(Delivery::country_id, City::country_id);
});
eligibility_case!(r24_not_relation, |f| {
    f.field(Delivery::country_id).relatable_scope(field(City::name).eq("x"));
});
eligibility_case!(r24_parent_key, |f| {
    f.field(Delivery::city_id).scoped_by(Delivery::id, City::country_id);
});
eligibility_case!(r30_inline, |f| {
    f.field(Delivery::r#ref).create_inline();
});

fn boot_app(module: &'static str) -> ApplicationBuilder {
    let panel = BackroomPanel::new("m28b-boot").admin_roles(["admin"]).discover(module);
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

async fn refused(case: &'static str) -> String {
    boot_app(case)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

async fn expect(cases: &[(&'static str, &str)]) {
    for (case, message) in cases {
        let error = refused(case).await;
        assert!(error.contains(message), "{case}: {error}");
    }
}

/// `options_with` beside `.choices` / `.labels` / `.options`, on a relation's key, a
/// toggle, a select or a dates filter (another column kind doesn't compile: `OptionColumn`).
#[laravel::test]
async fn providers_that_dont_fit_are_boot_errors() {
    expect(&[
        (
            concat!(module_path!(), "::r9_choices"),
            "`priority`: `.options_with` can't go with `.choices` or `.labels`",
        ),
        (
            concat!(module_path!(), "::r9_relation"),
            "`.options_with` goes on text and integer fields, and `owner_id` isn't one",
        ),
        (
            concat!(module_path!(), "::r9_toggle"),
            "filter `listed`: `.options_with` needs an input; a toggle takes none",
        ),
        (
            concat!(module_path!(), "::r9_select"),
            "filter `pick`: `.options_with` can't go with a select or `.labels`",
        ),
        (
            concat!(module_path!(), "::r9_labels"),
            "filter `key`: `.options_with` can't go with a select or `.labels`",
        ),
    ])
    .await;
    for (filter, message) in [
        (
            BoardFilter::select("both", "Both")
                .options([("a", "A")])
                .options_with(board_choices),
            "a select takes `.options` or `.options_with`, not both",
        ),
        (
            BoardFilter::dates("when", "When").options_with(board_choices),
            "filter `when`: a dates filter has no options",
        ),
    ] {
        let panel = BackroomPanel::new("m28b-boot")
            .admin_roles(["admin"])
            .discover(concat!(module_path!(), "::r9_board"))
            .dashboard(move |d| d.filter(filter.clone()).rest());
        let error = crate::common::with_wire_contract(Application::configure())
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
            .with_providers(|providers| {
                providers.add(panel);
            })
            .create()
            .boot()
            .await
            .expect_err("booting should fail")
            .to_string();
        assert!(error.contains(message), "{error}");
    }
}

/// Morph and filtered tabs that can't hold (a non-string discriminator doesn't
/// compile: `Column<C, String>`; nor does `.password()` on a string column, so no write-only
/// discriminator or text id column exists).
#[laravel::test]
async fn tabs_that_cant_hold_are_boot_errors() {
    expect(&[
        (
            concat!(module_path!(), "::r14_twice"),
            "two related tabs have the id `notes`",
        ),
        (
            concat!(module_path!(), "::r14_named_twice"),
            "two related tabs have the id `refunds`",
        ),
        (
            concat!(module_path!(), "::r14_text_key"),
            "`slugs`'s key is text and `seq` is an integer column",
        ),
        (
            concat!(module_path!(), "::r14_undeclared"),
            "`subject_type` isn't a field of `notes`",
        ),
        (
            concat!(module_path!(), "::r14_redacted"),
            "`subject_type` is write-only or redacted",
        ),
        (concat!(module_path!(), "::r14_sql"), "`.filter(..)` has an `Sql` part"),
        (
            concat!(module_path!(), "::r14_model"),
            "`.filter(..)` is a clause on `Note`; give one on `Refund`",
        ),
    ])
    .await;
}

/// (A non-integer column doesn't compile at all: `IntegerColumn`.)
#[laravel::test]
async fn choices_that_dont_fit_are_boot_errors() {
    expect(&[
        (
            concat!(module_path!(), "::r12_twice"),
            "`priority`: `.choices` names 0 twice",
        ),
        (
            concat!(module_path!(), "::r12_blank"),
            "`priority`: the label of 0 is empty",
        ),
        (
            concat!(module_path!(), "::r12_empty"),
            "`priority`: `.choices` lists no values",
        ),
        (
            concat!(module_path!(), "::r12_many"),
            "`priority`: `.choices` takes at most 100 values, not 101",
        ),
        (
            concat!(module_path!(), "::r12_key"),
            "`.choices` goes on integer fields, and `owner_id` isn't one",
        ),
    ])
    .await;
}

/// Input conditions and `default_all` that can't hold.
#[laravel::test]
async fn input_conditions_that_cant_hold_are_boot_errors() {
    expect(&[
        (
            concat!(module_path!(), "::r32_required"),
            "the input `note` is hidden at times, so it must be possible to leave it out",
        ),
        (
            concat!(module_path!(), "::r32_string"),
            "compares `note` by value; compare enum or bool inputs, or test `is_null`",
        ),
        (concat!(module_path!(), "::r32_value"), "compares `mode` with"),
        (concat!(module_path!(), "::r32_bool"), "compares `urgent` with"),
        (concat!(module_path!(), "::r32_self"), "reads `detail` itself"),
        (
            concat!(module_path!(), "::r32_unknown"),
            "names `nope`, which isn't an input",
        ),
        (
            concat!(module_path!(), "::r32_reads_unknown"),
            "reads `nope`, which isn't an input",
        ),
        (
            concat!(module_path!(), "::r32_chain"),
            "reads `detail`, which has a condition of its own; conditions don't chain",
        ),
        (
            concat!(module_path!(), "::r32_empty_in"),
            "compares `mode` with no values",
        ),
        (
            concat!(module_path!(), "::r32_wide"),
            "more than 16 comparisons or 3 levels",
        ),
        (concat!(module_path!(), "::r35_plain"), "takes no computed options"),
        (
            concat!(module_path!(), "::r35_single"),
            "holds one value; it goes on a `Vec<String>` input",
        ),
    ])
    .await;
}

/// Relation filters that can't hold.
#[laravel::test]
async fn relation_filters_that_cant_hold_are_boot_errors() {
    expect(&[
        (
            concat!(module_path!(), "::r1_shape"),
            "filter `flip`: `flip` builds a different clause for different values; with a relation predicate, \
             build the same shape for every value",
        ),
        (
            concat!(module_path!(), "::r1_mixed"),
            "filter `mixed`: `mixed` builds a different clause for different values",
        ),
        (
            concat!(module_path!(), "::r1_mixed_late"),
            "filter `mixed`: `mixed` builds a different clause for different values",
        ),
        (
            concat!(module_path!(), "::r5_target"),
            "`products.supplier_id` points at `suppliers`, but the inner clause of `supplier_id` is a column of `Tag`",
        ),
        (
            concat!(module_path!(), "::r8_two_hops"),
            "a two-hop via field can't be `.filterable(true)`; filter through both hops with `Filter::new`",
        ),
    ])
    .await;
}

/// `.required()` with `.required_when(..)`, a server-filled controller, and the
/// controller rules `when::check` applies to every condition (no chains across conditions, no
/// self-reference, comparable controllers, mutual read coverage, a field the edit form shows).
#[laravel::test]
async fn write_conditions_that_cant_hold_are_boot_errors() {
    expect(&[
        (
            concat!(module_path!(), "::r22_both"),
            "field `tracking`: `.required()` and `.required_when(..)` both decide when it is required; keep one",
        ),
        (
            concat!(module_path!(), "::r22_server"),
            "field `shipping_note`: `title` can't decide whether it is read-only: it is filled in by the server",
        ),
        (
            concat!(module_path!(), "::r22_chain"),
            "field `tracking`: `tracking` controls another field's condition, so it can't be conditional itself",
        ),
        (
            concat!(module_path!(), "::r22_self"),
            "field `tracking`: its condition reads `tracking` itself",
        ),
        (
            concat!(module_path!(), "::r22_text"),
            "field `tracking`: `eq` compares bools, enums and narrow integers, and `status` is none",
        ),
        (
            concat!(module_path!(), "::r22_coverage"),
            "field `tracking`: everyone who can read it must be able to read `signed`, which decides whether it is \
             required (every role can read `tracking`, but `signed` only admin)",
        ),
        (
            concat!(module_path!(), "::r22_readonly_coverage"),
            "field `shipping_note`: everyone who can write `signed` must be able to read `shipping_note` \
             (`readonly_when` decides from both; every role can write `signed`, but `shipping_note` only admin)",
        ),
        (
            concat!(module_path!(), "::r22_hidden_form"),
            "field `tracking`: `required_when` on a field the edit form never shows",
        ),
    ])
    .await;
}

/// A `relatable_scope` or `scoped_by` child column on another model than
/// the target, either on a field that isn't a relation, a `scoped_by` parent that is the key, and
/// `.create_inline()` off a relation (row 25 doesn't compile: `tests/ui/scoped_by_key_types.rs`).
#[laravel::test]
async fn relation_eligibility_that_cant_hold_is_a_boot_error() {
    expect(&[
        (
            concat!(module_path!(), "::r24_model"),
            "field `supplier_id`: `relatable_scope` is a clause on `City`, but `supplier_id` points at `suppliers`",
        ),
        (
            concat!(module_path!(), "::r24_child_model"),
            "field `supplier_id`: `scoped_by`'s child column is a clause on `City`, but `supplier_id` points at \
             `suppliers`",
        ),
        (
            concat!(module_path!(), "::r24_not_relation"),
            "field `country_id`: `.relatable_scope(..)` and `.scoped_by(..)` go on belongs-to and many fields",
        ),
        (
            concat!(module_path!(), "::r24_parent_key"),
            "field `city_id`: `scoped_by`'s parent column `id` is the key",
        ),
        (
            concat!(module_path!(), "::r30_inline"),
            "field `ref`: `.create_inline()` goes on belongs-to and many fields",
        ),
    ])
    .await;
}
