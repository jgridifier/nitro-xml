// SPDX-License-Identifier: MIT
//! A one-sheet workbook built in the test (stored zip), so every rule under test sits beside its test.
#![allow(dead_code)]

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
pub fn zip(parts: &[(&str, String)]) -> Vec<u8> {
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

const STYLES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/></cellXfs><dxfs count=\"1\"><dxf><font><b/><color rgb=\"FF0000FF\"/></font><fill><patternFill><bgColor rgb=\"FFDDEBF7\"/></patternFill></fill></dxf></dxfs></styleSheet>";

/// Numbers 1..=20 down column A, `Open`/`Closed` down column B, then `tail` (rules) after `sheetData`.
pub fn workbook(tail: &str) -> Vec<u8> {
    package(
        tail,
        "<sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets>",
        false,
    )
}

/// The same workbook with a second, empty sheet `My Sheet` and `names` (`<definedName>` elements) after the sheets.
pub fn workbook_with_names(names: &str) -> Vec<u8> {
    let sheets = format!(
        "<sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"My Sheet\" sheetId=\"2\" r:id=\"rId3\"/></sheets><definedNames>{names}</definedNames>"
    );
    package("", &sheets, true)
}

/// The one-sheet workbook with `rows` (`<row>` elements) as its data and `tail` after `sheetData`.
pub fn workbook_with_rows(rows: &str, tail: &str) -> Vec<u8> {
    package_rows(
        "",
        rows,
        tail,
        "<sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets>",
        false,
    )
}

fn package(tail: &str, sheets_xml: &str, two: bool) -> Vec<u8> {
    let mut rows = String::new();
    for r in 1..=20 {
        let status = if r % 2 == 0 { "Open" } else { "Closed" };
        rows.push_str(&format!(
            "<row r=\"{r}\"><c r=\"A{r}\"><v>{r}</v></c><c r=\"B{r}\" t=\"inlineStr\"><is><t>{status}</t></is></c></row>"
        ));
    }
    package_rows("", &rows, tail, sheets_xml, two)
}

/// Two sheets (`Sheet1`, `My Sheet`) whose first has `head` (`<sheetPr>` and the like) before its `sheetData` and `tail`
/// after it; `names` are `<definedName>` elements.
pub fn workbook_with_head(head: &str, tail: &str, names: &str) -> Vec<u8> {
    let sheets = format!(
        "<sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"My Sheet\" sheetId=\"2\" r:id=\"rId3\"/></sheets><definedNames>{names}</definedNames>"
    );
    package_rows(
        head,
        "<row r=\"1\"><c r=\"A1\"><v>1</v></c></row>",
        tail,
        &sheets,
        true,
    )
}

fn package_rows(head: &str, rows: &str, tail: &str, sheets_xml: &str, two: bool) -> Vec<u8> {
    let sheet = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:xr=\"http://schemas.microsoft.com/office/spreadsheetml/2014/revision\">{head}<sheetData>{rows}</sheetData>{tail}</worksheet>"
    );
    let second = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>";
    let mut parts = vec![
        (
            "[Content_Types].xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/></Types>".into(),
        ),
        (
            "_rels/.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>".into(),
        ),
        (
            "xl/workbook.xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">".to_owned() + sheets_xml + "</workbook>",
        ),
        (
            "xl/_rels/workbook.xml.rels",
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>".into(),
        ),
        ("xl/styles.xml", STYLES.into()),
        ("xl/worksheets/sheet1.xml", sheet),
    ];
    if two {
        parts[0].1 = parts[0].1.replace("</Types>", "<Override PartName=\"/xl/worksheets/sheet2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/></Types>");
        parts[3].1 = parts[3].1.replace("</Relationships>", "<Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet2.xml\"/></Relationships>");
        parts.push(("xl/worksheets/sheet2.xml", second.into()));
    }
    zip(&parts)
}

/// One part of a saved package, as text.
pub fn part(bytes: &[u8], name: &str) -> String {
    let mut package = nitro_xml_opc::opc::Package::open(bytes).expect("package");
    package
        .text(name)
        .expect("text")
        .unwrap_or_else(|| panic!("no part {name}"))
        .to_owned()
}
