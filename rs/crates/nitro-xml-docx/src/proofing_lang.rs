// SPDX-License-Identifier: MIT
//! Document proofing language (`w:lang` in `docDefaults`), for the spelling overlay (#685).

use nitro_xml_opc::opc::Package;
use nitro_xml_opc::xml::parse_xml_str;

use crate::xml_util::{first_w, get_w};

/// `w:docDefaults/w:rPrDefault/w:rPr/w:lang/@w:val` of `word/styles.xml`, when present.
pub fn default_proofing_language(bytes: &[u8]) -> Option<String> {
    let mut pkg = Package::open(bytes).ok()?;
    let xml = nitro_xml_opc::opc::repair::ok_or_note(
        "word/styles.xml",
        pkg.take_text("word/styles.xml"),
    )?;
    default_language_from_styles(&xml)
}

pub fn default_language_from_styles(xml: &str) -> Option<String> {
    let doc = parse_xml_str(xml).ok()?;
    let rpr = first_w(
        first_w(first_w(Some(&doc.root), "docDefaults"), "rPrDefault"),
        "rPr",
    );
    get_w(first_w(rpr, "lang"), "val").filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_doc_defaults_lang_not_a_style_lang() {
        // Catches: a German document checked against the English dictionary because docDefaults lang was ignored
        let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:lang w:val="de-DE"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:styleId="X"><w:rPr><w:lang w:val="fr-FR"/></w:rPr></w:style></w:styles>"#;
        assert_eq!(default_language_from_styles(xml).as_deref(), Some("de-DE"));
        assert_eq!(default_language_from_styles("<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"/>"), None);
    }
}
