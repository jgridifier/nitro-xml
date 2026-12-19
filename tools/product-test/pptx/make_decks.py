# SPDX-License-Identifier: MIT
"""Build the product-test decks: the kind of files a deck builder really works on.

    python3 tools/product-test/pptx/make_decks.py [out_dir]

Writes (default out_dir fixtures/product-test/pptx):
  pitch_deck.pptx        16:9 fundraising pitch, 14 slides: bullets, pictures, TAM/SAM/SOM circles,
                         pricing table, traction line chart, 2x2 competition matrix with groups,
                         chevron process, team photos, financials chart + table, doughnut, links,
                         sections, speaker notes, slide numbers and footers.
  analytics_review.pptx  4:3 quarterly business review, 22 slides: KPI tiles, stacked/clustered/
                         bar/line/area/pie/scatter/bubble charts, small multiples, 15x8 number
                         tables, heatmap picture, footnotes, two-content and comparison layouts.
  large_analytics.pptx   the analytics slides repeated to 300 slides, for open/save speed.

Deterministic: same input, same bytes (fixed seeds, fixed core properties).
"""
import copy
import datetime
import io
import os
import random
import sys

from lxml import etree
from PIL import Image, ImageDraw
from pptx import Presentation
from pptx.chart.data import BubbleChartData, CategoryChartData, XyChartData
from pptx.dml.color import RGBColor
from pptx.enum.chart import XL_CHART_TYPE, XL_LEGEND_POSITION
from pptx.enum.shapes import MSO_CONNECTOR, MSO_SHAPE
from pptx.enum.text import MSO_ANCHOR, PP_ALIGN
from pptx.oxml.ns import qn
from pptx.util import Emu, Inches, Pt

NAVY = RGBColor(0x1F, 0x2A, 0x44)
TEAL = RGBColor(0x00, 0x8C, 0x8C)
CORAL = RGBColor(0xE8, 0x6A, 0x50)
GREY = RGBColor(0x6B, 0x72, 0x80)
GREEN = RGBColor(0x2E, 0x9E, 0x5B)
RED = RGBColor(0xC6, 0x3D, 0x3D)
WHITE = RGBColor(0xFF, 0xFF, 0xFF)

# Default template layouts (python-pptx default.pptx)
L_TITLE, L_CONTENT, L_SECTION, L_TWO, L_COMPARE, L_TITLE_ONLY, L_BLANK, L_CAPTION, L_PIC = range(9)


def png(w, h, painter, seed=0):
    img = Image.new("RGB", (w, h), (245, 247, 250))
    painter(ImageDraw.Draw(img), w, h, random.Random(seed))
    buf = io.BytesIO()
    img.save(buf, "PNG", optimize=True)
    buf.seek(0)
    return buf


def paint_screenshot(d, w, h, r):
    d.rectangle([0, 0, w, 40], fill=(31, 42, 68))
    d.rectangle([0, 40, 180, h], fill=(230, 233, 240))
    for i in range(6):
        d.rectangle([20, 70 + i * 40, 160, 90 + i * 40], fill=(200, 205, 215))
    for i in range(4):
        x0 = 210 + i * 150
        d.rectangle([x0, 70, x0 + 130, 150], fill=(255, 255, 255), outline=(210, 214, 222))
        d.rectangle([x0 + 10, 120, x0 + 10 + r.randint(30, 110), 135], fill=(0, 140, 140))
    pts = [(210 + i * 40, 380 - int(120 * (i / 14) + r.randint(-20, 20))) for i in range(15)]
    d.line(pts, fill=(232, 106, 80), width=4)


def paint_face(d, w, h, r):
    bg = tuple(r.randint(150, 220) for _ in range(3))
    d.rectangle([0, 0, w, h], fill=bg)
    d.ellipse([w * 0.3, h * 0.18, w * 0.7, h * 0.58], fill=(236, 200, 170))
    d.ellipse([w * 0.12, h * 0.6, w * 0.88, h * 1.3], fill=tuple(r.randint(40, 120) for _ in range(3)))


def paint_heatmap(d, w, h, r):
    rows, cols = 12, 18
    cw, ch = w / cols, h / rows
    for y in range(rows):
        for x in range(cols):
            v = (x / cols + y / rows) / 2 + r.uniform(-0.2, 0.2)
            v = max(0, min(1, v))
            d.rectangle([x * cw, y * ch, (x + 1) * cw - 1, (y + 1) * ch - 1],
                        fill=(int(255 * v), int(80 + 100 * (1 - v)), int(200 * (1 - v))))


def notes(slide, text):
    slide.notes_slide.notes_text_frame.text = text


def bullets(tf, items):
    """items: list of (level, text)."""
    tf.clear()
    first = True
    for level, text in items:
        p = tf.paragraphs[0] if first else tf.add_paragraph()
        first = False
        p.text = text
        p.level = level


