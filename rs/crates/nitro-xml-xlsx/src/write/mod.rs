// SPDX-License-Identifier: MIT
//! Workbook writer (#68): dirty saves rebuild modeled parts; a clean host returns the original bytes.

mod chart_cache;
mod charts;
mod copied;
mod cross_markup;
mod dynamic_array;
pub(crate) mod fragments;
mod notes;
mod page_breaks;
mod pivot_parts;
mod shared_strings;
mod sheet_data;
mod sheet_props;
mod sheet_source;
mod slicers;
mod stale;
pub(crate) mod style_xml;
mod styles;
mod table_parts;
mod theme;
mod value_patch;
mod workbook_part;
mod worksheet;
pub(crate) mod xml_out;

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::{HashMap, HashSet};
use std::io::Write;

use nitro_xml_opc::opc::{is_signature_part, relationship_types as rt};
use nitro_xml_opc::opc::{
    relationships_part_for, resolve_part_path, Package, RelMode, Relationship,
};
use nitro_xml_opc::write::{PackageWriter, PartEncoder, PartWrite};
use nitro_xml_opc::xml::ns;

use crate::edit::XlsxHost;
use crate::metadata::parse_dynamic_array_metadata;
use crate::model::SheetState;

use self::dynamic_array::DYNAMIC_ARRAY_METADATA_XML;
use self::shared_strings::SharedStringTable;
use self::sheet_source::SheetSources;
use self::styles::StyleWriter;
use self::theme::theme_part;
use self::workbook_part::{patch_active_tab, patch_calc_pr, workbook_xml, SheetRef};
use self::worksheet::{write_worksheet, SheetWriteExtra};
use self::xml_out::{escape_attr, relative_target};

pub(crate) use stale::{stale_formula_cells, RefCache, RestoredFormula, StaleTable};

const CT_WORKSHEET: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const CT_WORKBOOK: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
const CT_WORKBOOK_MACRO: &str = "application/vnd.ms-excel.sheet.macroEnabled.main+xml";
const CT_SST: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml";
const CT_THEME: &str = "application/vnd.openxmlformats-officedocument.theme+xml";
const CT_STYLES: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml";
const CT_CHARTSHEET: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.chartsheet+xml";
const CT_DIALOGSHEET: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.dialogsheet+xml";
const CT_MACROSHEET: &str = "application/vnd.ms-excel.macrosheet+xml";
const CT_SHEET_METADATA: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml";

const SIG_ORIGIN: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/origin";

/// Options for [`save_xlsx_with_options`].
#[derive(Debug, Clone)]
pub struct XlsxSaveOptions {
    /// When true (default), a save with stale formula cells sets `calcPr fullCalcOnLoad="1"`.
    pub full_calc_on_load: bool,
}

impl Default for XlsxSaveOptions {
    fn default() -> Self {
        Self {
            full_calc_on_load: true,
        }
    }
}

/// Save `host` over `original` package bytes.
///
/// A host with no dirty sheets, styles, or workbook structure returns `original` unchanged
/// ([`PackageWriter::finish`] identity shortcut). A dirty save rewrites only the dirty worksheets,
/// shared strings when new strings exist, and styles, workbook, or relationships when they changed.
/// It drops `calcChain` and carries every other part as written.
pub fn save_xlsx(host: &XlsxHost, original: &[u8]) -> Result<Vec<u8>, String> {
    save_xlsx_with_options(host, original, &XlsxSaveOptions::default())
}

