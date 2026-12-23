// SPDX-License-Identifier: MIT
//! Comments (#1432): the Review tab's threads are read from PowerPoint's modern and legacy comment parts, edited, and
//! saved in the modern form PowerPoint writes, so a reply or a resolve survives the round trip.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

const MODERN: &[u8] =
    include_bytes!("../../../../fixtures/upstream/pptx/d173badb4435_comment-mentions.pptx");
const LEGACY: &[u8] = include_bytes!("../../../../fixtures/real/pptx/poi-45545_Comment.pptx");
const PLAIN: &[u8] = include_bytes!("../../../../demo/samples/deck.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

fn text(bytes: &[u8], part: &str) -> Option<String> {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text(part).expect("read").map(str::to_owned)
}

fn parts(bytes: &[u8], needle: &str) -> Vec<String> {
    let pkg = Package::open(bytes).expect("package");
    pkg.part_names()
        .filter(|n| n.contains(needle))
        .map(str::to_owned)
        .collect()
}

#[test]
fn catches_new_comment_reply_and_resolve_not_saved() {
    // Catches: a new comment on a deck without comments saved with no part, relationship, slide extension, content
    // type or author (PowerPoint shows nothing, or repairs the file), or a reply and resolve lost on reopen; and
    // undo not taking the comment back.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    ed.set_slide(1).expect("slide 2");
    let who = json!({"author": "Ann Lee", "created": "2026-12-17T10:00:00.000Z"});
    let mut args = who.clone();
    args["text"] = json!("Tighten this title\nand the subtitle");
    args["x"] = json!(914400);
    args["y"] = json!(457200);
    run(&mut ed, "review.comment-new", args);
    let id = ed.session.host.slides[1].comments[0].id.clone();
    let mut reply = who.clone();
    reply["id"] = json!(id);
    reply["text"] = json!("Done & dusted <ok>");
    reply["author"] = json!("Bo Chen");
    run(&mut ed, "review.comment-reply", reply);
    run(&mut ed, "review.comment-resolve", json!({"id": id}));
    let saved = ed.save().expect("save");

    let comment_parts = parts(&saved, "ppt/comments/modernComment_");
    assert_eq!(comment_parts.len(), 1, "{comment_parts:?}");
    let ct = text(&saved, "[Content_Types].xml").expect("content types");
    assert!(
        ct.contains(&format!(
            "/{}\" ContentType=\"application/vnd.ms-powerpoint.comments+xml\"",
            comment_parts[0]
        )),
        "{ct}"
    );
    assert!(
        ct.contains("/ppt/authors.xml\" ContentType=\"application/vnd.ms-powerpoint.authors+xml\""),
        "{ct}"
    );
    let authors = text(&saved, "ppt/authors.xml").expect("authors");
    assert!(
        authors.contains("name=\"Ann Lee\" initials=\"AL\"")
            && authors.contains("name=\"Bo Chen\""),
        "{authors}"
    );
    let pres_rels = text(&saved, "ppt/_rels/presentation.xml.rels").unwrap();
    assert!(
        pres_rels.contains("2018/10/relationships/authors"),
        "{pres_rels}"
    );

    let reopened = PptxEditor::open(&saved).expect("reopen");
    let c = &reopened.session.host.slides[1].comments;
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].text, "Tighten this title\nand the subtitle");
    assert_eq!(c[0].author, "Ann Lee");
    assert!(c[0].resolved);
    assert_eq!(c[0].pos, Some((914400, 457200)));
    assert_eq!(c[0].replies.len(), 1);
    assert_eq!(c[0].replies[0].text, "Done & dusted <ok>");
    assert_eq!(c[0].replies[0].author, "Bo Chen");
    assert!(reopened.session.host.slides[0].comments.is_empty());

    // Slide 2's part points at the comment part through its own extension list.
    let order = {
        let ed = PptxEditor::open(&saved).expect("open");
        ed.session.host.slides[1].path.clone()
    };
    let slide = text(&saved, &order).unwrap();
    assert_eq!(
        slide
            .matches("{6950BFC3-D8DA-4A85-94F7-54DA5524770B}")
            .count(),
        1
    );

    // Undo takes the comment off again (resolve, reply, new).
    for _ in 0..3 {
        run(&mut ed, "edit.undo", json!({}));
    }
    assert!(ed.session.host.slides[1].comments.is_empty());
    let saved = ed.save().expect("save");
    assert!(parts(&saved, "modernComment_").is_empty());
    let slide = text(&saved, &order).unwrap();
    assert!(!slide.contains("6950BFC3"), "{slide}");
}

