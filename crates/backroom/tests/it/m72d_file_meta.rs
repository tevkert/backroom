//! A file field's stored name and size (`.store_original_name(..)`, `.store_size(..)`): the
//! server fills both from the upload a write attaches and clears both with the file, a dry run
//! shows them, `before_save` sees them, nobody else writes them, and only callers who read the
//! file read them.

use crate::common;
use crate::m17_files_fixtures as fx;

use backroom::prelude::*;
use backroom::schema::{FieldDef, FieldType};
use laravel::db::col;
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

/// The resources the requests use (the boot cases below are their own modules).
mod live {
    use super::*;

    /// An optional attachment, hidden (and cleared) while the document is a link.
    #[model(table = "m72d_documents")]
    #[derive(Admin)]
    pub struct Document {
        pub id: i64,
        pub title: String,
        pub linked: bool,
        pub attachment: Option<String>,
        pub attachment_name: Option<String>,
        pub attachment_size: Option<i64>,
    }

    #[backroom::resource]
    impl ModelResource for Document {
        fn fields(f: &mut Fields<Self>) {
            f.field(Document::attachment)
                .file(Accept::PDF)
                .read_roles(["admin"])
                .human_only()
                .visible_when(field(Document::linked).eq(false))
                .clear_when_hidden()
                .store_original_name(Document::attachment_name)
                .store_size(Document::attachment_size);
            // Create allows 20 characters and update 12: each write takes its own tightest cap,
            // whatever order the rules came in.
            f.field(Document::attachment_name)
                .create_rules(rules![max_length(30)])
                .rules(rules![max_length(20)])
                .update_rules(rules![max_length(12)]);
            f.field(Document::linked).write_roles(["admin"]).human_only();
            f.field(Document::id);
            f.field(Document::title);
            // Reads the stored name, so it is read where the file is.
            f.computed(
                "shown_name",
                (Document::attachment_name,),
                |(name,): (Option<String>,)| name.unwrap_or_default(),
            )
            .show_on_index();
        }

        fn policy() -> Policy<Self> {
            Policy::admins().allow(["viewer"], Ops::READ)
        }

        async fn before_save(_ctx: &AdminContext, save: &mut Save<'_, Self>) -> backroom::Result<()> {
            match save.get(Document::title).as_deref() {
                Some("probe") => {
                    let name = save.get(Document::attachment_name).flatten().unwrap_or_default();
                    let size = save.get(Document::attachment_size).flatten().unwrap_or_default();
                    save.set(Document::title, format!("seen {name} {size}"));
                }
                Some("spoof") => save.set(Document::attachment_name, Some("forged.pdf".to_owned())),
                _ => {}
            }
            Ok(())
        }
    }

    /// Another resource over the documents that declares none of the file's columns: the
    /// documents own them, so it leaves them out.
    #[model(table = "m72d_documents")]
    #[derive(Admin)]
    pub struct Mirror {
        pub id: i64,
        pub title: String,
        pub attachment: Option<String>,
        pub attachment_name: Option<String>,
        pub attachment_size: Option<i64>,
        pub deleted_at: Option<Timestamp>,
    }

    #[backroom::resource]
    impl ModelResource for Mirror {
        fn options(o: &mut Options<Self>) {
            o.import(|_| {});
        }
    }

    /// A mirror that deletes for good (the other one moves to trash).
    #[model(table = "m72d_documents")]
    #[derive(Admin)]
    pub struct HardMirror {
        pub id: i64,
        pub title: String,
    }

    #[backroom::resource]
    impl ModelResource for HardMirror {
        fn options(o: &mut Options<Self>) {
            o.slug("hard-mirrors");
        }
    }

    /// A mirror whose name for the stored name differs only in case: it is still the documents'.
    #[model(table = "m72d_documents")]
    #[derive(Admin)]
    pub struct CasedMirror {
        pub id: i64,
        pub title: String,
        #[column("ATTACHMENT_NAME")]
        pub attachment_name: Option<String>,
    }

    #[backroom::resource]
    impl ModelResource for CasedMirror {
        fn options(o: &mut Options<Self>) {
            o.slug("cased-mirrors");
        }
    }

    /// A mirror of the sealed documents, whose files stay when a record goes.
    #[model(table = "m72d_sealed")]
    #[derive(Admin)]
    pub struct SealedMirror {
        pub id: i64,
        pub title: String,
    }

    #[backroom::resource]
    impl ModelResource for SealedMirror {
        fn options(o: &mut Options<Self>) {
            o.slug("sealed-mirrors");
        }
    }

    /// A redacted file: its stored name and size are redacted in the audit too.
    #[model(table = "m72d_sealed")]
    #[derive(Admin)]
    pub struct Sealed {
        pub id: i64,
        pub title: String,
        pub attachment: Option<String>,
        pub attachment_name: Option<String>,
        pub attachment_size: Option<i64>,
    }

    #[backroom::resource]
    impl ModelResource for Sealed {
        fn options(o: &mut Options<Self>) {
            o.slug("sealed-documents");
        }

        fn fields(f: &mut Fields<Self>) {
            f.field(Sealed::attachment)
                .file(Accept::PDF)
                .redact()
                .keep_files()
                .store_original_name(Sealed::attachment_name)
                .store_size(Sealed::attachment_size);
        }
    }

    /// A required file: its stored name and size are filled on every create.
    #[model(table = "m72d_contracts")]
    #[derive(Admin)]
    pub struct Contract {
        pub id: i64,
        pub title: String,
        pub contract: String,
        pub contract_name: String,
        pub contract_size: i64,
    }

    #[backroom::resource]
    impl ModelResource for Contract {
        fn fields(f: &mut Fields<Self>) {
            f.field(Contract::contract)
                .file(Accept::PDF)
                .store_original_name(Contract::contract_name)
                .store_size(Contract::contract_size);
        }
    }
}