/// [`save_xlsx`] with an explicit `fullCalcOnLoad` choice. The omit flag is the negative control.
pub fn save_xlsx_with_options<'h>(
    host: &'h XlsxHost,
    original: &[u8],
    options: &XlsxSaveOptions,
) -> Result<Vec<u8>, String> {
    if !host.is_dirty() {
        return PackageWriter::open(original)
            .map_err(|e| e.to_string())?
            .finish()
            .map_err(|e| e.to_string());
    }
    if host.sheets.is_empty() {
        return Err("A workbook needs at least one sheet".into());
    }

    let mut package = Package::open(original).map_err(|e| e.to_string())?;
    let book_part = package
        .target_of_type("", rt::OFFICE_DOCUMENT)
        .map_err(|e| e.to_string())?
        .unwrap_or_else(|| "xl/workbook.xml".to_owned());
    let book_rels = owned_rels(&mut package, &book_part)?;
    let root_rels = owned_rels(&mut package, "")?;
    let source_parts: HashSet<String> = package.part_names().map(str::to_owned).collect();
    let mut part_ct: HashMap<String, String> = HashMap::new();
    for name in &source_parts {
        if let Some(ct) = package.content_type(name) {
            part_ct.insert(name.clone(), ct.to_owned());
        }
    }
    let styles_part = rel_target(&book_part, &book_rels, rt::STYLES);
    let strings_part = rel_target(&book_part, &book_rels, rt::SHARED_STRINGS);
    let theme_source_part = rel_target(&book_part, &book_rels, rt::THEME);
    let mut styles_xml = part_text(&mut package, styles_part.as_deref())?;
    let theme_xml = part_text(&mut package, theme_source_part.as_deref())?;
    let strings_xml = match strings_part.as_deref() {
        Some(part) => package.take_text(part).map_err(|e| e.to_string())?,
        None => None,
    };
    let metadata_source = rel_target(&book_part, &book_rels, rt::SHEET_METADATA);
    let metadata_xml = part_text(&mut package, metadata_source.as_deref())?;
    let workbook_xml_src = part_text(&mut package, Some(&book_part))?;
    // Raw bytes so a formula-only save can patch calcPr and keep everything else byte-for-byte (#509).
    let workbook_raw = package.read(&book_part).map_err(|e| e.to_string())?;
    let sheet_sources = SheetSources::new(
        original,
        host.sheets
            .iter()
            .chain(cross_markup::departed(host))
            .filter_map(|sheet| sheet.part_name.as_ref()),
    )?;
    // Charts loaded from the file: the drawing model holds their part text as this session's row/column shifts and sheet
    // renames left it, and each series' cache is rewritten to the cells' values (`chart_cache`). A part is written back
    // only when its text changed.
    let cached_chart = |index: usize, xml: &str| {
        let scope = (!host.sheets[index].is_chart_sheet()).then_some(index as u32);
        // Only once cells were edited can a cache have gone out of date.
        host.cells_edited()
            .then(|| chart_cache::refresh(xml, &host.workbook, &host.sheets, scope))
            .flatten()
    };
    let mut chart_rewrites: Vec<(String, String)> = Vec::new();
    let renamed_or_shifted = !host.sheet_renames.is_empty() || !host.axis_shifts.is_empty();
    for (index, sheet) in host.sheets.iter().enumerate() {
        for drawing in &sheet.drawings {
            if let crate::model::DrawingObject::Chart {
                part_name,
                chart_xml,
                ..
            } = drawing
            {
                // Charts made this session, and copies on duplicated sheets, have no part in the source package.
                if !crate::edit::file_charts::in_file(part_name) {
                    continue;
                }
                let cached = cached_chart(index, chart_xml);
                let next = cached.as_deref().unwrap_or(chart_xml);
                if (renamed_or_shifted
                    || cached.is_some()
                    || host.file_charts.is_changed(part_name))
                    && part_text(&mut package, Some(part_name))?.as_deref() != Some(next)
                {
                    chart_rewrites.push((part_name.clone(), next.to_owned()));
                }
            }
        }
    }
    let shifted_drawings = charts::shifted_drawings(&mut package, host, &sheet_sources)?;
    let chart_sources = charts::gather(&mut package, host, &sheet_sources, &shifted_drawings)?;
    let table_sources = table_parts::gather(&mut package, host)?;
    let table_part_edits = table_parts::edited_parts(&mut package, host)?;
    let cross_sources = cross_markup::gather(&mut package, host)?;
    let note_sources = notes::gather(&mut package, host)?;
    let pivot_sources = pivot_parts::gather(
        &mut package,
        host,
        &book_part,
        &book_rels,
        workbook_xml_src.as_deref(),
    )?;
    let slicer_source = slicers::gather(&mut package, host)?;
    let copied_drawings = copied::gather(&mut package, host, &|index, xml| {
        cached_chart(index, xml).unwrap_or_else(|| xml.to_owned())
    })?;
    drop(package);

    let mut writer = PackageWriter::open(original).map_err(|e| e.to_string())?;
    let mut rels = RelSet::reserving(&book_rels);
    let mut kept_vba = false;
    let mut keep_parts: HashSet<String> = HashSet::new();
    keep_parts.insert(book_part.clone());
    for rel in &book_rels {
        if is_regenerated(&rel.type_) {
            continue;
        }
        if rel.type_ == rt::VBA_PROJECT {
            if host.workbook.format != "xlsm" {
                continue;
            }
            kept_vba = true;
        }
        rels.keep(rel);
        if let Some(target) = internal_target(&book_part, rel) {
            keep_parts.insert(target);
        }
    }

    let mut states: Vec<SheetState> = host.sheets.iter().map(|s| s.state).collect();
    if !states.contains(&SheetState::Visible) {
        states[0] = SheetState::Visible;
    }
    let mut active = host.workbook.active_sheet.min(states.len() as u32 - 1);
    if states[active as usize] != SheetState::Visible {
        active = states
            .iter()
            .position(|s| *s == SheetState::Visible)
            .unwrap_or(0) as u32;
    }

    let has_stale = host.stale.values().any(|cells| !cells.is_empty()) || host.all_formulas_stale;
    let full_calc = options.full_calc_on_load && has_stale;

    let mut claimed: HashSet<String> = HashSet::new();
    let mut assigned: Vec<Option<String>> = Vec::with_capacity(host.sheets.len());
    for sheet in &host.sheets {
        let reused = sheet.part_name.as_ref().filter(|own| {
            !claimed.contains(own.as_str()) && part_reusable(own, &source_parts, &part_ct)
        });
        if let Some(own) = reused {
            claimed.insert(own.clone());
            assigned.push(Some(own.clone()));
        } else {
            assigned.push(None);
        }
    }

    // Authored conditional formats that format with a style each add a `dxf`; ids follow the source `dxfs`, in the
    // order of the edits.
    let base_dxfs = StyleWriter::dxf_count(styles_xml.as_deref());
    let new_dxfs = host.cf_log.new_dxfs();
    // The model folds duplicate source `xf`s into one style id. `cellXfs` keeps the source layout
    // (duplicates included) whether or not styles.xml is rewritten, so the `s` of a sheet copied
    // as it was still points at the same style, and a regenerated sheet writes each id's first
    // source index.
    let layout = xf_layout(&host.workbook.xf_map, host.workbook.styles.len());
    let xf_of = xf_of_layout(&layout, host.workbook.styles.len());
    let rewrite_styles = host.styles_dirty
        || styles_part.is_none()
        || !new_dxfs.is_empty()
        || layout.len() != host.workbook.xf_map.len();
    let dynamic_cm = dynamic_cm_index(metadata_xml.as_deref());
    let mut strings =
        SharedStringTable::from_source(strings_xml.as_deref(), host.workbook.palette.as_deref());
    let mut dynamic_used = false;
    // Reused parts keep their source relationship id, so a raw-copied workbook.xml still resolves.
    let mut plans: Vec<SheetPlan> = Vec::with_capacity(host.sheets.len());
    for (index, assigned_part) in assigned.iter().enumerate() {
        let part = match assigned_part.clone() {
            Some(name) => name,
            None => {
                let name = unique_sheet_name(&source_parts, &claimed);
                claimed.insert(name.clone());
                name
            }
        };
        let special = sheet_rel_for_ct(part_ct.get(&part).map(String::as_str));
        let reused_rel = if assigned_part.is_some() {
            book_rels
                .iter()
                .find(|r| {
                    is_sheet_rel(&r.type_)
                        && internal_target(&book_part, r).as_deref() == Some(part.as_str())
                })
                .cloned()
        } else {
            None
        };
        let dirty = host.dirty_sheets.contains(&(index as u32))
            || host.ignored_authored.contains(&host.sheets[index].sheet_id)
            || host.sheets[index].page_layout.authored
            || table_parts::changed(&host.sheets[index])
            || slicers::changed(host, index);
        plans.push(SheetPlan {
            part,
            special,
            reused_rel,
            dirty,
        });
    }

    let mut taken: HashSet<String> = source_parts.iter().cloned().collect();
    taken.extend(claimed.iter().cloned());
    taken.extend(plans.iter().map(|p| p.part.clone()));
    let mut chart_plans: HashMap<usize, charts::SheetPlanCharts> = HashMap::new();
    let charted = host
        .charts
        .iter()
        .filter_map(|c| host.sheet_index_by_id(c.sheet_id));
    for index in charted
        .chain(slicers::sheets_with_new(host))
        .chain(copied_drawings.keys().copied())
    {
        chart_plans.entry(index).or_insert_with(|| {
            charts::plan(
                chart_sources.get(&index),
                &plans[index].part,
                assigned[index].is_some(),
                &mut taken,
            )
        });
    }

    for (index, drawing) in copied_drawings {
        if let Some(plan) = chart_plans.get_mut(&index) {
            copied::write(&mut writer, drawing, plan, &mut taken);
        }
    }

    // Tables added or removed this session; a sheet with none keeps its carried `<tableParts>`.
    let mut table_plans: HashMap<usize, table_parts::TablePlan> = HashMap::new();
    for (index, sheet) in host.sheets.iter().enumerate() {
        if !table_parts::changed(sheet) {
            continue;
        }
        let reused = assigned[index].is_some();
        let own_xml = sheet
            .part_name
            .as_ref()
            .filter(|_| reused)
            .and_then(|p| sheet_sources.get(p))
            .map(String::as_str);
        let table_plan = table_parts::plan(
            host,
            index,
            &plans[index].part,
            reused,
            table_sources.get(&index),
            own_xml,
            &mut taken,
            &mut chart_plans,
        )?;
        table_plans.insert(index, table_plan);
    }

    // Conditional formats and hyperlinks a cut-paste moved to another sheet, with the relationships they need.
    let reused: Vec<bool> = assigned.iter().map(Option::is_some).collect();
    let mut cross = cross_markup::plan(
        host,
        &sheet_sources,
        cross_sources,
        &plans.iter().map(|p| p.part.as_str()).collect::<Vec<_>>(),
        &reused,
        base_dxfs,
        &mut chart_plans,
        &mut table_plans,
    )?;
    // Notes added, edited, moved or deleted: their parts, relationships and `<legacyDrawing>`.
    let notes_plan = notes::plan(
        host,
        note_sources,
        &book_part,
        &mut rels,
        &sheet_sources,
        &plans.iter().map(|p| p.part.as_str()).collect::<Vec<_>>(),
        &reused,
        &part_ct,
        &mut taken,
        &mut chart_plans,
        &mut table_plans,
        &mut cross.own_rels,
    )?;
    let pivots_plan = pivot_parts::plan(
        host,
        &pivot_sources,
        &plans.iter().map(|p| p.part.as_str()).collect::<Vec<_>>(),
        &book_part,
        &mut rels,
        &mut taken,
        &mut chart_plans,
        &mut table_plans,
        &mut cross.own_rels,
    );

    let slicer_plan = slicers::plan(
        host,
        &slicer_source,
        &plans.iter().map(|p| p.part.as_str()).collect::<Vec<_>>(),
        &book_part,
        &book_rels,
        &mut rels,
        &mut taken,
        &mut chart_plans,
        &mut table_plans,
        &mut cross.own_rels,
        &pivots_plan.slicer_ids,
    )?;

    // Each sheet is compressed as it is written: the text of a large one takes several times the memory of the workbook.
    let render = |index: usize,
                  part: &str,
                  strings: &mut SharedStringTable<'_, 'h>,
                  dynamic_used: &mut bool|
     -> Result<PartWrite, String> {
        let shifts: Vec<_> = host
            .axis_shifts
            .iter()
            .filter(|rec| rec.sheet == index as u32)
            .map(crate::edit::shift::banded_of)
            .collect();
        let mut formula_shifts = Vec::new();
        for rec in &host.axis_shifts {
            formula_shifts.push(crate::edit::shift::formula_shift_of(host, rec)?);
        }
        let mut encoder =
            PartEncoder::new(writer.compressed_size(part)).map_err(|e| e.to_string())?;
        write_worksheet(
            &mut encoder,
            &host.sheets[index],
            index as u32 == active,
            &xf_of,
            strings,
            sheet_sources.get(part).map(String::as_str),
            SheetWriteExtra {
                shifts: &shifts,
                formula_shifts: &formula_shifts,
                dynamic_cm,
                dynamic_used,
                new_drawing_rid: chart_plans
                    .get(&index)
                    .and_then(|p| p.new_drawing_rid.as_deref()),
                legacy_drawing_rid: notes_plan
                    .sheets
                    .get(&index)
                    .and_then(|p| p.legacy_rid.as_deref()),
                drop_legacy_drawing: notes_plan.sheets.get(&index).is_some_and(|p| p.drop_legacy),
                validations: host
                    .dv_authored
                    .contains(&host.sheets[index].sheet_id)
                    .then_some(host.sheets[index].data_validations.as_slice()),
                renames: &host.sheet_renames,
                moved_markup: cross.markup.get(&index),
                sparklines: host
                    .spark_authored
                    .contains(&host.sheets[index].sheet_id)
                    .then_some(host.sheets[index].sparkline_groups.as_slice()),
                slicer_lists: slicer_plan.lists.get(&index).map(String::as_str),
                table_parts: table_plans.get(&index).map(|p| p.rids.as_slice()),
                ignored_errors: host
                    .ignored_authored
                    .contains(&host.sheets[index].sheet_id)
                    .then_some(host.sheets[index].ignored_errors.as_slice()),
                page_layout: host.sheets[index]
                    .page_layout
                    .authored
                    .then_some(&host.sheets[index].page_layout),
                tab_color: host
                    .tab_color_edits
                    .get(&host.sheets[index].sheet_id)
                    .map(Option::as_deref),
            },
        )?;
        encoder.finish().map_err(|e| e.to_string())
    };
    let needs_render =
        |plan: &SheetPlan| plan.special.is_none() && (plan.dirty || plan.reused_rel.is_none());

    let mut sheet_parts: Vec<Option<PartWrite>> = Vec::new();
    sheet_parts.resize_with(plans.len(), || None);
    for (index, plan) in plans.iter().enumerate() {
        if needs_render(plan) {
            sheet_parts[index] = Some(render(index, &plan.part, &mut strings, &mut dynamic_used)?);
            continue;
        }
        // A part no edit rewrote still holds the cached values from before the session: patch the
        // ones a recalculation changed (a formula here may read a cell edited on another sheet).
        let sheet = &host.sheets[index];
        let wanted = host.recalc_candidates(index);
        if let (None, Some(_), Some(wanted)) = (plan.special, &plan.reused_rel, wanted) {
            let Some(source) = sheet_sources.whole(&plan.part)? else {
                continue;
            };
            match value_patch::patch_cached_values(&source, sheet, &wanted) {
                value_patch::Patched::Same => {}
                value_patch::Patched::Xml(xml) => {
                    let mut encoder = PartEncoder::new(writer.compressed_size(&plan.part))
                        .map_err(|e| e.to_string())?;
                    encoder
                        .write_all(xml.as_bytes())
                        .map_err(|e| e.to_string())?;
                    sheet_parts[index] = Some(encoder.finish().map_err(|e| e.to_string())?);
                }
                value_patch::Patched::Unpatchable => {
                    sheet_parts[index] =
                        Some(render(index, &plan.part, &mut strings, &mut dynamic_used)?);
                }
            }
        }
    }
    sheet_sources.check()?;
    let ids_changed = plans.iter().any(|plan| plan.reused_rel.is_none());

    let mut sheet_refs = Vec::with_capacity(host.sheets.len());
    for (index, (plan, written)) in plans.into_iter().zip(sheet_parts).enumerate() {
        if let Some(written) = written {
            writer.add(&plan.part, written.with_content_type(CT_WORKSHEET));
        }
        keep_parts.insert(plan.part.clone());
        let rel_id = match &plan.reused_rel {
            Some(rel) => {
                rels.keep(rel);
                rel.id.clone()
            }
            None => rels.add(
                plan.special.unwrap_or(rt::WORKSHEET),
                relative_target(&book_part, &plan.part),
                false,
            ),
        };
        sheet_refs.push(SheetRef {
            name: host.sheets[index].name.clone(),
            sheet_id: host.sheets[index].sheet_id,
            state: states[index],
            rel_id,
        });
    }

    let chart_written: HashSet<usize> = chart_plans.keys().copied().collect();
    for (index, chart_plan) in chart_plans {
        let sheet_charts: Vec<_> = host
            .charts
            .iter()
            .filter(|c| host.sheet_index_by_id(c.sheet_id) == Some(index))
            .collect();
        charts::write(
            &mut writer,
            chart_plan,
            &sheet_charts,
            host,
            index,
            &mut taken,
        )?;
    }
    for (_, table_plan) in table_plans {
        table_parts::write(&mut writer, table_plan);
    }
    for (part, xml) in table_part_edits {
        writer.replace(&part, xml.into_bytes());
    }
    cross_markup::write(&mut writer, std::mem::take(&mut cross.own_rels));
    notes::write(&mut writer, notes_plan);

    let out_strings = strings_part
        .clone()
        .unwrap_or_else(|| "xl/sharedStrings.xml".into());
    if strings.grew() {
        writer.add_text(&out_strings, strings.xml(), Some(CT_SST));
        if let Some(rel) = book_rels.iter().find(|r| r.type_ == rt::SHARED_STRINGS) {
            rels.keep(rel);
        } else {
            rels.add(
                rt::SHARED_STRINGS,
                relative_target(&book_part, &out_strings),
                false,
            );
        }
        keep_parts.insert(out_strings);
    } else if let Some(rel) = book_rels.iter().find(|r| r.type_ == rt::SHARED_STRINGS) {
        rels.keep(rel);
        keep_parts.insert(out_strings);
    }
    let out_styles = styles_part
        .clone()
        .unwrap_or_else(|| "xl/styles.xml".into());
    if rewrite_styles {
        let mut style_writer = StyleWriter::new(
            &host.workbook.styles,
            &layout,
            &host.workbook.named_styles,
            styles_xml.as_deref(),
        );
        style_writer.append_dxfs(&new_dxfs);
        let xml = style_writer.xml();
        writer.add_text(&out_styles, &xml, Some(CT_STYLES));
        styles_xml = Some(xml);
        rels.add(rt::STYLES, relative_target(&book_part, &out_styles), false);
    } else if let Some(rel) = book_rels.iter().find(|r| r.type_ == rt::STYLES) {
        rels.keep(rel);
    }
    keep_parts.insert(out_styles);

    if let Some(theme_name) = theme_source_part.clone() {
        if let Some(xml) = theme_part(&host.workbook.theme, theme_xml.as_deref()) {
            writer.add_text(&theme_name, xml, Some(CT_THEME));
        }
        if let Some(rel) = book_rels.iter().find(|r| r.type_ == rt::THEME) {
            rels.keep(rel);
        }
        keep_parts.insert(theme_name);
    }

    write_metadata(
        &mut writer,
        &mut rels,
        &book_part,
        &mut keep_parts,
        metadata_source.as_deref(),
        dynamic_used,
    );

    let source = match workbook_raw.as_deref().map(std::str::from_utf8) {
        Some(Ok(src)) => Some(src),
        // Not UTF-8 (e.g. UTF-16): cannot patch in place; the model rebuild re-encodes it.
        Some(Err(_)) | None => None,
    };
    // The sheet showing now is not the one the file opens on (the user switched sheets, then edited): workbook.xml
    // carries it as `activeTab`, so it is written even when nothing else in it changed.
    let active_moved =
        source.is_some_and(|src| patch_active_tab(src, active).as_deref() != Some(src));
    let needs_workbook = host.workbook_dirty || has_stale || ids_changed || active_moved;
    let book_ct = if kept_vba {
        CT_WORKBOOK_MACRO
    } else {
        CT_WORKBOOK
    };
    let mut book_xml: Option<String> = None;
    if needs_workbook {
        // Stale formulas or a switched sheet touch only calcPr and activeTab: patch the original bytes instead of
        // rebuilding workbook.xml from the model (which drops mc:/x15/xr markup and reorders attributes, #509).
        // Sheet list, names, states or rel ids changing still need the model rebuild.
        let states_kept = states
            .iter()
            .zip(&host.sheets)
            .all(|(state, sheet)| *state == sheet.state);
        let calc_only = !host.workbook_dirty && !ids_changed && states_kept;
        // No parseable <workbook> root also takes the model rebuild (the patchers return None).
        let patched = source
            .filter(|_| calc_only)
            .and_then(|src| patch_calc_pr(src, full_calc))
            .and_then(|xml| patch_active_tab(&xml, active));
        match (patched, source) {
            (Some(xml), Some(src)) if xml == src => {}
            (Some(xml), _) => book_xml = Some(xml),
            (None, _) => {
                book_xml = Some(workbook_xml(
                    &host.workbook,
                    &sheet_refs,
                    active,
                    workbook_xml_src.as_deref(),
                    full_calc,
                ));
            }
        }
    }
    let listed = pivot_parts::write(
        &mut writer,
        host,
        pivots_plan,
        styles_xml.as_deref(),
        book_xml.as_deref().or(workbook_xml_src.as_deref()),
    )?;
    let book_xml = listed.or(book_xml);
    let listed = slicers::write(
        &mut writer,
        slicer_plan,
        book_xml.as_deref().or(workbook_xml_src.as_deref()),
    )?;
    if let Some(xml) = listed.or(book_xml) {
        writer.add_text(&book_part, xml, Some(book_ct));
    }
    if rels_changed(&rels, &book_rels) {
        writer.add_text(relationships_part_for(&book_part), rels.xml(), None);
    }

    let mut root = RelSet::new();
    for rel in &root_rels {
        let target = internal_target("", rel);
        if rel.type_ == SIG_ORIGIN || target.as_deref().is_some_and(is_signature_part) {
            continue;
        }
        root.keep(rel);
    }
    if !root
        .entries
        .iter()
        .any(|(_, r)| r.type_ == rt::OFFICE_DOCUMENT)
    {
        root.add(rt::OFFICE_DOCUMENT, book_part.clone(), false);
    }
    if rels_changed(&root, &root_rels) {
        writer.add_text("_rels/.rels", root.xml(), None);
    }

    let mut dropped: Vec<String> = Vec::new();
    for rel in &book_rels {
        if !(is_sheet_rel(&rel.type_)
            || rel.type_ == rt::CALC_CHAIN
            || rel.type_ == rt::SHEET_METADATA
            || rel.type_ == rt::SHARED_STRINGS
            || rel.type_ == rt::STYLES
            || rel.type_ == rt::THEME)
        {
            continue;
        }
        if let Some(target) = internal_target(&book_part, rel) {
            if !keep_parts.contains(&target) {
                dropped.push(target);
            }
        }
    }
    if !dropped.is_empty() {
        {
            let ct = writer.content_types_mut();
            for name in &dropped {
                ct.overrides.remove(&format!("/{name}"));
                let rels_name = relationships_part_for(name);
                ct.overrides.remove(&format!("/{rels_name}"));
            }
        }
        for name in &dropped {
            writer.remove(name);
            writer.remove(&relationships_part_for(name));
        }
    }

    for (part, xml) in chart_rewrites {
        let ct = part_ct.get(&part).map(String::as_str);
        writer.add_text(&part, xml, ct);
    }
    charts::write_settled(&mut writer, shifted_drawings, &chart_written);

    writer.finish().map_err(|e| e.to_string())
}

