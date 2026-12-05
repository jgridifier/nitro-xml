// SPDX-License-Identifier: MIT
//! Data-validation rules read from a sheet, list resolution and enforcement on typed input (#777).
//! The workbook is built here (stored zip) so every rule under test is visible next to its test.
use nitro_xml_opc::opc::Package;
use nitro_xml_xlsx::editor::EditorSession;
use nitro_xml_xlsx::validation::{AlertStyle, Verdict, DEFAULT_ERROR, DEFAULT_TITLE};
use serde_json::json;

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A minimal stored (method 0) zip.
fn zip(parts: &[(&str, String)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, body) in parts {
        let data = body.as_bytes();
        let offset = out.len() as u32;
        let crc = crc32(data);
        let head = |out: &mut Vec<u8>, central: bool| {
            if central {
                out.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 0]);
            } else {
                out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
            }
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&[0, 0]);
        };
        head(&mut out, false);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        head(&mut central, true);
        central.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
    out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

fn text_cell(r: &str, t: &str) -> String {
    format!("<c r=\"{r}\" t=\"inlineStr\"><is><t>{t}</t></is></c>")
}

/// The `<dataValidations>` block of the Sheet1 fixture, verbatim (odd spacing and attribute order
/// on purpose: a rewrite would change it).
const RULES: &str = concat!(
    "<dataValidations count=\"16\">",
    "<dataValidation type=\"list\" allowBlank=\"1\" showErrorMessage=\"1\" errorTitle=\"Invalid status\" error=\"Pick one of the four statuses.\" sqref=\"B2\"><formula1>\"Open,In review,On hold,Closed\"</formula1></dataValidation>",
    "<dataValidation type=\"list\" showErrorMessage=\"1\" sqref=\"B3\"><formula1>$F$1:$F$3</formula1></dataValidation>",
    "<dataValidation type=\"list\" showErrorMessage=\"1\" sqref=\"B4\"><formula1>Lists!$A$1:$A$3</formula1></dataValidation>",
    "<dataValidation type=\"list\" showErrorMessage=\"1\" sqref=\"B5\"><formula1>Colors</formula1></dataValidation>",
    "<dataValidation type=\"list\" showDropDown=\"1\" showErrorMessage=\"1\" sqref=\"B6\"><formula1>\"x,y\"</formula1></dataValidation>",
    "<dataValidation type=\"list\" showErrorMessage=\"1\" sqref=\"B7\"><formula1>OFFSET($F$1,0,0,2,1)</formula1></dataValidation>",
    "<dataValidation type=\"whole\" operator=\"between\" allowBlank=\"1\" showErrorMessage=\"1\" sqref=\"C2\"><formula1>1</formula1><formula2>10</formula2></dataValidation>",
    "<dataValidation type=\"decimal\" operator=\"greaterThan\" showErrorMessage=\"1\" sqref=\"C3\"><formula1>0.5</formula1></dataValidation>",
    "<dataValidation type=\"date\" operator=\"between\" showErrorMessage=\"1\" sqref=\"C4\"><formula1>44197</formula1><formula2>44561</formula2></dataValidation>",
    "<dataValidation type=\"time\" operator=\"between\" showErrorMessage=\"1\" sqref=\"C5\"><formula1>0.25</formula1><formula2>0.75</formula2></dataValidation>",
    "<dataValidation type=\"textLength\" operator=\"lessThanOrEqual\" errorStyle=\"warning\" showErrorMessage=\"1\" sqref=\"C6\"><formula1>5</formula1></dataValidation>",
    "<dataValidation type=\"custom\" showErrorMessage=\"1\" sqref=\"C7\"><formula1>AND(ISNUMBER(C7),C7&gt;0)</formula1></dataValidation>",
    "<dataValidation type=\"whole\" operator=\"notBetween\" errorStyle=\"information\" showErrorMessage=\"1\" sqref=\"D2\"><formula1>5</formula1><formula2>10</formula2></dataValidation>",
    "<dataValidation type=\"whole\" operator=\"equal\" showErrorMessage=\"1\" sqref=\"D3\"><formula1>7</formula1></dataValidation>",
    "<dataValidation type=\"whole\" operator=\"lessThan\" sqref=\"D4\"><formula1>3</formula1></dataValidation>",
    "<dataValidation type=\"decimal\" operator=\"notEqual\" showInputMessage=\"1\" showErrorMessage=\"1\" promptTitle=\"Rate\" prompt=\"Anything but zero.\" sqref=\"E2\"><formula1>0</formula1></dataValidation>",
    "</dataValidations>"
);

/// Excel 2010+ keeps a list that reads another sheet in `extLst`, not in `<dataValidations>`.
const X14_RULES: &str = concat!(
    "<extLst><ext uri=\"{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\">",
    "<x14:dataValidations xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\" count=\"1\">",
    "<x14:dataValidation type=\"list\" allowBlank=\"1\" showErrorMessage=\"1\"><x14:formula1><xm:f>Lists!$A$1:$A$3</xm:f></x14:formula1><xm:sqref>G2</xm:sqref></x14:dataValidation>",
    "</x14:dataValidations></ext></extLst>"
);

