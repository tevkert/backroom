//! DX polish boot checks that need no database: default export columns, the dashboard title, and
//! the reverse coverage of conditional fields (writers of a controller read the field it decides,
//! or every reader does when a new record's defaults or the tenant column already decide it). Each
//! case lives in its own module, which its panel discovers alone.

use backroom::prelude::*;
use backroom::schema::{FieldDef, FieldType, ReadGate};
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

use crate::common;

/// A resource over `m28b_shipments` (and its tags) whose `options` and `fields` are the case's
/// (`tags` is the tags' options: under panel tenancy they say `o.global()`).
macro_rules! case {
    ($module:ident, tags: |$t:ident| $tags:block, |$o:ident| $options:block, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use backroom::prelude::*;
            #[allow(unused_imports)]
            use backroom::prelude::field;
            use laravel::model::{BelongsToMany, model};

            #[model(table = "m28b_tags")]
            #[derive(Admin)]
            pub struct Tag {
                pub id: i64,
                pub slug: String,
            }

            #[backroom::resource]
            impl ModelResource for Tag {
                #[allow(unused_variables)]
                fn options($t: &mut Options<Self>) $tags
            }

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
                #[belongs_to_many(table = "m28b_shipment_tag")]
                pub tags: BelongsToMany<Tag>,
            }

            #[backroom::resource]
            impl ModelResource for Row {
                #[allow(unused_variables)]
                fn options($o: &mut Options<Self>) $options

                fn fields($f: &mut Fields<Self>) $fields
            }
        }
    };
    ($module:ident, |$f:ident| $fields:block) => {
        case!($module, tags: |t| {}, |o| {}, |$f| $fields);
    };
}

// --- default export columns ---------------------------------------------------------------------

case!(export_valid, |f| {
    f.field(Row::shipping_note).read_roles(["admin"]).redact();
    f.computed("shout", (Row::title,), |(title,): (String,)| title.to_uppercase());
    f.many(Row::tags);
    f.export((Row::shipping_note, "shout", Row::title, "tags"));
});
case!(export_twice, |f| {
    f.export((Row::title, Row::status, Row::title));
});
case!(export_unknown, |f| {
    f.export((Row::title, "nope"));
});
case!(export_tab, |f| {
    f.many(Row::tags).as_tab();
    f.export((Row::title, "tags"));
});

/// A hand-written resource over `articles` (its token a password field) whose default export
/// columns are `columns`.
struct Exports {
    columns: Option<Vec<String>>,
    store: ModelStore<common::Article>,
}

impl Exports {
    fn new(columns: Option<Vec<&str>>) -> Self {
        Self {
            columns: columns.map(|columns| columns.into_iter().map(str::to_owned).collect()),
            store: ModelStore::read_only(Self::fields()),
        }
    }

    fn fields() -> Vec<FieldDef> {
        let mut fields: Vec<FieldDef> = common::article_fields()
            .into_iter()
            .filter(|field| field.name != "related_id")
            .collect();
        fields.push(FieldDef::new("secret_token", FieldType::Password).nullable());
        fields
    }
}