def box(slide, x, y, w, h, text, size=14, bold=False, color=None, fill=None, shape=MSO_SHAPE.RECTANGLE,
        align=PP_ALIGN.LEFT, font_color=None, name=None):
    sp = slide.shapes.add_shape(shape, x, y, w, h) if fill is not None or shape != MSO_SHAPE.RECTANGLE \
        else slide.shapes.add_textbox(x, y, w, h)
    if name:
        sp.name = name
    if fill is not None:
        sp.fill.solid()
        sp.fill.fore_color.rgb = fill
        sp.line.fill.background()
    tf = sp.text_frame
    tf.word_wrap = True
    tf.text = text
    for p in tf.paragraphs:
        p.alignment = align
        for run in p.runs:
            run.font.size = Pt(size)
            run.font.bold = bold
            if font_color is not None or color is not None:
                run.font.color.rgb = font_color or color
    return sp


def table(slide, x, y, w, h, rows, header_fill=NAVY, font=11, number_cols=()):
    nr, nc = len(rows), len(rows[0])
    gf = slide.shapes.add_table(nr, nc, x, y, w, h)
    t = gf.table
    for r, row in enumerate(rows):
        for c, val in enumerate(row):
            cell = t.cell(r, c)
            cell.text = str(val)
            para = cell.text_frame.paragraphs[0]
            if c in number_cols and r > 0:
                para.alignment = PP_ALIGN.RIGHT
            for run in para.runs:
                run.font.size = Pt(font)
                run.font.bold = r == 0
                if r == 0:
                    run.font.color.rgb = WHITE
            if r == 0:
                cell.fill.solid()
                cell.fill.fore_color.rgb = header_fill
            cell.vertical_anchor = MSO_ANCHOR.MIDDLE
    return gf


def chart(slide, kind, x, y, w, h, cats, series, legend=True, title=None, labels=False, number_format=None):
    cd = CategoryChartData()
    cd.categories = cats
    for name, vals in series:
        cd.add_series(name, vals, number_format)
    gf = slide.shapes.add_chart(kind, x, y, w, h, cd)
    ch = gf.chart
    ch.has_legend = legend
    if legend:
        ch.legend.position = XL_LEGEND_POSITION.BOTTOM
        ch.legend.include_in_layout = False
    if title:
        ch.has_title = True
        ch.chart_title.text_frame.text = title
    if labels:
        plot = ch.plots[0]
        plot.has_data_labels = True
        if number_format:
            plot.data_labels.number_format = number_format
            plot.data_labels.number_format_is_linked = False
    return gf


def footer(slide, prs, text):
    """Footer text and a slide number, as PowerPoint's Header & Footer writes them: placeholders that point
    at the layout's footer and slide-number placeholders."""
    layout = slide.slide_layout
    spTree = slide.shapes._spTree
    for ph in layout.placeholders:
        t = ph.placeholder_format.type
        if t is None:
            continue
        tname = str(t)
        if "FOOTER" in tname or "SLIDE_NUMBER" in tname:
            el = copy.deepcopy(ph._element)
            # fresh id
            ids = [int(x) for x in spTree.xpath(".//p:cNvPr/@id")]
            el.find(".//" + qn("p:cNvPr")).set("id", str(max(ids + [1]) + 1))
            txBody = el.find(qn("p:txBody"))
            if txBody is not None:
                for p in txBody.findall(qn("a:p")):
                    txBody.remove(p)
                p = etree.SubElement(txBody, qn("a:p"))
                if "FOOTER" in tname:
                    r = etree.SubElement(p, qn("a:r"))
                    etree.SubElement(r, qn("a:rPr"), lang="en-US")
                    etree.SubElement(r, qn("a:t")).text = text
                else:
                    f = etree.SubElement(p, qn("a:fld"), id="{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}", type="slidenum")
                    etree.SubElement(f, qn("a:rPr"), lang="en-US")
                    etree.SubElement(f, qn("a:t")).text = "‹#›"
            spPr = el.find(qn("p:spPr"))
            if spPr is not None:
                for child in list(spPr):
                    spPr.remove(child)
            spTree.append(el)


def sections(prs, groups):
    """groups: list of (name, [slide indexes]). Writes p14:sectionLst like PowerPoint does."""
    P14 = "http://schemas.microsoft.com/office/powerpoint/2010/main"
    pres = prs.part._element
    ids = [s.get("id") for s in pres.find(qn("p:sldIdLst"))]
    ext_lst = pres.find(qn("p:extLst"))
    if ext_lst is None:
        ext_lst = etree.SubElement(pres, qn("p:extLst"))
    ext = etree.SubElement(ext_lst, qn("p:ext"), uri="{521415D9-36F7-43E2-AB2F-B90AF26B5E84}")
    lst = etree.SubElement(ext, "{%s}sectionLst" % P14, nsmap={"p14": P14})
    for n, (name, idx) in enumerate(groups):
        sec = etree.SubElement(lst, "{%s}section" % P14, name=name,
                               id="{%08X-1111-2222-3333-%012X}" % (n + 1, n + 1))
        sl = etree.SubElement(sec, "{%s}sldIdLst" % P14)
        for i in idx:
            etree.SubElement(sl, "{%s}sldId" % P14, id=ids[i])


