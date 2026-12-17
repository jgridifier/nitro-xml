// SPDX-License-Identifier: MIT
//! Slide Show > Set Up Slide Show (#1443): write `p:showPr` into the deck's presentation properties part, over the
//! package a save produced. The part is created (with its relationship and content type) when the deck has none.

use nitro_xml_opc::opc::{Package, RelMode, Relationship};
use nitro_xml_opc::write::PackageWriter;

use super::comments_xml::{fresh_rid, resolve};
use super::pictures::rels_xml;
use crate::edit::host::PptxHost;
use crate::edit::show_setup;
use crate::presentation::PRES_PROPS_REL;

const PRES_PROPS_CT: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presProps+xml";
const PRES: &str = "ppt/presentation.xml";

/// Write the slide show setup when it changed in the editor.
pub(super) fn apply_show_setup(bytes: Vec<u8>, host: &PptxHost) -> Result<Vec<u8>, String> {
    if !host.show_setup_changed() {
        return Ok(bytes);
    }
    let setup = host.current_show_setup();
    let mut pkg = Package::open(&bytes).map_err(|e| e.to_string())?;
    let mut writer = PackageWriter::open(&bytes).map_err(|e| e.to_string())?;
    let rels = pkg.rels(PRES).map_err(|e| e.to_string())?.clone();
    match rels.values().find(|r| r.type_ == PRES_PROPS_REL) {
        Some(rel) => {
            let path = resolve(PRES, &rel.target);
            let old = pkg
                .text(&path)
                .map_err(|e| e.to_string())?
                .map(str::to_owned);
            writer.replace(&path, show_setup::write(old.as_deref(), setup).into_bytes());
        }
        None => {
            let mut rels = rels;
            let rid = fresh_rid(&rels);
            rels.insert(
                rid.clone(),
                Relationship {
                    id: rid,
                    type_: PRES_PROPS_REL.to_owned(),
                    target: "presProps.xml".to_owned(),
                    mode: RelMode::Internal,
                },
            );
            writer.add_text("ppt/_rels/presentation.xml.rels", rels_xml(&rels), None);
            writer.add_text(
                "ppt/presProps.xml",
                show_setup::write(None, setup),
                Some(PRES_PROPS_CT),
            );
        }
    }
    writer.finish().map_err(|e| e.to_string())
}
