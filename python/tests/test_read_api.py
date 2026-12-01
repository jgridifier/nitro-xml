# SPDX-License-Identifier: MIT
"""Catches: the xlsx data API (sheets, read_range, iter_rows, to_csv, open_path) returning wrong
values, parsing the whole sheet before the first row, or raising errors without a NitroError code."""

import csv
from pathlib import Path

import pytest

import nitro_xml

ROOT = Path(__file__).resolve().parents[2]
SAMPLE = ROOT / "demo" / "samples" / "sample.xlsx"
BIG = ROOT / "fixtures" / "generated" / "xlsx" / "cells_1m.xlsx"
BIG_ROWS = 31_000


def _big():
    # Generated on demand (gitignored): `python3 fixtures/gen/generate.py --id gen-xlsx-cells-1m`.
    assert BIG.exists(), f"missing {BIG}; run fixtures/gen/generate.py --id gen-xlsx-cells-1m"
    return nitro_xml.open_path(str(BIG))


def test_sheets_and_read_range_values():
    doc = nitro_xml.open_path(str(SAMPLE))
    assert doc.sheets() == ["Sheet1"]
    assert doc.read_range("Sheet1", "A1:E4") == [
        ["row-0", 2, 3, 4, 5],
        ["row-1", 4, 6, 8, 10],
        ["row-2", 6, 9, 12, 15],
        ["row-3", 8, 12, 16, 20],
    ]
    assert doc.read_range(0, "B2") == [[4]]
    # Cells outside the used range are None; the result keeps the requested shape.
    assert doc.read_range("Sheet1", "Z100:AA101") == [[None, None], [None, None]]


def test_open_bytes_matches_open_path():
    by_path = nitro_xml.open_path(str(SAMPLE))
    by_bytes = nitro_xml.open_bytes(SAMPLE.read_bytes(), "sample.xlsx")
    assert by_bytes.read_range(0, "A1:E10") == by_path.read_range(0, "A1:E10")
    assert by_bytes.sheets() == by_path.sheets()


def test_path_open_keeps_editing_api():
    doc = nitro_xml.open_path(str(SAMPLE))
    assert doc.cell_text(0, "A1") == "row-0"
    again = nitro_xml.open_bytes(doc.save(), "sample.xlsx")
    assert again.read_range(0, "A1:B1") == [["row-0", 2]]


def test_iter_rows_matches_read_range():
    doc = nitro_xml.open_path(str(SAMPLE))
    rows = list(doc.iter_rows("Sheet1"))
    assert len(rows) == 50
    assert [r[:5] for r in rows[:4]] == doc.read_range(0, "A1:E4")
    assert rows == doc.read_range(0, f"A1:T{len(rows)}")


def test_iter_rows_yields_first_row_before_sheet_is_parsed():
    doc = _big()
    it = doc.iter_rows("Sheet1")
    first = next(it)
    assert isinstance(first[0], str) and first[0] != ""
    parsed = doc.debug_rows_parsed("Sheet1")
    assert 0 < parsed < BIG_ROWS // 4, f"{parsed} of {BIG_ROWS} rows parsed before first row"
    # Draining the iterator walks the whole sheet.
    count = 1 + sum(1 for _ in it)
    assert count == BIG_ROWS
    assert doc.debug_rows_parsed("Sheet1") == BIG_ROWS


def test_to_csv(tmp_path):
    doc = _big()
    out = tmp_path / "out.csv"
    doc.to_csv("Sheet1", str(out))
    with out.open(newline="", encoding="utf-8") as f:
        rows = list(csv.reader(f))
    assert len(rows) == BIG_ROWS
    expected = doc.read_range("Sheet1", "A1:T3")
    assert [r[0] for r in rows[:3]] == [r[0] for r in expected]
    assert rows[1][1] == str(expected[1][1])


def test_errors_carry_nitro_error_code(tmp_path):
    doc = nitro_xml.open_path(str(SAMPLE))
    with pytest.raises(nitro_xml.NitroError) as e:
        doc.read_range("Nope", "A1")
    assert e.value.code == "sheet_not_found"
    with pytest.raises(nitro_xml.NitroError) as e:
        doc.read_range("Sheet1", "not a range")
    assert e.value.code == "bad_range"
    with pytest.raises(nitro_xml.NitroError) as e:
        doc.read_range(5, "A1")
    assert e.value.code == "sheet_not_found"

    bad = tmp_path / "bad.xlsx"
    bad.write_bytes(b"this is not a zip file at all" * 10)
    with pytest.raises(nitro_xml.NitroError) as e:
        nitro_xml.open_path(str(bad))
    assert e.value.code == "zip_eocd_missing"
    with pytest.raises(nitro_xml.NitroError) as e:
        nitro_xml.open_path(str(tmp_path / "missing.xlsx"))
    assert e.value.code == "io_error"
    with pytest.raises(nitro_xml.NitroError) as e:
        nitro_xml.open_bytes(b"x", "data.txt")
    assert e.value.code == "unsupported_format"


def test_data_api_rejects_non_xlsx():
    doc = nitro_xml.open_path(str(ROOT / "fixtures" / "generated" / "docx" / "pages_10.docx"))
    with pytest.raises(nitro_xml.NitroError) as e:
        doc.sheets()
    assert e.value.code == "unsupported_format"
