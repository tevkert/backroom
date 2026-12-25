//! `backroom:extension --types`: a resource's TypeScript declarations, from one panel's
//! declarations alone. The `kinds` fixture holds every kind of field, rule, form element binding,
//! screen and action placement the mapping has a row for; `orders` is shaped like the guide's
//! order composer and board. Both files are goldens under `ui/test/fixtures/types/`, which the kit
//! tests type-check consumers against (`UPDATE_GOLDEN=1` rewrites them).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::common;
use backroom::prelude::*;
use laravel::testing::prelude::*;

/// Every kind of field, rule, binding, screen and action placement the mapping has a row for.
pub mod kinds {
    use backroom::prelude::*;
    use laravel::db::Json;
    use laravel::model::{BelongsTo, BelongsToMany, model};
    use laravel::numeric::Decimal;
    use laravel::time::Timestamp;
    use serde::{Deserialize, Serialize};

    pub const MODULE: &str = module_path!();

    /// Asked for at runtime only: the types run must never call it.
    pub async fn warehouses(_: &AdminContext) -> backroom::Result<Vec<(String, String)>> {
        panic!("the types run called an options provider");
    }

    async fn reasons(_: &AdminContext) -> backroom::Result<Vec<Choice>> {
        panic!("the types run called an action's options");
    }

