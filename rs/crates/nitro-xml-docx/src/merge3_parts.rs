// SPDX-License-Identifier: MIT
//! What the settings in Word's own parts mean to the three-way merge (#698): list definitions
//! (`numbering.xml`), styles, document settings and the font table. The merge itself is
//! [`nitro_xml_opc::merge_xml`].

use std::borrow::Cow;
use std::collections::HashMap;

use nitro_xml_opc::merge_xml::{Clash, Outcome, Rules, Side};
use nitro_xml_opc::xml::{ns, Attr, Element};
use serde_json::{json, Value};

use crate::para_ids::W14;

/// `CT_AbstractNum`, `CT_Lvl`, ... children in schema order. Word calls a file with a paragraph or
/// list property out of place corrupt.
const ABSTRACT_NUM: &[&str] = &[
    "nsid",
    "multiLevelType",
    "tmpl",
    "name",
    "styleLink",
    "numStyleLink",
    "lvl",
];
const LVL: &[&str] = &[
    "start",
    "numFmt",
    "lvlRestart",
    "pStyle",
    "isLgl",
    "suff",
    "lvlText",
    "lvlPicBulletId",
    "legacy",
    "lvlJc",
    "pPr",
    "rPr",
];
const STYLE: &[&str] = &[
    "name",
    "aliases",
    "basedOn",
    "next",
    "link",
    "autoRedefine",
    "hidden",
    "uiPriority",
    "semiHidden",
    "unhideWhenUsed",
    "qFormat",
    "locked",
    "personal",
    "personalCompose",
    "personalReply",
    "rsid",
    "pPr",
    "rPr",
    "tblPr",
    "trPr",
    "tcPr",
    "tblStylePr",
];
const P_PR: &[&str] = &[
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "textboxTightWrap",
    "outlineLvl",
    "divId",
    "cnfStyle",
    "rPr",
    "sectPr",
    "pPrChange",
];
const R_PR: &[&str] = &[
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
];
const TBL_PR: &[&str] = &[
    "tblStyle",
    "tblpPr",
    "tblOverlap",
    "bidiVisual",
    "tblStyleRowBandSize",
    "tblStyleColBandSize",
    "tblW",
    "jc",
    "tblCellSpacing",
    "tblInd",
    "tblBorders",
    "shd",
    "tblLayout",
    "tblCellMar",
    "tblLook",
];
const SETTINGS: &[&str] = &[
    "writeProtection",
    "view",
    "zoom",
    "removePersonalInformation",
    "removeDateAndTime",
    "doNotDisplayPageBoundaries",
    "displayBackgroundShape",
    "printPostScriptOverText",
    "printFractionalCharacterWidth",
    "printFormsData",
    "embedTrueTypeFonts",
    "embedSystemFonts",
    "saveSubsetFonts",
    "saveFormsData",
    "mirrorMargins",
    "alignBordersAndEdges",
    "bordersDoNotSurroundHeader",
    "bordersDoNotSurroundFooter",
    "gutterAtTop",
    "hideSpellingErrors",
    "hideGrammaticalErrors",
    "activeWritingStyle",
    "proofState",
    "formsDesign",
    "attachedTemplate",
    "linkStyles",
    "stylePaneFormatFilter",
    "stylePaneSortMethod",
    "documentType",
    "mailMerge",
    "revisionView",
    "trackRevisions",
    "doNotTrackMoves",
    "doNotTrackFormatting",
    "documentProtection",
    "autoFormatOverride",
    "styleLockTheme",
    "styleLockQFSet",
    "defaultTabStop",
    "autoHyphenation",
    "consecutiveHyphenLimit",
    "hyphenationZone",
    "doNotHyphenateCaps",
    "showEnvelope",
    "summaryLength",
    "clickAndTypeStyle",
    "defaultTableStyle",
    "evenAndOddHeaders",
    "bookFoldRevPrinting",
    "bookFoldPrinting",
    "bookFoldPrintingSheets",
    "drawingGridHorizontalSpacing",
    "drawingGridVerticalSpacing",
    "displayHorizontalDrawingGridEvery",
    "displayVerticalDrawingGridEvery",
    "doNotUseMarginsForDrawingGridOrigin",
    "drawingGridHorizontalOrigin",
    "drawingGridVerticalOrigin",
    "doNotShadeFormData",
    "noPunctuationKerning",
    "characterSpacingControl",
    "printTwoOnOne",
    "strictFirstAndLastChars",
    "noLineBreaksAfter",
    "noLineBreaksBefore",
    "savePreviewPicture",
    "doNotValidateAgainstSchema",
    "saveInvalidXml",
    "ignoreMixedContent",
    "alwaysShowPlaceholderText",
    "doNotDemarcateInvalidXml",
    "saveXmlDataOnly",
    "useXSLTWhenSaving",
    "saveThroughXslt",
    "showXMLTags",
    "alwaysMergeEmptyNamespace",
    "updateFields",
    "hdrShapeDefaults",
    "footnotePr",
    "endnotePr",
    "compat",
    "docVars",
    "rsids",
    "mathPr",
    "attachedSchema",
    "themeFontLang",
    "clrSchemeMapping",
    "doNotIncludeSubdocsInStats",
    "doNotAutoCompressPictures",
    "forceUpgrade",
    "captions",
    "readModeInkLockDown",
    "smartTagType",
    "schemaLibrary",
    "shapeDefaults",
    "doNotEmbedSmartTags",
    "decimalSymbol",
    "listSeparator",
];

