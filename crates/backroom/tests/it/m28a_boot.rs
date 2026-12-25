//! Batch flag, presentation and sugar boot refusals: each case lives in its own
//! module, which its panel discovers alone.

use backroom::prelude::*;
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

mod removed {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m28a_notes")]
    #[derive(Admin)]
    pub struct Gone {
        pub id: i64,
        pub title: String,
        pub secret: Option<String>,
    }

    #[backroom::resource]
    impl ModelResource for Gone {
        fn fields(f: &mut Fields<Self>) {
            f.human_only((Gone::id, Gone::secret));
            f.remove(Gone::secret);
        }
    }
}

/// A resource over `m28a_items`' columns whose `fields` is the case's body.
macro_rules! case {
    ($module:ident, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use backroom::prelude::*;
            use laravel::model::model;

            #[model(table = "m28a_items")]
            #[derive(Admin)]
            pub struct Row {
                pub id: i64,
                pub name: String,
                pub stock: i64,
                pub code: String,
                pub site: Option<String>,
                pub seen_at: Option<laravel::time::Timestamp>,
            }

            #[backroom::resource]
            impl ModelResource for Row {
                fn fields($f: &mut Fields<Self>) $fields
            }
        }
    };
}

case!(r2_image, |f| {
    f.field(Row::stock).image_url();
});
case!(r3_bytes, |f| {
    f.field(Row::name).bytes();
});
case!(r3_relative, |f| {
    f.field(Row::stock).relative();
});
case!(r3_zero, |f| {
    f.field(Row::stock).progress(0.0);
});
case!(r3_nan, |f| {
    f.field(Row::stock).progress(f64::NAN);
});
case!(r4_empty, |f| {
    f.field(Row::name).badge(Vec::<(&str, Tone)>::new());
});
case!(r4_int, |f| {
    f.field(Row::stock).badge([(1, Tone::Info)]);
});
case!(r5_md_image, |f| {
    f.field(Row::name).image_url().markdown();
});
case!(r5_md_badge, |f| {
    f.field(Row::code).badge([("A", Tone::Info)]).markdown();
});
case!(r5_lang, |f| {
    f.field(Row::code).code_lang("json");
});
case!(r5_cobol, |f| {
    f.field(Row::code).code().code_lang("cobol");
});
case!(r5_label, |f| {
    f.field(Row::site).link_label("Visit");
});
case!(r5_trunc0, |f| {
    f.field(Row::name).truncate(0);
});
case!(r5_trunc_big, |f| {
    f.field(Row::name).truncate(1001);
});
case!(r6_cover, |f| {
    f.field(Row::site).read_roles(["admin"]);
    f.computed("loud", (Row::name,), |(name,): (String,)| name)
        .link(|_, row| Some(Link::external(row.get(Row::site)??)), Row::site);
});
case!(r10_kind, |f| {
    f.field(Row::seen_at).stamp_actor_on_create();
});
case!(r10_twice, |f| {
    f.field(Row::stock).set_on_create(|_| 1_i64).stamp_actor_on_save();
});

mod r10_owned {
    use backroom::prelude::*;
    use laravel::model::model;

    #[model(table = "m28a_items")]
    #[derive(Admin)]
    pub struct Row {
        pub id: i64,
        pub stock: i64,
    }

    #[backroom::resource]
    impl ModelResource for Row {
        fn options(o: &mut Options<Self>) {
            o.owned_by(Row::stock);
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Row::stock).stamp_actor_on_create();
        }
    }
}

case!(r8_both, |f| {
    f.panel("Shipping", |f| {
        f.field(Row::code);
    })
    .collapsed()
    .collapsible();
});

/// Posts with tags (many) and comments (has-many) over the shared test tables; `$post` and `$tag` are the
/// resources' bodies.
macro_rules! posts {
    ($module:ident, { $($post:tt)* }, { $($tag:tt)* }) => {
        #[allow(unused_imports)]
        mod $module {
            use backroom::prelude::*;
            use laravel::model::{BelongsTo, BelongsToMany, model};

            #[model(table = "m28a_posts")]
            #[derive(Admin)]
            pub struct Post {
                pub id: i64,
                pub title: String,
                pub score: i64,
                #[belongs_to_many(table = "m28a_post_tag")]
                pub tags: BelongsToMany<Tag>,
            }

            #[backroom::resource]
            impl ModelResource for Post {
                $($post)*
            }

            #[model(table = "m28a_tags")]
            #[derive(Admin)]
            pub struct Tag {
                pub id: i64,
                pub name: String,
                pub color: String,
                pub slug: String,
            }

            #[backroom::resource]
            impl ModelResource for Tag {
                $($tag)*
            }

            #[model(table = "m28a_comments")]
            #[derive(Admin)]
            pub struct Comment {
                pub id: i64,
                pub post_id: i64,
                pub body: String,
                #[belongs_to]
                pub post: BelongsTo<Post>,
            }

            #[backroom::resource]
            impl ModelResource for Comment {}
        }
    };
}

