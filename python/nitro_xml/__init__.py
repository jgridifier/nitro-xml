# SPDX-License-Identifier: MIT
"""Nitro XML: open, read, and save .xlsx / .docx / .pptx from Python."""

import json as _json

from nitro_xml._native import Document, NitroError, RowIter, open_bytes, open_path
from nitro_xml._native import merge_docx as _merge_docx
from nitro_xml._native import merge_pptx as _merge_pptx
from nitro_xml._native import merge_xlsx as _merge_xlsx

__all__ = ["Document", "NitroError", "RowIter", "merge_docx", "merge_pptx", "merge_xlsx", "open_bytes", "open_path"]


def merge_xlsx(base, mine, theirs, prefer="theirs"):
    """Three-way merge of two edited copies of one workbook.

    ``base`` is the revision both copies started from, ``mine`` this side's copy and ``theirs``
    the newer revision found in storage (a colleague in Excel, an agent, another tab). Returns
    ``(merged_bytes, report)``: the merged file is ``theirs`` with this side's changes applied,
    and ``report`` lists conflicts (cells both sides changed) and changes it could not carry.
    ``prefer`` picks the side kept in a conflict: ``"theirs"`` (default) or ``"mine"``.
    """
    data, report = _merge_xlsx(bytes(base), bytes(mine), bytes(theirs), prefer)
    return data, _json.loads(report)


def merge_docx(base, mine, theirs, prefer="theirs"):
    """Three-way merge of two edited copies of one Word document.

    Same arguments and result as :func:`merge_xlsx`. Paragraphs are matched by their Word
    paragraph id, so edits to different paragraphs both survive; a paragraph both sides changed
    is a conflict (``prefer`` picks the side kept), and table cells merge one by one. Moved
    paragraphs keep what the other side typed in them; changed lists, styles and document settings
    merge setting by setting. New comments, replies, lists, footnotes and endnotes are carried,
    and so are header and footer edits. What the merge cannot carry over (a deleted style or
    list) is listed in ``unmerged``.
    """
    data, report = _merge_docx(bytes(base), bytes(mine), bytes(theirs), prefer)
    return data, _json.loads(report)


def merge_pptx(base, mine, theirs, prefer="theirs"):
    """Three-way merge of two edited copies of one PowerPoint deck.

    Same arguments and result as :func:`merge_xlsx`. Slides are matched by slide id and shapes
    by shape id, so edits to different shapes both survive; the same setting changed on both
    sides is a conflict (``prefer`` picks the side kept). Slides, shapes, layouts, masters,
    speaker notes and comments added, changed, deleted or reordered on either side are carried,
    with any pictures and charts they use. What the merge cannot carry over (a deleted master, a
    single embedded object) is listed in ``unmerged``.
    """
    data, report = _merge_pptx(bytes(base), bytes(mine), bytes(theirs), prefer)
    return data, _json.loads(report)
