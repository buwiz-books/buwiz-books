use std::io::{Cursor, Write};

use app::migration::file_import::parse_qbo_export;
use app::migration::snapshot_import::{MigrationSnapshotImportInput, MigrationSnapshotImportService};
use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::json;
use zip::write::SimpleFileOptions;

async fn create_user(email: &str) -> User {
    let password = Password::from("MigrationImport!2026");
    create!(User {
        name: "Migration Owner",
        email,
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await
    .expect("create user")
}

async fn workspace(app: &Application, slug: &str) -> (Uuid, User) {
    let user = create_user(&format!("{slug}@example.com")).await;
    let response = app
        .post("/workspaces")
        .acting_as(&user)
        .json(json!({
            "name": slug,
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
            "blank_for_migration": true,
        }))
        .await;
    response.assert_status(201);
    let workspace_id = response.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
    (workspace_id, user)
}

fn zip_files(files: Vec<(&str, Vec<u8>)>) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in files {
            writer.start_file(name, options).expect("start zip file");
            writer.write_all(&bytes).expect("write zip file");
        }
        writer.finish().expect("finish zip");
    }
    cursor.into_inner()
}

fn tamper_second_workbook_member_name(mut bytes: Vec<u8>) -> Vec<u8> {
    let needle = b"xl/workbook.xmL";
    let positions = bytes
        .windows(needle.len())
        .enumerate()
        .filter_map(|(index, window)| (window == needle).then_some(index))
        .collect::<Vec<_>>();
    assert_eq!(
        positions.len(),
        2,
        "test ZIP must contain local and central second-workbook names"
    );
    for position in positions {
        bytes[position + needle.len() - 1] = b'l';
    }
    bytes
}

fn numeric_xlsx_money_fixture(amount_xml: &str) -> Vec<u8> {
    numeric_xlsx_money_fixture_with_suffix(amount_xml, "")
}

fn numeric_xlsx_money_fixture_with_suffix(amount_xml: &str, suffix: &str) -> Vec<u8> {
    let cell = format!(r#"<c r="C2"><v>{amount_xml}</v></c>"#);
    numeric_xlsx_money_zip(numeric_xlsx_sheet_with_cell(&cell, suffix))
}

fn numeric_xlsx_sheet_with_cell(cell: &str, suffix: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1">{}{}{}</row><row r="2">{}{}{}</row></sheetData>{suffix}</worksheet>"#,
        xlsx_cell("A", 1, "date"),
        xlsx_cell("B", 1, "description"),
        xlsx_cell("C", 1, "amount"),
        xlsx_cell("A", 2, "2026-11-01"),
        xlsx_cell("B", 2, "large exact money"),
        cell,
    )
}

fn numeric_xlsx_money_zip(sheet: String) -> Vec<u8> {
    zip_files(vec![
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.to_vec(),
        ),
        (
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec(),
        ),
        (
            "xl/workbook.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_vec(),
        ),
        ("xl/worksheets/sheet1.xml", sheet.into_bytes()),
    ])
}

fn workbook_metadata_probe_fixture(workbook_xml: &str, relationships_xml: &str) -> Vec<u8> {
    let sheet = |amount: &str, label: &str| {
        let cell = format!(r#"<c r="C2"><v>{amount}</v></c>"#);
        numeric_xlsx_sheet_with_cell(&cell, "").replace("large exact money", label)
    };
    zip_files(vec![
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.to_vec(),
        ),
        (
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec(),
        ),
        ("xl/workbook.xml", workbook_xml.as_bytes().to_vec()),
        ("xl/_rels/workbook.xml.rels", relationships_xml.as_bytes().to_vec()),
        ("xl/worksheets/sheet1.xml", sheet("1234.12345678", "real sheet").into_bytes()),
        ("xl/worksheets/sheet2.xml", sheet("1", "poison sheet").into_bytes()),
    ])
}

fn package_root_probe_fixture(package_relationships_xml: &str) -> Vec<u8> {
    let sheet = |amount: &str, label: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1">{}{}{}</row><row r="2">{}{}<c r="C2"><v>{amount}</v></c></row></sheetData></worksheet>"#,
            xlsx_cell("A", 1, "date"),
            xlsx_cell("B", 1, "description"),
            xlsx_cell("C", 1, "amount"),
            xlsx_cell("A", 2, "2026-11-01"),
            xlsx_cell("B", 2, label),
        )
    };
    let workbook = br#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec();
    zip_files(vec![
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/workbook2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/scanner.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/worksheets/actual.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.to_vec(),
        ),
        ("_rels/.rels", package_relationships_xml.as_bytes().to_vec()),
        ("xl/workbook.xml", workbook.clone()),
        ("xl/workbook2.xml", workbook),
        (
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/scanner.xml"/></Relationships>"#.to_vec(),
        ),
        (
            "xl/_rels/workbook2.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/actual.xml"/></Relationships>"#.to_vec(),
        ),
        ("xl/worksheets/scanner.xml", sheet("1234.12345678", "scanner workbook").into_bytes()),
        ("xl/worksheets/actual.xml", sheet("1", "actual workbook").into_bytes()),
    ])
}

fn content_types_probe_fixture(content_types_xml: Option<&str>) -> Vec<u8> {
    let sheet = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1">{}{}{}</row><row r="2">{}{}<c r="C2"><v>77.12345678</v></c></row></sheetData></worksheet>"#,
        xlsx_cell("A", 1, "date"),
        xlsx_cell("B", 1, "description"),
        xlsx_cell("C", 1, "amount"),
        xlsx_cell("A", 2, "2026-11-01"),
        xlsx_cell("B", 2, "content type probe"),
    );
    let mut files = Vec::new();
    if let Some(content_types_xml) = content_types_xml {
        files.push(("[Content_Types].xml", content_types_xml.as_bytes().to_vec()));
    }
    files.extend([
        (
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec(),
        ),
        (
            "xl/workbook.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_vec(),
        ),
        ("xl/worksheets/sheet1.xml", sheet.into_bytes()),
    ]);
    zip_files(files)
}

fn simple_xlsx_fixture(
    package_target: &str,
    workbook_path: &str,
    workbook_rels_path: &str,
    worksheet_target: &str,
    worksheet_path: &str,
    content_types_xml: &str,
) -> Vec<u8> {
    let sheet = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1">{}{}{}</row><row r="2">{}{}<c r="C2"><v>77.12345678</v></c></row></sheetData></worksheet>"#,
        xlsx_cell("A", 1, "date"),
        xlsx_cell("B", 1, "description"),
        xlsx_cell("C", 1, "amount"),
        xlsx_cell("A", 2, "2026-11-01"),
        xlsx_cell("B", 2, "nonstandard package probe"),
    );
    zip_files(vec![
        ("[Content_Types].xml", content_types_xml.as_bytes().to_vec()),
        (
            "_rels/.rels",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="{package_target}"/></Relationships>"#
            )
            .into_bytes(),
        ),
        (
            workbook_path,
            br#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec(),
        ),
        (
            workbook_rels_path,
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="{worksheet_target}"/></Relationships>"#
            )
            .into_bytes(),
        ),
        (worksheet_path, sheet.into_bytes()),
    ])
}

fn valid_content_types(workbook_part: &str, worksheet_part: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/{workbook_part}" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/{worksheet_part}" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#
    )
}

fn shared_strings_probe_fixture(
    shared_target: Option<&str>,
    include_conventional: bool,
    include_custom: bool,
    correct_content_type: bool,
) -> Vec<u8> {
    let shared_strings = |description: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="5" uniqueCount="5"><si><t>date</t></si><si><t>description</t></si><si><t>amount</t></si><si><t>2026-11-01</t></si><si><t>{description}</t></si></sst>"#
        )
    };
    let shared_cell =
        |column: &str, row: usize, index: usize| format!("<c r=\"{column}{row}\" t=\"s\"><v>{index}</v></c>");
    let sheet = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1">{}{}{}</row><row r="2">{}{}<c r="C2"><v>55.12345678</v></c></row></sheetData></worksheet>"#,
        shared_cell("A", 1, 0),
        shared_cell("B", 1, 1),
        shared_cell("C", 1, 2),
        shared_cell("A", 2, 3),
        shared_cell("B", 2, 4),
    );
    let shared_type = if correct_content_type {
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"
    } else {
        "application/xml"
    };
    let mut shared_overrides = String::new();
    if include_conventional {
        shared_overrides.push_str(&format!(
            r#"<Override PartName="/xl/sharedStrings.xml" ContentType="{shared_type}"/>"#
        ));
    }
    if include_custom {
        shared_overrides.push_str(
            r#"<Override PartName="/xl/actualSharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>"#,
        );
    }
    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>{shared_overrides}</Types>"#
    );
    let shared_relationship = shared_target
        .map(|target| {
            format!(
                r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="{target}"/>"#
            )
        })
        .unwrap_or_default();
    let mut files = vec![
        ("[Content_Types].xml", content_types.into_bytes()),
        (
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec(),
        ),
        (
            "xl/workbook.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>{shared_relationship}</Relationships>"#
            )
            .into_bytes(),
        ),
        ("xl/worksheets/sheet1.xml", sheet.into_bytes()),
    ];
    if include_conventional {
        files.push((
            "xl/sharedStrings.xml",
            shared_strings("relationship shared string").into_bytes(),
        ));
    }
    if include_custom {
        files.push((
            "xl/actualSharedStrings.xml",
            shared_strings("custom shared string").into_bytes(),
        ));
    }
    zip_files(files)
}

fn auxiliary_identity_fixture(
    extra_relationships: &str,
    extra_overrides: &str,
    extra_files: Vec<(&str, Vec<u8>)>,
) -> Vec<u8> {
    let sheet = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1">{}{}{}</row><row r="2">{}{}<c r="C2"><v>77.12345678</v></c></row></sheetData></worksheet>"#,
        xlsx_cell("A", 1, "date"),
        xlsx_cell("B", 1, "description"),
        xlsx_cell("C", 1, "amount"),
        xlsx_cell("A", 2, "2026-11-01"),
        xlsx_cell("B", 2, "auxiliary identity probe"),
    );
    let content_types = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>{extra_overrides}</Types>"#
    );
    let mut files = vec![
        ("[Content_Types].xml", content_types.into_bytes()),
        (
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec(),
        ),
        (
            "xl/workbook.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>{extra_relationships}</Relationships>"#
            )
            .into_bytes(),
        ),
        ("xl/worksheets/sheet1.xml", sheet.into_bytes()),
    ];
    files.extend(extra_files);
    zip_files(files)
}

fn minimal_styles_xml() -> Vec<u8> {
    br#"<?xml version="1.0" encoding="UTF-8"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="0"/><fills count="0"/><borders count="0"/><cellStyleXfs count="0"/><cellXfs count="0"/></styleSheet>"#.to_vec()
}

