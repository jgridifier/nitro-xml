// SPDX-License-Identifier: MIT
//! Insert > Video and Audio (#1434): the file is saved as PowerPoint saves one, `ppt/media/mediaN.<ext>` named by
//! `a:videoFile` / `a:audioFile` and `p14:media`, with the poster on the blip, and kept across undo and redo.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::edit::picture::{encode_base64, INSERTED_PNG};
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

const PLAIN: &[u8] = include_bytes!("../../../../demo/samples/deck.pptx");

/// The start of an MP4 file: an `ftyp` box with the `isom` brand, then some bytes.
fn mp4() -> Vec<u8> {
    let mut v = vec![0, 0, 0, 0x18];
    v.extend_from_slice(b"ftypisom\0\0\x02\0isomiso2");
    v.extend(std::iter::repeat_n(7u8, 4096));
    v
}

/// The start of an MP3 file with an ID3 tag.
fn mp3() -> Vec<u8> {
    let mut v = b"ID3\x04\0\0\0\0\0\0".to_vec();
    v.extend([0xFF, 0xFB, 0x90, 0x64]);
    v.extend(std::iter::repeat_n(1u8, 1024));
    v
}

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn text(bytes: &[u8], part: &str) -> Option<String> {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text(part).expect("read").map(str::to_owned)
}

fn bytes_of(saved: &[u8], part: &str) -> Option<Vec<u8>> {
    let mut pkg = Package::open(saved).expect("package");
    pkg.read(part).expect("read").map(|b| b.to_vec())
}

fn attr_after<'a>(xml: &'a str, marker: &str, attr: &str) -> Option<&'a str> {
    let at = xml.find(marker)?;
    let tail = &xml[at..];
    let a = tail.find(&format!("{attr}=\""))? + attr.len() + 2;
    Some(&tail[a..a + tail[a..].find('"')?])
}

/// The relationship `id`'s type and target.
fn rel<'a>(rels: &'a str, id: &str) -> (&'a str, &'a str) {
    let at = rels
        .find(&format!("Id=\"{id}\""))
        .unwrap_or_else(|| panic!("{id} in {rels}"));
    let start = rels[..at].rfind('<').unwrap();
    let el = &rels[start..start + rels[start..].find("/>").unwrap()];
    let get = |name: &str| {
        let a = el.find(&format!("{name}=\"")).unwrap() + name.len() + 2;
        &el[a..a + el[a..].find('"').unwrap()]
    };
    (get("Type"), get("Target"))
}

#[test]
fn catches_video_saved_without_its_file_or_the_links_powerpoint_reads() {
    // Catches: an inserted video saved as a plain picture (no `a:videoFile` / `p14:media`), the two relationships
    // missing or naming another part, the file's bytes not written, no mp4 content type, or the poster dropped.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    let video = mp4();
    run(
        &mut ed,
        "insert.media",
        json!({"data": encode_base64(&video), "poster": encode_base64(INSERTED_PNG)}),
    );
    let saved = ed.save().expect("save");
    let slide = text(&saved, "ppt/slides/slide1.xml").unwrap();
    let rels = text(&saved, "ppt/slides/_rels/slide1.xml.rels").unwrap();
    let link = attr_after(&slide, "<a:videoFile", "r:link").expect("a:videoFile");
    let embed = attr_after(&slide, "<p14:media", "r:embed").expect("p14:media");
    assert!(slide.contains(r#"action="ppaction://media""#), "{slide}");
    assert!(slide.contains("{DAA4B4D4-6D71-4841-9C94-3DE7FCFB9230}"));
    let (lt, ltarget) = rel(&rels, link);
    let (et, etarget) = rel(&rels, embed);
    assert!(lt.ends_with("/relationships/video"), "{lt}");
    assert!(et.ends_with("/2007/relationships/media"), "{et}");
    assert_eq!(ltarget, etarget);
    assert!(ltarget.ends_with(".mp4"), "{ltarget}");
    let part = format!("ppt/{}", ltarget.trim_start_matches("../"));
    assert_eq!(bytes_of(&saved, &part).as_deref(), Some(video.as_slice()));
    let poster = attr_after(&slide, "<a:blip ", "r:embed").expect("poster");
    assert!(rel(&rels, poster).1.ends_with(".png"));
    let ct = text(&saved, "[Content_Types].xml").unwrap();
    assert!(
        ct.contains(r#"Extension="mp4" ContentType="video/mp4""#),
        "{ct}"
    );
    PptxEditor::open(&saved).expect("reopen");
}

#[test]
fn catches_media_lost_after_undo_and_redo_or_copied_into_snapshots() {
    // Catches: the media store dropped when undo restores a snapshot (a redo then saves a video with no file), or the
    // file's bytes carried in every undo snapshot (a large video copied on each edit).
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    let sound = mp3();
    run(
        &mut ed,
        "insert.media",
        json!({"data": encode_base64(&sound)}),
    );
    let snapshot = serde_json::to_string(&ed.session.host).expect("snapshot");
    assert!(
        !snapshot.contains(&encode_base64(&sound)[..40]),
        "the sound's bytes are in the undo snapshot"
    );
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    ed.dispatch_command("edit.redo", &Value::Null)
        .expect("redo");
    let saved = ed.save().expect("save");
    let slide = text(&saved, "ppt/slides/slide1.xml").unwrap();
    let rels = text(&saved, "ppt/slides/_rels/slide1.xml.rels").unwrap();
    let link = attr_after(&slide, "<a:audioFile", "r:link").expect("a:audioFile");
    let (t, target) = rel(&rels, link);
    assert!(t.ends_with("/relationships/audio"), "{t}");
    assert!(target.ends_with(".mp3"), "{target}");
    let part = format!("ppt/{}", target.trim_start_matches("../"));
    assert_eq!(bytes_of(&saved, &part).as_deref(), Some(sound.as_slice()));
    // No poster given: the speaker icon is the picture (SVG).
    assert!(slide.contains("svgBlip"), "{slide}");
}

#[test]
fn catches_a_file_that_is_not_media_inserted() {
    // Catches: a PNG or random bytes taken as a video and saved as one; a refusal must leave the slide as it was.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    let before = ed.session.host.slides[0].elements.len();
    let err = ed
        .dispatch_command(
            "insert.media",
            &json!({"data": encode_base64(INSERTED_PNG)}),
        )
        .expect_err("a PNG is not a video");
    assert!(
        err.to_string().contains("media_format_unsupported"),
        "{err}"
    );
    assert_eq!(ed.session.host.slides[0].elements.len(), before);
}