impl Resource for Exports {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "exports"
    }
    fn label(&self) -> &'static str {
        "Export"
    }
    fn plural_label(&self) -> &'static str {
        "Exports"
    }
    fn fields(&self) -> Vec<FieldDef> {
        Self::fields()
    }
    fn export_columns(&self) -> Option<Vec<String>> {
        self.columns.clone()
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

// --- conditional fields ---------------------------------------------------------------------------

// The HR shape: a controller everyone reads and only admins write decides admin-only fields.
case!(cond_admin_writes_controller, |f| {
    f.field(Row::signed).write_roles(["admin"]);
    f.field(Row::tracking)
        .read_roles(["admin"])
        .write_roles(["admin"])
        .visible_when(field(Row::signed).eq(true))
        .clear_when_hidden()
        .required(true);
    f.field(Row::signature)
        .read_roles(["admin"])
        .write_roles(["admin"])
        .readonly_when(field(Row::signed).eq(true));
});
// A read-only controller is never moved by a write.
case!(cond_read_only_controller, |f| {
    f.field(Row::signed).read_only();
    f.field(Row::tracking)
        .read_roles(["admin"])
        .visible_when(field(Row::signed).eq(true))
        .clear_when_hidden();
});
// The new record's default already shows the required field.
case!(cond_baseline_default, |f| {
    f.field(Row::signed).write_roles(["admin"]).default(true);
    f.field(Row::tracking)
        .read_roles(["admin"])
        .write_roles(["admin"])
        .visible_when(field(Row::signed).eq(true))
        .required(true);
});
// A default that doesn't meet the clause leaves the writer rule.
case!(cond_baseline_quiet, |f| {
    f.field(Row::signed).write_roles(["admin"]).default(false);
    f.field(Row::tracking)
        .read_roles(["admin"])
        .write_roles(["admin"])
        .visible_when(field(Row::signed).eq(true))
        .required(true);
});
// A new record starts with `title` empty, so `required_when(title is empty)` holds.
case!(cond_baseline_empty, |f| {
    f.field(Row::title).write_roles(["admin"]);
    f.field(Row::tracking)
        .read_roles(["admin"])
        .write_roles(["admin"])
        .required_when(field(Row::title).is_null());
});
// `required_when` is judged on its own clause, whatever `visible_when` says.
case!(cond_baseline_ignores_visibility, |f| {
    f.field(Row::signed).write_roles(["admin"]);
    f.field(Row::title).write_roles(["admin"]);
    f.field(Row::tracking)
        .read_roles(["admin"])
        .write_roles(["admin"])
        .visible_when(field(Row::signed).eq(true))
        .required_when(field(Row::title).is_null());
});
case!(cond_tenant, tags: |t| { t.global(); }, |o| { o.tenant(Row::tenant_id); }, |f| {
    f.field(Row::tracking)
        .read_roles(["admin"])
        .write_roles(["admin"])
        .required_when(field(Row::tenant_id).is_not_null());
});
case!(cond_tenant_clear, tags: |t| { t.global(); }, |o| { o.tenant(Row::tenant_id); }, |f| {
    f.field(Row::tracking)
        .read_roles(["admin"])
        .write_roles(["admin"])
        .readonly_when(field(Row::tenant_id).is_not_null());
});
// Writing `signed` takes `hr` or `admin` to read it and `editor` to write it.
case!(cond_roles_gap, |f| {
    f.field(Row::signed).read_roles(["hr", "admin"]).write_roles(["editor"]);
    f.field(Row::tracking)
        .read_roles(["admin"])
        .visible_when(field(Row::signed).eq(true))
        .clear_when_hidden();
});
case!(cond_roles_covered, |f| {
    f.field(Row::signed)
        .read_roles(["hr", "admin", "editor"])
        .write_roles(["editor"]);
    f.field(Row::tracking)
        .read_roles(["admin", "editor"])
        .visible_when(field(Row::signed).eq(true))
        .clear_when_hidden();
});
// Without write roles, the read roles unlock the write.
case!(cond_read_roles_covered, |f| {
    f.field(Row::signed).read_roles(["admin"]);
    f.field(Row::tracking)
        .read_roles(["admin"])
        .readonly_when(field(Row::signed).eq(true));
});

/// A hand-written resource whose conditional field carries a read gate of its own.
struct Gated {
    gate: bool,
    read_only_controller: bool,
    store: ModelStore<common::Article>,
}

impl Gated {
    fn fields(gate: bool, read_only_controller: bool) -> Vec<FieldDef> {
        let mut notes = FieldDef::new("internal_notes", FieldType::Text).nullable();
        notes.visible_when = Some(FilterExpr::eq("status", "published"));
        notes.clear_when_hidden = true;
        if gate {
            notes.read_gates = vec![{
                let mut read_gate = ReadGate::default();
                read_gate.column = "title".to_owned();
                read_gate.human_only = true;
                read_gate.read_roles = vec!["admin".to_owned()];
                read_gate
            }];
        }
        let mut status = FieldDef::new(
            "status",
            FieldType::Enum(vec!["draft".into(), "in_review".into(), "published".into()]),
        );
        if read_only_controller {
            status = status.read_only();
        }
        vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            FieldDef::new("title", FieldType::String),
            status,
            notes,
        ]
    }

    fn new(gate: bool, read_only_controller: bool) -> Self {
        Self {
            gate,
            read_only_controller,
            store: ModelStore::read_only(Self::fields(gate, read_only_controller)),
        }
    }
}