fn app() -> Application {
    common::configure_with(
        common::panel()
            .discover(concat!(module_path!(), "::live"))
            .uploads(|u| u),
    )
    .create()
}

async fn admin(app: &Application) -> String {
    common::token(app, "user:admin", ActorKind::Human, &["admin"]).await
}

/// Uploads `bytes` as `name` for `resource`'s `field`: the token.
async fn upload(app: &Application, token: &str, resource: &str, field: &str, name: &str, bytes: &[u8]) -> String {
    let response = fx::post(app, token, fx::upload_form(resource, field, name, bytes)).await;
    response.assert_status(201);
    response.json()["upload"].as_str().expect("a token").to_owned()
}

async fn send(app: &Application, token: &str, method: &str, path: &str, body: Value) -> TestResponse {
    let url = format!("{API}{path}");
    match method {
        "post" => app.post(url).token(token).json(body).await,
        _ => app.patch(url).token(token).json(body).await,
    }
}

/// Document `id`'s stored name and size, as stored.
async fn stored(app: &Application, id: i64) -> (Option<String>, Option<i64>) {
    app.scope(async move || {
        let rows = laravel::db::table("m72d_documents")
            .select(["attachment_name", "attachment_size"])
            .filter(col("id").eq(id))
            .into_query()
            .select()
            .await?;
        let row = rows.first().expect("the row");
        Ok::<_, laravel::Error>((row.try_get::<Option<String>>(0)?, row.try_get::<Option<i64>>(1)?))
    })
    .await
    .expect("stored")
}

/// A document with `name` attached: its id.
async fn attached(app: &Application, token: &str, name: &str, bytes: &[u8]) -> i64 {
    let upload = upload(app, token, "documents", "attachment", name, bytes).await;
    let created = send(
        app,
        token,
        "post",
        "/resources/documents",
        json!({ "title": "Doc", "linked": false, "attachment": { "upload": upload } }),
    )
    .await;
    created.assert_status(201);
    created.json()["data"]["id"].as_i64().expect("an id")
}

/// Attach, replace, leave out, clear, and clear while hidden.
#[laravel::test(app = app)]
async fn the_stored_name_and_size_follow_the_file(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let pdf = fx::pdf();
    let id = attached(&app, &token, "dir/Q3 report final.pdf", &pdf).await;
    // The last segment; it fits the 20 characters a create allows.
    assert_eq!(
        stored(&app, id).await,
        (Some("Q3 report final.pdf".to_owned()), Some(pdf.len() as i64))
    );

    let mut bigger = fx::pdf();
    bigger.extend(std::iter::repeat_n(b'%', 100));
    let replacement = upload(&app, &token, "documents", "attachment", "v2.pdf", &bigger).await;
    send(
        &app,
        &token,
        "patch",
        &format!("/resources/documents/records/{id}"),
        json!({ "attachment": { "upload": replacement } }),
    )
    .await
    .assert_ok();
    assert_eq!(
        stored(&app, id).await,
        (Some("v2.pdf".to_owned()), Some(bigger.len() as i64))
    );

    send(
        &app,
        &token,
        "patch",
        &format!("/resources/documents/records/{id}"),
        json!({ "title": "Renamed" }),
    )
    .await
    .assert_ok();
    assert_eq!(
        stored(&app, id).await,
        (Some("v2.pdf".to_owned()), Some(bigger.len() as i64))
    );

    send(
        &app,
        &token,
        "patch",
        &format!("/resources/documents/records/{id}"),
        json!({ "attachment": null }),
    )
    .await
    .assert_ok();
    assert_eq!(stored(&app, id).await, (None, None));

    let hidden = attached(&app, &token, "hidden.pdf", &pdf).await;
    send(
        &app,
        &token,
        "patch",
        &format!("/resources/documents/records/{hidden}"),
        json!({ "linked": true }),
    )
    .await
    .assert_ok();
    assert_eq!(stored(&app, hidden).await, (None, None));
}

/// A storage key sent as a string is refused, and nothing changes.
#[laravel::test(app = app)]
async fn a_raw_key_is_refused(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let pdf = fx::pdf();
    let id = attached(&app, &token, "kept.pdf", &pdf).await;
    let raw = send(
        &app,
        &token,
        "patch",
        &format!("/resources/documents/records/{id}"),
        json!({ "attachment": "uploads/elsewhere.pdf" }),
    )
    .await;
    raw.assert_status(422);
    assert_eq!(
        stored(&app, id).await,
        (Some("kept.pdf".to_owned()), Some(pdf.len() as i64))
    );
}

/// Nobody sends them: not on create, not on update.
#[laravel::test(app = app)]
async fn a_caller_cant_set_them(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let pdf = fx::pdf();
    let id = attached(&app, &token, "real.pdf", &pdf).await;
    for (name, value) in [("attachment_name", json!("forged.pdf")), ("attachment_size", json!(1))] {
        let body = json!({ name: value });
        let refused = send(
            &app,
            &token,
            "patch",
            &format!("/resources/documents/records/{id}"),
            body.clone(),
        )
        .await;
        assert_eq!(refused.status(), 403, "{body}: {}", refused.text());
        let create = json!({ "title": "New", "linked": true, name: value });
        let refused = send(&app, &token, "post", "/resources/documents", create).await;
        assert_eq!(refused.status(), 403, "{body}: {}", refused.text());
    }
    assert_eq!(
        stored(&app, id).await,
        (Some("real.pdf".to_owned()), Some(pdf.len() as i64))
    );
    let schema = app.get(format!("{API}/schema")).token(&token).await.json();
    let documents = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "documents")
        .cloned()
        .expect("documents");
    for name in ["attachment_name", "attachment_size"] {
        let field = documents["fields"]
            .as_array()
            .expect("fields")
            .iter()
            .find(|field| field["x-admin"]["name"] == name)
            .cloned()
            .expect("the field");
        assert_eq!(field["x-admin"]["writable"], false, "{name}: {field}");
    }
}