/// Each copy's `w:abstractNumId` → the name the merge knows that definition by. Word renumbers the
/// ids when it saves, so a definition is recognised by its `w:nsid`.
#[derive(Default, Clone)]
pub(crate) struct ListKeys {
    pub base: HashMap<String, String>,
    pub mine: HashMap<String, String>,
    pub theirs: HashMap<String, String>,
}

impl ListKeys {
    fn of(&self, side: Side) -> &HashMap<String, String> {
        match side {
            Side::Base => &self.base,
            Side::Mine => &self.mine,
            Side::Theirs => &self.theirs,
        }
    }
}

/// [`Rules`] for every Word part merged setting by setting.
#[derive(Default)]
pub(crate) struct WordRules {
    pub lists: ListKeys,
}

fn w<'e>(el: &'e Element, local: &str) -> Option<&'e str> {
    el.attrs
        .iter()
        .find(|a| a.local == local && a.ns.as_deref() == Some(ns::W))
        .map(|a| a.value.as_str())
}

impl Rules for WordRules {
    fn key(&self, side: Side, parent: &Element, el: &Element) -> String {
        let by = |attr: &str| format!("{}:{}", el.local, w(el, attr).unwrap_or_default());
        match (parent.local.as_str(), el.local.as_str()) {
            (_, "abstractNum") => {
                let id = w(el, "abstractNumId").unwrap_or_default();
                match self.lists.of(side).get(id) {
                    Some(k) => k.clone(),
                    None => format!("list:{side:?}:{id}"),
                }
            }
            (_, "num") => by("numId"),
            (_, "lvl" | "lvlOverride") => format!("lvl:{}", w(el, "ilvl").unwrap_or_default()),
            // A number format, its text and where it starts are one choice.
            (
                "lvl",
                "start" | "numFmt" | "lvlRestart" | "isLgl" | "suff" | "lvlText" | "lvlPicBulletId"
                | "legacy",
            ) => "number".into(),
            (_, "style") => by("styleId"),
            (_, "tblStylePr") => by("type"),
            (_, "compatSetting" | "docVar" | "font") => by("name"),
            _ => el.local.clone(),
        }
    }

    fn skip(&self, el: &Element) -> bool {
        // Bookkeeping every save rewrites, and how each person looks at the document.
        matches!(
            el.local.as_str(),
            "nsid"
                | "tmpl"
                | "numPicBullet"
                | "numIdMacAtCleanup"
                | "latentStyles"
                | "rsid"
                | "rsids"
                | "docId"
                | "zoom"
                | "view"
                | "proofState"
                | "activeWritingStyle"
                | "shapeDefaults"
                | "hdrShapeDefaults"
        )
    }

    fn takes(
        &self,
        parent: &Element,
        _key: &str,
        (base, mine, theirs): (bool, bool, bool),
    ) -> bool {
        match parent.local.as_str() {
            // Lists and styles added here arrive with the paragraphs that use them, and what one
            // side removed stays with the other.
            "numbering" => base && mine && theirs,
            "styles" => mine && (base || theirs),
            "fonts" => mine && !theirs,
            _ => true,
        }
    }