    fn never_asked(_: &AdminContext, _: &Row) -> Option<String> {
        panic!("the types run called `can_run`");
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, laravel::Enum)]
    #[serde(rename_all = "snake_case")]
    pub enum Channel {
        Web,
        Shop,
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
    pub struct Line {
        pub sku: String,
        pub qty: u32,
    }

    #[model(table = "m58_makers")]
    #[derive(Admin)]
    pub struct M58Maker {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for M58Maker {
        fn options(o: &mut Options<Self>) {
            o.slug("makers");
            o.title(M58Maker::name);
        }
    }

    #[model(table = "m58_kinds")]
    #[derive(Admin)]
    pub struct M58Kind {
        pub id: i64,
        pub name: String,
        pub note: Option<String>,
        pub qty: i64,
        pub ratio: f64,
        pub price: Decimal,
        pub sale_price: Option<Decimal>,
        pub quirk: String,
        pub level: Option<String>,
        pub nothing: Option<String>,
        pub empty: String,
        pub odd: String,
        pub rank: i64,
        pub active: bool,
        pub maybe: Option<bool>,
        pub tags: Json<Vec<String>>,
        pub channels: Json<Vec<Channel>>,
        pub lines: Json<Vec<Line>>,
        pub raw: Option<serde_json::Value>,
        #[serde(skip)]
        pub password: laravel::hash::PasswordHash,
        pub maker_id: Option<i64>,
        #[belongs_to(foreign_key = "maker_id")]
        pub maker: BelongsTo<Option<M58Maker>>,
        #[belongs_to_many(table = "m58_kind_maker")]
        pub makers: BelongsToMany<M58Maker>,
        #[belongs_to_many(table = "m58_kind_partner")]
        pub partners: BelongsToMany<M58Maker>,
        pub class: String,
        pub slug: String,
        pub warehouse: String,
        pub cost: i64,
        pub locked: String,
        pub stage: String,
        pub phase: String,
        pub born: String,
        pub later: String,
        pub unseen: String,
        pub shown_if: Option<String>,
        pub stamped_at: Option<Timestamp>,
        pub deleted_at: Option<Timestamp>,
    }

    #[backroom::resource]
    impl ModelResource for M58Kind {
        fn options(o: &mut Options<Self>) {
            o.slug("kinds");
            o.title(M58Kind::name);
            o.screens(|s| {
                s.index("kinds-board", (M58Kind::qty, M58Kind::name))
                    .optional(M58Kind::level);
                s.detail("kinds-review");
                s.create(
                    "kinds-compose",
                    (M58Kind::name, M58Kind::phase, M58Kind::ratio, M58Kind::born),
                );
                s.edit(
                    "kinds-compose",
                    (M58Kind::name, M58Kind::phase, M58Kind::locked, M58Kind::later),
                );
            });
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(M58Kind::name);
            f.field(M58Kind::note).label("Ends */ here");
            f.field(M58Kind::ratio);
            f.field(M58Kind::quirk).rules(rules![one_of([
                "it's",
                "say \"hi\"",
                "back\\slash",
                "two\nlines",
                "line\u{2028}break",
            ])]);
            f.field(M58Kind::level).rules(rules![one_of(["low", "high"])]);
            f.field(M58Kind::nothing).rules(rules![one_of(Vec::<String>::new())]);
            f.field(M58Kind::empty).rules(rules![one_of(Vec::<String>::new())]);
            f.field(M58Kind::odd).rules(vec![backroom::schema::rules::Rule::one_of([
                serde_json::json!("plain"),
                serde_json::json!(true),
            ])]);
            f.field(M58Kind::rank).choices([
                (9_007_199_254_740_991, "Largest safe"),
                (9_007_199_254_740_992, "Past it"),
                (-9_007_199_254_740_992, "Below it"),
            ]);
            f.field(M58Kind::active);
            f.field(M58Kind::maybe);
            f.field(M58Kind::tags);
            f.field(M58Kind::channels);
            f.field(M58Kind::lines);
            f.field(M58Kind::raw);
            f.field(M58Kind::password).password();
            f.field(M58Kind::maker_id).label("Maker");
            f.many(M58Kind::makers).label("Makers");
            f.via("maker_name", M58Kind::maker_id, M58Maker::name)
                .label("Maker's name");
            f.computed("1st", (M58Kind::name,), |(_,): (String,)| -> String {
                panic!("the types run called a computed closure")
            });
            f.computed("a-b", (M58Kind::name,), |(name,): (String,)| name);
            f.computed("größe", (M58Kind::qty,), |(qty,): (i64,)| qty);
            f.computed("__proto__", (M58Kind::name,), |(name,): (String,)| name);
            f.computed("line\u{2028}name", (M58Kind::name,), |(name,): (String,)| name);
            f.field(M58Kind::class);
            f.field(M58Kind::warehouse).options_with(warehouses);
            f.field(M58Kind::cost)
                .read_roles(["ops", "admin"])
                .write_roles(["admin", "ops"]);
            f.field(M58Kind::locked).read_only();
            f.field(M58Kind::born).hide_on_update();
            f.field(M58Kind::later).hide_on_create();
            f.field(M58Kind::unseen).hide_on_detail();
            f.field(M58Kind::shown_if).visible_when(field(M58Kind::active).eq(true));
            f.field(M58Kind::stamped_at).label("Stamped").toggle();
            f.field(M58Kind::phase)
                .create_rules(rules![one_of(["new"])])
                .update_rules(rules![one_of(["new", "done"])]);
            f.panel("Pricing", |f| {
                f.field(M58Kind::qty);
                f.field(M58Kind::price);
                f.field(M58Kind::sale_price);
            })
            .form_element("kinds-pricing");
            f.group("naming", |f| {
                f.field(M58Kind::slug).slug_from(M58Kind::name);
                f.field(M58Kind::stage)
                    .create_rules(rules![one_of(["draft", "open"])])
                    .update_rules(rules![one_of(["draft", "open", "closed"])]);
            })
            .form_element("kinds-naming");
            f.tab("More", |f| {
                f.many(M58Kind::partners).label("Partners");
            });
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["ops"], Ops::READ | Ops::UPDATE)
        }

        fn actions() -> Actions<Self> {
            actions![ship, inspect, archive, sweep]
        }
    }

    /// On a row's menu only.
    #[backroom::action(mutating, roles("admin"), show(row), can_run(never_asked, M58Kind::qty))]
    async fn ship(_kind: One<M58Kind>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Shipped."))
    }

    /// On the record page only.
    #[backroom::action(mutating, roles("admin"), show(detail), options(reason = reasons))]
    async fn inspect(_kind: One<M58Kind>, #[input] reason: String) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message(reason))
    }

    /// In the bulk bar only.
    #[backroom::action(mutating, roles("admin"), show(bulk))]
    async fn archive(_kinds: Targets<M58Kind>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Archived."))
    }

    /// From the index header.
    #[backroom::action(mutating, roles("admin"), standalone(M58Kind))]
    async fn sweep() -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Swept."))
    }
}

/// Shaped like the guide's order composer and board.
pub mod orders {
    use backroom::prelude::*;
    use laravel::model::{BelongsTo, model};

    pub const MODULE: &str = module_path!();

    #[model(table = "m58_products")]
    #[derive(Admin)]
    pub struct M58Product {
        pub id: i64,
        pub name: String,
    }

    #[backroom::resource]
    impl ModelResource for M58Product {
        fn options(o: &mut Options<Self>) {
            o.slug("products");
            o.title(M58Product::name);
        }
    }

