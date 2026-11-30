# SPDX-License-Identifier: MIT
"""Issue #542 corpus, derived from the project's MIT demo samples."""
from pathlib import Path
import zipfile, re
ROOT = Path(__file__).resolve().parents[3]
OUT = Path(__file__).parent
for fmt, sample, part in [('xlsx', 'sample.xlsx', 'xl/worksheets/sheet1.xml'), ('pptx', 'deck.pptx', 'ppt/slides/slide1.xml')]:
    with zipfile.ZipFile(ROOT / 'demo/samples' / sample) as source, zipfile.ZipFile(OUT / ('replace.' + fmt), 'w', zipfile.ZIP_DEFLATED) as target:
        for name in source.namelist():
            data = source.read(name)
            if name == part:
                xml = data.decode()
                if fmt == 'xlsx':
                    rows = '<row r="1"><c r="A1" t="inlineStr"><is><t>İ foo foo food FOO</t></is></c><c r="B1" t="str"><f>"foo"</f><v>foo</v></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>foo</t></is></c></row>'
                    xml = re.sub(r'<sheetData>.*?</sheetData>', '<sheetData>' + rows + '</sheetData>', xml)
                else:
                    xml = re.sub(r'<a:r>.*?</a:r>', '<a:r><a:rPr b="1"/><a:t>fo</a:t></a:r><a:r><a:rPr i="1"/><a:t>o foo food FOO</a:t></a:r>', xml, count=1)
                data = xml.encode()
            info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            target.writestr(info, data)