fn workbook() -> Vec<u8> {
    let mut rows = String::new();
    for (i, v) in ["Red", "Green", "Blue"].iter().enumerate() {
        rows.push_str(&format!(
            "<row r=\"{}\">{}</row>",
            i + 1,
            text_cell(&format!("F{}", i + 1), v)
        ));
    }
    let sheet1 = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>{rows}</sheetData>{RULES}{X14_RULES}</worksheet>"
    );
    let lists = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>{}</sheetData></worksheet>",
        ["Low", "Mid", "High"]
            .iter()
            .enumerate()
            .map(|(i, v)| format!(
                "<row r=\"{}\">{}{}</row>",
                i + 1,
                text_cell(&format!("A{}", i + 1), v),
                text_cell(&format!("B{}", i + 1), ["Cyan", "Magenta", "Yellow"][i])
            ))
            .collect::<String>()
    );
    zip(&[
        (
            "[Content_Types].xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/worksheets/sheet2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/></Types>".into(),
        ),
        (
            "_rels/.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>".into(),
        ),
        (
            "xl/workbook.xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"Lists\" sheetId=\"2\" r:id=\"rId2\"/></sheets><definedNames><definedName name=\"Colors\">Lists!$B$1:$B$3</definedName></definedNames></workbook>".into(),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet2.xml\"/></Relationships>".into(),
        ),
        ("xl/worksheets/sheet1.xml", sheet1),
        ("xl/worksheets/sheet2.xml", lists),
    ])
}

fn session() -> EditorSession {
    EditorSession::open(&workbook()).expect("open fixture")
}

fn items(s: &EditorSession, a1: &str) -> Vec<String> {
    let (row, col) = at(a1);
    let info = s.validation_info(0, row, col).expect("rule info");
    info["items"]
        .as_array()
        .unwrap_or_else(|| panic!("{a1}: no items in {info}"))
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}

fn at(a1: &str) -> (u32, u32) {
    let col = (a1.as_bytes()[0] - b'A') as u32;
    (a1[1..].parse::<u32>().unwrap() - 1, col)
}

fn ok(s: &EditorSession, a1: &str, text: &str) -> bool {
    let (row, col) = at(a1);
    matches!(s.validate_input(0, row, col, text), Verdict::Valid)
}

#[test]
fn list_sources_resolve_inline_range_cross_sheet_and_defined_name() {
    // Catches: a dropdown that only knows inline lists, so range, other-sheet and named-range sources show an empty list.
    let s = session();
    assert_eq!(items(&s, "B2"), ["Open", "In review", "On hold", "Closed"]);
    assert_eq!(items(&s, "B3"), ["Red", "Green", "Blue"]);
    assert_eq!(items(&s, "B4"), ["Low", "Mid", "High"]);
    assert_eq!(items(&s, "B5"), ["Cyan", "Magenta", "Yellow"]);
}

#[test]
fn x14_cross_sheet_list_from_ext_lst_is_read() {
    // Catches: lists Excel 2010+ stores in x14 extLst (the usual home of a cross-sheet source) showing no arrow and no enforcement.
    let s = session();
    assert_eq!(items(&s, "G2"), ["Low", "Mid", "High"]);
    assert!(ok(&s, "G2", "mid") && !ok(&s, "G2", "Top"));
}

#[test]
fn show_drop_down_one_hides_the_arrow_and_unresolvable_sources_show_none() {
    // Catches: reading showDropDown="1" as "show" (OOXML inverts it), and an OFFSET() source raising an arrow with no list.
    let s = session();
    let hidden = s.validation_info(0, 5, 1);
    assert!(
        hidden.is_none(),
        "showDropDown=1 must hide the arrow: {hidden:?}"
    );
    assert!(s.validation_info(0, 6, 1).is_none());
    assert_eq!(s.validation_info(0, 1, 1).unwrap()["arrow"], json!(true));
}

#[test]
fn list_enforcement_is_case_sensitive_inline_and_insensitive_for_ranges() {
    // Catches: "open" accepted against an inline list (Excel is case-sensitive there) or "green" refused against a range.
    let s = session();
    assert!(ok(&s, "B2", "Closed"));
    assert!(!ok(&s, "B2", "closed"));
    assert!(!ok(&s, "B2", "Pending"));
    assert!(ok(&s, "B3", "green"));
    assert!(ok(&s, "B4", "High"));
    assert!(!ok(&s, "B4", "Huge"));
    assert!(ok(&s, "B5", "Yellow"));
    assert!(!ok(&s, "B5", "Black"));
}

#[test]
fn unevaluable_list_source_and_custom_formula_are_allowed() {
    // Catches: a custom or OFFSET() rule blocking every entry (or erroring) because Nitro cannot evaluate it.
    let s = session();
    assert!(ok(&s, "B7", "anything at all"));
    assert!(ok(&s, "C7", "-5"));
    assert!(ok(&s, "C7", "text"));
}

