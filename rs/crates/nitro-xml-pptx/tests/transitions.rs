// SPDX-License-Identifier: MIT
//! Transitions tab (#1431): pick a transition, its direction, duration and how the slide advances, for this slide or
//! all slides. Saved as PowerPoint writes it (`p14:dur` with a plain fallback); the slide show reads it back.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::Presentation;
use serde_json::{json, Value};

/// Two slides with no transitions.
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

fn slide_xml(bytes: &[u8], n: usize) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text(&format!("ppt/slides/slide{n}.xml"))
        .expect("read")
        .expect("slide part")
        .to_owned()
}

/// What the slide show reads for a slide: (effect, dir, duration ms, on click, after ms).
type Shown = (String, Option<String>, u32, bool, Option<u32>);

/// What the slide show reads for slide `i` of `bytes`.
fn shown(bytes: &[u8], i: usize) -> Option<Shown> {
    let mut pres = Presentation::open(bytes).expect("reopen");
    let t = pres.slide(i).expect("slide").show.transition.clone()?;
    Some((t.kind, t.dir, t.dur_ms, t.adv_click, t.adv_tm_ms))
}

#[test]
fn catches_transition_not_saved_the_way_powerpoint_reads_it() {
    // Catches: the transition not written, written after p:timing or without the p14 duration PowerPoint reads, the
    // p14 prefix undeclared where mc:Choice names it, the options not merged into the slide's transition, or more
    // than one undo step per change.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let before = ed.save().expect("save");
    assert_eq!(shown(&before, 0), None);
    run(&mut ed, "transitions.effect", json!({ "value": "push" })).expect("push");
    run(&mut ed, "transitions.options", json!({ "value": "u" })).expect("from bottom");
    run(&mut ed, "transitions.duration", json!({ "value": "1.5" })).expect("duration");
    run(&mut ed, "transitions.after", json!({ "value": 3 })).expect("after");
    run(&mut ed, "transitions.on-click", json!({ "value": "off" })).expect("no click");
    let saved = ed.save().expect("save");
    assert_eq!(
        shown(&saved, 0),
        Some((
            "push".to_owned(),
            Some("u".to_owned()),
            1500,
            false,
            Some(3000)
        ))
    );
    assert_eq!(shown(&saved, 1), None, "slide 2 keeps no transition");
    let xml = slide_xml(&saved, 1);
    let choice = &xml[xml.find("<mc:Choice").expect("choice")..];
    assert!(
        choice[..choice.find('>').unwrap()].contains("xmlns:p14="),
        "{xml}"
    );
    assert!(xml.contains(r#"p14:dur="1500""#), "{xml}");
    assert!(xml.contains("<mc:Fallback><p:transition"), "{xml}");
    assert!(xml.find("</p:cSld>") < xml.find("<mc:AlternateContent"));

    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert_eq!(
        shown(&ed.save().expect("save"), 0).map(|s| s.3),
        Some(true),
        "one step undoes On Mouse Click"
    );
    for _ in 0..4 {
        ed.dispatch_command("edit.undo", &Value::Null)
            .expect("undo");
    }
    assert_eq!(shown(&ed.save().expect("save"), 0), None);
}

#[test]
fn catches_apply_to_all_none_and_refusals() {
    // Catches: Apply To All missing a slide, None leaving the old transition, a new effect keeping the old one's
    // direction, or bad values changing anything.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(
        &mut ed,
        "transitions.set",
        json!({ "effect": "Uncover", "dir": "rd", "duration": 2, "applyTo": "all" }),
    )
    .expect("set");
    let saved = ed.save().expect("save");
    for i in 0..2 {
        assert_eq!(
            shown(&saved, i),
            Some(("pull".to_owned(), Some("rd".to_owned()), 2000, true, None)),
            "slide {}",
            i + 1
        );
    }
    run(&mut ed, "transitions.effect", json!({ "value": "fade" })).expect("fade");
    assert_eq!(
        shown(&ed.save().expect("save"), 0).map(|s| (s.1, s.2)),
        Some((None, 700))
    );
    run(&mut ed, "transitions.effect", json!({ "value": "none" })).expect("none");
    let cleared = ed.save().expect("save");
    assert_eq!(shown(&cleared, 0), None);
    assert!(!slide_xml(&cleared, 1).contains("AlternateContent"));

    for (id, value) in [
        ("transitions.effect", json!({ "value": "teleport" })),
        ("transitions.options", json!({ "value": "u" })),
        ("transitions.duration", json!({ "value": 0 })),
        ("transitions.duration", json!({ "value": 90 })),
        ("transitions.after", json!({ "value": "soon" })),
        ("transitions.set", json!({ "effect": "wipe", "dir": "lu" })),
        ("transitions.set", json!({ "speed": "fast" })),
    ] {
        assert!(run(&mut ed, id, value.clone()).is_err(), "{id} {value}");
    }
    assert_eq!(
        ed.save().expect("save"),
        cleared,
        "refused values change nothing"
    );
}