/// Formula cells on `sheet` whose cached values must be recomputed, sorted by row then column.
pub fn stale_cells(host: &XlsxHost, sheet: u32) -> Vec<(u32, u32)> {
    host.stale_cells(sheet)
}

fn dynamic_cm_index(source: Option<&str>) -> u32 {
    source
        .map(|xml| parse_dynamic_array_metadata(Some(xml)))
        .and_then(|set| set.into_iter().min())
        .unwrap_or(1)
}

/// Keeps a source `xl/metadata.xml` (so existing `cm` / `vm` indexes stay valid).
/// A workbook with no metadata part gets the XLDAPR part when a dynamic-array formula was written.
fn write_metadata(
    writer: &mut PackageWriter<'_>,
    rels: &mut RelSet,
    book_part: &str,
    keep_parts: &mut HashSet<String>,
    source_part: Option<&str>,
    dynamic_used: bool,
) {
    if let Some(part) = source_part {
        keep_parts.insert(part.to_owned());
        rels.add(rt::SHEET_METADATA, relative_target(book_part, part), false);
        return;
    }
    if !dynamic_used {
        return;
    }
    let part = "xl/metadata.xml".to_owned();
    writer.add_text(&part, DYNAMIC_ARRAY_METADATA_XML, Some(CT_SHEET_METADATA));
    rels.add(rt::SHEET_METADATA, relative_target(book_part, &part), false);
    keep_parts.insert(part);
}