def fixed_props(prs, title):
    cp = prs.core_properties
    cp.title = title
    cp.author = "Nitro XML product test"
    cp.last_modified_by = "Nitro XML product test"
    when = datetime.datetime(2026, 12, 19, 12, 0, 0)
    cp.created = when
    cp.modified = when
    cp.revision = 1


# ---------------------------------------------------------------------------------------------- pitch deck


def pitch_deck():
    prs = Presentation()
    prs.slide_width, prs.slide_height = Inches(13.333), Inches(7.5)
    W, H = prs.slide_width, prs.slide_height
    L = prs.slide_layouts
    foot = "Lumen Analytics · Confidential · Seed round 2027"

    s = prs.slides.add_slide(L[L_TITLE])
    s.shapes.title.text = "Lumen Analytics"
    s.placeholders[1].text = "Forecasting for every finance team, in minutes not months"
    notes(s, "Open with the story: our CFO friend spent six weeks on a forecast that was wrong in two.")

    s = prs.slides.add_slide(L[L_CONTENT])
    s.shapes.title.text = "The problem"
    bullets(s.placeholders[1].text_frame, [
        (0, "Finance teams forecast in spreadsheets stitched across 12+ systems"),
        (1, "Median close-to-forecast cycle: 23 business days"),
        (1, "71% of FP&A leads say their forecast is stale before it ships"),
        (0, "Existing tools need a data team to set up"),
        (1, "Six-figure implementations, 9-month rollouts"),
        (0, "Mid-market companies are left behind"),
    ])
    footer(s, prs, foot)
    notes(s, "Numbers from our 2026 survey of 410 FP&A leads. Pause on the 71%.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Our solution"
    s.shapes.add_picture(png(800, 450, paint_screenshot, 1), Inches(0.6), Inches(1.6), Inches(7.6))
    tb = box(s, Inches(8.6), Inches(1.7), Inches(4.2), Inches(4.5), "", size=16)
    bullets(tb.text_frame, [(0, "Connects to the ERP in one click"), (0, "Driver-based models built for you"),
                            (0, "Scenario planning in the browser"), (0, "Board-ready decks, automatically")])
    for p in tb.text_frame.paragraphs:
        for r in p.runs:
            r.font.size = Pt(18)
    footer(s, prs, foot)
    notes(s, "Demo video link is in the appendix if the room wants to see it live.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Market size"
    cx, cy = Inches(4.2), Inches(4.4)
    for r_in, label, value, fill in [(2.6, "TAM", "$48B", RGBColor(0xD6, 0xEA, 0xEA)),
                                     (1.8, "SAM", "$12B", RGBColor(0x7F, 0xC4, 0xC4)),
                                     (1.0, "SOM", "$1.1B", TEAL)]:
        sp = s.shapes.add_shape(MSO_SHAPE.OVAL, cx - Inches(r_in), cy - Inches(r_in) + Inches(2.6 - r_in),
                                Inches(2 * r_in), Inches(2 * r_in))
        sp.name = label
        sp.fill.solid()
        sp.fill.fore_color.rgb = fill
        sp.line.fill.background()
        sp.text_frame.text = f"{label}\n{value}"
        sp.text_frame.vertical_anchor = MSO_ANCHOR.TOP
    box(s, Inches(8.2), Inches(2.0), Inches(4.6), Inches(3.5),
        "TAM: all companies with 50-5,000 employees worldwide\nSAM: North America + EU, cloud ERP\nSOM: 3% of SAM by 2030",
        size=16)
    footer(s, prs, foot)
    notes(s, "Bottom-up: 410k companies x $28k average contract value.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Business model"
    table(s, Inches(0.8), Inches(1.8), Inches(11.7), Inches(3.2), [
        ["Plan", "Price / month", "Users", "Models", "Support"],
        ["Starter", "$990", "5", "3", "Email"],
        ["Growth", "$2,900", "25", "Unlimited", "Chat + email"],
        ["Enterprise", "Custom", "Unlimited", "Unlimited", "Dedicated CSM"],
    ], header_fill=TEAL, font=16, number_cols=(1, 2))
    box(s, Inches(0.8), Inches(5.4), Inches(11.7), Inches(0.8),
        "Net revenue retention 134% · Gross margin 81% · Payback 11 months", size=18, bold=True, color=NAVY)
    footer(s, prs, foot)
    notes(s, "Most customers land on Growth and expand seats within two quarters.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Traction"
    months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
    mrr = [42, 51, 63, 70, 88, 104, 121, 139, 162, 188, 214, 251]
    chart(s, XL_CHART_TYPE.LINE_MARKERS, Inches(0.6), Inches(1.5), Inches(8.4), Inches(5.2), months,
          [("MRR ($k)", mrr)], legend=False, title="Monthly recurring revenue, 2026 ($k)")
    callout = box(s, Inches(9.4), Inches(2.0), Inches(3.4), Inches(1.6), "6x MRR in 12 months", size=24, bold=True,
                  fill=CORAL, shape=MSO_SHAPE.ROUNDED_RECTANGLE, font_color=WHITE, align=PP_ALIGN.CENTER)
    callout.text_frame.vertical_anchor = MSO_ANCHOR.MIDDLE
    box(s, Inches(9.4), Inches(4.0), Inches(3.4), Inches(2.0), "87 paying customers\n0 churned logos\n4 Fortune 1000 pilots", size=16)
    footer(s, prs, foot)
    notes(s, "December includes two annual prepayments; adjusted MRR is 238k.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Competition"
    ox, oy, size = Inches(3.2), Inches(1.6), Inches(5.4)
    s.shapes.add_connector(MSO_CONNECTOR.STRAIGHT, ox, oy + size // 2, ox + size, oy + size // 2)
    s.shapes.add_connector(MSO_CONNECTOR.STRAIGHT, ox + size // 2, oy, ox + size // 2, oy + size)
    box(s, ox + size + Inches(0.1), oy + size // 2 - Inches(0.25), Inches(1.6), Inches(0.5), "Fast setup", size=12, color=GREY)
    box(s, ox - Inches(1.7), oy + size // 2 - Inches(0.25), Inches(1.6), Inches(0.5), "Slow setup", size=12, color=GREY,
        align=PP_ALIGN.RIGHT)
    box(s, ox + size // 2 - Inches(1), oy - Inches(0.45), Inches(2), Inches(0.4), "Powerful", size=12, color=GREY,
        align=PP_ALIGN.CENTER)
    box(s, ox + size // 2 - Inches(1), oy + size, Inches(2), Inches(0.4), "Basic", size=12, color=GREY,
        align=PP_ALIGN.CENTER)
    comps = [("Lumen", 0.82, 0.18, TEAL), ("Anaplan", 0.2, 0.15, GREY), ("Adaptive", 0.3, 0.3, GREY),
             ("Excel", 0.8, 0.8, GREY), ("Pigment", 0.45, 0.25, GREY), ("Causal", 0.7, 0.6, GREY)]
    for name, fx, fy, fill in comps:
        dot = s.shapes.add_shape(MSO_SHAPE.OVAL, ox + int(size * fx) - Inches(0.15), oy + int(size * fy) - Inches(0.15),
                                 Inches(0.3), Inches(0.3))
        dot.fill.solid()
        dot.fill.fore_color.rgb = fill
        dot.line.fill.background()
        lbl = box(s, ox + int(size * fx) + Inches(0.2), oy + int(size * fy) - Inches(0.2), Inches(1.4), Inches(0.4), name,
                  size=13, bold=name == "Lumen")
        grp = s.shapes.add_group_shape([dot, lbl])
        grp.name = f"Competitor {name}"
    footer(s, prs, foot)
    notes(s, "Position against Excel first; incumbents second.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Go-to-market"
    steps = ["Free forecast audit", "2-week pilot", "Growth plan", "Expand seats"]
    for i, step in enumerate(steps):
        sp = s.shapes.add_shape(MSO_SHAPE.CHEVRON if i else MSO_SHAPE.PENTAGON, Inches(0.7 + i * 3.0), Inches(2.6),
                                Inches(3.1), Inches(1.4))
        sp.fill.solid()
        sp.fill.fore_color.rgb = [NAVY, TEAL, RGBColor(0x3C, 0xA6, 0xA6), CORAL][i]
        sp.line.fill.background()
        sp.text_frame.text = step
        for r in sp.text_frame.paragraphs[0].runs:
            r.font.size = Pt(18)
            r.font.color.rgb = WHITE
            r.font.bold = True
    box(s, Inches(0.7), Inches(4.6), Inches(11.9), Inches(1.6),
        "Pilot-to-paid conversion 64% · Sales cycle 38 days · CAC $14k", size=18, align=PP_ALIGN.CENTER)
    footer(s, prs, foot)
    notes(s, "Audits come from content marketing and our FP&A community (6,200 members).")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Team"
    people = [("Maya Chen", "CEO · ex-FP&A lead, Stripe"), ("Daniel Okafor", "CTO · ex-staff eng, Snowflake"),
              ("Priya Raman", "Head of Product · ex-Anaplan"), ("Luis Ortega", "Head of Sales · ex-Workday")]
    for i, (name, role) in enumerate(people):
        x = Inches(0.8 + i * 3.1)
        pic = s.shapes.add_picture(png(300, 360, paint_face, 10 + i), x, Inches(1.7), Inches(2.4))
        pic.name = f"Photo {name}"
        pic.crop_bottom = 0.08
        box(s, x, Inches(4.8), Inches(2.6), Inches(0.5), name, size=18, bold=True)
        box(s, x, Inches(5.3), Inches(2.6), Inches(0.9), role, size=13, color=GREY)
    footer(s, prs, foot)
    notes(s, "Maya and Daniel worked together for four years before Lumen.")

    s = prs.slides.add_slide(L[L_TWO])
    s.shapes.title.text = "Financials"
    years = ["2025", "2026", "2027E", "2028E", "2029E"]
    ph_l, ph_r = s.placeholders[1], s.placeholders[2]
    chart(s, XL_CHART_TYPE.COLUMN_CLUSTERED, ph_l.left, ph_l.top, ph_l.width, ph_l.height, years,
          [("Revenue ($M)", [0.4, 3.0, 9.5, 24.0, 52.0]), ("Burn ($M)", [1.1, 2.6, 6.0, 9.0, 4.0])],
          title="Revenue and burn", labels=True, number_format='0.0')
    table(s, ph_r.left, ph_r.top, ph_r.width, Inches(2.6), [
        ["$M", "2026", "2027E", "2028E"],
        ["Revenue", "3.0", "9.5", "24.0"],
        ["Gross margin", "81%", "82%", "84%"],
        ["Opex", "5.0", "13.4", "28.1"],
        ["EBITDA", "(2.6)", "(5.6)", "(7.9)"],
    ], font=13, number_cols=(1, 2, 3))
    for ph in (ph_l, ph_r):
        ph._element.getparent().remove(ph._element)
    footer(s, prs, foot)
    notes(s, "Break-even in Q3 2029 on the base case.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Use of funds"
    chart(s, XL_CHART_TYPE.DOUGHNUT, Inches(0.8), Inches(1.5), Inches(6.2), Inches(5.3),
          ["Engineering", "Go-to-market", "Data partnerships", "G&A"], [("Share", [0.45, 0.35, 0.12, 0.08])],
          labels=True, number_format='0%')
    box(s, Inches(7.6), Inches(2.2), Inches(5.0), Inches(3.5),
        "18 months of runway\nTeam from 22 to 55\nSOC 2 Type II and EU data residency", size=20)
    footer(s, prs, foot)
    notes(s, "Hiring plan in the data room.")

    s = prs.slides.add_slide(L[L_TITLE])
    s.shapes.title.text = "Raising $12M Series A"
    sub = s.placeholders[1]
    sub.text = "maya@lumen.example · lumen.example/deck"
    run = sub.text_frame.paragraphs[0].runs[0]
    run.hyperlink.address = "https://lumen.example/deck"
    notes(s, "Leave this up during Q&A.")

    s = prs.slides.add_slide(L[L_SECTION])
    s.shapes.title.text = "Appendix"
    s.placeholders[1].text = "Detail for diligence"

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Customer cohort detail"
    rows = [["Cohort", "Logos", "M1", "M3", "M6", "M9", "M12"]]
    rnd = random.Random(7)
    for q in ["Q1-25", "Q2-25", "Q3-25", "Q4-25", "Q1-26", "Q2-26", "Q3-26", "Q4-26", "Total"]:
        base = 100
        row = [q, str(rnd.randint(4, 18))]
        for _ in range(5):
            base += rnd.randint(0, 9)
            row.append(f"{base}%")
        rows.append(row)
    table(s, Inches(0.6), Inches(1.4), Inches(12.1), Inches(5.0), rows, font=12, number_cols=(1, 2, 3, 4, 5, 6))
    footer(s, prs, foot)
    notes(s, "Net revenue retention by quarterly cohort.")

    sections(prs, [("Story", [0, 1, 2, 3]), ("Business", [4, 5, 6, 7, 8]), ("Financials", [9, 10, 11]),
                   ("Appendix", [12, 13])])
    fixed_props(prs, "Lumen Analytics pitch")
    return prs


# ------------------------------------------------------------------------------------------ analytics deck


REGIONS = ["North America", "EMEA", "APAC", "LATAM"]
QUARTERS = ["Q4-25", "Q1-26", "Q2-26", "Q3-26"]


def analytics_slides(prs, rnd, rep=0):
    L = prs.slide_layouts
    W = prs.slide_width
    tag = f" ({rep + 1})" if rep else ""

    s = prs.slides.add_slide(L[L_TITLE])
    s.shapes.title.text = "Q3 2026 Business Review" + tag
    s.placeholders[1].text = "Revenue, retention and unit economics · prepared by Strategy & Analytics"
    notes(s, "Thirty minutes; keep questions to the end of each section.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Executive summary" + tag
    kpis = [("Revenue", "$184.2M", "+12.4% YoY", True), ("Gross margin", "63.1%", "+1.8 pts", True),
            ("Net retention", "118%", "-3 pts", False), ("Free cash flow", "$21.7M", "+$6.0M", True)]
    for i, (k, v, d, good) in enumerate(kpis):
        x = Inches(0.4 + i * 2.35)
        tile = s.shapes.add_shape(MSO_SHAPE.ROUNDED_RECTANGLE, x, Inches(1.6), Inches(2.15), Inches(1.9))
        tile.name = f"KPI {k}"
        tile.fill.solid()
        tile.fill.fore_color.rgb = RGBColor(0xF1, 0xF4, 0xF8)
        tile.line.color.rgb = RGBColor(0xD0, 0xD6, 0xE0)
        tf = tile.text_frame
        tf.text = k
        tf.paragraphs[0].runs[0].font.size = Pt(12)
        tf.paragraphs[0].runs[0].font.color.rgb = GREY
        p = tf.add_paragraph()
        p.text = v
        p.runs[0].font.size = Pt(26)
        p.runs[0].font.bold = True
        p.runs[0].font.color.rgb = NAVY
        p = tf.add_paragraph()
        p.text = ("▲ " if good else "▼ ") + d
        p.runs[0].font.size = Pt(12)
        p.runs[0].font.color.rgb = GREEN if good else RED
    tb = box(s, Inches(0.4), Inches(3.8), Inches(9.2), Inches(3.0), "", size=14)
    bullets(tb.text_frame, [(0, "Revenue beat plan by $4.1M on EMEA enterprise renewals"),
                            (0, "Retention softened in SMB after the April price change"),
                            (1, "Win-back offer launched Sept 1; early read in Q4"),
                            (0, "Opex 2.3% under budget; hiring paused in G&A")])
    notes(s, "Lead with the beat, be direct about SMB retention.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Revenue by region" + tag
    chart(s, XL_CHART_TYPE.COLUMN_STACKED, Inches(0.4), Inches(1.4), Inches(9.2), Inches(5.6), QUARTERS,
          [(r, [round(rnd.uniform(20, 70), 1) for _ in QUARTERS]) for r in REGIONS], title="Revenue ($M)",
          labels=True, number_format='0.0')
    notes(s, "APAC grew fastest from a small base.")

    s = prs.slides.add_slide(L[L_TWO])
    s.shapes.title.text = "Bookings vs plan" + tag
    l, r = s.placeholders[1], s.placeholders[2]
    chart(s, XL_CHART_TYPE.COLUMN_CLUSTERED, l.left, l.top, l.width, l.height, REGIONS,
          [("Plan", [52, 38, 18, 9]), ("Actual", [55.4, 41.2, 17.1, 8.3])], labels=True, number_format='0.0')
    bullets(r.text_frame, [(0, "North America +6.5% vs plan"), (0, "EMEA +8.4%: two large renewals pulled in"),
                           (0, "APAC -5.0%: Japan partner ramp slower"), (0, "LATAM -7.8%: FX headwind")])
    l._element.getparent().remove(l._element)
    notes(s, "FX at budget rates would put LATAM at -2%.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Trend: ARR and customers" + tag
    months = [f"{m}-26" for m in ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep"]]
    chart(s, XL_CHART_TYPE.LINE_MARKERS, Inches(0.4), Inches(1.4), Inches(4.5), Inches(5.0), months,
          [("ARR ($M)", [610, 622, 631, 645, 652, 668, 690, 701, 717])], legend=False, title="ARR ($M)")
    chart(s, XL_CHART_TYPE.AREA, Inches(5.1), Inches(1.4), Inches(4.5), Inches(5.0), months,
          [("Enterprise", [410, 412, 420, 425, 431, 440, 446, 452, 460]),
           ("SMB", [2900, 2950, 2960, 2890, 2810, 2790, 2770, 2800, 2840])], title="Customers")
    box(s, Inches(0.4), Inches(6.6), Inches(9.2), Inches(0.4), "Source: billing system, month-end snapshots. ARR excludes one-time services.",
        size=9, color=GREY)
    notes(s, "SMB dip is the April price change.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Revenue detail by product line" + tag
    rows = [["Product line", "Q4-25", "Q1-26", "Q2-26", "Q3-26", "QoQ", "YoY", "Mix"]]
    for i in range(14):
        vals = [rnd.uniform(3, 25) for _ in range(4)]
        rows.append([f"Product {chr(65 + i)}"] + [f"{v:,.1f}" for v in vals] +
                    [f"{(vals[3] / vals[2] - 1) * 100:+.1f}%", f"{rnd.uniform(-15, 30):+.1f}%", f"{rnd.uniform(1, 12):.1f}%"])
    rows.append(["Total", "171.0", "176.3", "180.9", "184.2", "+1.8%", "+12.4%", "100.0%"])
    table(s, Inches(0.3), Inches(1.3), Inches(9.4), Inches(5.6), rows, font=10, number_cols=range(1, 8))
    notes(s, "Product D and K are the two to watch.")

    s = prs.slides.add_slide(L[L_SECTION])
    s.shapes.title.text = "Customers and retention" + tag
    s.placeholders[1].text = "Section 2"

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Net retention by segment" + tag
    chart(s, XL_CHART_TYPE.BAR_CLUSTERED, Inches(0.4), Inches(1.4), Inches(9.2), Inches(5.4),
          ["Enterprise", "Mid-market", "SMB", "Self-serve"],
          [("Q2-26", [1.31, 1.18, 1.02, 0.94]), ("Q3-26", [1.33, 1.17, 0.96, 0.91])], labels=True, number_format='0%')
    notes(s, "Enterprise still expanding; SMB under 100% for the first time.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Churn drivers" + tag
    chart(s, XL_CHART_TYPE.PIE, Inches(0.4), Inches(1.4), Inches(5.0), Inches(5.0),
          ["Price", "Missing features", "Consolidation", "Went out of business", "Other"],
          [("Share", [0.38, 0.24, 0.17, 0.12, 0.09])], labels=True, number_format='0%')
    box(s, Inches(5.7), Inches(1.8), Inches(3.9), Inches(4.0),
        "Price-driven churn doubled after April.\n\nTop missing features: SSO for SMB, Xero connector, multi-currency.",
        size=14)
    notes(s, "Exit survey n=212.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Usage vs expansion" + tag
    xy = XyChartData()
    ser = xy.add_series("Accounts")
    for _ in range(40):
        u = rnd.uniform(0, 100)
        ser.add_data_point(round(u, 1), round(u * 0.3 + rnd.uniform(-8, 8), 1))
    gf = s.shapes.add_chart(XL_CHART_TYPE.XY_SCATTER, Inches(0.4), Inches(1.4), Inches(4.6), Inches(5.2), xy)
    gf.chart.has_legend = False
    bub = BubbleChartData()
    ser = bub.add_series("Segments")
    for x, y, z in [(20, 1.31, 460), (45, 1.17, 1200), (70, 0.96, 2840), (85, 0.91, 9100)]:
        ser.add_data_point(x, y, z)
    gf = s.shapes.add_chart(XL_CHART_TYPE.BUBBLE, Inches(5.1), Inches(1.4), Inches(4.5), Inches(5.2), bub)
    gf.chart.has_legend = False
    notes(s, "Correlation 0.71; the outliers are partner-managed accounts.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Small multiples: win rate by region" + tag
    for i, region in enumerate(REGIONS):
        x = Inches(0.4 + (i % 2) * 4.7)
        y = Inches(1.4 + (i // 2) * 2.8)
        chart(s, XL_CHART_TYPE.LINE, x, y, Inches(4.5), Inches(2.6), QUARTERS,
              [(region, [round(rnd.uniform(0.18, 0.34), 3) for _ in QUARTERS])], legend=False, title=region)
    notes(s, "Same axis scale on all four would be better; flagged for next quarter.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Product usage heatmap" + tag
    s.shapes.add_picture(png(900, 600, paint_heatmap, 3 + rep), Inches(0.6), Inches(1.4), Inches(8.8))
    box(s, Inches(0.6), Inches(7.0), Inches(8.8), Inches(0.35), "Weekly active features by cohort; darker = more use.",
        size=9, color=GREY)
    notes(s, "Reports and scenarios drive retention; integrations lag.")

    s = prs.slides.add_slide(L[L_COMPARE])
    s.shapes.title.text = "Pricing test: old vs new" + tag
    phs = list(s.placeholders)
    if len(phs) >= 5:
        phs[1].text = "Old pricing (to March)"
        bullets(phs[2].text_frame, [(0, "Per-seat, $49"), (0, "Conversion 4.1%"), (0, "ARPA $610")])
        phs[3].text = "New pricing (from April)"
        bullets(phs[4].text_frame, [(0, "Platform fee + seats"), (0, "Conversion 3.2%"), (0, "ARPA $840")])
    notes(s, "Net: +11% new ARR per cohort despite lower conversion.")

    s = prs.slides.add_slide(L[L_SECTION])
    s.shapes.title.text = "Unit economics and outlook" + tag
    s.placeholders[1].text = "Section 3"

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Unit economics" + tag
    table(s, Inches(0.4), Inches(1.4), Inches(9.2), Inches(3.4), [
        ["Metric", "Enterprise", "Mid-market", "SMB", "Blended"],
        ["CAC ($k)", "92.0", "21.5", "3.1", "14.2"],
        ["ACV ($k)", "148.0", "31.0", "4.4", "22.6"],
        ["Gross margin", "71%", "66%", "58%", "63%"],
        ["Payback (months)", "10.5", "12.6", "12.1", "11.9"],
        ["LTV / CAC", "6.8", "4.1", "2.9", "4.4"],
    ], font=13, number_cols=(1, 2, 3, 4))
    chart(s, XL_CHART_TYPE.BAR_STACKED, Inches(0.4), Inches(5.0), Inches(9.2), Inches(2.1), ["Blended"],
          [("Payback", [11.9]), ("Profit", [24.1])], title="Months of customer life")
    notes(s, "LTV assumes 36-month life at current churn.")

    s = prs.slides.add_slide(L[L_TITLE_ONLY])
    s.shapes.title.text = "Forecast scenarios" + tag
    chart(s, XL_CHART_TYPE.LINE_MARKERS, Inches(0.4), Inches(1.4), Inches(9.2), Inches(4.4), ["Q4-26", "Q1-27", "Q2-27", "Q3-27"],
          [("Bear", [186, 188, 191, 195]), ("Base", [190, 196, 203, 211]), ("Bull", [193, 202, 214, 227])],
          title="Revenue ($M)")
    table(s, Inches(0.4), Inches(5.9), Inches(9.2), Inches(1.2), [
        ["Scenario", "FY27 revenue", "Assumption"],
        ["Base", "$810M", "SMB retention stabilises at 96%"],
    ], font=11, number_cols=(1,))
    notes(s, "Bull needs the Xero connector by Q1.")

    s = prs.slides.add_slide(L[L_CONTENT])
    s.shapes.title.text = "Decisions needed" + tag
    bullets(s.placeholders[1].text_frame, [(0, "Approve SMB win-back budget ($1.2M)"),
                                           (0, "Prioritise Xero connector over SSO for SMB"),
                                           (1, "Engineering estimate: 6 weeks"),
                                           (0, "Keep G&A hiring pause through Q4")])
    notes(s, "Ask for a decision on each before moving on.")

    s = prs.slides.add_slide(L[L_CAPTION])
    s.shapes.title.text = "Methodology" + tag
    phs = list(s.placeholders)
    phs[1].text = "Revenue is GAAP. ARR counts contracted recurring revenue at period end. Retention is dollar-based, trailing twelve months."
    phs[2].text = "Data: billing system, CRM and product analytics as of Oct 3, 2026. Figures unaudited."
    notes(s, "Footnotes for the appendix.")


def analytics_deck(repeat=1):
    prs = Presentation()  # 4:3 default template
    rnd = random.Random(42)
    for rep in range(repeat):
        analytics_slides(prs, rnd, rep)
    n = len(prs.slides)
    per = n // repeat
    if repeat == 1:
        sections(prs, [("Overview", list(range(0, 6))), ("Customers", list(range(6, 13))),
                       ("Outlook", list(range(13, n)))])
    else:
        sections(prs, [(f"Review {i + 1}", list(range(i * per, (i + 1) * per))) for i in range(repeat)])
    fixed_props(prs, "Q3 2026 Business Review")
    return prs


def fixed_zip(path):
    """Write every zip entry with a fixed timestamp, so the same input gives the same bytes."""
    import zipfile
    tmp = path + ".tmp"
    with zipfile.ZipFile(path) as zin, zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as zout:
        for item in zin.infolist():
            data = zin.read(item.filename)
            item.date_time = (2026, 12, 19, 12, 0, 0)
            zout.writestr(item, data)
    os.replace(tmp, path)


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
        os.path.dirname(__file__), "..", "..", "..", "fixtures", "product-test", "pptx")
    os.makedirs(out, exist_ok=True)
    pitch_deck().save(os.path.join(out, "pitch_deck.pptx"))
    analytics_deck(1).save(os.path.join(out, "analytics_review.pptx"))
    # 300 slides: 17 slides per review repeated.
    analytics_deck(18).save(os.path.join(out, "large_analytics.pptx"))
    for f in ("pitch_deck.pptx", "analytics_review.pptx", "large_analytics.pptx"):
        fixed_zip(os.path.join(out, f))
    for f in sorted(os.listdir(out)):
        if f.endswith(".pptx"):
            print(f, os.path.getsize(os.path.join(out, f)))


if __name__ == "__main__":
    main()
