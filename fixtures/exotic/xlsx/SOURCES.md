<!-- SPDX-License-Identifier: MIT -->
# Exotic xlsx: sources

Real files in formats other than the Transitional OOXML that Excel writes by default (#882). They are read by Rust tests directly and are **not** in `fixtures/manifest.json`: the parity corpus takes every S/M row of the manifest, and the upstream TS oracle cannot read these formats, so the gate would compare an error with a render.

| File | Bytes | SHA-256 | Licence | Source | Authoring app | What it covers |
|------|------:|---------|---------|--------|---------------|----------------|
| `poi-SampleSS.strict.xlsx` | 10006 | `cbfff2096b33055de1686ae99ff649f78f3cc97d7271c242840be6b40837f6e6` | Apache-2.0 ([evidence](https://github.com/apache/poi/blob/b36e5ca5a48c0da083183ebb931dfce62879a7c6/legal/LICENSE)) | [Apache POI](https://github.com/apache/poi/blob/b36e5ca5a48c0da083183ebb931dfce62879a7c6/test-data/spreadsheet/SampleSS.strict.xlsx) | Microsoft Excel 15.0300 | ISO/IEC 29500 Strict: purl.oclc.org namespaces and relationship types, DrawingML percentages written as `"75%"` |
| `poi-SampleSS.xlsx` | 9112 | `44f1b6ef310c370d4902ee3452e6174da25a67bdb09f47850d51b3287cb3db71` | Apache-2.0 ([evidence](https://github.com/apache/poi/blob/b36e5ca5a48c0da083183ebb931dfce62879a7c6/legal/LICENSE)) | [Apache POI](https://github.com/apache/poi/blob/b36e5ca5a48c0da083183ebb931dfce62879a7c6/test-data/spreadsheet/SampleSS.xlsx) | Microsoft Excel 12.0000 | The same workbook as Transitional: the Strict file must read exactly like it |
| `poi-SimpleStrict.xlsx` | 9225 | `dd6d2142e4c440c5cfaa241aa48883bfc0a76742b4531102dd41aea2f7a4d2ad` | Apache-2.0 ([evidence](https://github.com/apache/poi/blob/b36e5ca5a48c0da083183ebb931dfce62879a7c6/legal/LICENSE)) | [Apache POI](https://github.com/apache/poi/blob/b36e5ca5a48c0da083183ebb931dfce62879a7c6/test-data/spreadsheet/SimpleStrict.xlsx) | Microsoft Excel 15.0300 | Strict, two sheets with shared strings and numbers |