    #[model(table = "m58_orders")]
    #[derive(Admin)]
    pub struct M58Order {
        pub id: i64,
        pub number: String,
        pub status: String,
        pub placed_on: laravel::time::civil::Date,
        pub product_id: i64,
        #[belongs_to(foreign_key = "product_id")]
        pub product: BelongsTo<M58Product>,
        pub quantity: i64,
        pub warehouse: String,
    }

    #[backroom::resource]
    impl ModelResource for M58Order {
        fn options(o: &mut Options<Self>) {
            o.slug("orders");
            o.title(M58Order::number);
            o.screens(|s| {
                s.index(
                    "orders-board",
                    (M58Order::number, M58Order::status, M58Order::placed_on),
                );
                s.create(
                    "orders-compose",
                    (M58Order::product_id, M58Order::quantity, M58Order::warehouse),
                );
                s.edit(
                    "orders-compose",
                    (M58Order::product_id, M58Order::quantity, M58Order::warehouse),
                );
            });
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(M58Order::number).read_only();
            f.field(M58Order::status)
                .rules(rules![one_of(["placed", "packed", "shipped"])]);
            f.field(M58Order::placed_on);
            f.field(M58Order::product_id).label("Product");
            f.field(M58Order::quantity).rules(rules![min(1)]);
            f.field(M58Order::warehouse).options_with(super::kinds::warehouses);
        }

        fn policy() -> Policy<Self> {
            Policy::admins()
        }

        fn actions() -> Actions<Self> {
            actions![ship]
        }
    }

    /// Ships one order.
    #[backroom::action(mutating, roles("admin"), show(row, detail))]
    async fn ship(_order: One<M58Order>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Shipped."))
    }
}

/// One of two resources declaring the same fields and actions in different orders.
pub mod ab {
    use backroom::prelude::*;
    use laravel::model::model;

    pub const MODULE: &str = module_path!();

    #[model(table = "m58_ab")]
    #[derive(Admin)]
    pub struct M58Ab {
        pub id: i64,
        pub alpha: String,
        pub beta: Option<i64>,
        pub gamma: bool,
    }

    #[backroom::resource]
    impl ModelResource for M58Ab {
        fn options(o: &mut Options<Self>) {
            o.slug("ab");
            o.screens(|s| {
                s.index("ab-board", (M58Ab::alpha, M58Ab::gamma)).optional(M58Ab::beta);
                s.create("ab-compose", (M58Ab::alpha, M58Ab::beta, M58Ab::gamma));
            });
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(M58Ab::alpha).read_roles(["b", "a"]);
            f.field(M58Ab::beta);
            f.field(M58Ab::gamma);
        }

        fn actions() -> Actions<Self> {
            actions![one, two]
        }
    }

    #[backroom::action(mutating, roles("admin"))]
    async fn one(_rows: Targets<M58Ab>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("One."))
    }

    #[backroom::action(mutating, roles("admin"))]
    async fn two(_rows: One<M58Ab>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Two."))
    }
}

/// `ab`'s declarations, each list in another order.
pub mod ba {
    use backroom::prelude::*;
    use laravel::model::model;

    pub const MODULE: &str = module_path!();

    #[model(table = "m58_ba")]
    #[derive(Admin)]
    pub struct M58Ba {
        pub id: i64,
        pub gamma: bool,
        pub beta: Option<i64>,
        pub alpha: String,
    }

    #[backroom::resource]
    impl ModelResource for M58Ba {
        fn options(o: &mut Options<Self>) {
            o.slug("ba");
            o.screens(|s| {
                s.create("ab-compose", (M58Ba::gamma, M58Ba::beta, M58Ba::alpha));
                s.index("ab-board", (M58Ba::gamma, M58Ba::alpha)).optional(M58Ba::beta);
            });
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(M58Ba::gamma);
            f.field(M58Ba::beta);
            f.field(M58Ba::alpha).read_roles(["a", "b"]);
        }

        fn actions() -> Actions<Self> {
            actions![two, one]
        }
    }

    #[backroom::action(mutating, roles("admin"))]
    async fn one(_rows: Targets<M58Ba>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("One."))
    }

    #[backroom::action(mutating, roles("admin"))]
    async fn two(_rows: One<M58Ba>) -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Two."))
    }
}

/// A resource with nothing for an element: no screen, binding or action, and no readable field
/// but its key's.
pub mod bare {
    use backroom::prelude::*;
    use laravel::model::model;

