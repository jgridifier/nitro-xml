# SPDX-License-Identifier: MIT
"""#223: tools/render/nitro_render.py writes real PNG/PDF for all three formats. Failures exit 1."""
import re
import struct
import sys
sys.dont_write_bytecode = True
import tempfile
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[3] / 'tools' / 'render'))
from nitro_render import ROOT, parse_range, render

SAMPLES = ROOT / 'demo' / 'samples'
PNG_MAGIC = b'\x89PNG\r\n\x1a\n'

def png_size(path):
    data = path.read_bytes()
    assert data[:8] == PNG_MAGIC, f'{path.name} is not a PNG'
    return struct.unpack('>II', data[16:24])

def png_distinct_bytes(path):
    # A blank render compresses to a few hundred bytes; real content does not.
    return path.stat().st_size

def pdf_pages(path):
    data = path.read_bytes()
    assert data[:5] == b'%PDF-', f'{path.name} is not a PDF'
    return len(re.findall(rb'/Type\s*/Page\b(?!s)', data))

def main():
    # Catches: an agent-facing renderer that silently emits blank or wrong-size images.
    assert parse_range('2-3,5', 5) == [1, 2, 4]
    for bad in ('0', '3-2', '9', 'x'):
        try: parse_range(bad, 5)
        except ValueError: pass
        else: raise AssertionError(f'range {bad!r} was accepted')
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        files = render(SAMPLES / 'deck.pptx', out, ('png', 'pdf'), '2-3')
        assert sorted(f.name for f in files) == ['deck-slide-002.pdf', 'deck-slide-002.png', 'deck-slide-003.pdf', 'deck-slide-003.png'], files
        assert png_size(out / 'deck-slide-002.png') == (1280, 720)
        assert png_distinct_bytes(out / 'deck-slide-002.png') > 5000
        assert pdf_pages(out / 'deck-slide-002.pdf') == 1
        files = render(SAMPLES / 'sample.xlsx', out, ('png', 'pdf'))
        assert png_size(out / 'sample-sheet-001.png') == (1280, 800)
        assert png_distinct_bytes(out / 'sample-sheet-001.png') > 20000
        assert pdf_pages(out / 'sample-sheet-001.pdf') == 1
        files = render(SAMPLES / 'paged.docx', out, ('png', 'pdf'))
        assert png_size(out / 'paged-page-001.png')[0] in (794, 816)
        assert pdf_pages(out / 'paged.pdf') == len([f for f in files if f.suffix == '.png'])
        try: render(SAMPLES / 'deck.pptx', out, ('png',), '99')
        except ValueError: pass
        else: raise AssertionError('out-of-range slide was accepted')
    print('PASS headless render: pptx range, xlsx sheet, docx pages, PNG+PDF, bad range rejected', flush=True)
    return 0

if __name__ == '__main__': sys.exit(main())