fn owned_rels(package: &mut Package<'_>, part: &str) -> Result<Vec<Relationship>, String> {
    let rels = package.rels(part).map_err(|e| e.to_string())?;
    Ok(rels.values().cloned().collect())
}

fn part_text(package: &mut Package<'_>, name: Option<&str>) -> Result<Option<String>, String> {
    let Some(name) = name else {
        return Ok(None);
    };
    match package.text(name).map_err(|e| e.to_string())? {
        Some(text) => Ok(Some(text.to_owned())),
        None => Ok(None),
    }
}

fn rel_target(book: &str, rels: &[Relationship], type_: &str) -> Option<String> {
    rels.iter()
        .find(|rel| rel.type_ == type_ && rel.mode == RelMode::Internal)
        .map(|rel| resolve_part_path(book, &rel.target))
}

fn internal_target(base: &str, rel: &Relationship) -> Option<String> {
    if rel.mode == RelMode::External {
        None
    } else {
        Some(resolve_part_path(base, &rel.target))
    }
}

fn is_regenerated(type_: &str) -> bool {
    type_ == rt::WORKSHEET
        || type_ == rt::CHARTSHEET
        || type_ == rt::DIALOGSHEET
        || type_ == rt::XL_MACROSHEET
        || type_ == rt::STYLES
        || type_ == rt::SHARED_STRINGS
        || type_ == rt::THEME
        || type_ == rt::CALC_CHAIN
        || type_ == rt::SHEET_METADATA
}

