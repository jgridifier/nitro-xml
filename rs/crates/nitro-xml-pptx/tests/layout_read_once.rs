// SPDX-License-Identifier: MIT
//! A deck reads each shared part (slide layout, slide master, a picture on many slides) once, not
//! once per slide (#1351).
use std::io::{Cursor, Read, Write};

use nitro_xml_opc::opc::limits;
use nitro_xml_pptx::Presentation;
use zip::write::SimpleFileOptions;

/// Ten slides on one layout and one master.
const DECK: &[u8] = include_bytes!("../../../../fixtures/generated/pptx/slides_10.pptx");

const PIC: &str = r#"<p:pic><p:nvPicPr><p:cNvPr id="9" name="Logo"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rIdLogo"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#;

/// `DECK` with one 64 KB picture placed on every slide.
fn deck_with_shared_logo() -> Vec<u8> {
    let mut src = zip::ZipArchive::new(Cursor::new(DECK)).expect("zip");
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..src.len() {
        let mut entry = src.by_index(i).expect("entry");
        let name = entry.name().expect("name").to_string();
        let mut text = String::new();
        entry.read_to_string(&mut text).expect("utf-8 part");
        if name.starts_with("ppt/slides/slide") && name.ends_with(".xml") {
            text = text.replace("</p:spTree>", &format!("{PIC}</p:spTree>"));
        } else if name.starts_with("ppt/slides/_rels/") {
            text = text.replace(
                "</Relationships>",
                r#"<Relationship Id="rIdLogo" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/logo.png"/></Relationships>"#,
            );
        } else if name == "[Content_Types].xml" && !text.contains(r#"Extension="png""#) {
            text = text.replacen(
                "<Default ",
                r#"<Default Extension="png" ContentType="image/png"/><Default "#,
                1,
            );
        }
        out.start_file(name, opts).expect("start");
        out.write_all(text.as_bytes()).expect("write");
    }
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(64 * 1024, 0);
    out.start_file("ppt/media/logo.png", opts).expect("start");
    out.write_all(&png).expect("write");
    out.finish().expect("finish").into_inner()
}

fn declared_total(bytes: &[u8]) -> u64 {
    let zip = nitro_xml_opc::zip::ZipPackage::open(bytes).expect("zip");
    zip.part_names()
        .map(|n| zip.declared_size(n).unwrap_or(0))
        .sum()
}

#[test]
fn a_deck_opens_on_an_inflate_budget_of_its_own_size() {
    // Catches: the layout, the master and every picture on them or on many slides re-inflated for
    // each slide, so big decks ran out of the package's inflate budget and refused to open (the XL
    // tier failed with TotalTooLarge on a 20 MB package).
    let deck = deck_with_shared_logo();
    let mut tight = limits::current();
    tight.zip.max_total_bytes = declared_total(&deck);
    limits::set(tight);
    let result = (|| {
        let mut pres = Presentation::open(&deck).map_err(|e| e.to_string())?;
        let mut pictures = 0;
        for i in 0..pres.slide_count() {
            let slide = pres.slide(i).map_err(|e| format!("slide {i}: {e}"))?;
            pictures += slide
                .elements
                .iter()
                .filter(|e| {
                    e.image_src
                        .as_deref()
                        .is_some_and(|s| s.starts_with("data:image/png"))
                })
                .count();
        }
        Ok::<(usize, usize), String>((pres.slide_count(), pictures))
    })();
    limits::reset();
    assert_eq!(
        result,
        Ok((10, 10)),
        "every slide opens and shows the shared picture"
    );
}