posts!(
    r13_field,
    {
        fn fields(f: &mut Fields<Self>) {
            f.many(Post::tags).columns(Tag::name);
        }
    },
    {}
);
posts!(
    r13_seven,
    {
        fn fields(f: &mut Fields<Self>) {
            f.many(Post::tags).as_tab().columns((
                Tag::id,
                Tag::name,
                Tag::color,
                Tag::slug,
                Tag::id,
                Tag::name,
                Tag::color,
            ));
        }
    },
    {}
);
posts!(
    r13_removed,
    {
        fn fields(f: &mut Fields<Self>) {
            f.many(Post::tags).as_tab().columns((Tag::name, Tag::slug));
        }
    },
    {
        fn fields(f: &mut Fields<Self>) {
            f.remove(Tag::slug);
        }
    }
);
posts!(
    r14_both,
    {
        fn options(o: &mut Options<Self>) {
            o.related(Comment::post_id);
        }

        fn fields(f: &mut Fields<Self>) {
            f.related(Comment::post_id).label("Again");
        }
    },
    {}
);
posts!(
    r15_none,
    {
        fn filters() -> Filters<Self> {
            filters![Filter::select("band", Vec::<(&str, &str, Clause<Self>)>::new())]
        }
    },
    {}
);
posts!(
    r15_many,
    {
        fn filters() -> Filters<Self> {
            filters![Filter::select(
                "band",
                (0..25).map(|n| (format!("k{n}"), "K", field(Post::score).eq(n))),
            )]
        }
    },
    {}
);
posts!(
    r15_twice,
    {
        fn filters() -> Filters<Self> {
            filters![Filter::select(
                "band",
                [
                    ("low", "Low", field(Post::score).lt(10)),
                    ("low", "Again", field(Post::score).lt(5))
                ],
            )]
        }
    },
    {}
);
posts!(
    r15_malformed,
    {
        fn filters() -> Filters<Self> {
            filters![Filter::select("band", [("Low Band", "Low", field(Post::score).lt(10))])]
        }
    },
    {}
);
posts!(
    r16_menu,
    {
        fn options(o: &mut Options<Self>) {
            o.group("Content");
        }
    },
    {}
);