/// A dry run shows the stored name and size the upload would set, as the server's, and writes
/// nothing; a dry run that clears the file shows them cleared.
#[laravel::test(app = app)]
async fn a_dry_run_shows_them_and_fills_nothing(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let pdf = fx::pdf();
    let id = attached(&app, &token, "first.pdf", &pdf).await;
    let next = upload(&app, &token, "documents", "attachment", "second.pdf", &fx::pdf()[..300]).await;
    let dry = send(
        &app,
        &token,
        "patch",
        &format!("/resources/documents/records/{id}/dry-run"),
        json!({ "attachment": { "upload": next } }),
    )
    .await;
    dry.assert_ok();
    let changes = dry.json()["changes"].as_array().cloned().expect("changes");
    let change = |name: &str| {
        changes
            .iter()
            .find(|change| change["field"] == name)
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(change("attachment_name")["after"], "second.pdf", "{changes:?}");
    assert_eq!(change("attachment_name")["origin"], "server", "{changes:?}");
    assert_eq!(change("attachment_size")["after"], 300, "{changes:?}");
    assert_eq!(change("attachment_size")["origin"], "server", "{changes:?}");
    assert_eq!(
        stored(&app, id).await,
        (Some("first.pdf".to_owned()), Some(pdf.len() as i64))
    );

    let clearing = send(
        &app,
        &token,
        "patch",
        &format!("/resources/documents/records/{id}/dry-run"),
        json!({ "attachment": null }),
    )
    .await;
    clearing.assert_ok();
    let changes = clearing.json()["changes"].as_array().cloned().expect("changes");
    assert!(
        changes
            .iter()
            .any(|change| change["field"] == "attachment_name" && change["after"].is_null()),
        "{changes:?}"
    );
    assert_eq!(
        stored(&app, id).await,
        (Some("first.pdf".to_owned()), Some(pdf.len() as i64))
    );
}

/// `before_save` sees them, and may not set them.
#[laravel::test(app = app)]
async fn before_save_sees_them_and_cant_set_them(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let pdf = fx::pdf();
    let probe = upload(&app, &token, "documents", "attachment", "seen.pdf", &pdf).await;
    let created = send(
        &app,
        &token,
        "post",
        "/resources/documents",
        json!({ "title": "probe", "linked": false, "attachment": { "upload": probe } }),
    )
    .await;
    created.assert_status(201);
    assert_eq!(created.json()["data"]["title"], format!("seen seen.pdf {}", pdf.len()));

    let id = attached(&app, &token, "real.pdf", &pdf).await;
    let spoofed = send(
        &app,
        &token,
        "patch",
        &format!("/resources/documents/records/{id}"),
        json!({ "title": "spoof" }),
    )
    .await;
    assert_eq!(spoofed.status(), 500, "{}", spoofed.text());
    assert_eq!(
        stored(&app, id).await,
        (Some("real.pdf".to_owned()), Some(pdf.len() as i64))
    );
}

/// A caller who can't read the file can't read its name or size either: not in rows, not as a
/// column, not as a sort.
#[laravel::test(app = app)]
async fn they_are_read_only_where_the_file_is(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let id = attached(&app, &token, "secret.pdf", &fx::pdf()).await;
    let viewer = common::token(&app, "user:viewer", ActorKind::Human, &["viewer"]).await;
    let row = app
        .get(format!("{API}/resources/documents/records/{id}"))
        .token(&viewer)
        .await;
    row.assert_ok();
    let data = &row.json()["data"];
    for name in ["attachment", "attachment_name", "attachment_size"] {
        assert!(data.get(name).is_none(), "{name}: {data}");
    }
    for query in [
        "fields=title,attachment_name",
        "sort=attachment_size",
        "filter[attachment_size][gt]=1",
    ] {
        let refused = app
            .get(format!("{API}/resources/documents?{query}"))
            .token(&viewer)
            .await;
        assert!(refused.status().is_client_error(), "{query}: {}", refused.text());
    }
    let mine = app
        .get(format!("{API}/resources/documents/records/{id}"))
        .token(&token)
        .await
        .json();
    assert_eq!(mine["data"]["attachment_name"], "secret.pdf");
}

/// A required file's non-null columns don't block creates: every create fills them.
#[laravel::test(app = app)]
async fn a_required_files_columns_are_filled_on_create(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let schema = app.get(format!("{API}/schema")).token(&token).await.json();
    let contracts = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "contracts")
        .cloned()
        .expect("contracts");
    assert_eq!(contracts["abilities"]["create"], true, "{contracts}");
    let pdf = fx::pdf();
    let token_ = upload(&app, &token, "contracts", "contract", "signed.pdf", &pdf).await;
    let created = send(
        &app,
        &token,
        "post",
        "/resources/contracts",
        json!({ "title": "Lease", "contract": { "upload": token_ } }),
    )
    .await;
    created.assert_status(201);
    assert_eq!(created.json()["data"]["contract_name"], "signed.pdf");
    assert_eq!(created.json()["data"]["contract_size"], pdf.len());
}

// --- boot refusals --------------------------------------------------------------------------------

