// SPDX-License-Identifier: MIT
//! Threaded comments (Excel's "comments", as opposed to notes): a conversation on a cell with an author and a time per
//! message, replies and a resolved state. The conversation lives in the sheet's `threadedCommentN.xml`, the names of its
//! authors in the workbook's `persons/person.xml`, and an older Excel sees a shadow note (author `tc={guid}`) that holds
//! the whole text. The [`Thread`] hangs on that note, so whatever moves, copies, deletes or undoes a note carries the
//! conversation with it.
//!
//! A message keeps the element it was read from: a mention or an extension survives until the text itself is edited.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::HashMap;

use nitro_xml_opc::opc::{relationship_types, Package};

use crate::address::format_address;
use crate::notes::{attr, escape, strip_prefix_of_root, tag_attrs, unescape, Note};
use crate::write::fragments::direct_child_xml;

pub const CT_THREADED: &str = "application/vnd.ms-excel.threadedcomments+xml";
pub const CT_PERSON: &str = "application/vnd.ms-excel.person+xml";
const NS: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";

/// One message of a conversation: the comment itself or a reply.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadMessage {
    pub id: String,
    /// The author's id in the workbook's person list.
    pub person: String,
    pub author: String,
    /// `dT` as written: UTC without a zone, `2026-10-02T21:29:04.91`.
    pub when: String,
    pub text: String,
    /// The element as read; `None` once written or edited here.
    pub xml: Option<String>,
}

/// A conversation: the comment first, then its replies in order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Thread {
    pub messages: Vec<ThreadMessage>,
    pub done: bool,
}

impl Thread {
    pub fn id(&self) -> &str {
        self.messages.first().map_or("", |m| &m.id)
    }

