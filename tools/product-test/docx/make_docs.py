# SPDX-License-Identifier: MIT
"""Build the product-test Word files: the kind of documents a lawyer or an analyst really edits.

    python3 tools/product-test/docx/make_docs.py [out_dir] [--large | --large-only]

Writes (default out_dir fixtures/product-test/docx):
  services_agreement.docx  master services agreement, 3 pages: Title, Heading 1/2 clauses, numbered and bulleted
                           lists, a defined-terms table, a fee schedule table, header, footer with a PAGE field,
                           a hyperlink, a comment from opposing counsel, a signature block table.
  board_memo.docx          two-page board memo: bold lead-ins, bullets, a KPI table, a chart picture, a footnote-like
                           endnote paragraph, Heading styles.
  large_agreement.docx     the agreement's clauses repeated to ~300 pages (200 rounds), for typing speed on a long file.

Deterministic: same input, same bytes (fixed seeds, fixed core properties).
"""
import copy
import datetime
import io
import os
import random
import sys

from docx import Document
from docx.enum.table import WD_TABLE_ALIGNMENT
from docx.enum.text import WD_ALIGN_PARAGRAPH
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Inches, Pt, RGBColor
from PIL import Image, ImageDraw

FIXED = datetime.datetime(2026, 12, 1, 9, 0, 0)

PARTY_A = "Northwind Analytics, Inc."
PARTY_B = "Contoso Capital LLC"

DEFINED = [
    ("Affiliate", "any entity that controls, is controlled by, or is under common control with a party."),
    ("Confidential Information", "all non-public information disclosed by a party, in any form, that is marked "
                                 "or would reasonably be understood to be confidential."),
    ("Deliverables", "the reports, models, code and other materials the Supplier provides under a Statement of Work."),
    ("Fees", "the amounts set out in Schedule A and each Statement of Work."),
    ("Services", "the professional and data services described in each Statement of Work."),
    ("Statement of Work", "a document signed by both parties that describes Services, Deliverables and Fees."),
]

CLAUSES = [
    ("Services", [
        "The Supplier will perform the Services described in each Statement of Work in a professional manner, "
        "consistent with generally accepted industry standards.",
        "The Customer may request changes to a Statement of Work in writing. The Supplier will respond within ten "
        "(10) business days with any effect on the Fees or the schedule.",
        "The Supplier may use subcontractors with the Customer's prior written consent, which will not be "
        "unreasonably withheld. The Supplier remains responsible for its subcontractors.",
    ]),
    ("Fees and Payment", [
        "The Customer will pay the Fees within thirty (30) days of the date of each undisputed invoice.",
        "Late payments bear interest at the lesser of one percent (1%) per month or the highest rate the law allows.",
        "All Fees are exclusive of taxes. The Customer will pay all sales, use and similar taxes, other than taxes "
        "on the Supplier's net income.",
    ]),
    ("Confidentiality", [
        "Each party will protect the other party's Confidential Information with at least the care it uses for its "
        "own, and never less than reasonable care.",
        "A party may disclose Confidential Information to its Affiliates, employees and advisers who need to know it "
        "and who are bound by duties of confidentiality no less protective than this Agreement.",
        "These obligations survive for five (5) years after this Agreement ends, and for trade secrets for as long "
        "as they remain trade secrets.",
    ]),
    ("Intellectual Property", [
        "On full payment, the Customer owns the Deliverables. The Supplier keeps its pre-existing materials and "
        "grants the Customer a perpetual licence to use them as part of the Deliverables.",
        "Neither party acquires any right in the other party's trademarks.",
    ]),
    ("Warranties", [
        "Each party warrants that it has the authority to enter into this Agreement.",
        "The Supplier warrants that the Services will conform to the Statement of Work for ninety (90) days after "
        "delivery. The Customer's sole remedy is re-performance or a refund of the Fees for the affected Services.",
    ]),
    ("Limitation of Liability", [
        "Except for breaches of Confidentiality and indemnity obligations, neither party is liable for indirect, "
        "incidental, special or consequential damages.",
        "Each party's total liability under this Agreement is capped at the Fees paid in the twelve (12) months "
        "before the claim.",
    ]),
    ("Term and Termination", [
        "This Agreement starts on the Effective Date and continues for three (3) years unless ended earlier.",
        "Either party may terminate for material breach that is not cured within thirty (30) days of written notice.",
        "On termination the Customer will pay for Services performed up to the termination date.",
    ]),
    ("General", [
        "This Agreement is governed by the laws of the State of New York.",
        "Notices must be in writing and sent to the addresses in the signature block.",
        "This Agreement is the entire agreement of the parties and supersedes all prior agreements on its subject.",
    ]),
]


