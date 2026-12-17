// SPDX-License-Identifier: MIT
//! Header & Footer > Apply to All (#1428): set every slide master's `p:hf`, over the package a save produced, so
//! PowerPoint's New Slide shows the date, slide number and footer the rest of the deck shows.

use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;

use crate::edit::header_footer::write_master_hf;
use crate::edit::host::PptxHost;

/// Write the masters' `p:hf` when Apply to All ran in the editor.
pub(super) fn apply_master_hf(bytes: Vec<u8>, host: &PptxHost) -> Result<Vec<u8>, String> {
    let Some(hf) = host.master_hf else {
        return Ok(bytes);
    };
    let mut pkg = Package::open(&bytes).map_err(|e| e.to_string())?;
    let masters: Vec<String> = pkg
        .part_names()
        .map(|n| n.trim_start_matches('/'))
        .filter(|n| {
            n.strip_prefix("ppt/slideMasters/")
                .is_some_and(|rest| !rest.contains('/') && rest.ends_with(".xml"))
        })
        .map(str::to_owned)
        .collect();
    let mut writer = PackageWriter::open(&bytes).map_err(|e| e.to_string())?;
    let mut changed = false;
    for name in masters {
        let Some(xml) = pkg.text(&name).map_err(|e| e.to_string())? else {
            continue;
        };
        let out = write_master_hf(xml, hf);
        if out != xml {
            writer.replace(&name, out.into_bytes());
            changed = true;
        }
    }
    if !changed {
        return Ok(bytes);
    }
    writer.finish().map_err(|e| e.to_string())
}