macro_rules! case {
    ($module:ident, |$o:ident| $options:block, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use super::*;

            #[model(table = "m72d_documents")]
            #[derive(Admin)]
            pub struct Row {
                pub id: i64,
                pub title: String,
                pub attachment: Option<String>,
                pub attachment_name: Option<String>,
                pub attachment_size: Option<i64>,
                pub contract_name: String,
                pub contract_size: Option<i32>,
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
        case!($module, |o| {}, |$f| $fields);
    };
}

case!(fine, |f| {
    f.field(Row::attachment)
        .file(Accept::PDF)
        .store_original_name(Row::attachment_name)
        .store_size(Row::contract_size);
});
case!(own, |f| {
    f.field(Row::attachment)
        .file(Accept::PDF)
        .store_original_name(Row::attachment);
});
case!(both, |f| {
    f.field(Row::attachment)
        .file(Accept::PDF)
        .store_original_name(Row::attachment_name)
        .store_size(Row::attachment_size);
    f.field(Row::title)
        .file(Accept::PDF)
        .store_original_name(Row::attachment_name);
});
case!(kind, |f| {
    f.field(Row::attachment)
        .file(Accept::PDF)
        .store_original_name(Row::attachment_name);
    f.field(Row::attachment_name).file(Accept::PDF);
});
case!(range, |f| {
    f.field(Row::attachment)
        .file(Accept::PDF)
        .max_size(2 * GiB)
        .store_size(Row::contract_size);
});
case!(nullable, |f| {
    f.field(Row::attachment)
        .file(Accept::PDF)
        .store_original_name(Row::contract_name);
});
case!(writable, |f| {
    f.field(Row::attachment)
        .file(Accept::PDF)
        .store_size(Row::attachment_size);
    f.field(Row::attachment_size).writable();
});
case!(default, |f| {
    f.field(Row::attachment)
        .file(Accept::PDF)
        .store_original_name(Row::attachment_name);
    f.field(Row::attachment_name).default("x");
});
case!(removed, |f| {
    f.field(Row::attachment)
        .file(Accept::PDF)
        .store_size(Row::attachment_size);
    f.remove(Row::attachment_size);
});
case!(not_a_file, |f| {
    f.field(Row::attachment).store_size(Row::attachment_size);
});
case!(
    imported,
    |o| {
        o.import(|i| {
            i.columns((Row::title, Row::attachment_name));
        });
    },
    |f| {
        f.field(Row::attachment)
            .file(Accept::PDF)
            .store_original_name(Row::attachment_name);
    }
);

case!(name_rules, |f| {
    f.field(Row::attachment)
        .file(Accept::PDF)
        .store_original_name(Row::attachment_name);
    f.field(Row::attachment_name).rules(rules![min_length(3)]);
});
case!(size_rules, |f| {
    f.field(Row::attachment)
        .file(Accept::PDF)
        .store_size(Row::attachment_size);
    f.field(Row::attachment_size).rules(rules![min(1)]);
});

/// A non-null file column whose stored name is non-null too: refused unless every create
/// attaches the file.
macro_rules! paper {
    ($module:ident, $($default:meta)?, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use super::*;

            #[model(table = "m72d_documents")]
            #[derive(Admin)]
            pub struct Paper {
                pub id: i64,
                pub title: String,
                pub linked: bool,
                $(#[$default])?
                pub contract: String,
                pub contract_name: String,
            }

            #[backroom::resource]
            impl ModelResource for Paper {
                fn fields($f: &mut Fields<Self>) $fields
            }
        }
    };
}

paper!(attached_always, , |f| {
    f.field(Paper::contract)
        .file(Accept::PDF)
        .store_original_name(Paper::contract_name);
});
paper!(defaulted, default, |f| {
    f.field(Paper::contract)
        .file(Accept::PDF)
        .store_original_name(Paper::contract_name);
});
paper!(optional, , |f| {
    f.field(Paper::contract)
        .file(Accept::PDF)
        .required(false)
        .store_original_name(Paper::contract_name);
});
paper!(conditional, , |f| {
    f.field(Paper::contract)
        .file(Accept::PDF)
        .required_when(field(Paper::linked).eq(false))
        .store_original_name(Paper::contract_name);
});

/// An owner binding the documents' file, and another resource over the same table (named
/// `$table`, its stored name's column marked `$attr`) that declares what `$fields` and `$options`
/// give it.
macro_rules! over {
    ($module:ident, |$o:ident| $options:block, |$f:ident| $fields:block) => {
        over!($module, "m72d_documents", [], |$o| $options, |$f| $fields);
    };
    ($module:ident, $table:tt, [$($attr:tt)*], |$o:ident| $options:block, |$f:ident| $fields:block) => {
        mod $module {
            #[allow(unused_imports)]
            use super::*;

            #[model(table = "m72d_documents")]
            #[derive(Admin)]
            pub struct Owner {
                pub id: i64,
                pub title: String,
                pub attachment: Option<String>,
                pub attachment_name: Option<String>,
                pub attachment_size: Option<i64>,
            }

            #[backroom::resource]
            impl ModelResource for Owner {
                fn options(o: &mut Options<Self>) {
                    o.slug("owners");
                }

                fn fields(f: &mut Fields<Self>) {
                    f.field(Owner::attachment)
                        .file(Accept::PDF)
                        .store_original_name(Owner::attachment_name)
                        .store_size(Owner::attachment_size);
                }
            }

            #[model(table = $table)]
            #[derive(Admin)]
            pub struct Other {
                pub id: i64,
                pub title: String,
                pub attachment: Option<String>,
                $($attr)*
                pub attachment_name: Option<String>,
                pub attachment_size: Option<i64>,
            }

            #[backroom::resource]
            impl ModelResource for Other {
                fn options($o: &mut Options<Self>) {
                    $o.slug("others");
                    $options
                }

                #[allow(unused_variables)]
                fn fields($f: &mut Fields<Self>) $fields
            }
        }
    };
}

over!(plain, |o| {}, |f| {});
over!(qualified, "main.m72d_documents", [], |o| {}, |f| {
    f.field(Other::attachment_name).read_only();
});
over!(quoted, "MAIN.\"M72D_Documents\"", [], |o| {}, |f| {
    f.field(Other::attachment_size).read_only();
});
over!(cased, "m72d_documents", [#[column("Attachment_Name")]], |o| {}, |f| {
    f.field(Other::attachment_name).read_only();
});
over!(cased_plain, "m72d_documents", [#[column("Attachment_Name")]], |o| {}, |f| {});
over!(declared, |o| {}, |f| {
    f.field(Other::attachment_name).read_only();
});
over!(competing, |o| {}, |f| {
    f.field(Other::attachment)
        .file(Accept::PDF)
        .store_original_name(Other::attachment_name);
});
over!(stores_into, |o| {}, |f| {
    f.field(Other::title)
        .file(Accept::PDF)
        .store_size(Other::attachment_size);
});
over!(computed, |o| {}, |f| {
    f.computed("shown_name", (Other::attachment_name,), |(name,): (Option<String>,)| {
        name.unwrap_or_default()
    });
});
over!(
    imported_elsewhere,
    |o| {
        o.import(|i| {
            i.columns((Other::title, Other::attachment_name));
        });
    },
    |f| {}
);
over!(
    sorted,
    |o| {
        o.default_sort(Other::attachment_size, Direction::Asc);
    },
    |f| {}
);
over!(
    searched,
    |o| {
        o.search((Other::title, Other::attachment_name));
    },
    |f| {}
);
over!(kept, |o| {}, |f| {
    f.only((Other::title, Other::attachment));
});

/// A resource registered by hand over the documents that shows the stored name.
struct HandDocuments {
    name: &'static str,
    store: ModelStore<plain::Other>,
}

impl HandDocuments {
    /// Shows the stored name as `name`.
    fn new(name: &'static str) -> Self {
        Self {
            name,
            store: ModelStore::read_only(Self::fields(name)),
        }
    }

    fn fields(name: &str) -> Vec<FieldDef> {
        vec![
            FieldDef::new("id", FieldType::Integer).read_only(),
            FieldDef::new("title", FieldType::String),
            FieldDef::new(name, FieldType::String).nullable().read_only(),
        ]
    }
}

impl Resource for HandDocuments {
    type Store = ModelStore<plain::Other>;

    fn slug(&self) -> &'static str {
        "hand-documents"
    }
    fn label(&self) -> &'static str {
        "Hand documents"
    }
    fn plural_label(&self) -> &'static str {
        "Hand documents"
    }
    fn fields(&self) -> Vec<FieldDef> {
        Self::fields(self.name)
    }
    fn store(&self) -> &Self::Store {
        &self.store
    }
    fn access<'a>(&'a self, _ctx: &'a AdminContext, _op: Op) -> BoxFuture<'a, Result<Access, BackroomError>> {
        Box::pin(async { Ok(Access::Allow) })
    }
}

