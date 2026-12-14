# SPDX-License-Identifier: MIT
"""Nitro XML: open, read, and save .xlsx / .docx / .pptx from Python."""

import json as _json

from nitro_xml._native import Document, NitroError, RowIter, open_bytes, open_path
from nitro_xml._native import merge_xlsx as _merge_xlsx

__all__ = ["Document", "NitroError", "RowIter", "merge_xlsx", "open_bytes", "open_path"]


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