impl Resource for Gated {
    type Store = ModelStore<common::Article>;

    fn slug(&self) -> &'static str {
        "gated"
    }
    fn label(&self) -> &'static str {
        "Gated"
    }
    fn plural_label(&self) -> &'static str {
        "Gated"
    }
    fn fields(&self) -> Vec<FieldDef> {
        Self::fields(self.gate, self.read_only_controller)
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
}

// --- harness --------------------------------------------------------------------------------------

fn boot_app(panel: BackroomPanel) -> ApplicationBuilder {
    crate::common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

fn panel() -> BackroomPanel {
    BackroomPanel::new("dx-boot").admin_roles(["admin"])
}

fn module(case: &'static str) -> BackroomPanel {
    let panel = panel().discover(case);
    if case.ends_with("::cond_tenant") || case.ends_with("::cond_tenant_clear") {
        panel.tenancy(Tenancy::claim("team_id"))
    } else {
        panel
    }
}

async fn refused(panel: BackroomPanel) -> String {
    boot_app(panel)
        .create()
        .boot()
        .await
        .expect_err("booting should fail")
        .to_string()
}

async fn boots(panel: BackroomPanel) {
    boot_app(panel).create().boot().await.expect("boots");
}

async fn expect(cases: &[(&'static str, &str)]) {
    for (case, message) in cases {
        let error = refused(module(case)).await;
        assert!(error.contains(message), "{case}: expected `{message}` in: {error}");
    }
}

macro_rules! here {
    ($case:ident) => {
        concat!(module_path!(), "::", stringify!($case))
    };
}

// --- default export columns ---------------------------------------------------------------------

/// Computed, relation, role-restricted and redacted columns are all fine as defaults: an export
/// only ever writes what its caller reads.
#[laravel::test]
async fn export_columns_take_any_readable_field() {
    boots(module(here!(export_valid))).await;
    boots(panel().resource(Exports::new(Some(vec!["status", "title"])))).await;
    boots(panel().resource(Exports::new(None))).await;
}

#[laravel::test]
async fn export_columns_that_cant_be_exported_are_boot_errors() {
    expect(&[
        (
            here!(export_twice),
            "resource `rows`: export column `title` is named twice",
        ),
        (
            here!(export_unknown),
            "resource `rows`: export column `nope` isn't a field; name a column, a computed or a relation field",
        ),
        (
            here!(export_tab),
            "resource `rows`: export column `tags` is a tab, not a column; drop it from `f.export(..)`",
        ),
    ])
    .await;
    let empty = refused(panel().resource(Exports::new(Some(Vec::new())))).await;
    assert!(
        empty.contains(
            "resource `exports`: `export_columns` cannot be empty; return `None` to export all readable fields"
        ),
        "{empty}"
    );
    let password = refused(panel().resource(Exports::new(Some(vec!["title", "secret_token"])))).await;
    assert!(
        password.contains(
            "resource `exports`: export column `secret_token` is write-only or a password and can never be exported"
        ),
        "{password}"
    );
    let unknown = refused(panel().resource(Exports::new(Some(vec!["title", "nope"])))).await;
    assert!(
        unknown.contains("resource `exports`: export column `nope` isn't a field"),
        "{unknown}"
    );
}

// --- dashboard title ------------------------------------------------------------------------------

#[laravel::test]
async fn the_dashboard_title_takes_1_to_40_characters() {
    const MESSAGE: &str = "dashboard_title: the title takes 1 to 40 characters (not counting surrounding spaces)";
    for title in ["", "   ", &"x".repeat(41)] {
        let error = refused(panel().dashboard_title(title)).await;
        assert!(error.contains(MESSAGE), "{title:?}: {error}");
    }
    // Forty characters (not bytes) after trimming.
    boots(panel().dashboard_title(format!("  {}  ", "é".repeat(40)))).await;
    boots(panel().dashboard_title("Operations")).await;
}

// --- conditional fields ---------------------------------------------------------------------------

/// Readers of the controller who can't write it never move it, so they needn't read the field.
#[laravel::test]
async fn controllers_only_admins_write_can_decide_admin_only_fields() {
    boots(module(here!(cond_admin_writes_controller))).await;
    boots(module(here!(cond_read_only_controller))).await;
    boots(module(here!(cond_baseline_quiet))).await;
    boots(module(here!(cond_roles_covered))).await;
    boots(module(here!(cond_read_roles_covered))).await;
    // Without its gate the field passes the coverage rules; only the store (not atomic) stops it.
    let ungated = refused(panel().resource(Gated::new(false, false))).await;
    assert!(
        ungated.contains("field `internal_notes`: a conditional field needs an atomic store"),
        "{ungated}"
    );
    // A read-only controller has no writers to cover, so even a gated field passes writer coverage.
    let read_only = refused(panel().resource(Gated::new(true, true))).await;
    assert!(
        read_only.contains("field `internal_notes`: a conditional field needs an atomic store"),
        "{read_only}"
    );
}

#[laravel::test]
async fn writers_of_a_controller_must_read_the_field_it_decides() {
    expect(&[(
        here!(cond_roles_gap),
        "field `tracking`: everyone who can write `signed` must be able to read `tracking` (`clear_when_hidden` \
         decides from both; the role editor can write `signed` but not read `tracking`); give `signed` write roles \
         covered by `tracking`'s read roles, widen `tracking`'s read roles, or make `signed` read-only",
    )])
    .await;
    let gated = refused(panel().resource(Gated::new(true, false))).await;
    assert!(
        gated.contains(
            "field `internal_notes`: everyone who can write `status` must be able to read `internal_notes` \
             (`clear_when_hidden` decides from both; `internal_notes` has read gates of its own)"
        ),
        "{gated}"
    );
}

/// A required field whose clause a new record already meets (its defaults, or empty columns) needs
/// every reader of the controller to read it: else a creator gets a `422` naming a field it can't
/// see or fill.
#[laravel::test]
async fn a_clause_a_new_record_already_meets_needs_full_read_coverage() {
    expect(&[
        (
            here!(cond_baseline_default),
            "field `tracking`: a new record starts with `signed` at its default (or empty) where `tracking` is \
             required, so everyone who can read `signed` must be able to read `tracking` (every role can read \
             `signed`, but `tracking` only admin); align their read roles and `.human_only()`, or remove the \
             triggering default",
        ),
        (
            here!(cond_baseline_empty),
            "field `tracking`: a new record starts with `title` at its default (or empty) where `tracking` is required",
        ),
        (
            here!(cond_baseline_ignores_visibility),
            "field `tracking`: a new record starts with `title` at its default (or empty) where `tracking` is required",
        ),
    ])
    .await;
}

/// The server stamps the tenant column on create, so no write ever moves it and the writer rule
/// would pass any admin-only field it decides. It can't decide a condition at all.
#[laravel::test]
async fn the_tenant_column_never_decides_an_admin_only_field() {
    expect(&[
        (
            here!(cond_tenant),
            "field `tracking`: `tenant_id` can't decide whether it is required: it is filled in by the server",
        ),
        (
            here!(cond_tenant_clear),
            "field `tracking`: `tenant_id` can't decide whether it is read-only: it is filled in by the server",
        ),
    ])
    .await;
}