fn boot_app(panel: BackroomPanel) -> ApplicationBuilder {
    common::with_wire_contract(Application::configure())
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("APP_ENV", "testing"), ("DATABASE_URL", "sqlite::memory:")])
        .with_providers(|providers| {
            providers.add(panel);
        })
}

fn panel(case: &str) -> BackroomPanel {
    BackroomPanel::new("m72d-files").admin_roles(["admin"]).discover(case)
}

macro_rules! here {
    ($case:ident) => {
        concat!(module_path!(), "::", stringify!($case))
    };
}

#[laravel::test]
async fn bound_columns_that_cant_hold_are_boot_errors() {
    boot_app(panel(here!(fine))).create().boot().await.expect("boots");
    boot_app(panel(here!(attached_always)))
        .create()
        .boot()
        .await
        .expect("boots");
    for (case, why) in [
        (here!(own), "it is the file's own column"),
        (here!(both), "`attachment` already stores into it"),
        (here!(kind), "it isn't a string column"),
        (here!(range), "its range can't hold the field's `max_size`"),
        (here!(nullable), "the file isn't attached by every create"),
        (here!(defaulted), "the file isn't attached by every create"),
        (here!(optional), "the file isn't attached by every create"),
        (here!(conditional), "the file isn't attached by every create"),
        (here!(name_rules), "it takes only `max_length`"),
        (here!(size_rules), "it has rules"),
        (here!(writable), "only its uploads set"),
        (here!(default), "it has a default or a server value"),
        (here!(removed), "it isn't a field of the resource"),
        (here!(not_a_file), "need it to be a file field"),
        (
            here!(imported),
            "`attachment_name`, which is read-only and can't be imported",
        ),
    ] {
        let error = boot_app(panel(case)).create().boot().await.expect_err(case).to_string();
        assert!(error.contains(why), "{case}: expected `{why}` in: {error}");
    }
}

/// The resource that stores a file's name and size owns the file's column and both of theirs:
/// another resource over the table that names any of them, any way, is refused, naming both.
/// One that names none of them boots without them.
#[laravel::test]
async fn another_resource_that_names_an_owned_column_is_refused() {
    boot_app(panel(here!(plain))).create().boot().await.expect("boots");
    let owns = "but `owners` owns that column: it stores the original name or size of its file `attachment`";
    for (case, what) in [
        (
            here!(declared),
            "resource `others`: it declares the field `attachment_name`",
        ),
        (
            here!(competing),
            "resource `others`: it declares the field `attachment`",
        ),
        (
            here!(stores_into),
            "resource `others`: it stores a file's size in `attachment_size`",
        ),
        (
            here!(computed),
            "resource `others`: it computes a field from `attachment_name`",
        ),
        (
            here!(imported_elsewhere),
            "resource `others`: it imports `attachment_name`",
        ),
        (here!(sorted), "resource `others`: it sorts by `attachment_size`"),
        (here!(searched), "resource `others`: it searches `attachment_name`"),
        (here!(kept), "resource `others`: it keeps `attachment`"),
        // The same table under its schema's name, or quoted in another case.
        (
            here!(qualified),
            "resource `others`: it declares the field `attachment_name`",
        ),
        (
            here!(quoted),
            "resource `others`: it declares the field `attachment_size`",
        ),
        // The same column in another case.
        (
            here!(cased),
            "resource `others`: it declares the field `Attachment_Name`",
        ),
    ] {
        let error = boot_app(panel(case)).create().boot().await.expect_err(case).to_string();
        assert!(
            error.contains(&format!("{what}, {owns}")),
            "{case}: expected `{what}, {owns}` in: {error}"
        );
    }
    boot_app(panel(here!(cased_plain)))
        .create()
        .boot()
        .await
        .expect("boots");
    // A resource registered by hand, naming the column in any case.
    for name in ["attachment_name", "ATTACHMENT_NAME"] {
        let error = boot_app(panel(here!(plain)).resource(HandDocuments::new(name)))
            .create()
            .boot()
            .await
            .expect_err(name)
            .to_string();
        assert!(
            error.contains(&format!("`hand-documents` declares the field `{name}`, {owns}")),
            "{error}"
        );
    }
}

