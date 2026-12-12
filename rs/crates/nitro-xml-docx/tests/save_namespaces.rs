// SPDX-License-Identifier: MIT
// Catches: a dirty Word save writing `Ignorable=`, `paraId=` and bare `<wsp>`/`<shape>` because the
// writer only knew prefixes for a few namespaces, which drops paragraph ids and corrupts shapes.

use std::collections::BTreeMap;

use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::edit::register_docx_command_registry;
use nitro_xml_docx::para_ids::W14;
use nitro_xml_docx::save_docx;
use nitro_xml_opc::edit::CommandRegistry;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::xml::{ns, parse_xml_str, Element, Node};
use serde_json::json;

/// Count of elements and attributes per namespace URI, Word's main and `xml:` left out (a text
/// edit rewrites `w:` runs and their `xml:space`).
fn ns_counts(root: &Element) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root];
    while let Some(el) = stack.pop() {
        let uris = el.ns.as_deref().into_iter().chain(
            el.attrs
                .iter()
                // Every saved paragraph carries `w14:paraId` on purpose (#698), and the root lists
                // `w14` in `mc:Ignorable` when the file had no Word 2010 markup.
                .filter(|a| !(a.local == "paraId" && a.ns.as_deref() == Some(W14)))
                .filter(|a| !(a.local == "Ignorable" && a.ns.as_deref() == Some(ns::MC)))
                .filter_map(|a| a.ns.as_deref()),
        );
        for uri in uris.filter(|u| *u != ns::W && *u != ns::XML) {
            *out.entry(uri.to_owned()).or_default() += 1;
        }
        stack.extend(el.children.iter().filter_map(|c| match c {
            Node::Element(e) => Some(e),
            _ => None,
        }));
    }
    out
}

fn root_decls(xml: &str) -> Vec<String> {
    let start = xml.find("<w:document").expect("w:document root");
    let tag = &xml[start..start + xml[start..].find('>').unwrap()];
    tag.split_whitespace()
        .filter(|a| a.starts_with("xmlns:"))
        .map(|a| a.to_owned())
        .collect()
}

#[test]
fn dirty_save_keeps_every_namespace_and_root_declaration() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/real/docx");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".docx"))
        .collect();
    names.sort();
    let mut registry = CommandRegistry::new();
    register_docx_command_registry(&mut registry);
    let mut checked = Vec::new();
    for name in names {
        let bytes = std::fs::read(dir.join(&name)).unwrap();
        let Ok(mut host) = DocxHost::open(&bytes) else {
            continue;
        };
        let paras: Vec<usize> = (0..host.blocks.len())
            .filter(|&i| host.blocks[i]["type"] == "paragraph")
            .collect();
        let edited = paras.into_iter().any(|i| {
            registry
                .run(
                    "insertText",
                    &mut host,
                    &json!({"blockIndex": i, "offset": 0, "text": "X"}),
                )
                .is_ok()
        });
        if !edited {
            continue;
        }
        // Some packages refuse a rewrite (content the writer cannot carry); not this test's subject.
        let Ok(out) = save_docx(&host, &bytes) else {
            continue;
        };
        let read = |b: &[u8]| {
            Package::open(b)
                .unwrap()
                .text("word/document.xml")
                .unwrap()
                .unwrap()
                .to_owned()
        };
        let (before, after) = (read(&bytes), read(&out));
        let parsed = parse_xml_str(&after).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            ns_counts(&parse_xml_str(&before).unwrap().root),
            ns_counts(&parsed.root),
            "{name}: elements or attributes changed namespace on save"
        );
        let kept = root_decls(&after);
        for decl in root_decls(&before) {
            assert!(kept.contains(&decl), "{name}: lost root declaration {decl}");
        }
        assert!(
            !after.contains(" Ignorable="),
            "{name}: unprefixed Ignorable"
        );
        checked.push(name);
    }
    for must in [
        "poi-bug65649.docx",
        "poi-drawing.docx",
        "python-docx-comments-rich-para.docx",
    ] {
        assert!(
            checked.iter().any(|n| n == must),
            "{must} not exercised: {checked:?}"
        );
    }
}