fn minimal_theme_xml() -> Vec<u8> {
    br#"<?xml version="1.0" encoding="UTF-8"?><a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:clrScheme name="Office"/></a:themeElements></a:theme>"#.to_vec()
}

fn xlsx_cell(column: &str, row: usize, value: &str) -> String {
    let escaped = value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    if let Some(formula) = value.strip_prefix("FORMULA:") {
        let escaped_formula = formula.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        return format!("<c r=\"{column}{row}\"><f>{escaped_formula}</f><v>2</v></c>");
    }
    format!("<c r=\"{column}{row}\" t=\"inlineStr\"><is><t>{escaped}</t></is></c>")
}

fn xlsx_fixture(rows: &[Vec<&str>]) -> Vec<u8> {
    let columns = ["A", "B", "C", "D", "E", "F"];
    let sheet_rows = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let row_number = index + 1;
            let cells = row
                .iter()
                .enumerate()
                .map(|(column, value)| xlsx_cell(columns[column], row_number, value))
                .collect::<String>();
            format!("<row r=\"{row_number}\">{cells}</row>")
        })
        .collect::<String>();
    zip_files(vec![
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.to_vec(),
        ),
        (
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec(),
        ),
        (
            "xl/workbook.xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_vec(),
        ),
        (
            "xl/worksheets/sheet1.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{sheet_rows}</sheetData></worksheet>"#
            )
            .into_bytes(),
        ),
    ])
}

fn xlsx_multisheet_fixture(sheet_count: usize) -> Vec<u8> {
    xlsx_multisheet_fixture_with_rows(sheet_count, 0)
}

fn xlsx_multisheet_fixture_with_rows(sheet_count: usize, rows_per_sheet: usize) -> Vec<u8> {
    xlsx_multisheet_fixture_with_rows_and_malformed(sheet_count, rows_per_sheet, None)
}

fn xlsx_multisheet_fixture_with_rows_and_malformed(
    sheet_count: usize,
    rows_per_sheet: usize,
    malformed_sheet: Option<usize>,
) -> Vec<u8> {
    let sheet_overrides = (1..=sheet_count)
        .map(|index| {
            format!(
                r#"<Override PartName="/xl/worksheets/sheet{index}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
            )
        })
        .collect::<String>();
    let sheets = (1..=sheet_count)
        .map(|index| format!(r#"<sheet name="Sheet{index}" sheetId="{index}" r:id="rId{index}"/>"#))
        .collect::<String>();
    let relationships = (1..=sheet_count)
        .map(|index| {
            format!(
                r#"<Relationship Id="rId{index}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{index}.xml"/>"#
            )
        })
        .collect::<String>();
    let mut files = vec![
        (
            "[Content_Types].xml".to_string(),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>{sheet_overrides}</Types>"#
            )
            .into_bytes(),
        ),
        (
            "_rels/.rels".to_string(),
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec(),
        ),
        (
            "xl/workbook.xml".to_string(),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{sheets}</sheets></workbook>"#
            )
            .into_bytes(),
        ),
        (
            "xl/_rels/workbook.xml.rels".to_string(),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{relationships}</Relationships>"#
            )
            .into_bytes(),
        ),
    ];
    for index in 1..=sheet_count {
        let sheet_xml = if malformed_sheet == Some(index) {
            br#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row"#.to_vec()
        } else if rows_per_sheet == 0 {
            br#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>"#.to_vec()
        } else {
            let mut sheet_rows = String::with_capacity(rows_per_sheet * 160);
            sheet_rows.push_str(
                r#"<row r="1"><c r="A1" t="inlineStr"><is><t>date</t></is></c><c r="B1" t="inlineStr"><is><t>description</t></is></c><c r="C1" t="inlineStr"><is><t>amount</t></is></c></row>"#,
            );
            for row in 2..=rows_per_sheet + 1 {
                sheet_rows.push_str(&format!(
                    r#"<row r="{row}"><c r="A{row}" t="inlineStr"><is><t>2026-11-01</t></is></c><c r="B{row}" t="inlineStr"><is><t>x</t></is></c><c r="C{row}"><v>1</v></c></row>"#
                ));
            }
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{sheet_rows}</sheetData></worksheet>"#
            )
            .into_bytes()
        };
        files.push((format!("xl/worksheets/sheet{index}.xml"), sheet_xml));
    }
    let references = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.clone()))
        .collect::<Vec<_>>();
    zip_files(references)
}