/// The documents' file column, stored name and size, as stored.
async fn file_columns(app: &Application, id: i64) -> Value {
    app.scope(async move || {
        let rows = laravel::db::table("m72d_documents")
            .select(["attachment", "attachment_name", "attachment_size"])
            .filter(col("id").eq(id))
            .into_query()
            .select()
            .await?;
        let row = rows.first().expect("the row");
        Ok::<_, laravel::Error>(json!([
            row.try_get::<Option<String>>(0)?,
            row.try_get::<Option<String>>(1)?,
            row.try_get::<Option<i64>>(2)?,
        ]))
    })
    .await
    .expect("stored")
}

/// A resource over the documents that names none of the file's columns leaves all three out:
/// it doesn't show, list, export, sort by, select, write, import or log them, and works for its
/// other columns.
#[laravel::test(app = app)]
async fn another_resource_leaves_the_owned_columns_out(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let id = attached(&app, &token, "real.pdf", &fx::pdf()).await;
    let before = file_columns(&app, id).await;
    assert_eq!(before[1], "real.pdf");
    let owned = ["attachment", "attachment_name", "attachment_size"];

    // Not in its schema.
    let schema = app.get(format!("{API}/schema")).token(&token).await.json();
    let mirror = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == "mirrors")
        .cloned()
        .expect("mirrors");
    let names: Vec<&str> = mirror["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter_map(|field| field["x-admin"]["name"].as_str())
        .collect();
    assert!(names.contains(&"title"), "{names:?}");
    assert!(owned.iter().all(|column| !names.contains(column)), "{names:?}");

    // Nor on its record, its list or its export, nor selectable or sortable.
    let row = app
        .get(format!("{API}/resources/mirrors/records/{id}"))
        .token(&token)
        .await;
    row.assert_ok();
    assert!(!row.text().contains("real.pdf"), "{}", row.text());
    for column in owned {
        assert!(row.json()["data"].get(column).is_none(), "{column}: {}", row.json());
        let asked = app
            .get(format!("{API}/resources/mirrors?fields=title,{column}"))
            .token(&token)
            .await;
        assert!(asked.status().is_client_error(), "{column}: {}", asked.text());
        let sorted = app
            .get(format!("{API}/resources/mirrors?sort={column}"))
            .token(&token)
            .await;
        assert!(sorted.status().is_client_error(), "{column}: {}", sorted.text());
    }
    let list = app.get(format!("{API}/resources/mirrors")).token(&token).await;
    list.assert_ok();
    assert!(!list.text().contains("real.pdf"), "{}", list.text());
    let export = app
        .get(format!("{API}/resources/mirrors/export?format=jsonl"))
        .token(&token)
        .await;
    export.assert_ok();
    assert!(export.text().contains("\"Doc\""), "{}", export.text());
    assert!(!export.text().contains("real.pdf"), "{}", export.text());

    // Its import takes none of them.
    let template = app
        .get(format!("{API}/resources/mirrors/import-template?mode=create"))
        .token(&token)
        .await;
    template.assert_ok();
    assert!(template.text().contains("title"), "{}", template.text());
    assert!(!template.text().contains("attachment"), "{}", template.text());

    // It writes none of them: not the file's column (which would leave the old name behind),
    // nor the name or size.
    for (column, value) in [
        ("attachment", json!("elsewhere.pdf")),
        ("attachment_name", json!("forged.pdf")),
        ("attachment_size", json!(1)),
    ] {
        let forged = send(
            &app,
            &token,
            "patch",
            &format!("/resources/mirrors/records/{id}"),
            json!({ column: value }),
        )
        .await;
        assert!(forged.status().is_client_error(), "{column}: {}", forged.text());
    }
    assert_eq!(file_columns(&app, id).await, before);

    // An ordinary write there still works, and its audit names none of them.
    send(
        &app,
        &token,
        "patch",
        &format!("/resources/mirrors/records/{id}"),
        json!({ "title": "Mirrored" }),
    )
    .await
    .assert_ok();
    assert_eq!(file_columns(&app, id).await, before);
    let logged: Vec<(String, String)> = app
        .scope(async || {
            let rows = laravel::db::table("backroom_audit_logs")
                .select(["event", "before", "after"])
                .filter(col("resource_slug").eq("mirrors"))
                .into_query()
                .select()
                .await?;
            rows.iter()
                .map(|row| {
                    let json = |at: usize| {
                        row.try_get::<Option<laravel::db::Json<Value>>>(at)
                            .map(|value| value.map_or(Value::Null, |laravel::db::Json(value)| value))
                    };
                    Ok((row.try_get::<String>(0)?, format!("{} {}", json(1)?, json(2)?)))
                })
                .collect::<Result<Vec<_>, laravel::Error>>()
        })
        .await
        .expect("audit rows");
    // The record's snapshots (the export's event counts rows).
    let logged: Vec<String> = logged
        .into_iter()
        .filter(|(event, _)| event == "resource.updated")
        .map(|(_, text)| text)
        .collect();
    assert!(!logged.is_empty(), "the mirror's update is logged");
    for text in &logged {
        assert!(text.contains("Mirrored"), "{text}");
        assert!(!text.contains("real.pdf") && !text.contains("attachment"), "{text}");
    }
}