def png(w, h, painter, seed=0):
    img = Image.new("RGB", (w, h), (255, 255, 255))
    painter(ImageDraw.Draw(img), w, h, random.Random(seed))
    buf = io.BytesIO()
    img.save(buf, "PNG", optimize=True)
    buf.seek(0)
    return buf


def paint_bars(d, w, h, r):
    vals = [r.uniform(20, 95) for _ in range(8)]
    bw = w // (len(vals) * 2)
    for i, v in enumerate(vals):
        x = bw // 2 + i * bw * 2
        y = h - 20 - int((h - 40) * v / 100)
        d.rectangle([x, y, x + bw, h - 20], fill=(0, 140, 140))
    d.line([0, h - 20, w, h - 20], fill=(80, 80, 80), width=2)


def fix_props(doc, title):
    cp = doc.core_properties
    cp.author = "Product Test"
    cp.last_modified_by = "Product Test"
    cp.created = FIXED
    cp.modified = FIXED
    cp.revision = 1
    cp.title = title


def add_field(paragraph, instr):
    """A simple field (PAGE, NUMPAGES) as Word writes it: begin, instruction, separate, result, end."""
    run = paragraph.add_run()
    for kind, text in (("begin", None), (None, instr), ("separate", None), (None, "1"), ("end", None)):
        if kind:
            fc = OxmlElement("w:fldChar")
            fc.set(qn("w:fldCharType"), kind)
            run._r.append(fc)
        elif text == "1":
            t = OxmlElement("w:t")
            t.text = "1"
            run._r.append(t)
        else:
            it = OxmlElement("w:instrText")
            it.set(qn("xml:space"), "preserve")
            it.text = f" {text} "
            run._r.append(it)


def add_hyperlink(paragraph, url, text):
    part = paragraph.part
    rid = part.relate_to(url, "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
                         is_external=True)
    h = OxmlElement("w:hyperlink")
    h.set(qn("r:id"), rid)
    r = OxmlElement("w:r")
    rpr = OxmlElement("w:rPr")
    style = OxmlElement("w:rStyle")
    style.set(qn("w:val"), "Hyperlink")
    rpr.append(style)
    color = OxmlElement("w:color")
    color.set(qn("w:val"), "0563C1")
    rpr.append(color)
    u = OxmlElement("w:u")
    u.set(qn("w:val"), "single")
    rpr.append(u)
    r.append(rpr)
    t = OxmlElement("w:t")
    t.text = text
    r.append(t)
    h.append(r)
    paragraph._p.append(h)


def shade(cell, fill):
    tcpr = cell._tc.get_or_add_tcPr()
    shd = OxmlElement("w:shd")
    shd.set(qn("w:val"), "clear")
    shd.set(qn("w:color"), "auto")
    shd.set(qn("w:fill"), fill)
    tcpr.append(shd)


def header_footer(doc, title):
    sec = doc.sections[0]
    sec.left_margin = sec.right_margin = Inches(1)
    hp = sec.header.paragraphs[0]
    hp.text = title + "  |  Confidential"
    hp.alignment = WD_ALIGN_PARAGRAPH.RIGHT
    fp = sec.footer.paragraphs[0]
    fp.alignment = WD_ALIGN_PARAGRAPH.CENTER
    fp.add_run("Page ")
    add_field(fp, "PAGE")
    fp.add_run(" of ")
    add_field(fp, "NUMPAGES")


