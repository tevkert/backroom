//! `Accept::ZIP` and `Accept::XLSX` classification, for an action input.

use laravel::testing::prelude::*;

use crate::m29_fixtures::{self as fx, openpyxl_xlsx, upload, xlsx, zip, zip_with_comment};

fn file_error(response: &laravel::testing::TestResponse) -> String {
    response.assert_status(422);
    response.json()["error"]["fields"]["file"][0]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[laravel::test(app = fx::app)]
async fn a_zip_is_accepted_by_its_signature_and_extension(app: Application) {
    fx::fake_local(&app).await;
    let admin = fx::admin(&app).await;
    let archive = zip(&[("prices.csv", b"sku,price\n".as_slice())]);
    let response = upload(&app, &admin, "@import.file", "Prices.ZIP", &archive).await;
    response.assert_status(201);
    assert_eq!(response.json()["type"], "application/zip", "{}", response.json());
    // An empty archive is only its end record.
    let empty = zip(&[]);
    upload(&app, &admin, "@import.file", "empty.zip", &empty)
        .await
        .assert_status(201);
}

#[laravel::test(app = fx::app)]
async fn a_zip_needs_the_zip_extension_and_a_zip_signature(app: Application) {
    fx::fake_local(&app).await;
    let admin = fx::admin(&app).await;
    let archive = zip(&[("word/document.xml", b"<w/>".as_slice())]);
    for name in ["report.docx", "tool.jar"] {
        let message = file_error(&upload(&app, &admin, "@import.file", name, &archive).await);
        assert!(!message.is_empty(), "{name}");
    }
    file_error(&upload(&app, &admin, "@import.file", "fake.zip", b"not a zip at all").await);
}

#[laravel::test(app = fx::app)]
async fn a_workbook_passes_its_directory_check(app: Application) {
    fx::fake_local(&app).await;
    let admin = fx::admin(&app).await;
    for (name, bytes) in [("book.xlsx", xlsx()), ("openpyxl.xlsx", openpyxl_xlsx())] {
        let response = upload(&app, &admin, "@import.file", name, &bytes).await;
        response.assert_status(201);
        assert_eq!(
            response.json()["type"],
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "{name}"
        );
    }
}

#[laravel::test(app = fx::app)]
async fn a_zip_named_xlsx_or_a_workbook_with_macros_is_refused(app: Application) {
    fx::fake_local(&app).await;
    let admin = fx::admin(&app).await;
    let cases = [
        ("plain zip", zip(&[("prices.csv", b"x".as_slice())])),
        ("no content types", zip(&[("xl/workbook.xml", b"<w/>".as_slice())])),
        ("no xl entry", zip(&[("[Content_Types].xml", b"<T/>".as_slice())])),
        (
            "macros",
            zip(&[
                ("[Content_Types].xml", b"<T/>".as_slice()),
                ("xl/workbook.xml", b"<w/>".as_slice()),
                ("xl/vbaProject.bin", b"\0".as_slice()),
            ]),
        ),
        ("empty archive", zip(&[])),
    ];
    for (case, bytes) in cases {
        let message = file_error(&upload(&app, &admin, "@import.file", "book.xlsx", &bytes).await);
        assert!(!message.is_empty(), "{case}");
    }
}

#[laravel::test(app = fx::app)]
async fn a_damaged_or_zip64_directory_is_refused(app: Application) {
    fx::fake_local(&app).await;
    let admin = fx::admin(&app).await;
    let good = xlsx();
    let eocd = good.len() - 22;

    // ZIP64: the entry count saturated.
    let mut saturated = good.clone();
    saturated[eocd + 8..eocd + 12].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    // A split archive.
    let mut split = good.clone();
    split[eocd + 4..eocd + 6].copy_from_slice(&1_u16.to_le_bytes());
    // Entries on this disk differ from the total.
    let mut uneven = good.clone();
    uneven[eocd + 8..eocd + 10].copy_from_slice(&1_u16.to_le_bytes());
    // A directory offset past the record.
    let mut beyond = good.clone();
    beyond[eocd + 16..eocd + 20].copy_from_slice(&u32::MAX.wrapping_sub(1).to_le_bytes());
    // A name length that runs past the directory.
    let mut long_name = good.clone();
    let directory = usize::try_from(u32::from_le_bytes(good[eocd + 16..eocd + 20].try_into().unwrap())).unwrap();
    long_name[directory + 28..directory + 30].copy_from_slice(&u16::MAX.to_le_bytes());
    // A directory header without its signature.
    let mut unsigned = good.clone();
    unsigned[directory..directory + 4].copy_from_slice(b"PK\x09\x09");
    // A trailing byte: the end record no longer ends the file.
    let mut trailing = good.clone();
    trailing.push(0);

    for (case, bytes) in [
        ("saturated", saturated),
        ("split", split),
        ("uneven", uneven),
        ("beyond", beyond),
        ("long name", long_name),
        ("unsigned", unsigned),
        ("trailing", trailing),
    ] {
        let message = file_error(&upload(&app, &admin, "@import.file", "book.xlsx", &bytes).await);
        assert!(!message.is_empty(), "{case}");
    }

    // An archive comment is skipped to the record it belongs to.
    let entries = [
        ("[Content_Types].xml", b"<T/>".as_slice()),
        ("xl/workbook.xml", b"<w/>".as_slice()),
    ];
    upload(
        &app,
        &admin,
        "@import.file",
        "book.xlsx",
        &zip_with_comment(&entries, b"made by hand"),
    )
    .await
    .assert_status(201);
    // A comment that ends in a record of its own: the last record (as readers find it) names an
    // empty archive, so the file is refused, never read from the earlier record.
    let mut fake = b"PK\x05\x06".to_vec();
    fake.extend_from_slice(&[0; 18]);
    file_error(
        &upload(
            &app,
            &admin,
            "@import.file",
            "book.xlsx",
            &zip_with_comment(&entries, &fake),
        )
        .await,
    );
}

#[laravel::test(app = fx::app)]
async fn a_directory_over_4096_entries_is_refused(app: Application) {
    fx::fake_local(&app).await;
    let admin = fx::admin(&app).await;
    let names: Vec<String> = (0..4096).map(|n| format!("xl/{n}")).collect();
    let mut entries: Vec<(&str, &[u8])> = vec![("[Content_Types].xml", b"<T/>".as_slice())];
    entries.extend(names.iter().map(|name| (name.as_str(), b"".as_slice())));
    let bytes = zip(&entries);
    file_error(&upload(&app, &admin, "@import.file", "big.xlsx", &bytes).await);
}

#[laravel::test(app = fx::app)]
async fn text_never_falls_back_for_a_zip(app: Application) {
    fx::fake_local(&app).await;
    let admin = fx::admin(&app).await;
    // A CSV still passes; a zip named `.csv` doesn't.
    upload(&app, &admin, "@import.file", "prices.csv", b"sku,price\nA,1\n")
        .await
        .assert_status(201);
    let archive = zip(&[("prices.csv", b"x".as_slice())]);
    file_error(&upload(&app, &admin, "@import.file", "prices.csv", &archive).await);
}