/// A computed field over the stored name is read where the file is: not by a viewer or an
/// agent who can't read the file, on the record, the list or an export.
#[laravel::test(app = app)]
async fn a_computed_field_over_a_stored_name_is_read_where_the_file_is(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let id = attached(&app, &token, "secret.pdf", &fx::pdf()).await;
    let row = app
        .get(format!("{API}/resources/documents/records/{id}"))
        .token(&token)
        .await
        .json();
    assert_eq!(row["data"]["shown_name"], "secret.pdf", "the admin reads it");
    let viewer = common::token(&app, "user:viewer", ActorKind::Human, &["viewer"]).await;
    let agent = common::token(&app, "agent:reader", ActorKind::Agent, &["admin"]).await;
    for (who, caller) in [("viewer", &viewer), ("agent", &agent)] {
        let row = app
            .get(format!("{API}/resources/documents/records/{id}"))
            .token(caller)
            .await;
        row.assert_ok();
        assert!(row.json()["data"].get("shown_name").is_none(), "{who}: {}", row.json());
        let list = app.get(format!("{API}/resources/documents")).token(caller).await;
        list.assert_ok();
        assert!(
            list.json()["data"]
                .as_array()
                .expect("rows")
                .iter()
                .all(|row| row.get("shown_name").is_none()),
            "{who}: {}",
            list.json()
        );
        let asked = app
            .get(format!("{API}/resources/documents?fields=title,shown_name"))
            .token(caller)
            .await;
        assert!(asked.status().is_client_error(), "{who}: {}", asked.text());
        let export = app
            .get(format!("{API}/resources/documents/export?format=jsonl"))
            .token(caller)
            .await;
        // The default export holds the record, without the field.
        export.assert_ok();
        let text = export.text();
        assert!(text.contains(&format!("\"id\":{id}")), "{who}: {text}");
        assert!(text.contains("\"title\":\"Doc\""), "{who}: {text}");
        assert!(
            !text.contains("shown_name") && !text.contains("secret.pdf"),
            "{who}: {text}"
        );
        let asked = app
            .get(format!(
                "{API}/resources/documents/export?format=jsonl&fields=id,shown_name"
            ))
            .token(caller)
            .await;
        assert!(asked.status().is_client_error(), "{who}: {}", asked.text());
    }
}

/// The audit redacts a redacted file's stored name and size with it, on create and on replace.
#[laravel::test(app = app)]
async fn a_redacted_files_name_and_size_are_redacted_in_the_audit(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let first = upload(
        &app,
        &token,
        "sealed-documents",
        "attachment",
        "hidden-name.pdf",
        &fx::pdf(),
    )
    .await;
    let created = send(
        &app,
        &token,
        "post",
        "/resources/sealed-documents",
        json!({ "title": "Sealed", "attachment": { "upload": first } }),
    )
    .await;
    created.assert_status(201);
    let id = created.json()["data"]["id"].as_i64().expect("an id");
    let next = upload(
        &app,
        &token,
        "sealed-documents",
        "attachment",
        "other-name.pdf",
        &fx::pdf(),
    )
    .await;
    send(
        &app,
        &token,
        "patch",
        &format!("/resources/sealed-documents/records/{id}"),
        json!({ "attachment": { "upload": next } }),
    )
    .await
    .assert_ok();
    let rows: Vec<(String, Value, Value)> = app
        .scope(async || {
            let rows = laravel::db::table("backroom_audit_logs")
                .select(["event", "before", "after"])
                .filter(col("resource_slug").eq("sealed-documents"))
                .into_query()
                .select()
                .await?;
            rows.iter()
                .map(|row| {
                    let json = |at: usize| {
                        row.try_get::<Option<laravel::db::Json<Value>>>(at)
                            .map(|value| value.map_or(Value::Null, |laravel::db::Json(value)| value))
                    };
                    Ok((row.try_get::<String>(0)?, json(1)?, json(2)?))
                })
                .collect::<Result<Vec<_>, laravel::Error>>()
        })
        .await
        .expect("audit rows");
    let events: Vec<&str> = rows.iter().map(|(event, _, _)| event.as_str()).collect();
    assert!(
        events.contains(&"resource.created") && events.contains(&"resource.updated"),
        "{events:?}"
    );
    // Every row: the record's snapshots and the uploads' own events.
    for (event, before, after) in &rows {
        let text = format!("{before} {after}");
        assert!(
            !text.contains("hidden-name") && !text.contains("other-name"),
            "{event}: {text}"
        );
        for snapshot in [before, after] {
            for column in ["attachment_name", "attachment_size"] {
                if let Some(value) = snapshot.get(column) {
                    assert!(value == "[REDACTED]" || value.is_null(), "{event} {column}: {value}");
                }
            }
        }
    }
    let after = &rows
        .iter()
        .find(|(event, _, _)| event == "resource.created")
        .expect("created")
        .2;
    assert_eq!(after["attachment_name"], "[REDACTED]", "{after}");
    assert_eq!(after["attachment_size"], "[REDACTED]", "{after}");
    let uploads: Vec<&Value> = rows
        .iter()
        .filter(|(event, _, _)| event == "file.uploaded")
        .map(|(_, _, after)| after)
        .collect();
    assert_eq!(uploads.len(), 2, "{rows:?}");
    for after in uploads {
        assert_eq!(after["field"], "attachment", "{after}");
        assert_eq!(after["name"], "[REDACTED]", "{after}");
        assert_eq!(after["size"], "[REDACTED]", "{after}");
    }
}

