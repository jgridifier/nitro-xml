# SPDX-License-Identifier: MIT
from typing import Any, Dict, Iterator, List, Literal, Optional, Tuple, Union

CellValue = Union[None, bool, int, float, str]
Sheet = Union[str, int]

class NitroError(ValueError):
    """Failure carrying a stable machine-readable ``code`` (same tags as the JS ``NitroError``),
    e.g. ``invalid_archive``, ``unsupported_format``, ``sheet_not_found``, ``bad_range``,
    ``io_error``, ``open_failed``."""

    code: str

class RowIter(Iterator[List[CellValue]]):
    def __iter__(self) -> "RowIter": ...
    def __next__(self) -> List[CellValue]: ...

class Document:
    @property
    def format(self) -> Literal["xlsx", "docx", "pptx"]: ...
    def cell_text(self, sheet_index: int, address: str) -> str: ...
    def text(self) -> str: ...
    def sheets(self) -> List[str]: ...
    def read_range(self, sheet: Sheet, range: str) -> List[List[CellValue]]: ...
    def iter_rows(self, sheet: Sheet) -> RowIter: ...
    def to_csv(self, sheet: Sheet, path: str) -> None: ...
    def debug_rows_parsed(self, sheet: Sheet) -> int: ...
    def save(self) -> bytes: ...

def open_bytes(data: bytes, name: str) -> Document: ...
def open_path(path: str) -> Document: ...

def merge_xlsx(
    base: bytes,
    mine: bytes,
    theirs: bytes,
    prefer: Literal["theirs", "mine"] = "theirs",
) -> Tuple[bytes, Dict[str, Any]]:
    """Three-way merge of two edited copies of one workbook: ``theirs`` with this side's changes
    applied, plus a report of conflicts and changes it could not carry over."""
    ...

def merge_docx(
    base: bytes,
    mine: bytes,
    theirs: bytes,
    prefer: Literal["theirs", "mine"] = "theirs",
) -> Tuple[bytes, Dict[str, Any]]:
    """Three-way merge of two edited copies of one Word document, matched by paragraph id:
    ``theirs`` with this side's changes applied, plus a report of conflicts and changes it
    could not carry over."""
    ...

def merge_pptx(
    base: bytes,
    mine: bytes,
    theirs: bytes,
    prefer: Literal["theirs", "mine"] = "theirs",
) -> Tuple[bytes, Dict[str, Any]]:
    """Three-way merge of two edited copies of one PowerPoint deck, matched by slide id and shape
    id: ``theirs`` with this side's changes applied, plus a report of conflicts and changes it
    could not carry over."""
    ...
