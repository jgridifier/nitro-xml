// SPDX-License-Identifier: MIT
//! A link on a whole shape or picture (`p:cNvPr/a:hlinkClick`, Insert > Link with the shape selected) is painted on
//! the shape, so the slide show follows it on a click as PowerPoint does; an unsafe address in the file is not.
use std::io::{Cursor, Read, Write};

use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::render::StringIntern;
use nitro_xml_pptx::{paint_slide_frame, Presentation, SlidePaintViewport};
use nitro_xml_render::measure::{MeasureBatch, OutlineBatch};
use nitro_xml_render::{CommandBuffer, LayoutReadBatch};
use serde_json::json;
use zip::write::SimpleFileOptions;

const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");
const URL: &str = "https://example.com/logo";

/// Every string the painter interns, in call order (repeats kept), so an attribute is seen as its name then value.
struct Log(Vec<String>);

impl StringIntern for Log {
    fn intern(&mut self, s: &str) -> u32 {
        self.0.push(s.to_owned());
        (self.0.len() - 1) as u32
    }
}

/// The values slide 1 paints for `data-nitro-shape-href`.
fn painted_shape_links(bytes: &[u8]) -> Vec<String> {
    let mut pres = Presentation::open(bytes).expect("open");
    let mut log = Log(Vec::new());
    paint_slide_frame(
        &mut CommandBuffer::new(),
        &mut log,
        &mut MeasureBatch::default(),
        &mut OutlineBatch::default(),
        &mut LayoutReadBatch::default(),
        &mut pres,
        &mut Default::default(),
        &SlidePaintViewport {
            slide_index: 0,
            scale: 1.0,
            ..SlidePaintViewport::default()
        },
    )
    .expect("paint");
    log.0
        .windows(2)
        .filter(|w| w[0] == "data-nitro-shape-href")
        .map(|w| w[1].clone())
        .collect()
}

/// `bytes` with every `from` in slide 1's rels replaced by `to`.
fn with_rel_target(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    let mut src = zip::ZipArchive::new(Cursor::new(bytes)).expect("zip");
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..src.len() {
        let mut entry = src.by_index(i).expect("entry");
        let name = entry.name().expect("name").to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).expect("read");
        if name == "ppt/slides/_rels/slide1.xml.rels" {
            let text = String::from_utf8(data).expect("utf-8");
            assert!(text.contains(from), "no {from} in {text}");
            data = text.replace(from, to).into_bytes();
        }
        out.start_file(name, opts).expect("start");
        out.write_all(&data).expect("write");
    }
    out.finish().expect("finish").into_inner()
}

#[test]
fn catches_a_linked_shape_not_clickable_in_the_slide_show_or_an_unsafe_address_painted() {
    // Catches: a picture linked as a whole (Insert > Link with it selected) reopening with no link on its paint, so a
    // click in the slide show advances instead of opening the address, or a javascript: target written into a file
    // by another tool reaching the page.
    assert!(
        painted_shape_links(DECK).is_empty(),
        "the fixture links nothing"
    );
    let mut ed = PptxEditor::open(DECK).expect("open");
    let pic = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "picture")
        .expect("a picture")
        .id
        .clone();
    ed.select_elements([pic]);
    ed.dispatch_command("insert.link", &json!({ "url": URL }))
        .expect("link");
    let saved = ed.save().expect("save");

    let mut pres = Presentation::open(&saved).expect("open");
    let pic = pres
        .slide(0)
        .expect("slide")
        .elements
        .iter()
        .find(|e| e.type_ == "picture")
        .expect("picture")
        .clone();
    assert_eq!(pic.shape_link.as_deref(), Some(URL));
    assert_eq!(painted_shape_links(&saved), vec![URL.to_owned()]);

    let unsafe_target = with_rel_target(&saved, URL, "javascript:alert(1)");
    assert!(
        painted_shape_links(&unsafe_target).is_empty(),
        "a javascript: target is never painted"
    );
}