#[test]
fn catches_file_comment_anchor_or_mention_lost_on_reply() {
    // Catches: replying to a comment PowerPoint wrote dropping its slide marker, position or @mention, or writing a
    // second comment part beside the old one.
    let mut ed = PptxEditor::open(MODERN).expect("open");
    let c = ed.session.host.slides[0].comments[0].clone();
    assert_eq!(c.author, "Christopher van Rooyen");
    assert!(c.text.starts_with("Please check this with @Bob Grant"));
    run(
        &mut ed,
        "review.comment-reply",
        json!({"id": c.id, "text": "On it", "author": "Bob Grant", "created": "2026-12-17T10:00:00Z"}),
    );
    let saved = ed.save().expect("save");
    let comment_parts = parts(&saved, "ppt/comments/");
    assert_eq!(comment_parts.len(), 1, "{comment_parts:?}");
    let xml = text(&saved, &comment_parts[0]).unwrap();
    assert!(
        xml.contains("<pc:sldMk cId=\"3474961217\" sldId=\"256\"/>"),
        "{xml}"
    );
    assert!(
        xml.contains("<p188:pos x=\"762000\" y=\"3302000\"/>"),
        "{xml}"
    );
    assert!(xml.contains("<p188:mentionLst>"), "{xml}");
    // Bob Grant is already an author: the reply uses his id rather than adding him again.
    assert!(
        xml.contains("authorId=\"{7C9E4A21-5F30-4C88-9B1E-2D6A0F4B7E15}\""),
        "{xml}"
    );
    let authors = text(&saved, "ppt/authors.xml").unwrap();
    assert_eq!(
        authors.matches("name=\"Bob Grant\"").count(),
        1,
        "{authors}"
    );
    let reopened = PptxEditor::open(&saved).expect("reopen");
    assert_eq!(
        reopened.session.host.slides[0].comments[0].replies[0].text,
        "On it"
    );

    // Editing the text drops the mention (it points at characters of the old text).
    run(
        &mut ed,
        "review.comment-edit",
        json!({"id": c.id, "text": "Please check this"}),
    );
    let saved = ed.save().expect("save");
    let xml = text(&saved, &parts(&saved, "ppt/comments/")[0]).unwrap();
    assert!(!xml.contains("mentionLst"), "{xml}");
}

#[test]
fn catches_legacy_comments_unread_or_left_beside_modern() {
    // Catches: legacy comments (PowerPoint 2007-2016) not listed, or a legacy part left on the slide next to the
    // modern one a reply writes (PowerPoint would show the comment twice).
    let mut ed = PptxEditor::open(LEGACY).expect("open");
    let c = ed.session.host.slides[0].comments[0].clone();
    assert_eq!(
        (c.author.as_str(), c.text.as_str()),
        ("XPVMWARE01", "testdoc")
    );
    assert!(c.pos.is_some());
    let others: usize = ed
        .session
        .host
        .slides
        .iter()
        .map(|s| s.comments.len())
        .sum();
    run(
        &mut ed,
        "review.comment-reply",
        json!({"id": c.id, "text": "Seen", "author": "Ann"}),
    );
    let saved = ed.save().expect("save");
    let path = ed.session.host.slides[0].path.clone();
    let rels = text(
        &saved,
        &format!("ppt/slides/_rels/{}.rels", path.rsplit('/').next().unwrap()),
    )
    .unwrap();
    assert!(
        !rels.contains("officeDocument/2006/relationships/comments"),
        "{rels}"
    );
    assert!(rels.contains("2018/10/relationships/comments"), "{rels}");
    let reopened = PptxEditor::open(&saved).expect("reopen");
    let after: usize = reopened
        .session
        .host
        .slides
        .iter()
        .map(|s| s.comments.len())
        .sum();
    assert_eq!(after, others, "every comment is still there once");
    assert_eq!(reopened.session.host.slides[0].comments[0].text, "testdoc");
    assert_eq!(
        reopened.session.host.slides[0].comments[0].replies[0].text,
        "Seen"
    );
}

#[test]
fn catches_bad_comment_args_accepted() {
    // Catches: an empty comment, an unknown id or deleting from a slide without comments accepted (an empty undo
    // step, or a comment with no text saved).
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    for (id, args, code) in [
        ("review.comment-new", json!({"text": "  "}), "comment_text"),
        (
            "review.comment-reply",
            json!({"id": "{nope}", "text": "x"}),
            "comment_missing",
        ),
        ("review.comment-delete-slide", json!({}), "comment_none"),
        ("review.comment-delete-all", json!({}), "comment_none"),
    ] {
        let e = ed.dispatch_command(id, &args).expect_err(id);
        assert!(
            e.to_string().contains(code) || format!("{e:?}").contains(code),
            "{id}: {e:?}"
        );
    }
    assert!(!ed.can_undo());
}

#[test]
fn catches_new_comment_not_pinned_to_the_selected_shape() {
    // Catches: New Comment with a shape selected landing on the slide's corner (PowerPoint pins it to the shape's top
    // right), or a comment with nothing selected getting a made-up position instead of being on the whole slide.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    ed.set_slide(0).expect("slide 1");
    let shape = ed.session.host.slides[0].elements[0].clone();
    ed.selection.select(vec![shape.id.clone()]);
    run(
        &mut ed,
        "review.comment-new",
        json!({"text": "Bigger?", "author": "Ann Lee"}),
    );
    let px = 9525.0;
    let want_x = shape.x_emu.unwrap_or((shape.x * px).round() as i64)
        + shape.width_emu.unwrap_or((shape.width * px).round() as i64);
    let want_y = shape.y_emu.unwrap_or((shape.y * px).round() as i64);
    assert_eq!(
        ed.session.host.slides[0].comments[0].pos,
        Some((want_x, want_y))
    );
    ed.selection.select(Vec::new());
    run(
        &mut ed,
        "review.comment-new",
        json!({"text": "Whole slide", "author": "Ann Lee"}),
    );
    assert_eq!(ed.session.host.slides[0].comments[1].pos, None);
}