def agreement_body(doc, rounds=1, comment=True):
    doc.add_paragraph("Master Services Agreement", style="Title")
    p = doc.add_paragraph()
    p.add_run("This Master Services Agreement (the ").italic = False
    p.add_run("\u201cAgreement\u201d").bold = True
    p.add_run(f") is entered into on December 1, 2026 (the \u201cEffective Date\u201d) between {PARTY_A} "
              f"(the \u201cSupplier\u201d) and {PARTY_B} (the \u201cCustomer\u201d).")
    doc.add_paragraph("Background", style="Heading 1")
    for t in ("The Supplier provides data engineering and quantitative analytics services.",
              "The Customer wishes to engage the Supplier on the terms of this Agreement."):
        doc.add_paragraph(t, style="List Bullet")
    doc.add_paragraph("Definitions", style="Heading 1")
    doc.add_paragraph("In this Agreement the following terms have these meanings:")
    t = doc.add_table(rows=1, cols=2)
    t.style = "Table Grid"
    t.alignment = WD_TABLE_ALIGNMENT.CENTER
    t.rows[0].cells[0].text = "Term"
    t.rows[0].cells[1].text = "Meaning"
    for c in t.rows[0].cells:
        c.paragraphs[0].runs[0].bold = True
        shade(c, "D9E2F3")
    for term, meaning in DEFINED:
        row = t.add_row().cells
        row[0].paragraphs[0].add_run(term).bold = True
        row[1].text = meaning
    n = 0
    target = None
    for r in range(rounds):
        for heading, items in CLAUSES:
            n += 1
            doc.add_paragraph(f"{n}. {heading}" if rounds == 1 else f"{n}. {heading} (Part {r + 1})",
                              style="Heading 1")
            for i, text in enumerate(items, 1):
                para = doc.add_paragraph(style="List Number" if i == 1 and heading == "General" else None)
                lead = para.add_run(f"{n}.{i}  ")
                lead.bold = True
                para.add_run(text)
                para.paragraph_format.space_after = Pt(6)
                if heading == "Limitation of Liability" and i == 2 and target is None:
                    target = para
    doc.add_paragraph("Schedule A: Fees", style="Heading 1")
    fees = doc.add_table(rows=1, cols=4)
    fees.style = "Table Grid"
    for c, h in zip(fees.rows[0].cells, ("Role", "Rate (USD/hour)", "Estimated hours", "Amount (USD)")):
        c.text = h
        c.paragraphs[0].runs[0].bold = True
        shade(c, "D9E2F3")
    rng = random.Random(7)
    total = 0
    for role in ("Engagement Partner", "Quant Lead", "Data Engineer", "Analyst", "Project Manager"):
        rate = rng.choice([180, 225, 275, 350, 450])
        hours = rng.randrange(40, 400, 10)
        total += rate * hours
        cells = fees.add_row().cells
        for c, v in zip(cells, (role, f"{rate:,}", f"{hours:,}", f"{rate * hours:,}")):
            c.text = v
        for c in cells[1:]:
            c.paragraphs[0].alignment = WD_ALIGN_PARAGRAPH.RIGHT
    cells = fees.add_row().cells
    cells[0].paragraphs[0].add_run("Total").bold = True
    cells[3].paragraphs[0].add_run(f"{total:,}").bold = True
    cells[3].paragraphs[0].alignment = WD_ALIGN_PARAGRAPH.RIGHT
    p = doc.add_paragraph("Rates are reviewed each year. The current rate card is at ")
    add_hyperlink(p, "https://example.com/rates", "the Supplier's rate card")
    p.add_run(".")
    doc.add_paragraph("Signatures", style="Heading 1")
    sig = doc.add_table(rows=4, cols=2)
    for c, v in zip(sig.rows[0].cells, (PARTY_A, PARTY_B)):
        c.paragraphs[0].add_run(v).bold = True
    for row, label in zip(sig.rows[1:], ("By: ____________________", "Name:", "Title:")):
        for c in row.cells:
            c.text = label
    if comment and target is not None:
        run = target.runs[1]
        doc.add_comment(run, text="We need a higher cap for data breaches. Can we discuss 2x Fees?",
                        author="Opposing Counsel", initials="OC")
    return doc