    /// What the box beside the cell shows: every message under its author's name.
    pub fn display_text(&self) -> String {
        self.messages
            .iter()
            .map(|m| {
                format!(
                    "{}: {}",
                    if m.author.is_empty() {
                        "Unknown"
                    } else {
                        &m.author
                    },
                    m.text
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The text of the shadow note, word for word as Excel writes it.
    pub fn shadow_text(&self) -> String {
        let mut out = String::from(
            "[Threaded comment]\n\nYour version of Excel allows you to read this threaded comment; however, any edits to it will get removed if the file is opened in a newer version of Excel. Learn more: https://go.microsoft.com/fwlink/?linkid=870924\n",
        );
        for (i, m) in self.messages.iter().enumerate() {
            let head = if i == 0 { "\nComment:" } else { "\nReply:" };
            out.push_str(&format!("{head}\n    {}", m.text));
        }
        out
    }

    /// The shadow note's `<comment>` element.
    pub fn shadow_xml(&self) -> String {
        format!(
            "<comment ref=\"A1\" authorId=\"0\" shapeId=\"0\" xr:uid=\"{}\"><text><t xml:space=\"preserve\">{}</t></text></comment>",
            escape(self.id()),
            escape(&self.shadow_text())
        )
    }
}

/// `id` to display name of a `personList`.
pub fn read_persons(xml: &str) -> HashMap<String, String> {
    direct_child_xml(xml)
        .into_iter()
        .filter(|(name, _)| name == "person")
        .filter_map(|(_, raw)| {
            let head = raw.split('>').next().unwrap_or("");
            let attrs = tag_attrs(head);
            Some((
                unescape(attr(&attrs, "id")?),
                unescape(attr(&attrs, "displayName").unwrap_or("")),
            ))
        })
        .collect()
}

/// The part that lists the workbook's comment authors, with its text.
pub fn persons_part(pkg: &mut Package) -> Option<(String, String)> {
    let book = pkg
        .target_of_type("", relationship_types::OFFICE_DOCUMENT)
        .ok()
        .flatten()
        .unwrap_or_else(|| "xl/workbook.xml".to_owned());
    let part = pkg
        .target_of_type(&book, relationship_types::PERSON)
        .ok()
        .flatten()?;
    let text = pkg.text(&part).ok()??.to_owned();
    Some((part, text))
}

fn message_text(raw: &str) -> String {
    direct_child_xml(raw)
        .into_iter()
        .find(|(name, _)| name == "text")
        .map(|(_, chunk)| {
            let inner = chunk
                .split_once('>')
                .map_or("", |(_, rest)| rest.trim_end_matches("</text>"));
            unescape(inner).replace("\r\n", "\n").replace('\r', "\n")
        })
        .unwrap_or_default()
}

/// The conversations of a `threadedComments` part. A reply to a comment that is not in the part is left out here and
/// stays in the part as it is (see [`threaded_xml`]).
pub fn read_threads(xml: &str, persons: &HashMap<String, String>) -> Vec<Thread> {
    let mut out: Vec<Thread> = Vec::new();
    let mut replies: Vec<(String, ThreadMessage)> = Vec::new();
    for (name, raw) in direct_child_xml(xml) {
        if name != "threadedComment" {
            continue;
        }
        let raw = strip_prefix_of_root(xml, raw);
        let head = raw.split('>').next().unwrap_or("");
        let attrs = tag_attrs(head);
        let get = |name: &str| attr(&attrs, name).map(unescape);
        let Some(id) = get("id") else { continue };
        let person = get("personId").unwrap_or_default();
        let message = ThreadMessage {
            id,
            author: persons.get(&person).cloned().unwrap_or_default(),
            person,
            when: get("dT").unwrap_or_default(),
            text: message_text(&raw),
            xml: Some(raw.clone()),
        };
        match get("parentId") {
            Some(parent) => replies.push((parent, message)),
            None => out.push(Thread {
                done: matches!(get("done").as_deref(), Some("1" | "true")),
                messages: vec![message],
            }),
        }
    }
    for (parent, reply) in replies {
        if let Some(t) = out
            .iter_mut()
            .find(|t| t.id().eq_ignore_ascii_case(&parent))
        {
            t.messages.push(reply);
        }
    }
    out
}

/// One `<threadedComment>`: the element as read with its cell, person and resolved state set, or a new one.
fn message_xml(note: &Note, thread: &Thread, index: usize, person: &str) -> String {
    let m = &thread.messages[index];
    let mut head = format!(
        "<threadedComment ref=\"{}\"",
        format_address(&note.address())
    );
    let parent = (index > 0).then(|| thread.id());
    let done = index == 0 && thread.done;
    let mut set = |name: &str, value: &str| {
        head.push_str(&format!(" {name}=\"{}\"", escape(value)));
    };
    if !m.when.is_empty() {
        set("dT", &m.when);
    }
    if !person.is_empty() {
        set("personId", person);
    }
    set("id", &m.id);
    if let Some(parent) = parent {
        set("parentId", parent);
    }
    if done {
        set("done", "1");
    }
    match &m.xml {
        Some(raw) => {
            let end = raw.find('>').unwrap_or(raw.len());
            let tag = &raw[..end];
            for (name, value) in tag_attrs(tag) {
                if !matches!(name, "ref" | "dT" | "personId" | "id" | "parentId" | "done") {
                    head.push_str(&format!(" {name}=\"{value}\""));
                }
            }
            if tag.ends_with('/') {
                head.push('/');
            }
            head + &raw[end..]
        }
        None => {
            let space = if m.text.trim() == m.text {
                ""
            } else {
                " xml:space=\"preserve\""
            };
            format!(
                "{head}><text{space}>{}</text></threadedComment>",
                escape(&m.text)
            )
        }
    }
}

/// The sheet's conversations part: every thread of `notes`, then whatever the source part holds that no thread of
/// `was` (the notes as read) came from. `None` when nothing is left to write. `person_of` gives the id an author has in
/// the saved person list.
pub fn threaded_xml(
    source: Option<&str>,
    was: &[Note],
    notes: &[Note],
    person_of: &dyn Fn(&ThreadMessage) -> String,
) -> Option<String> {
    let mut order: Vec<(&Note, &Thread)> = notes
        .iter()
        .filter_map(|n| n.thread.as_ref().map(|t| (n, t)))
        .collect();
    order.small_sort_by_key(|(n, _)| (n.row, n.col));
    let mut body = String::new();
    for (note, thread) in &order {
        for (i, m) in thread.messages.iter().enumerate() {
            body.push_str(&message_xml(note, thread, i, &person_of(m)));
        }
    }
    if let Some(source) = source {
        let read: Vec<&str> = was
            .iter()
            .filter_map(|n| n.thread.as_ref())
            .flat_map(|t| t.messages.iter().map(|m| m.id.as_str()))
            .collect();
        for (_, raw) in direct_child_xml(source) {
            let raw = strip_prefix_of_root(source, raw);
            let head = raw.split('>').next().unwrap_or("");
            let id = attr(&tag_attrs(head), "id").map(unescape);
            if !id.is_some_and(|id| read.contains(&id.as_str())) {
                body.push_str(&raw);
            }
        }
    }
    if body.is_empty() {
        return None;
    }
    Some(format!("{}{body}</ThreadedComments>", root_tag(source)))
}

/// The declaration and root tag: the source's, under the default namespace, or Excel's own for a new part.
fn root_tag(source: Option<&str>) -> String {
    let fresh = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<ThreadedComments xmlns=\"{NS}\" xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">"
    );
    let Some(source) = source else { return fresh };
    let Some(at) = source
        .match_indices('<')
        .map(|(at, _)| at)
        .find(|at| !source[at + 1..].starts_with(['?', '!']))
    else {
        return fresh;
    };
    let Some(end) = source[at..].find('>') else {
        return fresh;
    };
    let tag = source[at..at + end].trim_end_matches('/');
    let name = tag[1..]
        .split(|c: char| c.is_whitespace())
        .next()
        .unwrap_or("");
    match name.split_once(':') {
        None => format!("{}{tag}>", &source[..at]),
        Some(_) => {
            let rest = &tag[1 + name.len()..];
            let own = if rest.contains("xmlns=\"") {
                String::new()
            } else {
                format!(" xmlns=\"{NS}\"")
            };
            format!("{}<ThreadedComments{own}{rest}>", &source[..at])
        }
    }
}

/// The person list with `added` (`id`, display name) at its end.
pub fn persons_xml(source: Option<&str>, added: &[(String, String)]) -> String {
    let person = |prefix: &str| -> String {
        added
            .iter()
            .map(|(id, name)| {
                let name = escape(name);
                format!("<{prefix}person displayName=\"{name}\" id=\"{}\" userId=\"{name}\" providerId=\"None\"/>", escape(id))
            })
            .collect()
    };
    if let Some(source) = source {
        if let Some(close) = source.rfind("</") {
            let name = source[close + 2..].trim_end().trim_end_matches('>');
            if name.ends_with("personList") {
                let prefix = name.trim_end_matches("personList");
                return format!("{}{}{}", &source[..close], person(prefix), &source[close..]);
            }
        }
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<personList xmlns=\"{NS}\" xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">{}</personList>",
        person("")
    )
}

/// Hang each conversation on its shadow note.
pub fn attach(notes: &mut [Note], mut threads: Vec<Thread>) {
    for note in notes.iter_mut().filter(|n| n.is_threaded()) {
        let id = &note.author[crate::notes::THREADED_AUTHOR_PREFIX.len()..];
        if let Some(i) = threads.iter().position(|t| t.id().eq_ignore_ascii_case(id)) {
            note.thread = Some(threads.swap_remove(i));
        }
    }
}
