//! Rows of stacks and untitled groups in the form layout: the DSL's boot errors (`boot`), and the
//! manifest, `inspect` and catalog text for resources that use them (`manifest`).

/// Each test switches one declaration on (a thread-local read by the resource file; each test runs
/// on its own current-thread runtime) and asserts boot's exact message. No database is needed.
mod boot {
    use std::cell::Cell;

    use backroom::prelude::*;
    use laravel::foundation::ApplicationBuilder;
    use laravel::model::{BelongsTo, model};
    use laravel::testing::prelude::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Valid,
        PanelInPanelOutsideRows,
        RowInRow,
        RowInPanel,
        RowInGroup,
        TabInStack,
        TabInGroup,
        AsideInStack,
        FieldInStack,
        ComputedInStack,
        RowEmpty,
        RowOneStack,
        RowFourStacks,
        WeightZero,
        WeightFour,
        StackEmpty,
        UntitledInRow,
        UntitledGroupInRow,
        GroupInPanel,
        GroupInGroup,
        PanelInGroup,
        PanelInPanelInRow,
        PanelRowThenOutside,
        PanelOutsideThenRow,
        PanelTwoStacks,
        GroupTwice,
        GroupThenPanel,
        PanelThenGroup,
        GroupBadKey,
        DisplayTwiceGroupPanel,
        DisplayTwicePanelGroup,
        DisplayTwiceGroups,
    }

    thread_local! {
        static CASE: Cell<Case> = const { Cell::new(Case::Valid) };
    }

    fn case() -> Case {
        CASE.get()
    }

    #[model(table = "b55_sheets")]
    #[derive(Admin)]
    pub struct Sheet {
        pub id: i64,
        pub title: String,
        pub body: String,
        pub price: i64,
        pub stock: i64,
        pub note: Option<String>,
        pub code: String,
    }

    #[model(table = "b55_lines")]
    #[derive(Admin)]
    pub struct Line {
        pub id: i64,
        pub sheet_id: i64,
        pub label: String,
        #[belongs_to]
        pub sheet: BelongsTo<Sheet>,
    }

    #[backroom::resource]
    impl ModelResource for Line {}

    /// Two stacks of one panel each, for the cases about something else.
    fn two_stacks(f: &mut Fields<Sheet>) {
        f.row(|row| {
            row.stack(1, |f| {
                f.panel("Pricing", |f| {
                    f.field(Sheet::price);
                });
            });
            row.stack(1, |f| {
                f.panel("Inventory", |f| {
                    f.field(Sheet::stock);
                });
            });
        });
    }

    #[backroom::resource]
    impl ModelResource for Sheet {
        #[allow(clippy::too_many_lines)]
        fn fields(f: &mut Fields<Self>) {
            match case() {
                Case::Valid => {
                    // A row in a tab, a top-level row and group joining the first tab, flag calls
                    // and a related list inside a stack.
                    f.tab("Main", |f| {
                        f.panel("Basics", |f| {
                            f.field(Sheet::title);
                        });
                        f.row(|row| {
                            row.stack(3, |f| {
                                f.panel("Pricing", |f| {
                                    f.field(Sheet::price);
                                });
                                f.group("restock", |f| {
                                    f.field(Sheet::stock).span(2);
                                })
                                .columns(3);
                                f.related(Line::sheet_id).label("Lines");
                            });
                            row.stack(2, |f| {
                                f.panel("Inventory", |f| {
                                    f.field(Sheet::body);
                                })
                                .columns(1)
                                .collapsible();
                                // Re-opening a panel where it was declared adds to it.
                                f.panel("Inventory", |f| {
                                    f.field(Sheet::note);
                                });
                            });
                        });
                    });
                    f.group("loose", |f| {
                        f.field(Sheet::code);
                    });
                }
                Case::PanelInPanelOutsideRows => {
                    f.panel("Outer", |f| {
                        f.field(Sheet::title);
                        f.panel("Inner", |f| {
                            f.field(Sheet::body);
                        });
                    });
                }
                Case::RowInRow => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            two_stacks(f);
                        });
                        row.stack(1, |f| {
                            f.panel("Other", |f| {
                                f.field(Sheet::title);
                            });
                        });
                    });
                }
                Case::RowInPanel => {
                    f.panel("Outer", |f| {
                        two_stacks(f);
                    });
                }
                Case::RowInGroup => {
                    f.group("outer", |f| {
                        two_stacks(f);
                    });
                }
                Case::TabInStack => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.tab("Inner", |f| {
                                f.panel("Pricing", |f| {
                                    f.field(Sheet::price);
                                });
                            });
                        });
                        row.stack(1, |f| {
                            f.panel("Inventory", |f| {
                                f.field(Sheet::stock);
                            });
                        });
                    });
                }
                Case::TabInGroup => {
                    f.group("outer", |f| {
                        f.tab("Inner", |f| {
                            f.field(Sheet::title);
                        });
                    });
                }
                Case::AsideInStack => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.panel("Status", |f| {
                                f.field(Sheet::note);
                            })
                            .aside();
                        });
                        row.stack(1, |f| {
                            f.panel("Inventory", |f| {
                                f.field(Sheet::stock);
                            });
                        });
                    });
                }
                Case::FieldInStack => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.field(Sheet::price);
                            f.panel("Pricing", |f| {
                                f.field(Sheet::title);
                            });
                        });
                        row.stack(1, |f| {
                            f.panel("Inventory", |f| {
                                f.field(Sheet::stock);
                            });
                        });
                    });
                }
                Case::ComputedInStack => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.computed("doubled", (Sheet::price,), |(price,): (i64,)| price * 2);
                            f.panel("Pricing", |f| {
                                f.field(Sheet::price);
                            });
                        });
                        row.stack(1, |f| {
                            f.panel("Inventory", |f| {
                                f.field(Sheet::stock);
                            });
                        });
                    });
                }
                Case::RowEmpty => {
                    f.row(|_| {});
                }
                Case::RowOneStack => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.panel("Pricing", |f| {
                                f.field(Sheet::price);
                            });
                        });
                    });
                }
                Case::RowFourStacks => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.panel("A", |f| {
                                f.field(Sheet::title);
                            });
                        });
                        row.stack(1, |f| {
                            f.panel("B", |f| {
                                f.field(Sheet::body);
                            });
                        });
                        row.stack(1, |f| {
                            f.panel("C", |f| {
                                f.field(Sheet::price);
                            });
                        });
                        row.stack(1, |f| {
                            f.panel("D", |f| {
                                f.field(Sheet::stock);
                            });
                        });
                    });
                }
                Case::WeightZero | Case::WeightFour => {
                    let weight = if case() == Case::WeightZero { 0 } else { 4 };
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.panel("Pricing", |f| {
                                f.field(Sheet::price);
                            });
                        });
                        row.stack(weight, |f| {
                            f.panel("Inventory", |f| {
                                f.field(Sheet::stock);
                            });
                        });
                    });
                }
                Case::UntitledInRow => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.panel("", |f| {
                                f.field(Sheet::price);
                            });
                        });
                        row.stack(1, |f| {
                            f.panel("Inventory", |f| {
                                f.field(Sheet::stock);
                            });
                        });
                    });
                }
                Case::UntitledGroupInRow => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.group("", |f| {
                                f.field(Sheet::price);
                            });
                        });
                        row.stack(1, |f| {
                            f.panel("Inventory", |f| {
                                f.field(Sheet::stock);
                            });
                        });
                    });
                }
                Case::StackEmpty => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.panel("Pricing", |f| {
                                f.field(Sheet::price);
                            });
                        });
                        row.stack(1, |_| {});
                    });
                }
                Case::GroupInPanel => {
                    f.panel("Outer", |f| {
                        f.group("inner", |f| {
                            f.field(Sheet::title);
                        });
                    });
                }
                Case::GroupInGroup => {
                    f.group("outer", |f| {
                        f.group("inner", |f| {
                            f.field(Sheet::title);
                        });
                    });
                }
                Case::PanelInGroup => {
                    f.group("outer", |f| {
                        f.panel("Inner", |f| {
                            f.field(Sheet::title);
                        });
                    });
                }
                Case::PanelInPanelInRow => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.panel("Outer", |f| {
                                f.panel("Inner", |f| {
                                    f.field(Sheet::price);
                                });
                            });
                        });
                        row.stack(1, |f| {
                            f.panel("Inventory", |f| {
                                f.field(Sheet::stock);
                            });
                        });
                    });
                }
                Case::PanelRowThenOutside => {
                    two_stacks(f);
                    f.panel("Pricing", |f| {
                        f.field(Sheet::title);
                    });
                }
                Case::PanelOutsideThenRow => {
                    f.panel("Pricing", |f| {
                        f.field(Sheet::title);
                    });
                    two_stacks(f);
                }
                Case::PanelTwoStacks => {
                    f.row(|row| {
                        row.stack(1, |f| {
                            f.panel("Pricing", |f| {
                                f.field(Sheet::price);
                            });
                        });
                        row.stack(1, |f| {
                            f.panel("Pricing", |f| {
                                f.field(Sheet::stock);
                            });
                        });
                    });
                }
                Case::GroupTwice => {
                    f.group("restock", |f| {
                        f.field(Sheet::stock);
                    });
                    f.group("restock", |f| {
                        f.field(Sheet::note);
                    });
                }
                Case::GroupThenPanel => {
                    f.group("restock", |f| {
                        f.field(Sheet::stock);
                    });
                    f.panel("restock", |f| {
                        f.field(Sheet::note);
                    });
                }
                Case::PanelThenGroup => {
                    f.panel("restock", |f| {
                        f.field(Sheet::note);
                    });
                    f.group("restock", |f| {
                        f.field(Sheet::stock);
                    });
                }
                Case::GroupBadKey => {
                    f.group("Re stock", |f| {
                        f.field(Sheet::stock);
                    });
                }
                Case::DisplayTwiceGroupPanel => {
                    f.group("restock", |f| {
                        f.field(Sheet::stock);
                    });
                    f.panel("Inventory", |f| {
                        f.field(Sheet::stock);
                    });
                }
                Case::DisplayTwicePanelGroup => {
                    f.panel("Inventory", |f| {
                        f.field(Sheet::stock);
                    });
                    f.group("restock", |f| {
                        f.field(Sheet::stock);
                    });
                }
                Case::DisplayTwiceGroups => {
                    f.group("restock", |f| {
                        f.field(Sheet::stock);
                    });
                    f.group("spare", |f| {
                        f.field(Sheet::stock);
                    });
                }
            }
        }
    }

    fn application() -> ApplicationBuilder {
        crate::common::with_wire_contract(Application::configure())
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
            .with_providers(|providers| {
                providers.add(
                    BackroomPanel::new("m55-boot")
                        .admin_roles(["admin"])
                        .discover(module_path!()),
                );
            })
    }

    async fn boot_error(case: Case) -> String {
        CASE.set(case);
        application()
            .create()
            .boot()
            .await
            .expect_err("booting should fail")
            .to_string()
    }

    async fn boots(case: Case) {
        CASE.set(case);
        application().create().boot().await.expect("boots");
    }

    fn assert_message(error: &str, expected: &str) {
        assert!(error.contains(expected), "expected `{expected}` in: {error}");
        assert!(!error.contains('\n'), "one cause, one problem: {error}");
    }

    /// A layout the DSL builds is never one the structural checks refuse: rows in a tab and at the
    /// top level, a group with its own columns and spans, flag calls and a related list in a stack,
    /// a panel re-opened in its own stack.
    #[laravel::test]
    async fn rows_and_groups_boot() {
        boots(Case::Valid).await;
    }

    /// A panel in a panel is refused outside rows too, with the same message as in a row (it used
    /// to boot as two sibling panels).
    #[laravel::test]
    async fn a_panel_in_a_panel_outside_rows_is_refused() {
        assert_message(
            &boot_error(Case::PanelInPanelOutsideRows).await,
            "`f.panel(\"Inner\")` is inside `f.panel(\"Outer\")`; groups and panels don't nest, so move it out",
        );
    }

    #[laravel::test]
    async fn rows_hold_panels_and_nest_nowhere() {
        assert_message(
            &boot_error(Case::RowInRow).await,
            "`f.row` is inside another row's stack; rows don't nest, so move it out",
        );
        assert_message(
            &boot_error(Case::RowInPanel).await,
            "`f.row` is inside `f.panel(\"Outer\")`; a row holds panels, so move it out",
        );
        assert_message(
            &boot_error(Case::RowInGroup).await,
            "`f.row` is inside `f.group(\"outer\")`; a row holds panels, so move it out",
        );
    }

    #[laravel::test]
    async fn tabs_hold_rows_and_groups() {
        assert_message(
            &boot_error(Case::TabInStack).await,
            "`f.tab(\"Inner\")` is inside a row; a tab holds rows, so move the tab out",
        );
        assert_message(
            &boot_error(Case::TabInGroup).await,
            "`f.tab(\"Inner\")` is inside `f.group(\"outer\")`; a tab holds groups, so move the tab out",
        );
    }

    #[laravel::test]
    async fn an_aside_in_a_stack_is_refused() {
        assert_message(
            &boot_error(Case::AsideInStack).await,
            "the panel \"Status\" is `.aside()` inside a row; an aside shows on every tab beside the main column, \
             so declare it at the top level",
        );
    }

    #[laravel::test]
    async fn a_field_directly_in_a_stack_is_refused() {
        assert_message(
            &boot_error(Case::FieldInStack).await,
            "field `price` is in a row's stack outside any panel or group; put it in `f.panel(..)` or `f.group(..)`",
        );
        assert_message(
            &boot_error(Case::ComputedInStack).await,
            "field `doubled` is in a row's stack outside any panel or group; put it in `f.panel(..)` or \
             `f.group(..)`",
        );
    }

    #[laravel::test]
    async fn a_row_has_two_or_three_stacks_of_weight_one_to_three() {
        assert_message(
            &boot_error(Case::RowEmpty).await,
            "a row has 2 or 3 stacks, and this one has 0; add stacks, or use the panels without `f.row`",
        );
        assert_message(
            &boot_error(Case::RowOneStack).await,
            "a row has 2 or 3 stacks, and this one has 1; add stacks, or use the panels without `f.row`",
        );
        assert_message(
            &boot_error(Case::RowFourStacks).await,
            "a row has 2 or 3 stacks, and this one has 4; move a stack's panels into another stack",
        );
        assert_message(
            &boot_error(Case::WeightZero).await,
            "a row's stack has weight 0; a weight is 1 to 3",
        );
        assert_message(
            &boot_error(Case::WeightFour).await,
            "a row's stack has weight 4; a weight is 1 to 3",
        );
        assert_message(
            &boot_error(Case::StackEmpty).await,
            "a row's stack 1 (counted from 0) holds no panel or group; put one in it or drop the stack",
        );
    }

    #[laravel::test]
    async fn a_panel_or_group_in_a_row_has_a_name() {
        assert_message(
            &boot_error(Case::UntitledInRow).await,
            "a panel in a row has an empty name, so its fields would be drawn outside the row; name the panel, or \
             use a group (`f.group(\"key\", ..)`, `FormPanel::group(\"key\")`) for untitled fields",
        );
        assert_message(
            &boot_error(Case::UntitledGroupInRow).await,
            "the group key \"\" isn't a key: use lower-case letters, digits, `-` and `_`, starting with a letter \
             (at most 40)",
        );
    }

    #[laravel::test]
    async fn groups_and_panels_dont_nest() {
        assert_message(
            &boot_error(Case::GroupInPanel).await,
            "`f.group(\"inner\")` is inside `f.panel(\"Outer\")`; groups and panels don't nest, so move it out",
        );
        assert_message(
            &boot_error(Case::GroupInGroup).await,
            "`f.group(\"inner\")` is inside `f.group(\"outer\")`; groups and panels don't nest, so move it out",
        );
        assert_message(
            &boot_error(Case::PanelInGroup).await,
            "`f.panel(\"Inner\")` is inside `f.group(\"outer\")`; groups and panels don't nest, so move it out",
        );
        assert_message(
            &boot_error(Case::PanelInPanelInRow).await,
            "`f.panel(\"Inner\")` is inside `f.panel(\"Outer\")`; groups and panels don't nest, so move it out",
        );
    }

    /// Re-opening a panel adds to it only where it was first declared: never across a row's
    /// boundary, in either order, nor in another stack of the same row.
    #[laravel::test]
    async fn a_panel_is_declared_in_one_place_around_rows() {
        for case in [
            Case::PanelRowThenOutside,
            Case::PanelOutsideThenRow,
            Case::PanelTwoStacks,
        ] {
            assert_message(
                &boot_error(case).await,
                "the panel \"Pricing\" is declared in a row and again outside its stack; declare it once",
            );
        }
    }

    #[laravel::test]
    async fn group_keys_are_unique_keys() {
        assert_message(
            &boot_error(Case::GroupTwice).await,
            "the group \"restock\" is declared twice; declare it once",
        );
        for case in [Case::GroupThenPanel, Case::PanelThenGroup] {
            assert_message(
                &boot_error(case).await,
                "the group \"restock\" has the same name as the panel \"restock\"; rename one",
            );
        }
        assert_message(
            &boot_error(Case::GroupBadKey).await,
            "the group key \"Re stock\" isn't a key: use lower-case letters, digits, `-` and `_`, starting with a \
             letter (at most 40)",
        );
    }

    #[laravel::test]
    async fn a_field_in_a_group_and_a_panel_is_placed_twice() {
        assert_message(
            &boot_error(Case::DisplayTwiceGroupPanel).await,
            "field `stock` is declared in the group \"restock\" and again in the panel \"Inventory\" \
             (`display_twice`)",
        );
        assert_message(
            &boot_error(Case::DisplayTwicePanelGroup).await,
            "field `stock` is declared in the panel \"Inventory\" and again in the group \"restock\" \
             (`display_twice`)",
        );
        assert_message(
            &boot_error(Case::DisplayTwiceGroups).await,
            "field `stock` is declared in the group \"restock\" and again in the group \"spare\" (`display_twice`)",
        );
    }
}