fn input(workspace_id: Uuid, user: &User, filename: &str, bytes: Vec<u8>, key: &str) -> MigrationSnapshotImportInput {
    MigrationSnapshotImportInput {
        workspace_id,
        actor_user_id: user.id as i64,
        filename: filename.to_string(),
        content_type: None,
        bytes,
        idempotency_key: key.to_string(),
        migration_mode: "full_history".to_string(),
        cutoff_date: Date::new(2026, 11, 30).expect("date"),
        source_product_region: None,
    }
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_normalizes_exact_unicode_csv_and_disambiguates_duplicate_rows() -> laravel::Result<()> {
    let csv = concat!(
        "QuickBooks Journal Export\n",
        "date,description,amount,currency\n",
        "2026-11-01,  Cafe\u{0301}   supplies  ,1234.12345678,php\n",
        "2026-11-01,  Cafe\u{0301}   supplies  ,1234.12345678,php\n",
        "2026-11-02,\"=SUM(1,2)\",-2.50000000,PHP\n",
        "2026-11-03,usd sale,1.00000000,usd\n"
    );
    let parsed = parse_qbo_export("Journal.csv", Some("text/csv"), csv.as_bytes()).expect("parse csv");
    assert_eq!(parsed.artifact_kind, "csv");
    assert_eq!(parsed.object_count, 4);
    assert_eq!(parsed.quarantined_count, 0, "objects: {:?}", parsed.objects);
    assert_eq!(
        parsed.objects[0].canonical_payload_json["normalized"]["amount"],
        "1234.12345678"
    );
    assert_eq!(
        parsed.objects[0].canonical_payload_json["normalized"]["currency"],
        "PHP"
    );
    assert_eq!(
        parsed.objects[0].canonical_payload_json["fields"]["description"],
        "Café supplies"
    );
    assert_eq!(
        parsed.objects[3].canonical_payload_json["normalized"]["currency"],
        "USD"
    );
    assert_eq!(parsed.objects[0].dedupe_sha256, parsed.objects[1].dedupe_sha256);
    assert_ne!(parsed.objects[0].identity_key, parsed.objects[1].identity_key);
    assert_eq!(
        parsed.objects[0].canonical_payload_json["source"]["duplicate_ordinal"],
        1
    );
    assert_eq!(
        parsed.objects[1].canonical_payload_json["source"]["duplicate_ordinal"],
        2
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_quarantines_malformed_rows_and_workbook_cap_violations() -> laravel::Result<()> {
    let csv = "date,description,amount\nnot-a-date,bad,10\n2026-11-02,missing amount,\n2026-11-01,good,10.25\n2026-11-03,bad\u{0000}control,1\n";
    let parsed = parse_qbo_export("Journal.csv", None, csv.as_bytes()).expect("parse malformed row");
    assert_eq!(parsed.object_count, 4);
    assert_eq!(parsed.quarantined_count, 3);
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("invalid_date_in_date")
    );
    assert!(
        parsed
            .objects
            .iter()
            .any(|object| { object.disposition_reason.as_deref() == Some("missing_required_date_or_amount") })
    );

    let ambiguous = "date,description,amount\n01/02/2026,ambiguous,1\n";
    let parsed = parse_qbo_export("Journal.csv", None, ambiguous.as_bytes()).expect("ambiguous date parse");
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("ambiguous_date_in_date")
    );
    let unambiguous = "date,description,amount\n12/31/2026,us-style,1\n";
    let parsed = parse_qbo_export("Journal.csv", None, unambiguous.as_bytes()).expect("unambiguous date parse");
    assert_eq!(parsed.quarantined_count, 0);
    assert_eq!(
        parsed.objects[0].canonical_payload_json["normalized"]["date"],
        "2026-12-31"
    );

    let parsed = parse_qbo_export("broken.zip", None, b"not a zip").expect("malformed zip quarantine");
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("malformed_zip_archive")
    );

    let bomb_csv = format!(
        "date,description,amount\n{}",
        "2026-01-01,".to_string() + &"0".repeat(2 * 1024 * 1024) + ",1\n"
    );
    let archive = zip_files(vec![("Journal.csv", bomb_csv.into_bytes())]);
    let parsed = parse_qbo_export("export.zip", None, &archive).expect("parse bounded archive");
    assert_eq!(parsed.quarantined_count, 1);
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("archive_expansion_ratio_exceeded")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_reads_bounded_xlsx_without_formula_execution() -> laravel::Result<()> {
    let xlsx = xlsx_fixture(&[
        vec!["date", "description", "amount"],
        vec!["2026-11-01", "FORMULA:1+1", "10.12500000"],
    ]);
    let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("parse xlsx");
    assert_eq!(parsed.artifact_kind, "xlsx");
    assert_eq!(parsed.object_count, 1, "unexpected quarantine: {:?}", parsed.objects);
    assert_eq!(parsed.quarantined_count, 0);
    assert_eq!(parsed.objects[0].object_type, "journal_entry");
    assert_eq!(
        parsed.objects[0].canonical_payload_json["fields"]["description"],
        "=1+1"
    );
    assert_eq!(
        parsed.objects[0].canonical_payload_json["normalized"]["amount"],
        "10.125"
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_quarantines_inconsistent_totals_zero_or_negative_debit_and_encoding_ambiguity() -> laravel::Result<()> {
    let csv = concat!(
        "transaction_id,date,description,debit,credit\n",
        "je-1,2026-11-01,unbalanced debit,10,\n",
        "je-2,2026-11-01,balanced debit,10,\n",
        "je-2,2026-11-01,balanced credit,,10\n",
        "je-3,2026-11-01,zero debit,0,\n",
        "je-4,2026-11-01,negative debit,-1,\n",
        "je-exact,2026-11-01,exact debit,0.00000001,\n",
        "je-exact,2026-11-01,exact credit,,0.00000001\n"
    );
    let parsed = parse_qbo_export("Journal.csv", None, csv.as_bytes()).expect("parse journal csv");
    let reasons = parsed
        .objects
        .iter()
        .filter_map(|object| object.disposition_reason.as_deref())
        .collect::<Vec<_>>();
    assert!(reasons.contains(&"inconsistent_debit_credit_totals"));
    assert!(reasons.contains(&"zero_amount_in_debit"));
    assert!(reasons.contains(&"negative_amount_in_debit"));
    assert_eq!(
        parsed
            .objects
            .iter()
            .filter(|object| object.disposition == "pending")
            .count(),
        4
    );

    let invalid_utf8 = [0xff, 0xfe, b'a'];
    let parsed = parse_qbo_export("Journal.csv", None, &invalid_utf8).expect("encoding quarantine");
    assert_eq!(parsed.quarantined_count, 1);
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("encoding_ambiguity")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_reads_qbo_report_sections_and_skips_calculated_totals() -> laravel::Result<()> {
    let csv = concat!(
        "QuickBooks Online\n",
        "General Ledger\n",
        "November 2026\n",
        "date,transaction_type,transaction_id,memo,account,debit,credit\n",
        "Operating Account\n",
        "11/13/2026,Journal,T-1,Opening,Checking,100.00000001,\n",
        "11/13/2026,Journal,T-1,Opening,Revenue,,100.00000001\n",
        "Total for Operating Account,,,,,100.00000001,\n",
        "Secondary Account\n",
        "11/13/2026,Journal,T-2,Opening,Checking,25,\n",
        "11/13/2026,Journal,T-2,Opening,Revenue,,25\n",
        "Total for Secondary Account,,,,,25,\n"
    );
    let parsed = parse_qbo_export("General Ledger.csv", None, csv.as_bytes()).expect("qbo report layout");
    assert_eq!(parsed.object_count, 4);
    assert_eq!(parsed.quarantined_count, 0);
    assert!(parsed.objects.iter().all(|object| object.disposition == "pending"));
    assert_eq!(
        parsed.objects[0].canonical_payload_json["source"]["section_name"],
        serde_json::json!("Operating Account")
    );
    assert_eq!(
        parsed.objects[2].canonical_payload_json["source"]["section_name"],
        serde_json::json!("Secondary Account")
    );
    assert_eq!(
        parsed.objects[0].canonical_payload_json["fields"]["transaction_id"],
        serde_json::json!("T-1")
    );
    assert!(
        parsed
            .objects
            .iter()
            .all(|object| object.canonical_payload_json["fields"]["memo"] != "Total for Operating Account")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_preserves_exact_xlsx_numeric_money_and_requires_journal_groups() -> laravel::Result<()> {
    let exact_xml_amount = "999999999999.12345678";
    let xlsx = numeric_xlsx_money_fixture(exact_xml_amount);
    let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("numeric xlsx parses");
    assert_eq!(
        parsed.objects[0].canonical_payload_json["normalized"]["amount"],
        serde_json::json!(exact_xml_amount)
    );
    assert_eq!(parsed.objects[0].disposition, "pending");

    let ordinary_xlsx = numeric_xlsx_money_fixture("1234.12345678");
    let ordinary = parse_qbo_export("journal.xlsx", None, &ordinary_xlsx).expect("ordinary numeric xlsx parses");
    assert_eq!(
        ordinary.objects[0].canonical_payload_json["normalized"]["amount"],
        serde_json::json!("1234.12345678")
    );
    assert_eq!(ordinary.objects[0].disposition, "pending");

    let csv = concat!(
        "transaction_type,date,description,debit,credit\n",
        "Journal,2026-11-01,unbalanced debit without journal id,100,\n",
        "Journal,2026-11-01,undersized credit without journal id,,50\n"
    );
    let parsed = parse_qbo_export("Journal.csv", None, csv.as_bytes()).expect("missing-id journal parses");
    assert_eq!(parsed.quarantined_count, 2);
    assert!(
        parsed
            .objects
            .iter()
            .all(|object| object.disposition_reason.as_deref() == Some("missing_journal_grouping_key"))
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_rejects_scoped_cell_markup_poisoning_and_exponent_money_lexemes() -> laravel::Result<()> {
    let malicious_suffix = r#"<extLst><ext><x:c xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main" r="C2"><x:v>1</x:v></x:c></ext></extLst>"#;
    let poisoned_xlsx = numeric_xlsx_money_fixture_with_suffix("1234.12345678", malicious_suffix);
    let poisoned = parse_qbo_export("journal.xlsx", None, &poisoned_xlsx).expect("extension-poisoned xlsx parses");
    assert_eq!(poisoned.object_count, 1);
    assert_eq!(poisoned.quarantined_count, 1);
    assert_eq!(
        poisoned.objects[0].disposition_reason.as_deref(),
        Some("workbook_cell_lexemes_invalid")
    );

    let invalid_cell_markup = [
        r#"<c r="C2"><v>1234.12345678</v></c><c r="C2"><v>1</v></c>"#,
        r#"<c r="C2"><v>1234.12345678</v><v>1</v></c>"#,
        r#"<c r="C2"><is><v>1</v></is></c>"#,
        r#"<x:c xmlns:x="urn:not-spreadsheetml" r="C2"><x:v>1</x:v></x:c>"#,
        r#"<c r="C2"><c r="C3"><v>1</v></c></c>"#,
    ];
    for cell_markup in invalid_cell_markup {
        let xlsx = numeric_xlsx_money_zip(numeric_xlsx_sheet_with_cell(cell_markup, ""));
        let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("structurally invalid xlsx parses");
        assert_eq!(parsed.object_count, 1, "unexpected object shape for {cell_markup}");
        assert_eq!(
            parsed.quarantined_count, 1,
            "invalid cell markup must fail closed for {cell_markup}"
        );
        assert_eq!(
            parsed.objects[0].disposition_reason.as_deref(),
            Some("workbook_cell_lexemes_invalid"),
            "unexpected structural rejection reason for {cell_markup}"
        );
    }

    for amount_xml in ["1e-9", "1E-9", "1e+8", "1E2"] {
        let xlsx = numeric_xlsx_money_fixture(amount_xml);
        let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("exponent xlsx parses");
        assert_eq!(parsed.object_count, 1, "unexpected object shape for {amount_xml}");
        assert_eq!(
            parsed.quarantined_count, 1,
            "exponent notation must fail closed for {amount_xml}"
        );
        assert_eq!(
            parsed.objects[0].disposition_reason.as_deref(),
            Some("invalid_decimal_in_amount"),
            "unexpected rejection reason for {amount_xml}"
        );
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_rejects_workbook_metadata_poisoning_and_non_unique_inventory() -> laravel::Result<()> {
    let relationships = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#;
    let extension_poisoned = (
        r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets><extLst><ext><x:sheet name="Journal" sheetId="2" r:id="rId2"/></ext></extLst></workbook>"#,
        relationships,
        "extension sheet metadata",
    );
    let duplicate_names = (
        r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/><sheet name="Journal" sheetId="2" r:id="rId2"/></sheets></workbook>"#,
        relationships,
        "duplicate sheet names",
    );
    let duplicate_sheet_ids = (
        r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/><sheet name="JournalCopy" sheetId="1" r:id="rId2"/></sheets></workbook>"#,
        relationships,
        "duplicate sheet ids",
    );
    let foreign_sheet = (
        r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/><x:sheet xmlns:x="urn:not-spreadsheetml" name="JournalCopy" sheetId="2" r:id="rId2"/></sheets></workbook>"#,
        relationships,
        "foreign sheet markup",
    );
    let duplicate_relationship_ids = (
        r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#,
        "duplicate relationship ids",
    );
    let duplicate_targets = (
        r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/../worksheets/sheet1.xml"/></Relationships>"#,
        "duplicate normalized targets",
    );
    let ambiguous_relative_target = (
        r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="xl/worksheets/sheet1.xml"/></Relationships>"#,
        "ambiguous xl-prefixed relative target",
    );
    let noncanonical_dot_target = (
        r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/../worksheets/sheet1.xml"/></Relationships>"#,
        "noncanonical dot-segment target",
    );

    for (workbook_xml, relationships_xml, label) in [
        extension_poisoned,
        duplicate_names,
        duplicate_sheet_ids,
        foreign_sheet,
        duplicate_relationship_ids,
        duplicate_targets,
        ambiguous_relative_target,
        noncanonical_dot_target,
    ] {
        let xlsx = workbook_metadata_probe_fixture(workbook_xml, relationships_xml);
        let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("metadata probe xlsx parses");
        assert_eq!(parsed.object_count, 1, "unexpected object shape for {label}");
        assert_eq!(
            parsed.quarantined_count, 1,
            "metadata poisoning must fail closed for {label}"
        );
        assert_eq!(
            parsed.objects[0].disposition_reason.as_deref(),
            Some("workbook_cell_lexemes_invalid"),
            "unexpected metadata rejection reason for {label}"
        );
    }

    let workbook_xml = br#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Journal" sheetId="1" r:id="rId1"/></sheets></workbook>"#.to_vec();
    let duplicate_member_xlsx = tamper_second_workbook_member_name(zip_files(vec![
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.to_vec(),
        ),
        (
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec(),
        ),
        ("xl/workbook.xml", workbook_xml.clone()),
        ("xl/workbook.xmL", workbook_xml),
        (
            "xl/_rels/workbook.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#.to_vec(),
        ),
        (
            "xl/worksheets/sheet1.xml",
            numeric_xlsx_sheet_with_cell(r#"<c r="C2"><v>1234.12345678</v></c>"#, "").into_bytes(),
        ),
    ]));
    let duplicate_member =
        parse_qbo_export("journal.xlsx", None, &duplicate_member_xlsx).expect("duplicate-member xlsx parses");
    assert_eq!(duplicate_member.object_count, 1);
    assert_eq!(duplicate_member.quarantined_count, 1);
    assert_eq!(
        duplicate_member.objects[0].disposition_reason.as_deref(),
        Some("workbook_cap_violation")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_resolves_validated_package_root_without_hybrid_cell_evidence() -> laravel::Result<()> {
    let selected_root = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook2.xml"/></Relationships>"#;
    let xlsx = package_root_probe_fixture(selected_root);
    let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("package-root xlsx parses");
    assert_eq!(parsed.object_count, 1);
    assert_eq!(parsed.quarantined_count, 0);
    assert_eq!(parsed.objects[0].disposition, "pending");
    assert_eq!(
        parsed.objects[0].canonical_payload_json["normalized"]["amount"],
        serde_json::json!("1")
    );
    assert_eq!(
        parsed.objects[0].canonical_payload_json["fields"]["description"],
        serde_json::json!("actual workbook")
    );

    let duplicate_office_documents = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook2.xml"/></Relationships>"#;
    let external_office_document = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="https://example.invalid/workbook.xlsx" TargetMode="External"/></Relationships>"#;
    let dot_segment_office_document = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="./xl/workbook2.xml"/></Relationships>"#;
    let escaping_office_document = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="../xl/workbook2.xml"/></Relationships>"#;
    let extension_relationship = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><extLst><ext><x:Relationship xmlns:x="http://schemas.openxmlformats.org/package/2006/relationships" Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></ext></extLst><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook2.xml"/></Relationships>"#;
    let missing_office_document = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#;
    let foreign_office_document_type = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="https://example.invalid/relationships/officeDocument" Target="xl/workbook.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook2.xml"/></Relationships>"#;
    let only_foreign_office_document_type = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="https://example.invalid/relationships/officeDocument" Target="xl/workbook2.xml"/></Relationships>"#;

    for (relationships_xml, label) in [
        (duplicate_office_documents, "duplicate officeDocument relationships"),
        (external_office_document, "external officeDocument relationship"),
        (dot_segment_office_document, "dot-segment officeDocument target"),
        (escaping_office_document, "escaping officeDocument target"),
        (extension_relationship, "extension relationship markup"),
        (missing_office_document, "missing officeDocument relationship"),
        (
            foreign_office_document_type,
            "foreign plus canonical officeDocument types",
        ),
        (only_foreign_office_document_type, "foreign-only officeDocument type"),
    ] {
        let xlsx = package_root_probe_fixture(relationships_xml);
        let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("invalid package-root xlsx parses");
        assert_eq!(parsed.object_count, 1, "unexpected object shape for {label}");
        assert_eq!(
            parsed.quarantined_count, 1,
            "invalid package root must fail closed for {label}"
        );
        assert_eq!(
            parsed.objects[0].disposition_reason.as_deref(),
            Some("workbook_cell_lexemes_invalid"),
            "unexpected package-root rejection reason for {label}"
        );
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_preserves_nonstandard_package_base_and_rejects_trailing_slash() -> laravel::Result<()> {
    let xlsx = simple_xlsx_fixture(
        "custom/books/workbook.xml",
        "custom/books/workbook.xml",
        "custom/books/_rels/workbook.xml.rels",
        "worksheets/sheet1.xml",
        "custom/books/worksheets/sheet1.xml",
        &valid_content_types("custom/books/workbook.xml", "custom/books/worksheets/sheet1.xml"),
    );
    let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("nonstandard-base xlsx parses");
    assert_eq!(parsed.object_count, 1);
    assert_eq!(parsed.quarantined_count, 0);
    assert_eq!(parsed.objects[0].disposition, "pending");
    assert_eq!(
        parsed.objects[0].canonical_payload_json["normalized"]["amount"],
        serde_json::json!("77.12345678")
    );

    let xlsx = simple_xlsx_fixture(
        "xl/workbook.xml/",
        "xl/workbook.xml",
        "xl/_rels/workbook.xml.rels",
        "worksheets/sheet1.xml",
        "xl/worksheets/sheet1.xml",
        &valid_content_types("xl/workbook.xml", "xl/worksheets/sheet1.xml"),
    );
    let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("trailing-slash xlsx parses");
    assert_eq!(parsed.object_count, 1);
    assert_eq!(parsed.quarantined_count, 1);
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("workbook_cell_lexemes_invalid")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_validates_opc_content_type_identity() -> laravel::Result<()> {
    let valid = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let xlsx = content_types_probe_fixture(Some(valid));
    let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("valid content-types xlsx parses");
    assert_eq!(parsed.object_count, 1);
    assert_eq!(parsed.quarantined_count, 0);
    assert_eq!(parsed.objects[0].disposition, "pending");
    assert_eq!(
        parsed.objects[0].canonical_payload_json["normalized"]["amount"],
        serde_json::json!("77.12345678")
    );

    let default_resolved_worksheet = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#;
    let xlsx = content_types_probe_fixture(Some(default_resolved_worksheet));
    let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("default-resolved worksheet xlsx parses");
    assert_eq!(parsed.quarantined_count, 0);
    assert_eq!(parsed.objects[0].disposition, "pending");

    let wrong_workbook_type = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let wrong_worksheet_type = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/xml"/></Types>"#;
    let wrong_relationships_type = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let missing_workbook_type = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let malformed = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default"#;
    let duplicate_override = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let duplicate_default = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let extension_override = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><extLst><ext><x:Override xmlns:x="http://schemas.openxmlformats.org/package/2006/content-types" PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></ext></extLst><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
    let noncanonical_override_path = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/../xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;

    let missing_member_xlsx = content_types_probe_fixture(None);
    let parsed =
        parse_qbo_export("journal.xlsx", None, &missing_member_xlsx).expect("missing content-types xlsx parses");
    assert_eq!(parsed.object_count, 1);
    assert_eq!(parsed.quarantined_count, 1);
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("workbook_cell_lexemes_invalid")
    );

    for (content_types_xml, label) in [
        (wrong_workbook_type, "wrong workbook type"),
        (wrong_worksheet_type, "wrong worksheet type"),
        (wrong_relationships_type, "wrong relationship parts type"),
        (missing_workbook_type, "missing workbook type"),
        (malformed, "malformed content types"),
        (duplicate_override, "duplicate override"),
        (duplicate_default, "duplicate default"),
        (extension_override, "extension override lookalike"),
        (noncanonical_override_path, "noncanonical override path"),
    ] {
        let xlsx = content_types_probe_fixture(Some(content_types_xml));
        let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("invalid content-types xlsx parses");
        assert_eq!(parsed.object_count, 1, "unexpected object shape for {label}");
        assert_eq!(
            parsed.quarantined_count, 1,
            "invalid content types must fail closed for {label}"
        );
        assert_eq!(
            parsed.objects[0].disposition_reason.as_deref(),
            Some("workbook_cell_lexemes_invalid"),
            "unexpected content-type rejection reason for {label}"
        );
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_enforces_styles_and_theme_auxiliary_identity() -> laravel::Result<()> {
    let relationship = |id: &str, relationship_type: &str, target: &str| {
        format!(r#"<Relationship Id="{id}" Type="{relationship_type}" Target="{target}"/>"#)
    };
    let override_for =
        |part: &str, content_type: &str| format!(r#"<Override PartName="/{part}" ContentType="{content_type}"/>"#);
    let styles_type = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
    let theme_type = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme";
    let styles_content_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml";
    let theme_content_type = "application/vnd.openxmlformats-officedocument.theme+xml";

    let positive_relationships = format!(
        "{}{}",
        relationship("rId2", styles_type, "styles.xml"),
        relationship("rId3", theme_type, "theme/theme1.xml")
    );
    let positive_overrides = format!(
        "{}{}",
        override_for("xl/styles.xml", styles_content_type),
        override_for("xl/theme/theme1.xml", theme_content_type)
    );
    let xlsx = auxiliary_identity_fixture(
        &positive_relationships,
        &positive_overrides,
        vec![
            ("xl/styles.xml", minimal_styles_xml()),
            ("xl/theme/theme1.xml", minimal_theme_xml()),
        ],
    );
    let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("conventional auxiliary xlsx parses");
    assert_eq!(parsed.quarantined_count, 0);
    assert_eq!(parsed.objects[0].disposition, "pending");

    let cases = [
        (
            relationship("rId2", styles_type, "customStyles.xml"),
            override_for("xl/customStyles.xml", styles_content_type),
            vec![("xl/customStyles.xml", minimal_styles_xml())],
            "divergent styles target",
        ),
        (
            String::new(),
            override_for("xl/styles.xml", styles_content_type),
            vec![("xl/styles.xml", minimal_styles_xml())],
            "unreferenced conventional styles part",
        ),
        (
            relationship("rId2", styles_type, "styles.xml"),
            String::new(),
            vec![],
            "missing styles target",
        ),
        (
            relationship("rId2", styles_type, "styles.xml"),
            override_for("xl/styles.xml", "application/xml"),
            vec![("xl/styles.xml", minimal_styles_xml())],
            "wrong styles content type",
        ),
        (
            relationship("rId2", theme_type, "theme/customTheme.xml"),
            override_for("xl/theme/customTheme.xml", theme_content_type),
            vec![("xl/theme/customTheme.xml", minimal_theme_xml())],
            "divergent theme target",
        ),
        (
            String::new(),
            override_for("xl/theme/theme1.xml", theme_content_type),
            vec![("xl/theme/theme1.xml", minimal_theme_xml())],
            "unreferenced conventional theme part",
        ),
        (
            relationship("rId2", theme_type, "theme/theme1.xml"),
            String::new(),
            vec![],
            "missing theme target",
        ),
        (
            relationship("rId2", theme_type, "theme/theme1.xml"),
            override_for("xl/theme/theme1.xml", "application/xml"),
            vec![("xl/theme/theme1.xml", minimal_theme_xml())],
            "wrong theme content type",
        ),
        (
            format!(
                "{}{}",
                relationship("rId2", theme_type, "theme/theme1.xml"),
                relationship("rId3", theme_type, "theme/theme2.xml")
            ),
            format!(
                "{}{}",
                override_for("xl/theme/theme1.xml", theme_content_type),
                override_for("xl/theme/theme2.xml", theme_content_type)
            ),
            vec![
                ("xl/theme/theme1.xml", minimal_theme_xml()),
                ("xl/theme/theme2.xml", minimal_theme_xml()),
            ],
            "ambiguous theme relationships",
        ),
    ];
    for (relationships, overrides, files, label) in cases {
        let xlsx = auxiliary_identity_fixture(&relationships, &overrides, files);
        let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("invalid auxiliary xlsx parses");
        assert_eq!(parsed.object_count, 1, "unexpected object shape for {label}");
        assert_eq!(
            parsed.quarantined_count, 1,
            "invalid auxiliary identity must fail closed for {label}"
        );
        assert_eq!(
            parsed.objects[0].disposition_reason.as_deref(),
            Some("workbook_cell_lexemes_invalid"),
            "unexpected auxiliary rejection reason for {label}"
        );
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_enforces_validated_shared_strings_identity() -> laravel::Result<()> {
    let xlsx = shared_strings_probe_fixture(Some("sharedStrings.xml"), true, false, true);
    let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("conventional shared-strings xlsx parses");
    assert_eq!(parsed.object_count, 1);
    assert_eq!(parsed.quarantined_count, 0);
    assert_eq!(parsed.objects[0].disposition, "pending");
    assert_eq!(
        parsed.objects[0].canonical_payload_json["fields"]["description"],
        serde_json::json!("relationship shared string")
    );
    assert_eq!(
        parsed.objects[0].canonical_payload_json["normalized"]["amount"],
        serde_json::json!("55.12345678")
    );

    for ((target, conventional, custom, correct_type), label) in [
        (
            (Some("actualSharedStrings.xml"), true, true, true),
            "divergent sharedStrings target",
        ),
        (
            (None, true, false, true),
            "unreferenced conventional sharedStrings part",
        ),
        (
            (Some("sharedStrings.xml"), false, false, true),
            "missing sharedStrings target",
        ),
        (
            (Some("sharedStrings.xml"), true, false, false),
            "wrong sharedStrings content type",
        ),
    ] {
        let xlsx = shared_strings_probe_fixture(target, conventional, custom, correct_type);
        let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("invalid shared-strings xlsx parses");
        assert_eq!(parsed.object_count, 1, "unexpected object shape for {label}");
        assert_eq!(
            parsed.quarantined_count, 1,
            "invalid sharedStrings identity must fail closed for {label}"
        );
        assert_eq!(
            parsed.objects[0].disposition_reason.as_deref(),
            Some("workbook_cell_lexemes_invalid"),
            "unexpected sharedStrings rejection reason for {label}"
        );
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_enforces_cell_member_count_and_workbook_caps() -> laravel::Result<()> {
    let oversized = format!("date,description,amount\n2026-11-01,{},1\n", "x".repeat(4097));
    let parsed = parse_qbo_export("Journal.csv", None, oversized.as_bytes()).expect("cell cap");
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("cell_cap_exceeded")
    );

    let files = (0..65)
        .map(|index| {
            let name = format!("Journal{index}.csv");
            (name, b"date,description,amount\n2026-11-01,One,1\n".to_vec())
        })
        .collect::<Vec<_>>();
    let references = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.clone()))
        .collect::<Vec<_>>();
    let archive = zip_files(references);
    let parsed = parse_qbo_export("export.zip", None, &archive).expect("member count cap");
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("archive_member_count_exceeded")
    );

    let many_rows = format!("date,description,amount\n{}", "2026-11-01,One,1\n".repeat(10_001));
    let parsed = parse_qbo_export("Journal.csv", None, many_rows.as_bytes()).expect("row cap");
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("row_cap_exceeded")
    );

    let wide_header = (0..65)
        .map(|index| format!("date{index}"))
        .collect::<Vec<_>>()
        .join(",");
    let wide_row = (0..65).map(|_| "2026-11-01").collect::<Vec<_>>().join(",");
    let wide = format!("{wide_header}\n{wide_row}\n");
    let parsed = parse_qbo_export("Journal.csv", None, wide.as_bytes()).expect("column cap");
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("column_cap_exceeded")
    );

    let multisheet = xlsx_multisheet_fixture(33);
    let parsed = parse_qbo_export("journal.xlsx", None, &multisheet).expect("workbook sheet cap");
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("workbook_sheet_cap_exceeded")
    );

    let large_cell = "x".repeat(4097);
    let xlsx = xlsx_fixture(&[
        vec!["date", "description", "amount"],
        vec!["2026-11-01", &large_cell, "1"],
    ]);
    let parsed = parse_qbo_export("journal.xlsx", None, &xlsx).expect("workbook cell cap");
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("cell_cap_exceeded")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_reads_valid_zip_inventory_and_skips_non_goal_objects() -> laravel::Result<()> {
    let journal = b"date,description,amount\n2026-11-01,One,1\n".to_vec();
    let accounts = b"name,type\nOperating Cash,Bank\n".to_vec();
    let archive = zip_files(vec![("Journal.csv", journal), ("Accounts.csv", accounts)]);
    let parsed = parse_qbo_export("qbo-export.zip", None, &archive).expect("valid zip");
    assert_eq!(parsed.artifact_kind, "zip_archive");
    assert_eq!(parsed.member_count, 2);
    assert_eq!(parsed.object_count, 2);
    assert!(
        parsed
            .objects
            .iter()
            .any(|object| object.object_type == "journal_entry")
    );
    assert!(parsed.objects.iter().any(|object| object.object_type == "account"));

    let bank = b"date,description,debit,credit\n2026-11-01,Withdrawal,12.34,\n2026-11-02,Deposit,,56.78\n".to_vec();
    let parsed = parse_qbo_export("Bank.csv", None, &bank).expect("bank debit credit");
    assert_eq!(parsed.object_count, 2);
    assert_eq!(parsed.quarantined_count, 0);
    assert_eq!(
        parsed.objects[0].canonical_payload_json["normalized"]["amount"],
        serde_json::json!("-12.34")
    );
    assert_eq!(
        parsed.objects[0].canonical_payload_json["normalized"]["direction"],
        serde_json::json!("outflow")
    );
    assert_eq!(
        parsed.objects[1].canonical_payload_json["normalized"]["amount"],
        serde_json::json!("56.78")
    );
    assert_eq!(
        parsed.objects[1].canonical_payload_json["normalized"]["direction"],
        serde_json::json!("inflow")
    );

    let invalid_bank = b"date,description,debit,credit\n2026-11-01,Both sides,1,2\n".to_vec();
    let parsed = parse_qbo_export("Bank.csv", None, &invalid_bank).expect("invalid bank sides");
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("both_debit_and_credit_in_bank_row")
    );

    let invoice = b"customer,date,amount\nCustomer,2026-11-01,10\n".to_vec();
    let parsed = parse_qbo_export("Invoices.csv", None, &invoice).expect("invoice non-goal");
    assert_eq!(parsed.skipped_non_goal_count, 1);
    assert_eq!(parsed.objects[0].disposition, "skipped_non_goal");

    let payroll = b"employee,date,amount\nEmployee,2026-11-01,10\n".to_vec();
    let parsed = parse_qbo_export("Payroll.csv", None, &payroll).expect("payroll non-goal");
    assert_eq!(parsed.objects[0].object_type, "payroll");
    assert_eq!(parsed.objects[0].disposition, "skipped_non_goal");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn parser_enforces_snapshot_object_cap_incrementally_across_workbook_sheets() -> laravel::Result<()> {
    let workbook = xlsx_multisheet_fixture_with_rows_and_malformed(7, 9_000, Some(7));
    let parsed = parse_qbo_export("journal.xlsx", None, &workbook).expect("oversized workbook parses");
    assert_eq!(parsed.object_count, 1);
    assert_eq!(parsed.quarantined_count, 1);
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("snapshot_object_cap_exceeded")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn initial_snapshot_import_persists_immutable_inventory_and_exactly_replays(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = workspace(&app, "migration-import").await;
    let csv = concat!(
        "date,description,amount,currency\n",
        "2026-11-01,Opening sale,100.00000001,PHP\n",
        "not-a-date,Bad row,2,PHP\n"
    )
    .as_bytes()
    .to_vec();
    let user_id = user.id as i64;
    let first = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, {
        let csv = csv.clone();
        let user = user.clone();
        async move |_ctx| MigrationSnapshotImportService::import(input(ws, &user, "Journal.csv", csv, "import-1")).await
    })
    .await?;
    assert_eq!(first.status, "mapping_review");
    assert_eq!(first.object_count, 2);
    assert_eq!(first.quarantined_count, 1);
    assert!(!first.idempotent_replay);
    let authority_mode: Option<String> =
        with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
            db::query!(
                "SELECT current_authoritative_system || ':' || migration_interaction_mode
             FROM workspace_migration_states WHERE workspace_id = {ws}"
            )
            .scalar()
            .await
        })
        .await?;
    assert_eq!(authority_mode, Some("quickbooks_online:migration_trial".to_string()));

    let (artifact_matches, identity_count, object_count, quarantined_count, journals, ingestion_rows) =
        with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
            let artifact_matches: i64 = db::query!(
                "SELECT COUNT(*) FROM migration_source_artifacts
                 WHERE workspace_id = {ws} AND batch_id = {first.batch_id} AND data IS NOT NULL"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            let identities: i64 = db::query!(
                "SELECT COUNT(*) FROM migration_object_identities
                 WHERE workspace_id = {ws} AND root_batch_id = {first.batch_id} AND identity_basis = 'hash_only_file_row'"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            let objects: i64 = db::query!(
                "SELECT COUNT(*) FROM migration_objects WHERE workspace_id = {ws} AND batch_id = {first.batch_id}"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            let quarantined: i64 = db::query!(
                "SELECT COUNT(*) FROM migration_object_states
                 WHERE workspace_id = {ws} AND disposition = 'quarantined'"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            let journals: i64 = db::query!("SELECT COUNT(*) FROM journal_headers WHERE workspace_id = {ws}")
                .scalar()
                .await?
                .unwrap_or(0);
            let ingestion_rows: i64 = db::query!(
                "SELECT
                     (SELECT COUNT(*) FROM ingestion_items WHERE workspace_id = {ws}) +
                     (SELECT COUNT(*) FROM ingestion_envelopes WHERE workspace_id = {ws}) +
                     (SELECT COUNT(*) FROM proposals WHERE workspace_id = {ws})"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            Ok((artifact_matches, identities, objects, quarantined, journals, ingestion_rows))
        })
        .await?;
    assert_eq!(artifact_matches, 1);
    assert_eq!(identity_count, 2);
    assert_eq!(object_count, 2);
    assert_eq!(quarantined_count, 1);
    assert_eq!(journals, 0);
    assert_eq!(ingestion_rows, 0);

    let replay = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, {
        let csv = csv.clone();
        let user = user.clone();
        async move |_ctx| MigrationSnapshotImportService::import(input(ws, &user, "Journal.csv", csv, "import-1")).await
    })
    .await?;
    assert!(replay.idempotent_replay);
    assert_eq!(replay.batch_id, first.batch_id);
    assert_eq!(replay.artifact_id, first.artifact_id);
    assert_eq!(replay.operation_id, first.operation_id);

    let conflict = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, {
        let user = user.clone();
        async move |_ctx| {
            MigrationSnapshotImportService::import(input(
                ws,
                &user,
                "Journal.csv",
                b"date,description,amount\n2026-11-01,changed,1\n".to_vec(),
                "import-1",
            ))
            .await
        }
    })
    .await;
    assert!(
        conflict
            .expect_err("conflicting replay")
            .to_string()
            .contains("idempotency")
    );

    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn malformed_snapshot_import_stores_evidence_and_marks_batch_quarantined(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = workspace(&app, "migration-malformed").await;
    let user_id = user.id as i64;
    let result = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, {
        let user = user.clone();
        async move |_ctx| {
            MigrationSnapshotImportService::import(input(
                ws,
                &user,
                "broken.zip",
                b"not a zip".to_vec(),
                "malformed-import",
            ))
            .await
        }
    })
    .await?;
    assert_eq!(result.status, "quarantined");
    assert_eq!(result.object_count, 1);
    assert_eq!(result.quarantined_count, 1);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn migration_import_rows_are_isolated_under_workspace_rls(app: Application) -> laravel::Result<()> {
    let (ws, user) = workspace(&app, "migration-isolation").await;
    let (other_ws, other_user) = workspace(&app, "migration-isolation-other").await;
    let user_id = user.id as i64;
    let csv = b"date,description,amount\n2026-11-01,One,1\n".to_vec();
    let imported = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, {
        let user = user.clone();
        async move |_ctx| {
            MigrationSnapshotImportService::import(input(ws, &user, "Journal.csv", csv, "isolated-import")).await
        }
    })
    .await?;
    let other_user_id = other_user.id as i64;
    let visible = with_workspace_context(other_ws, Some(other_user_id), WorkspaceRole::Owner, async move |_ctx| {
        let objects: i64 = db::query!(
            "SELECT COUNT(*) FROM migration_objects WHERE workspace_id = {ws} AND batch_id = {imported.batch_id}"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        let artifacts: i64 = db::query!(
            "SELECT COUNT(*) FROM migration_source_artifacts WHERE workspace_id = {ws} AND batch_id = {imported.batch_id}"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        Ok((objects, artifacts))
    })
    .await?;
    assert_eq!(visible, (0, 0));
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn migration_import_rejects_existing_operational_writes(app: Application) -> laravel::Result<()> {
    let user = create_user("migration-nonempty@example.com").await;
    let response = app
        .post("/workspaces")
        .acting_as(&user)
        .json(json!({
            "name": "migration-nonempty",
            "slug": "migration-nonempty",
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
            "coa_preset": "philippines_smb",
        }))
        .await;
    response.assert_status(201);
    let ws: Uuid = response.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
    let user_id = user.id as i64;
    let csv = b"date,description,amount\n2026-11-01,One,1\n".to_vec();
    let account_id: Uuid =
        db::query!("SELECT id FROM accounts WHERE workspace_id = {ws} ORDER BY account_number ASC LIMIT 1")
            .scalar()
            .await?
            .expect("account");
    let journal_id = laravel::str::uuid();
    db::query!(
        "INSERT INTO journal_headers (id, workspace_id, entry_number, entry_date, transaction_type, status, description, currency_code, created_by)
         VALUES ({journal_id}, {ws}, 'JE-BLOCK-1', DATE '2026-11-01', 'journal', 'draft', 'existing', 'PHP', {user_id})"
    )
    .insert()
    .await?;
    let line_id = laravel::str::uuid();
    db::query!(
        "INSERT INTO journal_lines (id, workspace_id, journal_header_id, line_number, account_id, debit, credit)
         VALUES ({line_id}, {ws}, {journal_id}, 1, {account_id}, 1, 0)"
    )
    .insert()
    .await?;
    let rejected = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, {
        let user = user.clone();
        async move |_ctx| {
            MigrationSnapshotImportService::import(input(ws, &user, "Journal.csv", csv, "nonempty-import")).await
        }
    })
    .await;
    assert!(
        rejected
            .expect_err("nonempty workspace rejection")
            .to_string()
            .contains("blank/empty workspace")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn migration_import_http_creates_and_exactly_replays_snapshot(app: Application) -> laravel::Result<()> {
    let (_ws, owner) = workspace(&app, "migration-http").await;
    let csv = "date,description,amount\n2026-11-01,One,1\n";
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, csv.as_bytes());
    let payload = json!({
        "filename": "Journal.csv",
        "content_type": "text/csv",
        "content_base64": encoded,
        "idempotency_key": "http-import",
        "migration_mode": "full_history",
        "cutoff_date": "2026-11-30"
    });
    let first = app
        .post("/w/migration-http/migration/imports")
        .acting_as(&owner)
        .json(payload.clone())
        .await;
    first.assert_status(201);
    assert_eq!(first.json()["import"]["object_count"], 1);
    assert_eq!(first.json()["import"]["status"], "mapping_review");

    let replay = app
        .post("/w/migration-http/migration/imports")
        .acting_as(&owner)
        .json(payload)
        .await;
    replay.assert_status(200);
    assert_eq!(replay.json()["import"]["idempotent_replay"], true);
    assert_eq!(replay.json()["import"]["batch_id"], first.json()["import"]["batch_id"]);

    let mut conflict_payload = json!({
        "filename": "Journal.csv",
        "content_type": "text/csv",
        "content_base64": base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            b"date,description,amount\n2026-11-02,Changed,2\n",
        ),
        "idempotency_key": "http-import",
        "migration_mode": "full_history",
        "cutoff_date": "2026-11-30"
    });
    let conflict = app
        .post("/w/migration-http/migration/imports")
        .acting_as(&owner)
        .json(conflict_payload.clone())
        .await;
    conflict.assert_status(409);

    conflict_payload["content_base64"] = json!("not valid base64!");
    conflict_payload["idempotency_key"] = json!("invalid-base64");
    let invalid = app
        .post("/w/migration-http/migration/imports")
        .acting_as(&owner)
        .json(conflict_payload)
        .await;
    invalid.assert_status(422);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn concurrent_identical_migration_imports_create_exactly_one_batch(app: Application) -> laravel::Result<()> {
    let (_ws, owner) = workspace(&app, "migration-concurrent").await;
    let csv = "date,description,amount\n2026-11-01,One,1\n";
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, csv.as_bytes());
    let payload = json!({
        "filename": "Journal.csv",
        "content_type": "text/csv",
        "content_base64": encoded,
        "idempotency_key": "concurrent-import",
        "migration_mode": "full_history",
        "cutoff_date": "2026-11-30"
    });
    let first_payload = payload.clone();
    let second_payload = payload;
    let first = async {
        app.post("/w/migration-concurrent/migration/imports")
            .acting_as(&owner)
            .json(first_payload)
            .await
    };
    let second = async {
        app.post("/w/migration-concurrent/migration/imports")
            .acting_as(&owner)
            .json(second_payload)
            .await
    };
    let (first, second) = tokio::join!(first, second);
    let mut statuses = [first.status(), second.status()];
    statuses.sort();
    assert_eq!(statuses, [200, 201], "statuses: {statuses:?}");
    assert_eq!(first.json()["import"]["batch_id"], second.json()["import"]["batch_id"]);

    let owner_id = owner.id as i64;
    let ws_id: Uuid = db::query!("SELECT workspace_id FROM workspace_members WHERE user_id = {owner_id} LIMIT 1")
        .scalar()
        .await?
        .expect("owner workspace");
    let batch_count: i64 = db::query!(
        "SELECT COUNT(*) FROM migration_batches WHERE workspace_id = {ws_id} AND idempotency_key = 'concurrent-import'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(batch_count, 1);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn migration_import_http_requires_authorized_human_role(app: Application) -> laravel::Result<()> {
    let (_ws, owner) = workspace(&app, "migration-authz").await;
    let viewer = create_user("migration-authz-viewer@example.com").await;
    let member_id = laravel::str::uuid();
    let owner_id = owner.id as i64;
    let ws_id: Uuid = db::query!("SELECT workspace_id FROM workspace_members WHERE user_id = {owner_id} LIMIT 1")
        .scalar()
        .await?
        .expect("owner workspace");
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({member_id}, {ws_id}, {viewer.id}, 'viewer')"
    )
    .insert()
    .await?;
    let csv = "date,description,amount\n2026-11-01,One,1\n";
    let encoded = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, csv.as_bytes());
    let response = app
        .post("/w/migration-authz/migration/imports")
        .acting_as(&viewer)
        .json(json!({
            "filename": "Journal.csv",
            "content_base64": encoded,
            "idempotency_key": "viewer-import",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    assert!(response.status() == 403 || response.status() == 404);

    let unauthenticated = app.post("/w/migration-authz/migration/imports").json(json!({})).await;
    unauthenticated.assert_status(401);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr_a_regression_preserves_valid_rows_and_tracks_row_inventory() -> laravel::Result<()> {
    let bank_csv = concat!(
        "Description,Date,Amount\n",
        "Coffee,2026-11-01,100.12345678\n",
        "Subtotal Cafe,2026-11-02,42.00\n",
    );
    let parsed = parse_qbo_export("Bank.csv", None, bank_csv.as_bytes()).expect("bank csv parses");
    assert_eq!(parsed.object_count, 2);
    assert_eq!(parsed.quarantined_count, 0);
    assert_eq!(parsed.members[0].row_inventory.non_blank_row_count, 2);
    assert_eq!(parsed.members[0].row_inventory.data_row_count, 2);
    assert_eq!(parsed.members[0].row_inventory.structural_aggregate_row_count, 0);
    assert_eq!(parsed.members[0].row_inventory.structural_section_row_count, 0);
    let sum: laravel::numeric::Decimal = parsed
        .objects
        .iter()
        .map(|obj| {
            let raw = obj.canonical_payload_json["normalized"]["amount"]
                .as_str()
                .expect("normalized amount");
            app::accounting::parse_import_decimal(raw).expect("exact decimal")
        })
        .fold(laravel::numeric::Decimal::from(0), |acc, val| acc + val);
    assert_eq!(sum.normalized().to_string(), "142.12345678");

    let customers_csv = "Name,Email\nAna,\nBen,ben@example.com\n";
    let parsed_customers = parse_qbo_export("Customers.csv", None, customers_csv.as_bytes()).expect("customers parse");
    assert_eq!(parsed_customers.object_count, 2);
    assert_eq!(parsed_customers.quarantined_count, 0);
    assert_eq!(
        parsed_customers.objects[0].canonical_payload_json["fields"]["name"],
        json!("Ana")
    );
    assert_eq!(
        parsed_customers.objects[1].canonical_payload_json["fields"]["name"],
        json!("Ben")
    );

    // Class & location exports preceded by a report title must preserve name-only rows.
    let classes_csv = "QuickBooks Online\nClass List\nName,Active\nNorth,\nSouth,Yes\n";
    let parsed_classes = parse_qbo_export("Classes.csv", None, classes_csv.as_bytes()).expect("classes parse");
    assert_eq!(parsed_classes.object_count, 2);
    assert_eq!(parsed_classes.quarantined_count, 0);
    assert_eq!(
        parsed_classes.objects[0].canonical_payload_json["fields"]["name"],
        json!("North")
    );

    let locations_csv = "QuickBooks Online\nLocation List\nName,Active\nManila,\nCebu,Yes\n";
    let parsed_locations = parse_qbo_export("Locations.csv", None, locations_csv.as_bytes()).expect("locations parse");
    assert_eq!(parsed_locations.object_count, 2);
    assert_eq!(parsed_locations.quarantined_count, 0);
    assert_eq!(
        parsed_locations.objects[0].canonical_payload_json["fields"]["name"],
        json!("Manila")
    );

    // Indented report section headings in General Ledger exports must be treated as structural headings.
    let indented_gl = concat!(
        "QuickBooks Online\n",
        "General Ledger\n",
        "date,transaction_type,transaction_id,memo,account,debit,credit\n",
        ",Operating Account,,,,,\n",
        "11/13/2026,Journal,T-1,Opening,Checking,50.00,\n",
        "11/13/2026,Journal,T-1,Opening,Revenue,,50.00\n",
        "Total for Operating Account,,,,,50.00,\n",
    );
    let parsed_gl = parse_qbo_export("GeneralLedger.csv", None, indented_gl.as_bytes()).expect("indented gl parses");
    assert_eq!(parsed_gl.object_count, 2);
    assert_eq!(parsed_gl.quarantined_count, 0);
    assert_eq!(parsed_gl.members[0].row_inventory.structural_section_row_count, 1);
    assert_eq!(parsed_gl.members[0].row_inventory.structural_aggregate_row_count, 1);

    // Titled bank export with an incomplete description-only row must quarantine it, never drop it as a heading.
    let titled_bank =
        "QuickBooks Online\nBank Transactions\nDate,Description,Amount\n,Orphan Coffee,\n2026-11-01,Valid,10.00\n";
    let parsed_titled_bank = parse_qbo_export("Bank.csv", None, titled_bank.as_bytes()).expect("titled bank parses");
    assert_eq!(parsed_titled_bank.object_count, 2);
    assert_eq!(parsed_titled_bank.quarantined_count, 1);
    assert_eq!(
        parsed_titled_bank.members[0].row_inventory.structural_section_row_count,
        0
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr_a_regression_rejects_conflicting_bank_amounts_malformed_decimals_and_accepts_equal_dates()
-> laravel::Result<()> {
    let conflicting = concat!(
        "Date,Description,Amount,Debit,Credit\n",
        "2026-11-01,Three columns,100.12345678,300,200\n",
        "2026-11-02,Scale8 mismatch,100.12345678,,100.12345679\n",
        "2026-11-03,Opposite sign,100.00,100.00,\n",
        "2026-11-04,Consistent outflow,-100.12345678,100.12345678,\n",
        "2026-11-05,Consistent inflow,250.50,,250.50\n",
    );
    let parsed = parse_qbo_export("Bank.csv", None, conflicting.as_bytes()).expect("bank conflicts parse");
    assert_eq!(parsed.object_count, 5);
    assert_eq!(parsed.quarantined_count, 3);
    assert_eq!(
        parsed.objects[0].disposition_reason.as_deref(),
        Some("both_debit_and_credit_in_bank_row")
    );
    assert_eq!(
        parsed.objects[1].disposition_reason.as_deref(),
        Some("conflicting_bank_amount_columns")
    );
    assert_eq!(
        parsed.objects[2].disposition_reason.as_deref(),
        Some("conflicting_bank_amount_columns")
    );
    assert_eq!(parsed.objects[3].disposition, "pending");
    assert_eq!(
        parsed.objects[3].canonical_payload_json["normalized"]["amount"],
        json!("-100.12345678")
    );
    assert_eq!(
        parsed.objects[3].canonical_payload_json["normalized"]["direction"],
        json!("outflow")
    );
    assert_eq!(parsed.objects[4].disposition, "pending");
    assert_eq!(
        parsed.objects[4].canonical_payload_json["normalized"]["amount"],
        json!("250.5")
    );
    assert_eq!(
        parsed.objects[4].canonical_payload_json["normalized"]["direction"],
        json!("inflow")
    );

    let malformed_money = concat!(
        "Date,Description,Amount\n",
        "2026-11-01,Double neg,(-100.12345678)\n",
        "2026-11-02,Embedded symbol,1$25.00\n",
        "2026-11-03,Double currency,PHPPHP 125.00\n",
        "2026-11-04,Parens outflow,(125.00)\n",
        "2026-11-05,Minus outflow,-PHP 125.00\n",
        "2026-11-06,Grouped inflow,\"₱1,250.50\"\n",
    );
    let parsed_money = parse_qbo_export("Bank.csv", None, malformed_money.as_bytes()).expect("money cases parse");
    assert_eq!(parsed_money.object_count, 6);
    assert_eq!(parsed_money.quarantined_count, 3);
    for (idx, obj) in parsed_money.objects.iter().enumerate().take(3) {
        assert_eq!(
            obj.disposition_reason.as_deref(),
            Some("invalid_decimal_in_amount"),
            "row {idx} must be quarantined"
        );
    }
    assert_eq!(
        parsed_money.objects[3].canonical_payload_json["normalized"]["amount"],
        json!("-125")
    );
    assert_eq!(
        parsed_money.objects[3].canonical_payload_json["normalized"]["direction"],
        json!("outflow")
    );
    assert_eq!(
        parsed_money.objects[4].canonical_payload_json["normalized"]["amount"],
        json!("-125")
    );
    assert_eq!(
        parsed_money.objects[4].canonical_payload_json["normalized"]["direction"],
        json!("outflow")
    );
    assert_eq!(
        parsed_money.objects[5].canonical_payload_json["normalized"]["amount"],
        json!("1250.5")
    );

    let dates = concat!(
        "Date,Description,Amount\n",
        "11/11/2026,Equal slash,10.00\n",
        "03-03-2026,Equal dash,20.00\n",
        "03/04/2026,Ambiguous,30.00\n",
        "02/30/2026,Impossible,40.00\n",
    );
    let parsed_dates = parse_qbo_export("Bank.csv", None, dates.as_bytes()).expect("date cases parse");
    assert_eq!(parsed_dates.object_count, 4);
    assert_eq!(parsed_dates.quarantined_count, 2);
    assert_eq!(
        parsed_dates.objects[0].canonical_payload_json["normalized"]["date"],
        json!("2026-11-11")
    );
    assert_eq!(
        parsed_dates.objects[1].canonical_payload_json["normalized"]["date"],
        json!("2026-03-03")
    );
    assert_eq!(
        parsed_dates.objects[2].disposition_reason.as_deref(),
        Some("ambiguous_date_in_date")
    );
    assert_eq!(
        parsed_dates.objects[3].disposition_reason.as_deref(),
        Some("invalid_date_in_date")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr_a_regression_independent_inventory_detects_dropped_source_object(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = workspace(&app, "migration-dropped-row").await;
    let csv = concat!(
        "Description,Date,Amount\n",
        "Coffee,2026-11-01,100.12345678\n",
        "Subtotal Cafe,2026-11-02,42.00\n",
    );
    let imported = with_workspace_context(ws_id, Some(owner.id as i64), WorkspaceRole::Owner, async move |_ctx| {
        MigrationSnapshotImportService::import(MigrationSnapshotImportInput {
            workspace_id: ws_id,
            actor_user_id: owner.id as i64,
            filename: "Bank.csv".to_string(),
            content_type: Some("text/csv".to_string()),
            bytes: csv.as_bytes().to_vec(),
            idempotency_key: "dropped-row-test".to_string(),
            cutoff_date: Date::new(2026, 11, 30).unwrap(),
            migration_mode: "full_history".to_string(),
            source_product_region: Some("US".to_string()),
        })
        .await
    })
    .await?;

    // Simulate a legacy/dropped-row artifact: store a second immutable source artifact
    // containing 2 bank rows with no corresponding persisted migration_objects.
    let unpersisted_artifact_id = laravel::str::uuid();
    let unpersisted_corr = laravel::str::uuid();
    let unpersisted_bytes = csv.as_bytes().to_vec();
    let unpersisted_hash = {
        use sha2::{Digest, Sha256};
        hex::encode(Sha256::digest(&unpersisted_bytes))
    };
    let unpersisted_len = unpersisted_bytes.len() as i64;
    let owner_id = owner.id as i64;
    db::query!(
        "INSERT INTO migration_source_artifacts (
             id, workspace_id, batch_id, artifact_kind, filename, content_type, byte_size,
             content_sha256, payload_sha256, data, parser_version, encryption_state,
             redaction_state, retention_class, metadata, actor_type, actor_user_id, correlation_id
         ) VALUES (
             {unpersisted_artifact_id}, {ws_id}, {imported.batch_id}, 'csv', 'DroppedBank.csv', 'text/csv', {unpersisted_len},
             {unpersisted_hash}, {unpersisted_hash}, {unpersisted_bytes}, 'books.qbo-file-parser.v1', 'plaintext_bounded',
             'none', 'migration_evidence', '{{}}'::jsonb, 'user', {owner_id}, {unpersisted_corr}
         )"
    )
    .insert()
    .await?;

    let validation = with_workspace_context(ws_id, Some(owner.id as i64), WorkspaceRole::Owner, async move |_ctx| {
        app::migration::mapping_review::MigrationMappingReviewService::generate_proposals(
            ws_id,
            imported.batch_id,
            owner.id as i64,
        )
        .await?;
        app::migration::verification::MigrationVerificationService::validate_pre_commit(
            ws_id,
            imported.batch_id,
            owner.id as i64,
        )
        .await
    })
    .await?;
    assert_eq!(validation.overall_result, "failed");
    let count_mismatch: i64 = db::query!(
        "SELECT COUNT(*) FROM migration_exceptions
         WHERE workspace_id = {ws_id}
           AND verification_report_id = {validation.verification_report_id}
           AND reason_code = 'source_inventory_count_mismatch'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(count_mismatch, 1);
    let bank_mismatch: i64 = db::query!(
        "SELECT COUNT(*) FROM migration_exceptions
         WHERE workspace_id = {ws_id}
           AND verification_report_id = {validation.verification_report_id}
           AND reason_code = 'source_bank_inventory_mismatch'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert!(bank_mismatch >= 1);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr_b_regression_blank_workspace_vs_seeded_and_custom_reference_rejection(
    app: Application,
) -> laravel::Result<()> {
    let owner = create_user("pr-b-blank@example.com").await;

    // 1. Standard workspace seeds COA/tax rows and must be rejected for v1 QBO migration.
    let seeded_res = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": "Seeded Co",
            "slug": "pr-b-seeded",
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
        }))
        .await;
    seeded_res.assert_status(201);
    let seeded_ws: Uuid = seeded_res.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
    let seeded_account_count: i64 = db::query!("SELECT COUNT(*) FROM accounts WHERE workspace_id = {seeded_ws}")
        .scalar()
        .await?
        .unwrap_or(0);
    assert!(seeded_account_count > 0, "standard workspace must keep seeded COA");

    let csv_b64 = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        b"Description,Date,Amount\nCoffee,2026-11-01,10.00\n",
    );
    let seeded_import = app
        .post("/w/pr-b-seeded/migration/imports")
        .acting_as(&owner)
        .json(json!({
            "filename": "Bank.csv",
            "content_type": "text/csv",
            "content_base64": csv_b64,
            "idempotency_key": "pr-b-seeded-import",
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    seeded_import.assert_status(422);
    let seeded_account_count_after: i64 = db::query!("SELECT COUNT(*) FROM accounts WHERE workspace_id = {seeded_ws}")
        .scalar()
        .await?
        .unwrap_or(0);
    assert_eq!(
        seeded_account_count_after, seeded_account_count,
        "rejected import must never delete existing accounts"
    );

    // 2. Blank workspace has 0 accounts and 0 tax codes and accepts v1 QBO migration.
    let blank_res = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": "Blank Migration Co",
            "slug": "pr-b-blank",
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
            "blank_for_migration": true,
        }))
        .await;
    blank_res.assert_status(201);
    let blank_ws: Uuid = blank_res.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
    let blank_counts: (i64, i64) = db::query!(
        "SELECT (SELECT COUNT(*) FROM accounts WHERE workspace_id = {blank_ws}),
                (SELECT COUNT(*) FROM tax_codes WHERE workspace_id = {blank_ws})"
    )
    .select_one_as()
    .await?
    .unwrap();
    assert_eq!(blank_counts, (0, 0));

    let blank_import = app
        .post("/w/pr-b-blank/migration/imports")
        .acting_as(&owner)
        .json(json!({
            "filename": "Bank.csv",
            "content_type": "text/csv",
            "content_base64": csv_b64,
            "idempotency_key": "pr-b-blank-import",
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    blank_import.assert_status(201);

    // 3. Blank workspace with custom reference data (dimension) must be rejected.
    let custom_res = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": "Custom Ref Co",
            "slug": "pr-b-custom-ref",
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
            "blank_for_migration": true,
        }))
        .await;
    custom_res.assert_status(201);
    let custom_ws: Uuid = custom_res.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
    let dim_id = laravel::str::uuid();
    db::query!(
        "INSERT INTO dimensions (id, workspace_id, dimension_type, code, name, is_active)
         VALUES ({dim_id}, {custom_ws}, 'class', 'OPS', 'Operations', true)"
    )
    .insert()
    .await?;
    let custom_import = app
        .post("/w/pr-b-custom-ref/migration/imports")
        .acting_as(&owner)
        .json(json!({
            "filename": "Bank.csv",
            "content_type": "text/csv",
            "content_base64": csv_b64,
            "idempotency_key": "pr-b-custom-ref-import",
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    custom_import.assert_status(422);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr_b_regression_unusable_upload_stays_normal_and_owner_can_abandon_no_effect_trial(
    app: Application,
) -> laravel::Result<()> {
    let (ws_id, owner) = workspace(&app, "pr-b-trial-exit").await;
    let accountant = create_user("pr-b-accountant@example.com").await;
    let member_id = laravel::str::uuid();
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({member_id}, {ws_id}, {accountant.id}, 'accountant')"
    )
    .insert()
    .await?;

    // 1. Unusable/corrupt ZIP produces a quarantined batch WITHOUT locking the workspace into migration_trial.
    let bad_zip_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, b"not-a-valid-zip");
    let bad_upload = app
        .post("/w/pr-b-trial-exit/migration/imports")
        .acting_as(&owner)
        .json(json!({
            "filename": "corrupt.zip",
            "content_type": "application/zip",
            "content_base64": bad_zip_b64,
            "idempotency_key": "pr-b-bad-zip",
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    bad_upload.assert_status(201);
    assert_eq!(bad_upload.json()["import"]["status"], "quarantined");

    let mode_after_bad: (String, String, i64) = db::query!(
        "SELECT current_authoritative_system, migration_interaction_mode, version
         FROM workspace_migration_states WHERE workspace_id = {ws_id}"
    )
    .select_one_as()
    .await?
    .unwrap();
    assert_eq!(mode_after_bad.0, "books");
    assert_eq!(mode_after_bad.1, "normal");

    // 2. Valid import enters migration_trial.
    let valid_csv_b64 = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        b"Description,Date,Amount\nCoffee,2026-11-01,10.00\n",
    );
    let good_upload = app
        .post("/w/pr-b-trial-exit/migration/imports")
        .acting_as(&owner)
        .json(json!({
            "filename": "Bank.csv",
            "content_type": "text/csv",
            "content_base64": valid_csv_b64,
            "idempotency_key": "pr-b-good-csv",
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    good_upload.assert_status(201);
    let batch_id = good_upload.json()["import"]["batch_id"].as_str().unwrap().to_string();

    let trial_state: (String, String, i64) = db::query!(
        "SELECT current_authoritative_system, migration_interaction_mode, version
         FROM workspace_migration_states WHERE workspace_id = {ws_id}"
    )
    .select_one_as()
    .await?
    .unwrap();
    assert_eq!(trial_state.0, "quickbooks_online");
    assert_eq!(trial_state.1, "migration_trial");

    // 3. Accountant cannot abandon trial (owner-only -> 403).
    let accountant_abandon = app
        .post("/w/pr-b-trial-exit/migration/trial/abandon")
        .acting_as(&accountant)
        .json(json!({ "expected_version": trial_state.2 }))
        .await;
    accountant_abandon.assert_status(403);

    // 4. Stale expected_version fails closed (409).
    let stale_abandon = app
        .post("/w/pr-b-trial-exit/migration/trial/abandon")
        .acting_as(&owner)
        .json(json!({ "expected_version": trial_state.2 - 1 }))
        .await;
    stale_abandon.assert_status(409);

    // 5. Owner with matching expected_version succeeds, cancels open trial batch, restores books/normal.
    let owner_abandon = app
        .post("/w/pr-b-trial-exit/migration/trial/abandon")
        .acting_as(&owner)
        .json(json!({ "expected_version": trial_state.2 }))
        .await;
    owner_abandon.assert_status(200);
    assert_eq!(owner_abandon.json()["trial"]["next_interaction_mode"], "normal");
    assert_eq!(owner_abandon.json()["trial"]["cancelled_batch_ids"], json!([batch_id]));

    let restored_state: (String, String, i64) = db::query!(
        "SELECT current_authoritative_system, migration_interaction_mode, version
         FROM workspace_migration_states WHERE workspace_id = {ws_id}"
    )
    .select_one_as()
    .await?
    .unwrap();
    assert_eq!(restored_state.0, "books");
    assert_eq!(restored_state.1, "normal");
    assert_eq!(restored_state.2, trial_state.2 + 1);

    // 6. Second abandon fails closed (409) since workspace is no longer in migration_trial.
    let repeat_abandon = app
        .post("/w/pr-b-trial-exit/migration/trial/abandon")
        .acting_as(&owner)
        .json(json!({ "expected_version": restored_state.2 }))
        .await;
    repeat_abandon.assert_status(409);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn pr_b_regression_early_validation_does_not_strand_and_failed_no_effect_recovers(
    app: Application,
) -> laravel::Result<()> {
    let (ws_id, owner) = workspace(&app, "pr-b-early-val").await;
    let csv_b64 = base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        b"Description,Date,Amount\nCoffee,2026-11-01,10.00\n",
    );
    let import_res = app
        .post("/w/pr-b-early-val/migration/imports")
        .acting_as(&owner)
        .json(json!({
            "filename": "Bank.csv",
            "content_type": "text/csv",
            "content_base64": csv_b64,
            "idempotency_key": "pr-b-early-val-import",
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        }))
        .await;
    import_res.assert_status(201);
    let batch_id: Uuid = import_res.json()["import"]["batch_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // 1. Calling pre-commit validation before generating mapping proposals fails with 422
    //    and leaves the batch in mapping_review (never stranding it).
    let early_val = app
        .post(format!(
            "/w/pr-b-early-val/migration/batches/{batch_id}/pre-commit-validation"
        ))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    early_val.assert_status(422);

    let status_after_early: String =
        db::query!("SELECT status FROM migration_batches WHERE workspace_id = {ws_id} AND id = {batch_id}")
            .scalar()
            .await?
            .unwrap();
    assert_eq!(status_after_early, "mapping_review");

    // 2. Generating mapping proposals immediately succeeds.
    let gen_res = app
        .post(format!(
            "/w/pr-b-early-val/migration/batches/{batch_id}/mapping-proposals"
        ))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    gen_res.assert_status(201);

    // 3. A legacy/pre-existing no-effect failed batch recovers cleanly to mapping_review on generate_proposals.
    let owner_id = owner.id as i64;
    db::transaction(async move |tx| {
        let ev1 = laravel::str::uuid();
        let ev2 = laravel::str::uuid();
        let corr = laravel::str::uuid();
        db::query!(
            tx,
            "INSERT INTO migration_batch_events (
                 id, workspace_id, batch_id, event_type, previous_status, next_status,
                 reason, batch_version, actor_type, actor_user_id, correlation_id
             ) VALUES
             ({ev1}, {ws_id}, {batch_id}, 'status_transition', 'mapping_review', 'validating', 'test', 4, 'user', {owner_id}, {corr})"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "UPDATE migration_batches SET status = 'validating', version = version + 1
             WHERE workspace_id = {ws_id} AND id = {batch_id}"
        )
        .statement()
        .await?;
        db::query!(
            tx,
            "INSERT INTO migration_batch_events (
                 id, workspace_id, batch_id, event_type, previous_status, next_status,
                 reason, batch_version, actor_type, actor_user_id, correlation_id
             ) VALUES
             ({ev2}, {ws_id}, {batch_id}, 'status_transition', 'validating', 'failed', 'test', 5, 'user', {owner_id}, {corr})"
        )
        .insert()
        .await?;
        db::query!(
            tx,
            "UPDATE migration_batches SET status = 'failed', version = version + 1
             WHERE workspace_id = {ws_id} AND id = {batch_id}"
        )
        .statement()
        .await?;
        Ok::<(), laravel::Error>(())
    })
    .await?;

    let recover_res = app
        .post(format!(
            "/w/pr-b-early-val/migration/batches/{batch_id}/mapping-proposals"
        ))
        .acting_as(&owner)
        .json(json!({}))
        .await;
    recover_res.assert_status(200);
    let recovered_status: String =
        db::query!("SELECT status FROM migration_batches WHERE workspace_id = {ws_id} AND id = {batch_id}")
            .scalar()
            .await?
            .unwrap();
    assert_eq!(recovered_status, "mapping_review");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_rule_neither_changes_in_a_trial_nor_blocks_the_next_import(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = workspace(&app, "rule-in-trial").await;
    let send = async |path: String, body: serde_json::Value| {
        app.post(format!("/w/rule-in-trial/{path}"))
            .acting_as(&owner)
            .json(body)
            .await
    };
    let rule = |key: &str| {
        json!({
            "name": "Fuel",
            "priority": 10,
            "ast": {
                "schema_version": 1,
                "evaluator_version": 1,
                "normalizer_version": 1,
                "condition": {"all": [{"field": "direction", "op": "eq", "value": "outflow"}]},
                "actions": [{"family": "add_tag", "tags": ["fuel"]}],
            },
            "idempotency_key": key,
        })
    };
    let export = |key: &str| {
        json!({
            "filename": "Bank.csv",
            "content_type": "text/csv",
            "content_base64": base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                b"Description,Date,Amount\nCoffee,2026-11-01,10.00\n",
            ),
            "idempotency_key": key,
            "migration_mode": "full_history",
            "cutoff_date": "2026-11-30",
        })
    };
    let created = send("rules".to_string(), rule("before-the-trial")).await;
    created.assert_status(201);
    let rule_id = created.json()["rule_id"].as_str().expect("rule id").to_string();

    send("migration/imports".to_string(), export("wrong-export"))
        .await
        .assert_status(201);

    send("rules".to_string(), rule("in-the-trial")).await.assert_status(409);
    let mut edit = rule("edit-in-the-trial");
    edit["base_version_id"] = created.json()["version_id"].clone();
    send(format!("rules/{rule_id}/revisions"), edit)
        .await
        .assert_status(409);
    send(
        format!("rules/{rule_id}/transitions"),
        json!({
            "version_id": created.json()["version_id"],
            "lifecycle_version": 1,
            "target_status": "pending_approval",
            "idempotency_key": "submit-in-the-trial",
        }),
    )
    .await
    .assert_status(409);

    let version: Option<i64> =
        db::query!("SELECT version FROM workspace_migration_states WHERE workspace_id = {ws_id}")
            .scalar()
            .await?;
    send(
        "migration/trial/abandon".to_string(),
        json!({ "expected_version": version }),
    )
    .await
    .assert_status(200);
    send("migration/imports".to_string(), export("right-export"))
        .await
        .assert_status(201);
    Ok(())
}