#[test]
fn whole_decimal_and_operators() {
    // Catches: a decimal accepted by a whole-number rule, text accepted by a numeric rule, or an operator read backwards.
    let s = session();
    assert!(ok(&s, "C2", "1") && ok(&s, "C2", "10") && ok(&s, "C2", "5"));
    assert!(
        !ok(&s, "C2", "11") && !ok(&s, "C2", "0") && !ok(&s, "C2", "2.5") && !ok(&s, "C2", "abc")
    );
    assert!(ok(&s, "C3", "0.51") && !ok(&s, "C3", "0.5") && !ok(&s, "C3", "-1"));
    assert!(ok(&s, "D2", "4") && ok(&s, "D2", "11") && !ok(&s, "D2", "5") && !ok(&s, "D2", "10"));
    assert!(ok(&s, "D3", "7") && !ok(&s, "D3", "8"));
    assert!(ok(&s, "E2", "1.5") && !ok(&s, "E2", "0"));
}

#[test]
fn date_time_and_text_length() {
    // Catches: typed dates compared as text, time rules using the date part, and text length counting bytes.
    let s = session();
    assert!(ok(&s, "C4", "2021-06-15") && ok(&s, "C4", "6/15/2021"));
    assert!(!ok(&s, "C4", "2022-01-01") && !ok(&s, "C4", "2020-12-31") && !ok(&s, "C4", "soon"));
    assert!(ok(&s, "C5", "12:00") && !ok(&s, "C5", "23:30") && !ok(&s, "C5", "5:00"));
    assert!(ok(&s, "C6", "abcde") && ok(&s, "C6", "héllo") && !ok(&s, "C6", "abcdef"));
}

#[test]
fn blank_formula_and_missing_error_message_are_never_refused() {
    // Catches: clearing a validated cell blocked, formulas rejected before they calculate, and rules without showErrorMessage enforced (D4 has none).
    let s = session();
    assert!(ok(&s, "C2", ""));
    assert!(ok(&s, "B2", ""));
    assert!(ok(&s, "C2", "=ROW()+100"));
    assert!(ok(&s, "D4", "99"));
    assert!(ok(&s, "A1", "no rule on this cell"));
}

#[test]
fn alert_uses_the_files_wording_and_style_with_excels_defaults() {
    // Catches: the file's errorTitle/error ignored, the alert style always Stop, or an empty default message.
    let s = session();
    let (row, col) = at("B2");
    let Verdict::Invalid(v) = s.validate_input(0, row, col, "Pending") else {
        panic!("expected a violation");
    };
    assert_eq!(v.style, AlertStyle::Stop);
    assert_eq!(v.title, "Invalid status");
    assert_eq!(v.message, "Pick one of the four statuses.");

    let (row, col) = at("C6");
    let Verdict::Invalid(v) = s.validate_input(0, row, col, "toolong") else {
        panic!("expected a violation");
    };
    assert_eq!(v.style, AlertStyle::Warning);
    assert_eq!(
        (v.title.as_str(), v.message.as_str()),
        (DEFAULT_TITLE, DEFAULT_ERROR)
    );

    let (row, col) = at("D2");
    let Verdict::Invalid(v) = s.validate_input(0, row, col, "7") else {
        panic!("expected a violation");
    };
    assert_eq!(v.style, AlertStyle::Information);
}

#[test]
fn input_message_is_exposed_only_when_enabled() {
    // Catches: prompts shown for rules that turned showInputMessage off, or the prompt title dropped.
    let s = session();
    let info = s.validation_info(0, 1, 4).expect("E2 has a prompt");
    assert_eq!(info["prompt"], json!("Anything but zero."));
    assert_eq!(info["promptTitle"], json!("Rate"));
    assert!(
        s.validation_info(0, 1, 2).is_none(),
        "C2 has no prompt and no arrow"
    );
}

#[test]
fn untouched_rules_survive_save_byte_for_byte() {
    // Catches: save re-serialising dataValidations (attribute order, spacing, entities) instead of carrying it.
    let original = workbook();
    let mut s = EditorSession::open(&original).unwrap();
    s.apply_raw(
        "setCellInput",
        json!({"sheet": 0, "row": 40, "col": 8, "text": "edit elsewhere"}),
    )
    .unwrap();
    let saved = s.save(&original).unwrap();
    let mut pkg = Package::open(&saved).unwrap();
    let sheet = String::from_utf8(pkg.read("xl/worksheets/sheet1.xml").unwrap().unwrap()).unwrap();
    assert!(
        sheet.contains("edit elsewhere"),
        "the edit did not reach the saved sheet"
    );
    assert!(
        sheet.contains(RULES),
        "dataValidations changed on save:\n{sheet}"
    );
    let reopened = EditorSession::open(&saved).unwrap();
    assert_eq!(items(&reopened, "B4"), ["Low", "Mid", "High"]);
}