fn is_sheet_rel(type_: &str) -> bool {
    type_ == rt::WORKSHEET
        || type_ == rt::CHARTSHEET
        || type_ == rt::DIALOGSHEET
        || type_ == rt::XL_MACROSHEET
}

fn sheet_rel_for_ct(ct: Option<&str>) -> Option<&'static str> {
    match ct {
        Some(CT_CHARTSHEET) => Some(rt::CHARTSHEET),
        Some(CT_DIALOGSHEET) => Some(rt::DIALOGSHEET),
        Some(CT_MACROSHEET) => Some(rt::XL_MACROSHEET),
        _ => None,
    }
}

fn part_reusable(
    name: &str,
    source_parts: &HashSet<String>,
    part_ct: &HashMap<String, String>,
) -> bool {
    if !source_parts.contains(name) {
        return true;
    }
    let ct = part_ct.get(name).map(String::as_str);
    ct == Some(CT_WORKSHEET) || sheet_rel_for_ct(ct).is_some()
}

fn unique_sheet_name(reserved: &HashSet<String>, claimed: &HashSet<String>) -> String {
    let mut n = 1u32;
    loop {
        let name = format!("xl/worksheets/sheet{n}.xml");
        if !reserved.contains(&name) && !claimed.contains(&name) {
            return name;
        }
        n += 1;
    }
}

