// SPDX-License-Identifier: MIT
use nitro_xml_opc::opc::{rel_types, Package};
use nitro_xml_pptx::{
    edit::{replay_pptx_session, PptxHost},
    save_pptx,
};
use std::{fs, path::PathBuf};

#[test]
fn notes_corpus_survives_save_reopen_and_undo() {
    // Catches: #541 notes edits never dirtied or serialized the package, especially on slides without notes.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("fixtures/manifest.json")).unwrap()).unwrap();
    for id in ["pptx-notes-existing-541", "pptx-notes-create-541"] {
        let script = fs::read_to_string(root.join(format!("edits/pptx/{id}.json"))).unwrap();
        let spec: serde_json::Value = serde_json::from_str(&script).unwrap();
        let fixture = manifest["fixtures"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == spec["fixture"])
            .unwrap();
        let original = fs::read(root.join(fixture["path"].as_str().unwrap())).unwrap();
        let (report, mut session) = replay_pptx_session(&original, &script).unwrap();
        assert_eq!(report.status, "ok");
        let saved = save_pptx(&session.host, &original).unwrap();
        let reopened = PptxHost::open(&saved).unwrap();
        assert_eq!(
            reopened.slides[0].notes.as_deref(),
            spec["ops"][0]["text"].as_str(),
            "{id}"
        );
        let mut before = Package::open(&original).unwrap();
        let mut after = Package::open(&saved).unwrap();
        let slide = &reopened.slides[0].path;
        assert_eq!(
            before.text(slide).unwrap(),
            after.text(slide).unwrap(),
            "notes must not rewrite slide drawings"
        );
        let rel = after
            .rels(slide)
            .unwrap()
            .values()
            .find(|r| r.type_ == rel_types::NOTES_SLIDE)
            .unwrap()
            .clone();
        let notes = after.target(slide, &rel).unwrap();
        let rels = after.rels(&notes).unwrap().clone();
        for rel in rels.values() {
            let target = after.target(&notes, rel).unwrap();
            assert!(after.part_names().any(|n| n == target), "missing {target}");
        }
        if id.contains("create") {
            assert!(rels.values().any(|r| r.type_.ends_with("/notesMaster")));
        }
        session.history.undo(&mut session.host).unwrap();
        assert_eq!(save_pptx(&session.host, &original).unwrap(), original);
        session.history.redo(&mut session.host).unwrap();
        assert_eq!(
            PptxHost::open(&save_pptx(&session.host, &original).unwrap())
                .unwrap()
                .slides[0]
                .notes,
            reopened.slides[0].notes
        );
        session.host.set_notes_text(0, "").unwrap();
        assert!(
            PptxHost::open(&save_pptx(&session.host, &original).unwrap())
                .unwrap()
                .slides[0]
                .notes
                .is_none()
        );
    }
}