def services_agreement(path):
    doc = Document()
    fix_props(doc, "Master Services Agreement")
    header_footer(doc, "Master Services Agreement")
    agreement_body(doc)
    doc.save(path)


def large_agreement(path):
    doc = Document()
    fix_props(doc, "Master Services Agreement (long)")
    header_footer(doc, "Master Services Agreement")
    agreement_body(doc, rounds=200, comment=True)
    doc.save(path)


def board_memo(path):
    doc = Document()
    fix_props(doc, "Board memo")
    header_footer(doc, "Board memo")
    doc.add_paragraph("Memorandum", style="Title")
    for label, value in (("To", "Board of Directors"), ("From", "Chief Financial Officer"),
                         ("Date", "December 1, 2026"), ("Re", "Q4 results and FY27 plan")):
        p = doc.add_paragraph()
        p.add_run(f"{label}: ").bold = True
        p.add_run(value)
    doc.add_paragraph("Summary", style="Heading 1")
    p = doc.add_paragraph()
    p.add_run("Revenue grew 18% year on year to $42.6 million. ").bold = True
    p.add_run("Gross margin expanded 210 basis points on mix. Operating expenses came in 3% under plan, mainly "
              "from slower hiring in sales.")
    for t in ("Net revenue retention reached 118%, up from 111%.",
              "Cash at quarter end was $61.2 million with no debt.",
              "Two enterprise renewals slipped into January; both are signed."):
        doc.add_paragraph(t, style="List Bullet")
    doc.add_paragraph("Key metrics", style="Heading 1")
    kpi = doc.add_table(rows=1, cols=4)
    kpi.style = "Light Grid Accent 1"
    for c, h in zip(kpi.rows[0].cells, ("Metric", "Q4 FY26", "Q4 FY25", "Change")):
        c.text = h
    rows = [("Revenue ($m)", "42.6", "36.1", "+18%"), ("Gross margin", "74.2%", "72.1%", "+2.1 pts"),
            ("Operating margin", "11.4%", "6.9%", "+4.5 pts"), ("Customers", "1,284", "1,102", "+17%"),
            ("NRR", "118%", "111%", "+7 pts")]
    for r in rows:
        for c, v in zip(kpi.add_row().cells, r):
            c.text = v
    doc.add_paragraph("Revenue by quarter", style="Heading 2")
    doc.add_picture(png(800, 360, paint_bars, seed=3), width=Inches(5.5))
    doc.add_paragraph("FY27 plan", style="Heading 1")
    doc.add_paragraph("We plan revenue of $205 million (+21%) with operating margin of 14%. The plan funds 60 net new "
                      "hires, two thirds of them in engineering, and a second data centre region.")
    for t in ("Approve the FY27 operating plan.", "Approve the $15 million share repurchase authorisation.",
              "Note the audit committee's report."):
        doc.add_paragraph(t, style="List Number")
    doc.add_paragraph("Sources: management accounts, unaudited. Figures may not add due to rounding.",
                      style="Caption" if "Caption" in [s.name for s in doc.styles] else None)
    doc.save(path)


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    out = args[0] if args else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..",
                                            "fixtures", "product-test", "docx")
    os.makedirs(out, exist_ok=True)
    if "--large-only" not in sys.argv:
        services_agreement(os.path.join(out, "services_agreement.docx"))
        board_memo(os.path.join(out, "board_memo.docx"))
    if "--large" in sys.argv or "--large-only" in sys.argv:
        large_agreement(os.path.join(out, "large_agreement.docx"))


if __name__ == "__main__":
    main()
