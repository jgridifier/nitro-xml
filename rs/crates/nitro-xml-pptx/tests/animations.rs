// SPDX-License-Identifier: MIT
//! Animations tab (#1431): pick an effect for the selected shapes, its direction, how it starts, its duration and
//! delay, and its place in the play order. Saved as PowerPoint writes the main sequence; the slide show plays it back,
//! and effects the file already had keep their own XML through a reorder or retime.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::Presentation;
use serde_json::{json, Value};

/// Two slides with no animations.
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");
/// Slides whose builds PowerPoint wrote, several effects per slide.
const ANIMATED: &[u8] = include_bytes!("../../../../fixtures/real/pptx/poi-45541_Header.pptx");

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

/// What the slide show plays on slide `i`: per click step, whether it starts by itself, and per effect its
/// (class, presetID, presetSubtype, start ms).
type Played = Vec<(bool, Vec<(String, Option<u32>, Option<u32>, u32)>)>;

fn played(bytes: &[u8], i: usize) -> Played {
    let mut pres = Presentation::open(bytes).expect("reopen");
    let show = pres.slide(i).expect("slide").show.clone();
    show.steps
        .iter()
        .map(|s| {
            (
                s.auto,
                s.effects
                    .iter()
                    .map(|e| (e.class.clone(), e.preset_id, e.preset_sub, e.start_ms))
                    .collect(),
            )
        })
        .collect()
}

fn ids(ed: &PptxEditor, slide: usize) -> Vec<String> {
    ed.session.host.slides[slide]
        .elements
        .iter()
        .map(|e| e.id.clone())
        .collect()
}