    pub const MODULE: &str = module_path!();

    #[model(table = "m58_bare")]
    #[derive(Admin)]
    pub struct M58Bare {
        pub id: i64,
        #[serde(skip)]
        pub secret: laravel::hash::PasswordHash,
    }

    #[backroom::resource]
    impl ModelResource for M58Bare {
        fn options(o: &mut Options<Self>) {
            o.slug("bare");
            o.screens(|s| {
                s.detail("bare-review");
            });
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(M58Bare::secret).password();
        }
    }

    /// `ab`'s table, as a resource whose only element is a form element under a title holding
    /// `*/`, so the alias printed for it would end a JSDoc comment if it weren't escaped.
    #[model(table = "m58_ab")]
    #[derive(Admin)]
    pub struct M58Note {
        pub id: i64,
        pub alpha: String,
    }

    #[backroom::resource]
    impl ModelResource for M58Note {
        fn options(o: &mut Options<Self>) {
            o.slug("notes");
        }

        fn fields(f: &mut Fields<Self>) {
            f.panel("Notes */ here", |f| {
                f.field(M58Note::alpha);
            })
            .form_element("bare-notes");
        }
    }

    /// A resource whose slug is path-like: an app may register one, and `--types` must not write
    /// outside `_types/<panel>/` for it.
    #[model(table = "m58_ab")]
    #[derive(Admin)]
    pub struct M58Escape {
        pub id: i64,
        pub alpha: String,
    }

    #[backroom::resource]
    impl ModelResource for M58Escape {
        fn options(o: &mut Options<Self>) {
            o.slug("../escape");
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(M58Escape::alpha);
        }
    }

    /// A slug holding a quote: the printed alias's import must stay one string literal.
    #[model(table = "m58_ab")]
    #[derive(Admin)]
    pub struct M58Quoted {
        pub id: i64,
        pub alpha: String,
    }

    #[backroom::resource]
    impl ModelResource for M58Quoted {
        fn options(o: &mut Options<Self>) {
            o.slug("author's-notes");
        }

        fn fields(f: &mut Fields<Self>) {
            f.panel("Notes", |f| {
                f.field(M58Quoted::alpha);
            })
            .form_element("bare-quoted");
        }
    }

    /// Slugs an app may register that no types file can carry: a drive prefix (a path on
    /// Windows), and line breaks that would end the file's first comment line.
    #[model(table = "m58_ab")]
    #[derive(Admin)]
    pub struct M58Drive {
        pub id: i64,
        pub alpha: String,
    }

    #[backroom::resource]
    impl ModelResource for M58Drive {
        fn options(o: &mut Options<Self>) {
            o.slug("C:orders");
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(M58Drive::alpha);
        }
    }

    #[model(table = "m58_ab")]
    #[derive(Admin)]
    pub struct M58Newline {
        pub id: i64,
        pub alpha: String,
    }

    #[backroom::resource]
    impl ModelResource for M58Newline {
        fn options(o: &mut Options<Self>) {
            o.slug("line\nbreak");
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(M58Newline::alpha);
        }
    }

    #[model(table = "m58_ab")]
    #[derive(Admin)]
    pub struct M58Separator {
        pub id: i64,
        pub alpha: String,
    }

    #[backroom::resource]
    impl ModelResource for M58Separator {
        fn options(o: &mut Options<Self>) {
            o.slug("line\u{2028}separator");
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(M58Separator::alpha);
        }
    }

    /// A page's standalone action: the page gets an action owner, `page.ops`, which isn't a resource.
    #[backroom::action(standalone, read_only, roles("admin"))]
    pub async fn check_notes() -> backroom::Result<ActionResponse> {
        Ok(ActionResponse::message("Fine."))
    }
}

pub(crate) fn kinds_extension() -> Extension {
    Extension::new("kinds", laravel::embed!("tests/m58_ext"))
        .abi(1)
        .lazy_module("forms.js", ["kinds-pricing", "kinds-naming", "kinds-compose"])
        .lazy_module("screens.js", ["kinds-board", "kinds-review"])
}

fn orders_extension() -> Extension {
    Extension::new("orders", laravel::embed!("tests/m58_ext"))
        .abi(1)
        .lazy_module("forms.js", ["orders-compose"])
        .lazy_module("screens.js", ["orders-board"])
}