/// The style id written at each `cellXfs` index: the source `xf`s in file order (several may
/// share an id), then every id no source `xf` maps to (styles added this session), in id order.
pub(super) fn xf_layout(xf_map: &[u32], style_count: usize) -> Vec<u32> {
    let mut layout: Vec<u32> = xf_map
        .iter()
        .copied()
        .filter(|&id| (id as usize) < style_count)
        .collect();
    let mut seen = vec![false; style_count];
    for &id in &layout {
        seen[id as usize] = true;
    }
    layout.extend((0..style_count as u32).filter(|&id| !seen[id as usize]));
    layout
}

/// For each style id, the first `cellXfs` index of `layout` that holds it.
fn xf_of_layout(layout: &[u32], style_count: usize) -> Vec<u32> {
    let mut out = vec![0u32; style_count];
    let mut set = vec![false; style_count];
    for (xf, &id) in layout.iter().enumerate() {
        if !set[id as usize] {
            set[id as usize] = true;
            out[id as usize] = xf as u32;
        }
    }
    out
}

/// One worksheet slot in the output, resolved before any XML is rendered.
struct SheetPlan {
    part: String,
    special: Option<&'static str>,
    /// Source relationship for a reused part; its id is kept so existing references stay valid.
    reused_rel: Option<Relationship>,
    dirty: bool,
}

struct RelItem {
    type_: String,
    target: String,
    external: bool,
}

/// Semantic comparison of relationships: ids are ignored, type, target and mode are compared.
fn rels_changed(generated: &RelSet, source: &[Relationship]) -> bool {
    let mut gen: Vec<(String, String, bool)> = generated
        .entries
        .iter()
        .map(|(_, r)| (r.type_.clone(), r.target.clone(), r.external))
        .collect();
    gen.small_sort();
    let mut src: Vec<(String, String, bool)> = source
        .iter()
        .map(|r| {
            (
                r.type_.clone(),
                r.target.clone(),
                r.mode == RelMode::External,
            )
        })
        .collect();
    src.small_sort();
    gen != src
}

struct RelSet {
    entries: Vec<(String, RelItem)>,
    /// Source ids that are still to be kept; `add` never generates these.
    reserved: HashSet<String>,
}