/// Resources over `l_items` (the form-layout tests' table) that use rows and groups: the manifest per actor,
/// `inspect`, a page's record section and the catalog's texts.
mod manifest {
    use crate::common;

    use backroom::inspect::{inspect, parse_actor, render};
    use backroom::prelude::*;
    use backroom::{FormLayout, FormPanel, FormTab, ModelStore};
    use laravel::model::model;
    use laravel::testing::prelude::*;
    use serde_json::{Value, json};

    const API: &str = "/api/admin/v2";

    /// Basics, then Pricing with the `restock` group (3 shares) beside Inventory (2 shares) in the
    /// Catalog tab. Inventory holds only an admins-only field, so a clerk's row has one stack. No
    /// aside and no 3–4 column panel: only the row makes the form wide.
    #[model(table = "l_items")]
    #[derive(Admin)]
    pub struct Stocked {
        pub id: i64,
        pub name: String,
        pub sku: String,
        pub description: Option<String>,
        pub note: Option<String>,
        pub secret: Option<String>,
        pub active: bool,
        pub cost_cents: Option<i32>,
    }

    #[backroom::resource]
    impl ModelResource for Stocked {
        fn options(o: &mut Options<Self>) {
            o.slug("stocked");
        }

        fn fields(f: &mut Fields<Self>) {
            f.tab("Catalog", |f| {
                f.panel("Basics", |f| {
                    f.field(Stocked::name);
                });
                f.row(|row| {
                    row.stack(3, |f| {
                        f.panel("Pricing", |f| {
                            f.field(Stocked::cost_cents);
                        });
                        f.group("restock", |f| {
                            f.field(Stocked::note).human_only();
                            f.field(Stocked::active).human_only();
                        });
                    });
                    row.stack(2, |f| {
                        f.panel("Inventory", |f| {
                            f.field(Stocked::secret).read_roles(["admin"]).human_only();
                        })
                        .columns(1);
                    });
                });
            });
            f.tab("More", |f| {
                f.field(Stocked::sku).human_only();
                f.field(Stocked::description).human_only();
            });
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["clerk"], Ops::READ)
        }
    }

    /// A hand-built layout on a custom resource: an author's row key (`prices`) and a group, and a
    /// field naming a panel the layout doesn't declare (drawn last, titled by its name). `shape`
    /// says where the row sits.
    struct Racks {
        store: ModelStore<Rack>,
        shape: Shape,
    }

    #[derive(Clone, Copy)]
    enum Shape {
        /// On the tab `main`, each panel naming it.
        OnItsTab,
        /// A resource without tabs.
        NoTabs,
        /// A tabbed resource whose row panels name no tab: they sit on the first.
        TabFromFirst,
    }

    /// `l_items` again, for the custom resource alone (a page's record names one resource per model).
    #[model(table = "l_items")]
    pub struct Rack {
        pub id: i64,
        pub name: String,
        pub sku: String,
        pub note: Option<String>,
        pub cost_cents: Option<i32>,
    }

    fn rack_fields() -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            FieldDef::new("name", FieldType::String).panel("Basics"),
            FieldDef::new("cost_cents", FieldType::Integer).panel("restock"),
            FieldDef::new("sku", FieldType::String).panel("Stock"),
            FieldDef::new("note", FieldType::String).panel("Loose"),
        ]
    }

    impl Resource for Racks {
        type Store = ModelStore<Rack>;

        fn slug(&self) -> &'static str {
            match self.shape {
                Shape::OnItsTab => "racks",
                Shape::NoTabs => "racks-flat",
                Shape::TabFromFirst => "racks-first",
            }
        }
        fn label(&self) -> &'static str {
            "Rack"
        }
        fn plural_label(&self) -> &'static str {
            "Racks"
        }
        fn fields(&self) -> Vec<FieldDef> {
            rack_fields()
        }
        fn store(&self) -> &Self::Store {
            &self.store
        }
        fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
            Box::pin(async { Ok(Access::Allow) })
        }
        fn layout(&self) -> FormLayout {
            let tabs = match self.shape {
                Shape::NoTabs => Vec::new(),
                Shape::OnItsTab | Shape::TabFromFirst => vec![FormTab::new("main", "Main")],
            };
            let place = |panel: FormPanel| match self.shape {
                Shape::OnItsTab => panel.tab("main"),
                Shape::NoTabs | Shape::TabFromFirst => panel,
            };
            FormLayout::new(
                tabs,
                vec![
                    place(FormPanel::new("Basics").row("prices", 0, 1)),
                    place(FormPanel::group("restock").row("prices", 0, 1)),
                    place(FormPanel::new("Stock").columns(1).row("prices", 1, 1)),
                ],
            )
        }
    }

    fn app() -> Application {
        common::configure_with(
            BackroomPanel::new("m55-layout")
                .admin_roles(["admin"])
                .discover(module_path!())
                .resource(Racks {
                    store: ModelStore::<Rack>::read_only(rack_fields()),
                    shape: Shape::OnItsTab,
                })
                .resource(Racks {
                    store: ModelStore::<Rack>::read_only(rack_fields()),
                    shape: Shape::NoTabs,
                })
                .resource(Racks {
                    store: ModelStore::<Rack>::read_only(rack_fields()),
                    shape: Shape::TabFromFirst,
                })
                .page(Page::new("stock-desk", "Stock desk").record::<Stocked>(1)),
        )
        .create()
    }

    async fn schema(app: &Application, token: &str) -> Value {
        let response = app.get(format!("{API}/schema")).token(token).await;
        response.assert_ok();
        response.json()
    }

    fn resource(schema: &Value, slug: &str) -> Value {
        schema["resources"]
            .as_array()
            .and_then(|resources| resources.iter().find(|resource| resource["slug"] == slug))
            .cloned()
            .unwrap_or_else(|| panic!("{slug} in {schema}"))
    }

    /// `name → panel` as the manifest's fields say, in order.
    fn panels(resource: &Value) -> Vec<(String, Value)> {
        resource["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .map(|field| {
                let admin = &field["x-admin"];
                (
                    admin["name"].as_str().unwrap_or_default().to_owned(),
                    admin["panel"].clone(),
                )
            })
            .collect()
    }

    fn stocked_layout() -> Value {
        json!({
            "tabs": [{ "key": "catalog", "label": "Catalog" }, { "key": "more", "label": "More" }],
            "panels": [
                { "name": "Basics", "tab": "catalog", "columns": 2, "aside": false, "collapsed": false, "description": null },
                { "name": "Pricing", "tab": "catalog", "columns": 2, "aside": false, "collapsed": false, "description": null,
                  "row": { "key": "row-1", "stack": 0, "weight": 3 } },
                { "name": "restock", "tab": "catalog", "columns": 2, "aside": false, "collapsed": false, "description": null,
                  "group": true, "row": { "key": "row-1", "stack": 0, "weight": 3 } },
                { "name": "Inventory", "tab": "catalog", "columns": 1, "aside": false, "collapsed": false, "description": null,
                  "row": { "key": "row-1", "stack": 1, "weight": 2 } },
            ],
            "wide": true,
        })
    }

    /// An admin gets the row and the group; the fields name the group as their panel; the row
    /// alone makes the form wide.
    #[laravel::test(app = app)]
    async fn the_admin_manifest_has_the_row_and_the_group(app: Application) {
        let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
        let stocked = resource(&schema(&app, &admin).await, "stocked");
        assert_eq!(stocked["layout"], stocked_layout());
        let panels = panels(&stocked);
        for (name, panel) in [
            ("name", json!("Basics")),
            ("cost_cents", json!("Pricing")),
            ("note", json!("restock")),
            ("active", json!("restock")),
            ("secret", json!("Inventory")),
            ("sku", Value::Null),
        ] {
            let found = panels.iter().find(|(field, _)| field == name).map(|(_, panel)| panel);
            assert_eq!(found, Some(&panel), "{name}: {stocked}");
        }
    }

    /// A clerk can't read Inventory's field: the row keeps one stack, so it isn't a row for them,
    /// and nothing else makes the form wide.
    #[laravel::test(app = app)]
    async fn a_narrow_role_gets_one_stack_as_plain_panels(app: Application) {
        let clerk = common::token(&app, "user:clerk", ActorKind::Human, &["clerk"]).await;
        let layout = resource(&schema(&app, &clerk).await, "stocked")["layout"].clone();
        let mut expected = stocked_layout();
        let panels = expected["panels"].as_array_mut().expect("panels");
        panels.pop();
        for panel in panels.iter_mut() {
            panel.as_object_mut().expect("panel").remove("row");
        }
        expected["wide"] = false.into();
        assert_eq!(layout, expected);
    }

    /// An agent reads `name` and `cost_cents`: Basics and Pricing, one tab, no row.
    #[laravel::test(app = app)]
    async fn an_agent_sees_its_panels_without_the_row(app: Application) {
        let bot = common::token(&app, "agent:bot", ActorKind::Agent, &["admin"]).await;
        let layout = resource(&schema(&app, &bot).await, "stocked")["layout"].clone();
        assert_eq!(
            layout,
            json!({
                "tabs": [{ "key": "catalog", "label": "Catalog" }],
                "panels": [
                    { "name": "Basics", "tab": "catalog", "columns": 2, "aside": false, "collapsed": false, "description": null },
                    { "name": "Pricing", "tab": "catalog", "columns": 2, "aside": false, "collapsed": false, "description": null },
                ],
                "wide": false,
            })
        );
    }

    /// A hand-built row keeps its author's key; a field naming an undeclared panel keeps it, and
    /// the layout lists nothing for it.
    #[laravel::test(app = app)]
    async fn a_hand_built_row_keeps_its_key(app: Application) {
        let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
        let racks = resource(&schema(&app, &admin).await, "racks");
        let rows: Vec<(&Value, &Value)> = racks["layout"]["panels"]
            .as_array()
            .expect("panels")
            .iter()
            .map(|panel| (&panel["name"], &panel["row"]))
            .collect();
        assert_eq!(
            rows,
            [
                (&json!("Basics"), &json!({ "key": "prices", "stack": 0, "weight": 1 })),
                (&json!("restock"), &json!({ "key": "prices", "stack": 0, "weight": 1 })),
                (&json!("Stock"), &json!({ "key": "prices", "stack": 1, "weight": 1 })),
            ]
        );
        let note = panels(&racks).into_iter().find(|(name, _)| name == "note");
        assert_eq!(note, Some(("note".to_owned(), json!("Loose"))));
    }

    /// A page's record section projects the layout the same way.
    #[laravel::test(app = app)]
    async fn a_record_section_carries_the_row(app: Application) {
        let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
        let schema = schema(&app, &admin).await;
        let page = schema["pages"]
            .as_array()
            .and_then(|pages| {
                pages
                    .iter()
                    .find(|page| page["id"] == "stock-desk" || page["slug"] == "stock-desk")
            })
            .cloned()
            .unwrap_or_else(|| panic!("the page in {schema}"));
        let layout = &page["sections"][0]["layout"];
        assert_eq!(
            layout["panels"][1]["row"],
            json!({ "key": "row-1", "stack": 0, "weight": 3 }),
            "{page}"
        );
        assert_eq!(layout["panels"][2]["group"], true, "{page}");
        assert_eq!(layout["wide"], true, "{page}");
    }

    async fn inspected(app: &Application, actor: &'static str, slug: &'static str) -> (Value, String) {
        let runtime = app.resolve::<backroom::PanelRegistry>().await.default_panel().clone();
        let report = app
            .scope(async move || inspect(&runtime, slug, parse_actor(actor).expect("actor")).await)
            .await
            .expect("report");
        let text = render(&report);
        (report, text)
    }

    /// `inspect` shows the row with its weights and threshold, and the group's fields; for a role
    /// that sees one stack, the panels are plain.
    #[laravel::test(app = app)]
    async fn inspect_reports_rows_and_groups(app: Application) {
        let (report, text) = inspected(&app, "human:admin", "stocked").await;
        let layout = report["layout"].as_array().expect("layout");
        assert!(
            layout.contains(
                &json!({ "row": "row-1", "tab": "Catalog", "threshold_rem": 36, "stacks": [
                { "weight": 3, "panels": ["Pricing", "restock"] },
                { "weight": 2, "panels": ["Inventory"] },
            ] })
            ),
            "{report}"
        );
        assert!(
            layout.contains(&json!({ "group": "restock", "fields": ["note", "active"] })),
            "{report}"
        );
        for line in [
            "  row row-1 (Catalog): Pricing, group restock | Inventory  [3:2, side by side from 36 rem]\n",
            "  group restock: note, active\n",
            "  panel Inventory (1 column): secret\n",
        ] {
            assert!(text.contains(line), "{line:?} in:\n{text}");
        }
        let row = text.find("  row row-1").expect("the row");
        let tab = text.find("  tab More").expect("the tab");
        assert!(tab < row, "rows come after the tabs:\n{text}");

        let (report, text) = inspected(&app, "human:clerk", "stocked").await;
        assert!(
            !report["layout"]
                .as_array()
                .expect("layout")
                .iter()
                .any(|entry| entry.get("row").is_some()),
            "{report}"
        );
        assert!(!text.contains("  row "), "{text}");
        assert!(text.contains("  group restock: note, active\n"), "{text}");
    }

    /// A hand-built row keeps its author's key and names its tab.
    #[laravel::test(app = app)]
    async fn inspect_names_a_hand_built_row_by_its_key(app: Application) {
        let (report, text) = inspected(&app, "human:admin", "racks").await;
        assert!(
            report["layout"].as_array().expect("layout").contains(&json!({
                "row": "prices", "tab": "Main", "threshold_rem": 29, "stacks": [
                    { "weight": 1, "panels": ["Basics", "restock"] },
                    { "weight": 1, "panels": ["Stock"] },
                ]
            })),
            "{report}"
        );
        assert!(
            text.contains("  row prices (Main): Basics, group restock | Stock  [1:1, side by side from 29 rem]\n"),
            "{text}"
        );
    }

    /// A row on a resource without tabs has no `tab` key and no tab in its line; the report still
    /// lists the layout.
    #[laravel::test(app = app)]
    async fn inspect_shows_a_row_without_tabs(app: Application) {
        let (report, text) = inspected(&app, "human:admin", "racks-flat").await;
        let layout = report["layout"]
            .as_array()
            .expect("a layout with a row and a group is reported");
        let row = layout.iter().find(|entry| entry.get("row").is_some()).expect("the row");
        assert_eq!(
            row,
            &json!({ "row": "prices", "threshold_rem": 29, "stacks": [
                { "weight": 1, "panels": ["Basics", "restock"] },
                { "weight": 1, "panels": ["Stock"] },
            ] })
        );
        assert!(
            layout.contains(&json!({ "group": "restock", "fields": ["cost_cents"] })),
            "{report}"
        );
        assert!(
            text.contains("  row prices: Basics, group restock | Stock  [1:1, side by side from 29 rem]\n"),
            "{text}"
        );
    }

    /// A hand-built row whose panels name no tab sits on the first tab, as its fields do and as
    /// the browser draws it.
    #[laravel::test(app = app)]
    async fn inspect_puts_a_row_without_a_tab_on_the_first(app: Application) {
        let (report, text) = inspected(&app, "human:admin", "racks-first").await;
        let row = report["layout"]
            .as_array()
            .expect("layout")
            .iter()
            .find(|entry| entry.get("row").is_some())
            .cloned()
            .expect("the row");
        assert_eq!(row["tab"], "Main", "{report}");
        assert!(text.contains("  row prices (Main): "), "{text}");
    }

    /// A group's key is never a text to translate, from its declaration or its fields; panel names
    /// still are.
    #[laravel::test(app = app)]
    async fn group_keys_are_not_catalog_text(app: Application) {
        let app_texts = common::lang_export(&app, "de").await;
        for panel in ["Basics", "Pricing", "Inventory", "Stock", "Loose"] {
            assert!(app_texts.get(panel).is_some(), "{panel} in {app_texts}");
        }
        assert!(app_texts.get("restock").is_none(), "{app_texts}");
    }
}