fn ab_extension() -> Extension {
    Extension::new("ab", laravel::embed!("tests/m58_ext"))
        .abi(1)
        .lazy_module("forms.js", ["ab-compose"])
        .lazy_module("screens.js", ["ab-board"])
}

fn bare_extension() -> Extension {
    Extension::new("bare", laravel::embed!("tests/m58_ext"))
        .abi(1)
        .lazy_module("screens.js", ["bare-review"])
        .lazy_module("forms.js", ["bare-notes", "bare-quoted"])
}

pub(crate) fn one_panel() -> BackroomPanel {
    common::panel()
        .discover(kinds::MODULE)
        .discover(orders::MODULE)
        .discover(ab::MODULE)
        .discover(ba::MODULE)
        .discover(bare::MODULE)
        .extension(kinds_extension())
        .extension(orders_extension())
        .extension(ab_extension())
        .extension(bare_extension())
        .page(Page::new("ops", "Operations").standalone_action(bare::check_notes))
}

fn app() -> Application {
    common::configure_with(one_panel()).create()
}

fn golden(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../ui/test/fixtures/types")
        .join(name)
}

/// Runs `backroom:extension --types <args> --dir <dir>`.
pub(crate) async fn types(app: &Application, dir: &Path, args: &[&str]) -> laravel::testing::TestCommandResult {
    let mut line: Vec<String> = vec!["backroom:extension".to_owned(), "--types".to_owned()];
    line.extend(args.iter().map(|arg| (*arg).to_owned()));
    line.extend(["--dir".to_owned(), dir.display().to_string()]);
    app.command_args(line).await
}

/// Every file under `dir`, relative, with its bytes.
pub(crate) fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path.strip_prefix(root).expect("under root").display().to_string();
                out.insert(relative, std::fs::read(&path).expect("read"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The written file equals its golden, or (`UPDATE_GOLDEN=1`) becomes it.
fn matches_golden(text: &str, name: &str) {
    let path = golden(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, text).expect("write the golden");
        return;
    }
    let held = std::fs::read_to_string(&path).unwrap_or_default();
    if held != text {
        let at = held
            .lines()
            .zip(text.lines())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| held.lines().count().min(text.lines().count()));
        panic!(
            "ui/test/fixtures/types/{name} is out of date (first difference at line {}): rerun with \
             UPDATE_GOLDEN=1, then the kit tests\n--- written ---\n{text}",
            at + 1
        );
    }
}