    fn split(&self, el: &Element) -> bool {
        matches!(
            el.local.as_str(),
            "numbering"
                | "abstractNum"
                | "num"
                | "lvlOverride"
                | "lvl"
                | "styles"
                | "style"
                | "docDefaults"
                | "rPrDefault"
                | "pPrDefault"
                | "tblStylePr"
                | "pPr"
                | "rPr"
                | "tblPr"
                | "tcPr"
                | "spacing"
                | "rFonts"
                | "settings"
                | "compat"
                | "docVars"
                | "fonts"
        )
    }

    fn rank(&self, parent: &Element, el: &Element) -> Option<usize> {
        let order: &[&str] = match parent.local.as_str() {
            "abstractNum" => ABSTRACT_NUM,
            "num" => &["abstractNumId", "lvlOverride"],
            "lvlOverride" => &["startOverride", "lvl"],
            "lvl" => LVL,
            "styles" => &["docDefaults", "latentStyles", "style"],
            "style" => STYLE,
            "tblStylePr" => &["pPr", "rPr", "tblPr", "trPr", "tcPr"],
            "docDefaults" => &["rPrDefault", "pPrDefault"],
            "pPr" => P_PR,
            "rPr" => R_PR,
            "tblPr" => TBL_PR,
            "settings" => SETTINGS,
            _ => return None,
        };
        order.iter().position(|x| *x == el.local)
    }

    fn attr<'a>(&self, side: Side, el: &Element, a: &'a Attr) -> Option<Cow<'a, str>> {
        match a.ns.as_deref() {
            Some(ns::W) if a.local.starts_with("rsid") => return None,
            Some(W14) if a.local == "paraId" || a.local == "textId" => return None,
            _ => {}
        }
        match (el.local.as_str(), a.local.as_str()) {
            // Told by the key; the number itself is each file's own.
            ("abstractNum", "abstractNumId") => None,
            ("abstractNumId", "val") => Some(match self.lists.of(side).get(&a.value) {
                Some(k) => Cow::Owned(k.clone()),
                None => Cow::Owned(format!("list:{side:?}:{}", a.value)),
            }),
            // Word marks a list it saves with these; neither changes how the list looks.
            ("abstractNum", "restartNumberingAfterBreak") | ("num", "durableId") => None,
            _ => Some(Cow::Borrowed(&a.value)),
        }
    }
}

/// Group a merge's paths by the thing they belong to (their first key), as `settings` lists.
fn grouped<'p>(paths: impl Iterator<Item = &'p Vec<String>>) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    for p in paths {
        let Some((first, rest)) = p.split_first() else {
            continue;
        };
        let setting = rest.join("/");
        match out.iter_mut().find(|(k, _)| k == first) {
            Some((_, list)) => {
                if !list.contains(&setting) {
                    list.push(setting);
                }
            }
            None => out.push((first.clone(), vec![setting])),
        }
    }
    for (_, list) in &mut out {
        list.retain(|s| !s.is_empty());
    }
    out
}

/// Names a merged thing in the report: extra fields for its key.
pub(crate) type Name<'n> = &'n dyn Fn(&str) -> Vec<(&'static str, Value)>;

/// Conflicts and refusals of one part for the report, one entry per list, style or setting.
/// Returns how many things this side changed that went in.
pub(crate) fn report(
    out: &Outcome,
    kind: &str,
    what: &str,
    kept: &str,
    name: Name<'_>,
    conflicts: &mut Vec<Value>,
    unmerged: &mut Vec<Value>,
) -> usize {
    let entry = |mut v: Value, key: &str, settings: Vec<String>| {
        for (k, x) in name(key) {
            v[k] = x;
        }
        if !settings.is_empty() {
            v["settings"] = json!(settings);
        }
        v
    };
    for (key, settings) in grouped(out.clashes.iter().map(|c: &Clash| &c.path)) {
        conflicts.push(entry(json!({ "kind": kind, "kept": kept }), &key, settings));
    }
    for r in &out.refused {
        let (key, settings) = match r.path.split_first() {
            Some((k, rest)) => (k.as_str(), rest.join("/")),
            None => ("", String::new()),
        };
        let settings = if settings.is_empty() {
            Vec::new()
        } else {
            vec![settings]
        };
        unmerged.push(entry(
            json!({ "what": what, "change": "edited", "reason": r.why }),
            key,
            settings,
        ));
    }
    grouped(out.taken.iter()).len()
}