/// An ordinary file's upload event keeps its name and size.
#[laravel::test(app = app)]
async fn an_ordinary_uploads_event_names_its_file(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let pdf = fx::pdf();
    upload(&app, &token, "documents", "attachment", "plain-name.pdf", &pdf).await;
    let rows: Vec<Value> = app
        .scope(async || {
            let rows = laravel::db::table("backroom_audit_logs")
                .select(["after"])
                .filter(col("resource_slug").eq("documents") & col("event").eq("file.uploaded"))
                .into_query()
                .select()
                .await?;
            rows.iter()
                .map(|row| {
                    row.try_get::<Option<laravel::db::Json<Value>>>(0)
                        .map(|value| value.map_or(Value::Null, |laravel::db::Json(value)| value))
                })
                .collect::<Result<Vec<_>, laravel::Error>>()
        })
        .await
        .expect("audit rows");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["name"], "plain-name.pdf", "{}", rows[0]);
    assert_eq!(rows[0]["size"], pdf.len(), "{}", rows[0]);
}

/// Each write caps the stored name by its own tightest `max_length`: create 20, update 12, a dry
/// run as the write it previews.
#[laravel::test(app = app)]
async fn the_stored_name_takes_each_writes_tightest_cap(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let pdf = fx::pdf();
    let long = "a much longer name here.pdf";
    let id = attached(&app, &token, long, &pdf).await;
    assert_eq!(stored(&app, id).await.0.as_deref(), Some("a much longer na.pdf"));

    let preview = upload(&app, &token, "documents", "attachment", long, &pdf).await;
    let dry = send(
        &app,
        &token,
        "post",
        "/resources/documents/dry-run",
        json!({ "title": "Doc", "linked": false, "attachment": { "upload": preview } }),
    )
    .await;
    dry.assert_ok();
    let after = |reply: &Value| {
        reply["changes"]
            .as_array()
            .expect("changes")
            .iter()
            .find(|change| change["field"] == "attachment_name")
            .map(|change| change["after"].clone())
            .unwrap_or(Value::Null)
    };
    assert_eq!(after(&dry.json()), "a much longer na.pdf", "{}", dry.json());

    let replace = upload(&app, &token, "documents", "attachment", long, &pdf).await;
    let dry = send(
        &app,
        &token,
        "patch",
        &format!("/resources/documents/records/{id}/dry-run"),
        json!({ "attachment": { "upload": replace.clone() } }),
    )
    .await;
    dry.assert_ok();
    assert_eq!(after(&dry.json()), "a much l.pdf", "{}", dry.json());
    send(
        &app,
        &token,
        "patch",
        &format!("/resources/documents/records/{id}"),
        json!({ "attachment": { "upload": replace } }),
    )
    .await
    .assert_ok();
    assert_eq!(stored(&app, id).await.0.as_deref(), Some("a much l.pdf"));
}

/// The names of `slug`'s fields in the schema.
async fn schema_fields(app: &Application, token: &str, slug: &str) -> Vec<String> {
    let schema = app.get(format!("{API}/schema")).token(token).await.json();
    let res = schema["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .find(|res| res["slug"] == slug)
        .cloned()
        .unwrap_or_else(|| panic!("{slug} in the schema"));
    res["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter_map(|field| field["x-admin"]["name"].as_str().map(str::to_owned))
        .collect()
}

/// A mirror whose column differs from the stored name's only in case leaves it out too.
#[laravel::test(app = app)]
async fn a_column_in_another_case_is_still_left_out(app: Application) {
    let token = admin(&app).await;
    let names = schema_fields(&app, &token, "cased-mirrors").await;
    assert!(names.iter().any(|name| name == "title"), "{names:?}");
    assert!(
        names.iter().all(|name| !name.eq_ignore_ascii_case("attachment_name")),
        "{names:?}"
    );
}

/// A hard delete or a force delete through a resource that doesn't own the row's file is
/// refused (`409`), so the upload is never left behind; the owner's own delete lets it go. A
/// mirror of a resource that keeps its files on delete deletes as that resource would.
#[laravel::test(app = app)]
async fn only_the_files_owner_deletes_its_row_for_good(app: Application) {
    let _disk = fx::fake_local(&app).await;
    let token = admin(&app).await;
    let id = attached(&app, &token, "kept.pdf", &fx::pdf()).await;
    let delete = |slug: &'static str| {
        let app = &app;
        let token = token.clone();
        async move {
            app.delete(format!("{API}/resources/{slug}/records/{id}"))
                .token(&token)
                .await
        }
    };

    // A hard delete through a mirror.
    let refused = delete("hard-mirrors").await;
    refused.assert_status(409);
    assert!(refused.text().contains("Documents"), "{}", refused.text());
    assert_eq!(file_columns(&app, id).await[1], "kept.pdf");

    // A move to trash keeps the file, so a mirror may; its force delete may not.
    let trashed = delete("mirrors").await;
    assert!(trashed.status().is_success(), "{}", trashed.text());
    let forced = app
        .post(format!("{API}/resources/mirrors/actions/@force_delete"))
        .token(&token)
        .json(json!({ "target_ids": [id.to_string()] }))
        .await;
    forced.assert_status(409);
    assert_eq!(file_columns(&app, id).await[1], "kept.pdf");

    // The owner deletes it.
    let owned = delete("documents").await;
    assert!(owned.status().is_success(), "{}", owned.text());

    // The sealed documents keep their files on delete, so their mirror deletes as they would.
    let upload = upload(&app, &token, "sealed-documents", "attachment", "sealed.pdf", &fx::pdf()).await;
    let created = send(
        &app,
        &token,
        "post",
        "/resources/sealed-documents",
        json!({ "title": "Sealed", "attachment": { "upload": upload } }),
    )
    .await;
    created.assert_status(201);
    let sealed = created.json()["data"]["id"].as_i64().expect("an id");
    let gone = app
        .delete(format!("{API}/resources/sealed-mirrors/records/{sealed}"))
        .token(&token)
        .await;
    assert!(gone.status().is_success(), "{}", gone.text());
}