#[laravel::test(app = app)]
async fn every_kind_of_declaration_maps_to_its_type(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    let run = types(&app, dir, &["kinds", "--panel", "main"]).await;
    run.assert_successful();
    let path = dir.join("_types/main/kinds.d.ts");
    let text = read(&path);
    assert!(text.ends_with("\n") && !text.ends_with("\n\n"), "one final newline");
    matches_golden(&text, "kinds.d.ts");
    assert!(
        run.output().contains(&format!("created   {}", path.display())),
        "{}",
        run.output()
    );
    // The first declared screen's alias, ready to paste.
    assert!(
        run.output()
            .contains(r#"/** @type {import("../_types/main/kinds.js").IndexSpec} */"#),
        "{}",
        run.output()
    );
}

#[laravel::test(app = app)]
async fn an_order_composer_and_board_get_their_types(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let run = types(&app, temp.path(), &["orders"]).await;
    run.assert_successful();
    matches_golden(&read(&temp.path().join("_types/main/orders.d.ts")), "orders.d.ts");
}

#[laravel::test(app = app)]
async fn a_resource_with_nothing_for_an_element_imports_nothing(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let run = types(&app, temp.path(), &["makers"]).await;
    run.assert_successful();
    let text = read(&temp.path().join("_types/main/makers.d.ts"));
    assert!(!text.contains("import"), "{text}");
    assert!(text.contains("export type RowAction = never"), "{text}");
    assert!(text.contains("export type DetailAction = never"), "{text}");
    assert!(
        run.output()
            .contains("`makers` declares no form element or screen yet; these are its values and actions."),
        "{}",
        run.output()
    );

    // A detail screen over a resource whose only other field is write-only.
    types(&app, temp.path(), &["bare"]).await.assert_successful();
    let text = read(&temp.path().join("_types/main/bare.d.ts"));
    assert!(
        text.contains("export type DetailValues = Pick<Values, \"id\">"),
        "{text}"
    );
    assert!(!text.contains("secret"), "a write-only field is no value: {text}");
}

#[laravel::test(app = app)]
async fn only_a_resource_slug_gets_types_and_its_alias_pastes_whole(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    // A page's action owner answers a resource slug on the wire, but no element draws it.
    let page = types(&app, dir, &["page.ops", "--panel", "main"]).await;
    page.assert_exit_code(2);
    let said = format!("{}{}", page.output(), page.error_output());
    assert!(said.contains("Panel `main` has no resource `page.ops`."), "{said}");
    // A slug names a file under `_types/<panel>/`: nothing path-like gets that far.
    for slug in ["", ".notes", "../escape", "a/notes", "a\\notes", "no..tes"] {
        let run = types(&app, dir, &[slug, "--panel", "main"]).await;
        run.assert_exit_code(2);
        let said = format!("{}{}", run.output(), run.error_output());
        assert!(
            said.contains(&format!("The slug {slug:?} can't name a file under `_types/main/`")),
            "{slug}: {said}"
        );
    }
    assert!(snapshot(dir).is_empty(), "nothing written: {:?}", snapshot(dir).keys());

    // The alias is printed inside `/** @type {..} */`: a title holding `*/` can't end it.
    let notes = types(&app, dir, &["notes", "--panel", "main"]).await;
    notes.assert_successful();
    assert!(
        notes
            .output()
            .contains(r#"    /** @type {import("../_types/main/notes.js").BindingSpecs["Notes *\/ here"]} */"#),
        "{}",
        notes.output()
    );
    let text = read(&dir.join("_types/main/notes.d.ts"));
    assert!(
        text.contains(r#"readonly "Notes */ here": {"#),
        "the file keeps the title: {text}"
    );
}

#[laravel::test(app = app)]
async fn a_slug_no_types_file_can_carry_is_refused_and_a_quoted_one_pastes_whole(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    // Registered slugs: a drive prefix, a line feed and a line separator, written or checked.
    for slug in ["C:orders", "line\nbreak", "line\u{2028}separator"] {
        for check in [false, true] {
            let mut args = vec![slug, "--panel", "main"];
            if check {
                args.push("--check");
            }
            let run = types(&app, dir, &args).await;
            run.assert_exit_code(2);
            let said = format!("{}{}", run.output(), run.error_output());
            assert!(
                said.contains(&format!("The slug {slug:?} can't name a file under `_types/main/`")),
                "{slug:?} (check: {check}): {said}"
            );
        }
    }
    assert!(snapshot(dir).is_empty(), "nothing written: {:?}", snapshot(dir).keys());

    // A quote: the file is written, and the alias's import is one string literal. The SPA's kit
    // tests compile the alias line below against the file.
    let run = types(&app, dir, &["author's-notes", "--panel", "main"]).await;
    run.assert_successful();
    let text = read(&dir.join("_types/main/author's-notes.d.ts"));
    assert!(
        text.starts_with("// backroom:extension --types 'author'\\''s-notes' --panel main (ABI 1)."),
        "{text}"
    );
    matches_golden(&text, "quoted.d.ts");
    let output = run.output();
    let alias = output
        .lines()
        .find(|line| line.contains("@type {import("))
        .unwrap_or_else(|| panic!("no alias printed: {output}"))
        .trim();
    matches_golden(&format!("{alias}\n"), "quoted.alias");
    assert_eq!(
        alias,
        r#"/** @type {import("../_types/main/author's-notes.js").BindingSpecs["Notes"]} */"#
    );
}

#[laravel::test(app = app)]
async fn the_file_is_the_same_whatever_the_declaration_order(app: Application) {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir = temp.path();
    types(&app, dir, &["ab"]).await.assert_successful();
    let first = read(&dir.join("_types/main/ab.d.ts"));
    types(&app, dir, &["ab"]).await.assert_successful();
    assert_eq!(
        read(&dir.join("_types/main/ab.d.ts")),
        first,
        "two runs, the same bytes"
    );
    types(&app, dir, &["ba"]).await.assert_successful();
    let swapped = read(&dir.join("_types/main/ba.d.ts"));
    // Only the slug differs between the two files.
    assert_eq!(
        swapped.replace("--types ba ", "--types ab ").replace("`ba`", "`ab`"),
        first
    );
    assert!(
        first.ends_with("}\n") || first.ends_with("]\n") || first.ends_with(">\n"),
        "{first}"
    );
    // A create screen alone: no merged map, which only one element on both forms needs.
    assert!(
        first.contains("export type CreateSpec") && !first.contains("FormFields"),
        "{first}"
    );
}