impl RelSet {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            reserved: HashSet::new(),
        }
    }

    fn reserving(source: &[Relationship]) -> Self {
        Self {
            entries: Vec::new(),
            reserved: source.iter().map(|r| r.id.clone()).collect(),
        }
    }

    fn keep(&mut self, rel: &Relationship) {
        self.entries.push((
            rel.id.clone(),
            RelItem {
                type_: rel.type_.clone(),
                target: rel.target.clone(),
                external: rel.mode == RelMode::External,
            },
        ));
    }

    fn contains(&self, id: &str) -> bool {
        self.entries.iter().any(|(existing, _)| existing == id)
    }

    fn add(&mut self, type_: &str, target: String, external: bool) -> String {
        let mut n = self.entries.len() + 1;
        while self.contains(&format!("rId{n}")) || self.reserved.contains(&format!("rId{n}")) {
            n += 1;
        }
        let id = format!("rId{n}");
        self.entries.push((
            id.clone(),
            RelItem {
                type_: type_.to_owned(),
                target,
                external,
            },
        ));
        id
    }

    /// Drops the relationship with this id (a table part that was removed).
    fn remove(&mut self, id: &str) {
        self.entries.retain(|(existing, _)| existing != id);
    }

    fn xml(&self) -> String {
        let items: String = self
            .entries
            .iter()
            .map(|(id, rel)| {
                let mode = if rel.external {
                    " TargetMode=\"External\""
                } else {
                    ""
                };
                format!(
                    "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{mode}/>",
                    escape_attr(id),
                    escape_attr(&rel.type_),
                    escape_attr(&rel.target),
                )
            })
            .collect();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"{}\">{items}</Relationships>",
            ns::RELS
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::cells::write_input;
    use crate::model::{DumpCell, DumpCellValue};
    use std::path::Path;

    fn cells_1k() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    // Catches: saving with no edits rebuilds the zip instead of returning the original bytes.
    #[test]
    fn clean_save_returns_original_bytes() {
        let bytes = cells_1k();
        let host = XlsxHost::open(&bytes).expect("open");
        let saved = save_xlsx(&host, &bytes).expect("save");
        assert_eq!(saved, bytes);
    }

    // Catches: a value edit does not mark formula dependents stale, and a dirty save omits fullCalcOnLoad="1".
    #[test]
    fn value_edit_stales_dependents_and_sets_full_calc() {
        let bytes = cells_1k();
        let mut host = XlsxHost::open(&bytes).expect("open");
        {
            let sheet = host.sheet_mut(0).expect("sheet");
            sheet.ensure_cell_pos();
            if let Some(i) = sheet.find_cell_pos(0, 2) {
                let cell = &mut sheet.cells[i];
                cell.formula = Some("A1+1".into());
                cell.value = DumpCellValue::Null;
            } else {
                sheet.push_cell(DumpCell {
                    row: 0,
                    col: 2,
                    value: DumpCellValue::Null,
                    type_tag: None,
                    formula: Some("A1+1".into()),
                    style_id: None,
                    ext: None,
                });
            }
        }
        write_input(&mut host, 0, 0, 0, "99").expect("edit");
        let stale = stale_cells(&host, 0);
        assert!(stale.contains(&(0, 2)), "C1 should be stale: {stale:?}");
        assert!(
            !stale.contains(&(0, 0)),
            "A1 is the precedent, not a formula"
        );
        let saved = save_xlsx(&host, &bytes).expect("save");
        let mut pkg = Package::open(&saved).expect("reopen");
        let xml = pkg
            .text("xl/workbook.xml")
            .expect("read")
            .expect("workbook");
        assert!(xml.contains("fullCalcOnLoad=\"1\""));
        let omitted = save_xlsx_with_options(
            &host,
            &bytes,
            &XlsxSaveOptions {
                full_calc_on_load: false,
            },
        )
        .expect("omit");
        let mut pkg = Package::open(&omitted).expect("reopen omit");
        let xml = pkg
            .text("xl/workbook.xml")
            .expect("read")
            .expect("workbook");
        assert!(!xml.contains("fullCalcOnLoad"));
    }

    fn workbook_xml_after_formula_edit(bytes: &[u8]) -> String {
        let mut host = XlsxHost::open(bytes).expect("open");
        {
            let sheet = host.sheet_mut(0).expect("sheet");
            sheet.ensure_cell_pos();
            sheet.push_cell(DumpCell {
                row: 0,
                col: 200,
                value: DumpCellValue::Null,
                type_tag: None,
                formula: Some("A1+1".into()),
                style_id: None,
                ext: None,
            });
        }
        write_input(&mut host, 0, 0, 0, "99").expect("edit");
        let saved = save_xlsx(&host, bytes).expect("save");
        let mut pkg = Package::open(&saved).expect("reopen");
        pkg.text("xl/workbook.xml")
            .expect("read")
            .expect("workbook")
            .to_string()
    }

    // Catches: a formula save rewrites workbook.xml fileVersion/calcId (claims Excel last edited the file) instead of only adding fullCalcOnLoad (#509).
    #[test]
    fn formula_save_keeps_file_version_and_calc_id() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures");
        let real = std::fs::read(root.join("real/xlsx/poi-45544.xlsx")).expect("read real");
        let mut pkg = Package::open(&real).expect("orig");
        let src = pkg.text("xl/workbook.xml").expect("read").expect("wb");
        let grab = |xml: &str, tag: &str| {
            let start = xml.find(tag).unwrap_or_else(|| panic!("{tag} in {xml}"));
            let end = xml[start..].find("/>").expect("end") + start + 2;
            xml[start..end].to_string()
        };
        let out = workbook_xml_after_formula_edit(&real);
        assert_eq!(grab(&out, "<fileVersion"), grab(src, "<fileVersion"));
        assert!(out.contains("fullCalcOnLoad=\"1\""));
        assert!(out.contains("calcId=\"125725\""), "calcId rewritten: {out}");

        let bare = workbook_xml_after_formula_edit(&cells_1k());
        assert!(
            !bare.contains("fileVersion"),
            "invented fileVersion: {bare}"
        );
        assert!(bare.contains("fullCalcOnLoad=\"1\""));
    }

    /// `(start, end)` of the direct `calcPr` start tag (any prefix); the test's own scan, not the writer's.
    fn calc_pr_span(xml: &str) -> Option<(usize, usize)> {
        let mut from = 0;
        while let Some(rel) = xml[from..].find("calcPr") {
            let at = from + rel;
            let lt = xml[..at].rfind('<')?;
            let between = &xml[lt + 1..at];
            let after = xml[at + 6..].chars().next();
            let name_ok = between.is_empty()
                || (between.ends_with(':') && !between.contains(char::is_whitespace));
            if name_ok && matches!(after, Some(' ' | '/' | '>' | '\t' | '\r' | '\n')) {
                let end = at + xml[at..].find('>')? + 1;
                return Some((lt, end));
            }
            from = at + 6;
        }
        None
    }

    fn without_full_calc(tag: &str) -> String {
        let Some(at) = tag.find(" fullCalcOnLoad=") else {
            return tag.to_owned();
        };
        let rest = &tag[at + " fullCalcOnLoad=".len()..];
        let quote = rest.chars().next().expect("quote");
        let close = rest[1..].find(quote).expect("closing quote") + 2;
        format!("{}{}", &tag[..at], &rest[close..])
    }

    /// Every xlsx/xlsm under fixtures/, sorted.
    fn xlsx_fixtures() -> Vec<std::path::PathBuf> {
        fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).expect("read fixtures dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    walk(&path, out);
                } else if matches!(
                    path.extension().and_then(|e| e.to_str()),
                    Some("xlsx" | "xlsm")
                ) {
                    out.push(path);
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures");
        let mut out = Vec::new();
        walk(&root, &mut out);
        out.sort();
        out
    }

    // Catches: a formula save rebuilds workbook.xml from the model (drops xmlns:mc, mc:Ignorable,
    // x15, mc:AlternateContent, xr:revisionPtr; reorders workbookView attributes) instead of
    // patching only calcPr fullCalcOnLoad="1" in the original bytes (#509). Runs every fixture.
    #[test]
    fn formula_save_changes_only_calc_pr_on_every_fixture() {
        let mut checked = Vec::new();
        let mut not_openable = Vec::new();
        for path in xlsx_fixtures() {
            let label = path.display().to_string();
            let bytes = std::fs::read(&path).expect("read fixture");
            let Ok(mut pkg) = Package::open(&bytes) else {
                not_openable.push(label);
                continue;
            };
            let book = pkg
                .target_of_type("", rt::OFFICE_DOCUMENT)
                .expect("root rels")
                .unwrap_or_else(|| "xl/workbook.xml".to_owned());
            let Some(original) = pkg.read(&book).expect("read workbook") else {
                not_openable.push(label);
                continue;
            };
            let Ok(mut host) = XlsxHost::open(&bytes) else {
                not_openable.push(label);
                continue;
            };
            if host.sheets.is_empty() {
                not_openable.push(label);
                continue;
            }
            write_input(&mut host, 0, 0, 200, "=1+1").expect("formula edit");
            assert!(
                host.stale.values().any(|cells| !cells.is_empty()),
                "{label}: formula edit must leave a stale formula"
            );
            let saved = save_xlsx(&host, &bytes).expect("save");
            let mut out = Package::open(&saved).expect("reopen");
            let saved_book = out.read(&book).expect("read").expect("workbook kept");
            let orig = std::str::from_utf8(&original).expect("utf-8 source");
            let new = std::str::from_utf8(&saved_book).expect("utf-8 output");
            let (ns, ne) =
                calc_pr_span(new).unwrap_or_else(|| panic!("{label}: no calcPr in {new}"));
            let new_tag = &new[ns..ne];
            assert!(
                new_tag.contains("fullCalcOnLoad=\"1\""),
                "{label}: calcPr lacks fullCalcOnLoad=\"1\": {new_tag}"
            );
            let (outside_orig, orig_tag) = match calc_pr_span(orig) {
                Some((os, oe)) => (format!("{}{}", &orig[..os], &orig[oe..]), &orig[os..oe]),
                None => (orig.to_owned(), ""),
            };
            let outside_new = format!("{}{}", &new[..ns], &new[ne..]);
            assert!(
                outside_new == outside_orig,
                "{label}: workbook.xml changed outside calcPr\n--- original\n{orig}\n--- saved\n{new}"
            );
            if orig_tag.is_empty() {
                let prefix = &new_tag[1..new_tag.find("calcPr").expect("name")];
                assert_eq!(
                    new_tag,
                    format!("<{prefix}calcPr fullCalcOnLoad=\"1\"/>"),
                    "{label}: inserted calcPr"
                );
            } else {
                assert_eq!(
                    without_full_calc(new_tag),
                    without_full_calc(orig_tag),
                    "{label}: calcPr attributes other than fullCalcOnLoad changed"
                );
            }
            checked.push(label);
        }
        eprintln!(
            "#509 workbook.xml preserve: {} fixtures checked, {} not openable: {not_openable:?}",
            checked.len(),
            not_openable.len()
        );
        assert!(checked.len() >= 40, "too few fixtures checked: {checked:?}");
    }

    // Catches: a plain-text setCellInput rewrites untouched parts (styles, theme).
    #[test]
    fn text_cell_edit_only_touches_sheet_and_strings() {
        let bytes = cells_1k();
        let mut host = XlsxHost::open(&bytes).expect("open");
        write_input(&mut host, 0, 0, 1, "hello").expect("edit");
        let saved = save_xlsx(&host, &bytes).expect("save");
        let mut original = Package::open(&bytes).expect("orig");
        let mut result = Package::open(&saved).expect("result");
        // Styles must not change on a plain-text edit.
        let orig_styles = original
            .text("xl/styles.xml")
            .expect("read orig styles")
            .expect("styles present");
        let result_styles = result
            .text("xl/styles.xml")
            .expect("read result styles")
            .expect("styles present");
        assert_eq!(
            orig_styles, result_styles,
            "xl/styles.xml should not change on plain-text cell edit"
        );
        assert_eq!(
            original.text("xl/workbook.xml").unwrap(),
            result.text("xl/workbook.xml").unwrap(),
            "a text edit without stale formulas must preserve workbook.xml"
        );
        assert!(
            result.text("xl/theme/theme1.xml").expect("read").is_none(),
            "theme must not be added"
        );
    }
}
