// SPDX-License-Identifier: MIT
//! Decks made of given shape XML, and the element tree a slide paints, for the tests next to it.
#![allow(dead_code)]
use std::io::{Cursor, Read, Write};

use nitro_xml_pptx::{paint_slide_frame, Presentation, SlidePaintViewport};
use nitro_xml_render::measure::{MeasureBatch, OutlineBatch};
use nitro_xml_render::{CommandBuffer, LayoutReadBatch};

/// Slide 1 is "Title and Content" with a picture and a table; the theme font is Calibri.
const DECK: &[u8] = include_bytes!("../../../../../fixtures/agent-generated/python-pptx.pptx");

/// The deck above with `shapes` as the only shapes of slide 1.
pub fn deck_with(shapes: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(DECK)).expect("zip");
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("entry");
        let name = f.name().expect("name").to_string();
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).expect("read");
        if name == "ppt/slides/slide1.xml" {
            let s = String::from_utf8(bytes).expect("utf8");
            let start = s.find("<p:sp>").expect("first shape");
            let end = s.find("</p:spTree>").expect("tree");
            bytes = format!("{}{shapes}{}", &s[..start], &s[end..]).into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .expect("start");
        out.write_all(&bytes).expect("write");
    }
    out.finish().expect("finish").into_inner()
}

/// A `p:sp` with the preset geometry `geom` (its `a:prstGeom` element) and the paragraphs `paras`, in EMU.
pub fn sp(id: u32, name: &str, geom: &str, size: (i64, i64), paras: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="914400" y="914400"/><a:ext cx="{}" cy="{}"/></a:xfrm>{geom}<a:solidFill><a:srgbClr val="4472C4"/></a:solidFill></p:spPr><p:txBody><a:bodyPr wrap="square"/><a:lstStyle/>{paras}</p:txBody></p:sp>"#,
        size.0, size.1
    )
}

/// The XML of slide 1 in `bytes`.
pub fn slide_xml(bytes: &[u8]) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).expect("zip");
    let mut f = zip.by_name("ppt/slides/slide1.xml").expect("slide 1");
    let mut s = String::new();
    f.read_to_string(&mut s).expect("utf8");
    s
}

struct Strings(Vec<String>);

impl nitro_xml_pptx::render::StringIntern for Strings {
    fn intern(&mut self, s: &str) -> u32 {
        if let Some(i) = self.0.iter().position(|e| e == s) {
            return i as u32;
        }
        self.0.push(s.to_owned());
        (self.0.len() - 1) as u32
    }
}

/// One painted element: the last value set for each attribute and style, its text (or markup) and its parent.
#[derive(Default, Debug, Clone)]
pub struct Painted {
    pub id: u32,
    pub parent: u32,
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub styles: Vec<(String, String)>,
    pub text: String,
}

impl Painted {
    pub fn attr(&self, name: &str) -> Option<&str> {
        last(&self.attrs, name)
    }
    pub fn style(&self, name: &str) -> Option<&str> {
        last(&self.styles, name)
    }
    /// A style in px as a number.
    pub fn px(&self, name: &str) -> f64 {
        let v = self
            .style(name)
            .unwrap_or_else(|| panic!("{name} on {self:?}"));
        v.trim_end_matches("px").parse().expect("a px length")
    }
}

fn last<'a>(all: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let hit = all.iter().rev().find(|(k, _)| k == name)?;
    Some(&hit.1)
}

/// The elements slide 1 of `bytes` paints, in paint order.
pub fn painted(bytes: &[u8]) -> Vec<Painted> {
    let mut pres = Presentation::open(bytes).expect("open");
    let mut strings = Strings(vec![String::new()]);
    let mut buffer = CommandBuffer::new();
    paint_slide_frame(
        &mut buffer,
        &mut strings,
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
    let b = buffer.as_slice();
    let num = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().expect("4 bytes"));
    let string = |i: usize| strings.0[num(i) as usize].clone();
    let mut out: Vec<Painted> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let op = b[i];
        i += 1;
        let at = out.iter().position(|e| e.id == num(i));
        // The op codes and lengths of `loader/apply.js`.
        i += match op {
            5 => {
                out.push(Painted {
                    id: num(i),
                    tag: string(i + 4),
                    parent: num(i + 8),
                    ..Painted::default()
                });
                12
            }
            6 => {
                out[at.expect("element")]
                    .attrs
                    .push((string(i + 4), string(i + 8)));
                12
            }
            9 => {
                out[at.expect("element")]
                    .styles
                    .push((string(i + 4), string(i + 8)));
                12
            }
            8 | 10 => {
                out[at.expect("element")].text = string(i + 4);
                8
            }
            7 => 8,
            11 => 20,
            _ => panic!("op {op}"),
        };
    }
    out
}

/// The painted elements inside `root`, itself not included.
pub fn inside(all: &[Painted], root: u32) -> Vec<Painted> {
    let mut ids = vec![root];
    let mut out = Vec::new();
    for e in all {
        if ids.contains(&e.parent) && e.id != root {
            ids.push(e.id);
            out.push(e.clone());
        }
    }
    out
}

/// A `p:graphicFrame` holding the `a:tbl` rows `rows`, two columns wide, with the table style options `tbl_pr`.
pub fn table(tbl_pr: &str, rows: &str) -> String {
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="7" name="Table 6"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="914400" y="914400"/><a:ext cx="6096000" cy="741680"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl>{tbl_pr}<a:tblGrid><a:gridCol w="3048000"/><a:gridCol w="3048000"/></a:tblGrid>{rows}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#
    )
}

/// The `a:tc` elements of slide 1 in `bytes`, as XML, in reading order.
pub fn cells(bytes: &[u8]) -> Vec<String> {
    let xml = slide_xml(bytes);
    xml.split("<a:tc>")
        .flat_map(|s| s.split("<a:tc "))
        .skip(1)
        .map(|s| s[..s.find("</a:tc>").expect("cell end")].to_owned())
        .collect()
}