#[test]
fn catches_new_animations_not_played_back() {
    // Catches: effects that only live in the editor, a timing tree the slide show cannot walk, After Previous not
    // waiting for the effect before it, a missing build list entry, or undo leaving a timing behind.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let shapes = ids(&ed, 0);
    assert!(shapes.len() >= 2, "{shapes:?}");
    ed.select_elements([shapes[0].clone()]);
    run(&mut ed, "animations.effect", json!({ "value": "Fly In" })).expect("fly");
    run(&mut ed, "animations.options", json!({ "value": "left" })).expect("from left");
    ed.select_elements([shapes[1].clone()]);
    run(&mut ed, "animations.effect", json!({ "value": "fade" })).expect("fade");
    run(&mut ed, "animations.start", json!({ "value": "after" })).expect("after");
    run(&mut ed, "animations.duration", json!({ "value": "1" })).expect("duration");
    run(&mut ed, "animations.add", json!({ "value": "spin" })).expect("spin");
    let saved = ed.save().expect("save");

    let steps = played(&saved, 0);
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert!(!steps[0].0, "the first step waits for a click");
    assert_eq!(
        steps[0].1,
        [
            ("entr".to_owned(), Some(2), Some(8), 0),
            ("entr".to_owned(), Some(10), Some(0), 500),
        ]
    );
    assert_eq!(steps[1].1, [("emph".to_owned(), Some(8), Some(0), 0)]);
    assert_eq!(played(&saved, 1), Played::new(), "slide 2 is untouched");
    let xml = slide_xml(&saved, 1);
    assert!(xml.contains(r#"nodeType="mainSeq""#), "{xml}");
    assert!(xml.contains("<p:bldLst>"), "{xml}");
    // Timing comes after the shapes and before any extension list.
    assert!(xml.find("<p:timing>") > xml.find("</p:cSld>"));

    // The reopened editor lists the same effects on the same shapes.
    let back = PptxEditor::open(&saved).expect("reopen");
    let list = &back.session.host.slides[0].animations;
    let names: Vec<_> = list
        .iter()
        .map(|a| (a.effect.as_str(), a.start.as_str()))
        .collect();
    assert_eq!(
        names,
        [("fly", "click"), ("fade", "after"), ("spin", "click")]
    );
    assert_eq!(list[0].dir.as_deref(), Some("left"));
    assert_eq!(list[1].duration_ms, 1000);
    assert!(
        list.iter().all(|a| !a.target.is_empty()),
        "targets resolve: {list:?}"
    );

    for _ in 0..6 {
        run(&mut ed, "edit.undo", json!({})).expect("undo");
    }
    let undone = ed.save().expect("save");
    assert!(!slide_xml(&undone, 1).contains("<p:timing"));
}

#[test]
fn catches_file_effects_lost_on_reorder_or_retime() {
    // Catches: an effect the file already had being rebuilt or dropped when the user only moved or retimed it or
    // animated another shape (a by-paragraph build has no gallery form), a duplicate cTn id, or a main sequence left
    // behind once every effect is removed.
    let mut ed = PptxEditor::open(ANIMATED).expect("open");
    let original = slide_xml(ANIMATED, 1);
    let kept = ed.session.host.slides[0].animations.clone();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let other = ids(&ed, 0)
        .into_iter()
        .find(|id| *id != kept[0].target)
        .expect("another shape");
    ed.select_elements([other]);
    run(&mut ed, "animations.add", json!({ "value": "fade" })).expect("fade");
    let saved = ed.save().expect("save");
    let xml = slide_xml(&saved, 1);
    assert_eq!(
        xml.matches("<p:txEl>").count(),
        original.matches("<p:txEl>").count(),
        "the paragraph build keeps its XML"
    );
    let back = PptxEditor::open(&saved).expect("reopen");
    let effects: Vec<_> = back.session.host.slides[0]
        .animations
        .iter()
        .map(|a| a.effect.as_str())
        .collect();
    assert_eq!(effects, ["custom", "fade"]);

    // Effects this editor wrote, reordered and retimed after a reopen, keep their XML (and preset) too.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let shapes = ids(&ed, 0);
    ed.select_elements([shapes[0].clone()]);
    run(&mut ed, "animations.effect", json!({ "value": "wipe" })).expect("wipe");
    run(&mut ed, "animations.options", json!({ "value": "top" })).expect("from top");
    ed.select_elements([shapes[1].clone()]);
    run(
        &mut ed,
        "animations.effect",
        json!({ "value": "zoom", "class": "exit" }),
    )
    .expect("zoom out");
    let first = ed.save().expect("save");
    let mut ed = PptxEditor::open(&first).expect("reopen");
    let shapes = ids(&ed, 0);
    ed.select_elements([shapes[0].clone()]);
    run(&mut ed, "animations.move-later", json!({})).expect("later");
    run(&mut ed, "animations.delay", json!({ "value": 0.25 })).expect("delay");
    run(&mut ed, "animations.duration", json!({ "value": 2 })).expect("duration");
    let saved = ed.save().expect("save");
    let back = PptxEditor::open(&saved).expect("reopen");
    let list = &back.session.host.slides[0].animations;
    let got: Vec<_> = list
        .iter()
        .map(|a| {
            (
                a.class.as_str(),
                a.effect.as_str(),
                a.dir.as_deref(),
                a.delay_ms,
                a.duration_ms,
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("exit", "zoom", None, 0, 500),
            ("entr", "wipe", Some("top"), 250, 2000),
        ]
    );
    let xml = slide_xml(&saved, 1);
    let mut seen = std::collections::HashSet::new();
    for part in xml.split("<p:cTn id=\"").skip(1) {
        let id = &part[..part.find('"').unwrap()];
        assert!(seen.insert(id.to_owned()), "cTn id {id} twice: {xml}");
    }

    // Removing every effect drops the main sequence and the build list.
    let mut ed = PptxEditor::open(&saved).expect("reopen");
    let all = ids(&ed, 0);
    ed.select_elements(all);
    run(&mut ed, "animations.remove", json!({})).expect("remove");
    let cleared = slide_xml(&ed.save().expect("save"), 1);
    assert!(
        !cleared.contains("mainSeq") && !cleared.contains("bldLst"),
        "{cleared}"
    );
}

#[test]
fn catches_bad_animation_args_accepted() {
    // Catches: an unknown effect, start or direction changing anything, or a timing change with nothing to retime
    // recording an undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let shapes = ids(&ed, 0);
    ed.select_elements([shapes[0].clone()]);
    let refused = |r: Result<(), String>, code: &str| {
        let e = r.expect_err("refused");
        assert!(e.contains(code), "{e}");
    };
    refused(
        run(&mut ed, "animations.effect", json!({ "value": "bounce" })),
        "animation_effect",
    );
    refused(
        run(&mut ed, "animations.start", json!({ "value": "later" })),
        "animation_start",
    );
    refused(
        run(&mut ed, "animations.options", json!({ "value": "up" })),
        "animation_option",
    );
    refused(
        run(&mut ed, "animations.duration", json!({ "value": 90 })),
        "animation_seconds",
    );
    refused(
        run(&mut ed, "animations.delay", json!({ "value": 1 })),
        "animation_none",
    );
    let saved = ed.save().expect("save");
    assert!(!slide_xml(&saved, 1).contains("<p:timing"));
}

#[test]
fn catches_animation_pane_edits_reaching_the_wrong_effect() {
    // Catches: an Animation Pane row (an effect named by its place in the play order) changing every effect of its
    // shape or of the selection, a drag that saves in another order than it shows, an index past the list taken as
    // "the last one", and a pane edit that undo cannot take back in one step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let shapes = ids(&ed, 0);
    ed.select_elements([shapes[0].clone()]);
    run(&mut ed, "animations.effect", json!({ "value": "fade" })).expect("fade");
    run(&mut ed, "animations.add", json!({ "value": "spin" })).expect("spin");
    ed.select_elements([shapes[1].clone()]);
    run(&mut ed, "animations.effect", json!({ "value": "zoom" })).expect("zoom");
    // [fade a, spin a, zoom b]; shape b is selected, the rows name effects of a.
    run(
        &mut ed,
        "animations.start",
        json!({ "value": "with", "index": 1 }),
    )
    .expect("row start");
    run(
        &mut ed,
        "animations.duration",
        json!({ "value": "2", "index": 0 }),
    )
    .expect("row dur");
    run(
        &mut ed,
        "animations.reorder",
        json!({ "index": 2, "to": 0 }),
    )
    .expect("drag");
    let list = &ed.session.host.slides[0].animations;
    let rows: Vec<_> = list
        .iter()
        .map(|a| (a.effect.as_str(), a.start.as_str(), a.duration_ms))
        .collect();
    assert_eq!(
        rows,
        [
            ("zoom", "click", 500),
            ("fade", "click", 2000),
            ("spin", "with", 2000)
        ]
    );
    let saved = ed.save().expect("save");
    let back = PptxEditor::open(&saved).expect("reopen");
    let reread: Vec<_> = back.session.host.slides[0]
        .animations
        .iter()
        .map(|a| (a.effect.as_str(), a.start.as_str()))
        .collect();
    assert_eq!(
        reread,
        [("zoom", "click"), ("fade", "click"), ("spin", "with")]
    );

    run(&mut ed, "animations.remove", json!({ "index": 1 })).expect("row remove");
    assert_eq!(ed.session.host.slides[0].animations.len(), 2);
    for (id, args) in [
        ("animations.remove", json!({ "index": 2 })),
        ("animations.reorder", json!({ "index": 0 })),
        ("animations.reorder", json!({ "to": 1 })),
        ("animations.move-earlier", json!({ "index": 0 })),
        ("animations.start", json!({ "value": "with", "index": -1 })),
    ] {
        let err = run(&mut ed, id, args.clone()).expect_err(&format!("{id} {args}"));
        assert!(
            err.contains("animation_index") || err.contains("index"),
            "{id}: {err}"
        );
    }
    run(&mut ed, "edit.undo", json!({})).expect("undo remove");
    assert_eq!(ed.session.host.slides[0].animations.len(), 3);
    run(&mut ed, "edit.undo", json!({})).expect("undo drag");
    assert_eq!(ed.session.host.slides[0].animations[0].effect, "fade");
}
