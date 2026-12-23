# SPDX-License-Identifier: MIT
"""Catches: the Python merge_xlsx / merge_docx / merge_pptx bindings dropping one side's edit or the report."""

from pathlib import Path

import pytest

import nitro_xml

ROOT = Path(__file__).resolve().parents[2]
BASE = ROOT / "fixtures" / "generated" / "xlsx" / "cells_1k.xlsx"


def test_merge_xlsx_returns_theirs_when_mine_is_unchanged():
    base = BASE.read_bytes()
    theirs = nitro_xml.open_bytes(base, "a.xlsx").save()
    merged, report = nitro_xml.merge_xlsx(base, base, theirs)
    assert merged == theirs
    assert report["conflictCount"] == 0
    assert report["result"] == "theirs"


def test_merge_xlsx_rejects_an_unknown_prefer():
    base = BASE.read_bytes()
    with pytest.raises(nitro_xml.NitroError) as err:
        nitro_xml.merge_xlsx(base, base, base, prefer="newest")
    assert err.value.code == "bad_argument"


DOCX = ROOT / "fixtures" / "generated" / "docx" / "pages_10.docx"


def test_merge_docx_returns_theirs_when_mine_is_unchanged():
    base = DOCX.read_bytes()
    theirs = nitro_xml.open_bytes(base, "a.docx").save()
    merged, report = nitro_xml.merge_docx(base, base, theirs)
    assert merged == theirs
    assert report["conflictCount"] == 0
    assert report["result"] == "theirs"


def test_merge_docx_rejects_an_unknown_prefer():
    base = DOCX.read_bytes()
    with pytest.raises(nitro_xml.NitroError) as err:
        nitro_xml.merge_docx(base, base, base, prefer="newest")
    assert err.value.code == "bad_argument"


PPTX = ROOT / "fixtures" / "generated" / "pptx" / "slides_10.pptx"


def test_merge_pptx_returns_theirs_when_mine_is_unchanged():
    base = PPTX.read_bytes()
    theirs = nitro_xml.open_bytes(base, "a.pptx").save()
    merged, report = nitro_xml.merge_pptx(base, base, theirs)
    assert merged == theirs
    assert report["conflictCount"] == 0
    assert report["result"] == "theirs"


def test_merge_pptx_rejects_an_unknown_prefer():
    base = PPTX.read_bytes()
    with pytest.raises(nitro_xml.NitroError) as err:
        nitro_xml.merge_pptx(base, base, base, prefer="newest")
    assert err.value.code == "bad_argument"