fn boot_app(module: &'static str) -> ApplicationBuilder {
    let panel = BackroomPanel::new("m28a-boot").admin_roles(["admin"]).discover(module);
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

#[laravel::test]
async fn a_batch_flag_on_a_removed_field_is_a_boot_error() {
    let error = boot_app(concat!(module_path!(), "::removed"))
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string();
    assert!(
        error.contains("`f.human_only` names `secret`, which isn't a field"),
        "{error}"
    );
}

async fn refused(case: &'static str) -> String {
    boot_app(case)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

#[laravel::test]
async fn presentation_settings_that_dont_fit_are_boot_errors() {
    let cases = [
        (
            concat!(module_path!(), "::r2_image"),
            "field `stock`: image URLs go on text fields",
        ),
        (
            concat!(module_path!(), "::r3_bytes"),
            "field `name`: `.bytes()` goes on number fields",
        ),
        (
            concat!(module_path!(), "::r3_relative"),
            "field `stock`: `.relative()` goes on date and time fields",
        ),
        (
            concat!(module_path!(), "::r3_zero"),
            "field `stock`: `.progress(max)` needs a finite `max` above 0",
        ),
        (
            concat!(module_path!(), "::r3_nan"),
            "field `stock`: `.progress(max)` needs a finite `max` above 0",
        ),
        (
            concat!(module_path!(), "::r4_empty"),
            "field `name`: `.badge(..)` needs at least one tone",
        ),
        (
            concat!(module_path!(), "::r4_int"),
            "field `stock`: badges go on enum, text or boolean fields",
        ),
        (
            concat!(module_path!(), "::r5_md_image"),
            "field `name`: `.markdown()` and `.image_url()` are two displays, and a field has one; keep one",
        ),
        (
            concat!(module_path!(), "::r5_md_badge"),
            "field `code`: `.markdown()` and `.badge(..)` are two displays, and a field has one; keep one",
        ),
        (
            concat!(module_path!(), "::r5_lang"),
            "field `code`: `.code_lang(..)` needs `.code()`",
        ),
        (
            concat!(module_path!(), "::r5_cobol"),
            "field `code`: `.code_lang(\"cobol\")` isn't one of html, json",
        ),
        (
            concat!(module_path!(), "::r5_label"),
            "field `site`: `.link_label(..)` needs `.link(..)` or `.url()`",
        ),
        (
            concat!(module_path!(), "::r5_trunc0"),
            "field `name`: `.truncate(n)` takes 1 to 1000 characters",
        ),
        (
            concat!(module_path!(), "::r5_trunc_big"),
            "field `name`: `.truncate(n)` takes 1 to 1000 characters",
        ),
        (
            concat!(module_path!(), "::r6_cover"),
            "field `loud`: its link reads `site`, so everyone who can read `loud` must be able to read `site`",
        ),
        (
            concat!(module_path!(), "::r10_kind"),
            "field `seen_at`: `stamp_actor_on_create` goes on an integer, UUID or string key column",
        ),
        (
            concat!(module_path!(), "::r10_twice"),
            "field `stock` has two server values",
        ),
        (
            concat!(module_path!(), "::r10_owned"),
            "field `stock`: `o.owned_by(..)` sets it, and so does `stamp_actor_on_create`; keep one",
        ),
        (
            concat!(module_path!(), "::r8_both"),
            "the panel \"Shipping\" is both `.collapsed()` (starts closed) and `.collapsible()` (starts open)",
        ),
    ];
    for (case, expected) in cases {
        let error = refused(case).await;
        assert!(error.contains(expected), "{case}: expected `{expected}` in: {error}");
    }
}

#[laravel::test]
async fn configuration_sugar_that_doesnt_fit_is_a_boot_error() {
    let cases = [
        (
            concat!(module_path!(), "::r13_field"),
            "`.columns(..)` are a tab's columns; add `.as_tab()`",
        ),
        (
            concat!(module_path!(), "::r13_seven"),
            "`.columns(..)` takes at most 6, and it has 7",
        ),
        (
            concat!(module_path!(), "::r13_removed"),
            "`.columns(..)` names `slug`, which isn't a field of `tags`",
        ),
        (
            concat!(module_path!(), "::r14_both"),
            "the related list over `Comment::post_id` is declared in both `o.related(..)` and `f.related(..)`",
        ),
        (
            concat!(module_path!(), "::r15_none"),
            "`Filter::select` takes 1 to 24 options, and it has 0",
        ),
        (
            concat!(module_path!(), "::r15_many"),
            "`Filter::select` takes 1 to 24 options, and it has 25",
        ),
        (
            concat!(module_path!(), "::r15_twice"),
            "`Filter::select` has the option key `low` twice",
        ),
        (
            concat!(module_path!(), "::r15_malformed"),
            "`Filter::select` option key `Low Band` isn't 1 to 40 of",
        ),
    ];
    for (case, expected) in cases {
        let error = refused(case).await;
        assert!(error.contains(expected), "{case}: expected `{expected}` in: {error}");
    }
    let menu = |order: &'static [&'static str]| {
        let panel = BackroomPanel::new("m28a-boot")
            .admin_roles(["admin"])
            .discover(concat!(module_path!(), "::r16_menu"))
            .menu_order(order.iter().copied());
        crate::common::with_wire_contract(Application::configure())
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
            .with_providers(|providers| {
                providers.add(panel);
            })
            .create()
    };
    menu(&["Content"]).boot().await.expect("a known group boots");
    for (order, expected) in [
        (
            &["Nowhere"][..],
            "`menu_order` names \"Nowhere\", which isn't the group of a resource, page or nav link",
        ),
        (&["Content", "Content"][..], "`menu_order` names \"Content\" twice"),
    ] {
        let error = menu(order).boot().await.expect_err("refused").to_string();
        assert!(error.contains(expected), "expected `{expected}` in: {error}");
    }
}
