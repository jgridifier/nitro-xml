# SPDX-License-Identifier: MIT
"""Build investment-banking style test models: the workbooks an analyst really edits.

    python3 tools/product-test/xlsx/make_models.py [out_dir]

Writes (default fixtures/product-test/xlsx):
  three_statement.xlsx  Assumptions / IS / BS / CF / Debt, 3 historical + 5 projected years, cross-sheet links,
                        named ranges, a circular interest calculation (iterative calc on), balance check.
  dcf.xlsx              Inputs / DCF / Sensitivity: WACC from CAPM, mid-year discounting, Gordon growth and exit
                        multiple terminal values, equity bridge, and a 2-variable Excel data table (TABLE()).
  lbo.xlsx              Sources & uses, three debt tranches with a cash sweep (MIN/MAX), scenario switch with
                        CHOOSE / INDEX, IRR, XIRR and MOIC.
  comps.xlsx            Trading comps as an Excel table with structured references, multiples, MEDIAN /
                        AVERAGE / QUARTILE / PERCENTILE, INDEX-MATCH, SUMPRODUCT, conditional formatting.
  large_model.xlsx      The 3-statement logic run monthly for 30 business units (about 60,000 formulas), for
                        open and recalc speed.

Formulas carry no cached values (as openpyxl writes them): every reader has to calculate. Deterministic.
"""
import os
import random
import re
import sys
import zipfile

from openpyxl import Workbook
from openpyxl.formatting.rule import CellIsRule, ColorScaleRule
from openpyxl.styles import Alignment, Border, Font, PatternFill, Side
from openpyxl.utils import get_column_letter as L
from openpyxl.workbook.defined_name import DefinedName
from openpyxl.worksheet.table import Table, TableStyleInfo

NUM = '#,##0.0_);(#,##0.0);"–"_)'
USD = '$#,##0.0_);($#,##0.0)'
PCT = '0.0%_);(0.0%)'
MULT = '0.0"x"'
BLUE = Font(color="0000FF")  # hard-coded input, banker convention
BOLD = Font(bold=True)
HDR_FILL = PatternFill("solid", fgColor="1F2A44")
HDR_FONT = Font(bold=True, color="FFFFFF")
TOP = Border(top=Side(style="thin"))
YEARS_H = [2023, 2024, 2025]
YEARS_P = [2026, 2027, 2028, 2029, 2030]
YEARS = YEARS_H + YEARS_P
C0 = 3  # first year column (C)


def col(i):
    """Column letter of year index i (0 = first historical year)."""
    return L(C0 + i)


def header(ws, title, row=1):
    ws.cell(row, 1, title).font = Font(bold=True, size=14)
    ws.cell(row + 1, 1, "($ in millions, fiscal year ending Dec-31)").font = Font(italic=True, color="6B7280")
    for i, y in enumerate(YEARS):
        c = ws.cell(row + 2, C0 + i, f"{y}{'A' if y in YEARS_H else 'E'}")
        c.font = HDR_FONT
        c.fill = HDR_FILL
        c.alignment = Alignment(horizontal="right")
    ws.cell(row + 2, 1).fill = HDR_FILL
    ws.cell(row + 2, 2).fill = HDR_FILL
    ws.column_dimensions["A"].width = 34
    ws.column_dimensions["B"].width = 4
    for i in range(len(YEARS)):
        ws.column_dimensions[col(i)].width = 11
    ws.freeze_panes = "C4"


def line(ws, r, label, formulas, fmt=NUM, bold=False, inputs=False, top=False):
    ws.cell(r, 1, label).font = BOLD if bold else Font()
    for i, f in enumerate(formulas):
        if f is None:
            continue
        c = ws.cell(r, C0 + i, f)
        c.number_format = fmt
        if inputs and not (isinstance(f, str) and f.startswith("=")):
            c.font = BLUE
        elif bold:
            c.font = BOLD
        if top:
            c.border = TOP


def name(wb, nm, ref):
    wb.defined_names[nm] = DefinedName(nm, attr_text=ref)


def iterate_on(path):
    """openpyxl has no API for calcPr: turn on iterative calculation (100 steps, 0.001) and full calc on load."""
    tmp = path + ".tmp"
    with zipfile.ZipFile(path) as zin, zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as zout:
        for item in zin.infolist():
            data = zin.read(item.filename)
            if item.filename == "xl/workbook.xml":
                s = data.decode()
                s = re.sub(r"<calcPr[^>]*/>", "", s)
                s = s.replace("</workbook>",
                              '<calcPr calcId="191029" iterate="1" iterateCount="100" iterateDelta="0.001" '
                              'fullCalcOnLoad="1"/></workbook>')
                # calcPr belongs after definedNames (schema order); openpyxl puts definedNames last.
                data = s.encode()
            item.date_time = (2026, 12, 19, 12, 0, 0)
            zout.writestr(item, data)
    os.replace(tmp, path)


def fix_order(path):
    """Write every zip entry with a fixed timestamp, so the same input gives the same bytes."""
    tmp = path + ".tmp"
    with zipfile.ZipFile(path) as zin, zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as zout:
        for item in zin.infolist():
            data = zin.read(item.filename)
            item.date_time = (2026, 12, 19, 12, 0, 0)
            zout.writestr(item, data)
    os.replace(tmp, path)


def props(wb, title):
    import datetime
    when = datetime.datetime(2026, 12, 19, 12, 0, 0)
    wb.properties.title = title
    wb.properties.creator = "Nitro XML product test"
    wb.properties.lastModifiedBy = "Nitro XML product test"
    wb.properties.created = when
    wb.properties.modified = when


# ---------------------------------------------------------------------------------------- three statement


def three_statement(wb=None, suffix="", units=1, rnd=None):
    rnd = rnd or random.Random(11)
    if wb is None:
        wb = Workbook()
        wb.remove(wb.active)
    A = wb.create_sheet("Assumptions" + suffix)
    IS = wb.create_sheet("IS" + suffix)
    BS = wb.create_sheet("BS" + suffix)
    CF = wb.create_sheet("CF" + suffix)
    D = wb.create_sheet("Debt" + suffix)
    q = lambda ws: f"'{ws.title}'" if " " in ws.title else ws.title  # noqa: E731
    a, i_, b, c, d = q(A), q(IS), q(BS), q(CF), q(D)
    P = range(len(YEARS_H), len(YEARS))  # projection indexes
    H = range(len(YEARS_H))

    header(A, "Operating assumptions")
    base = 1000.0 * (1 + rnd.random())
    line(A, 4, "Revenue growth", [None] * 3 + [0.12, 0.11, 0.10, 0.08, 0.07], PCT, inputs=True)
    line(A, 5, "Gross margin", [None] * 3 + [0.62, 0.625, 0.63, 0.63, 0.635], PCT, inputs=True)
    line(A, 6, "SG&A % revenue", [None] * 3 + [0.31, 0.30, 0.295, 0.29, 0.285], PCT, inputs=True)
    line(A, 7, "D&A % revenue", [None] * 3 + [0.04] * 5, PCT, inputs=True)
    line(A, 8, "Capex % revenue", [None] * 3 + [0.05, 0.05, 0.045, 0.045, 0.04], PCT, inputs=True)
    line(A, 9, "DSO (days)", [None] * 3 + [45] * 5, '0', inputs=True)
    line(A, 10, "DIO (days)", [None] * 3 + [60] * 5, '0', inputs=True)
    line(A, 11, "DPO (days)", [None] * 3 + [40] * 5, '0', inputs=True)
    A["A13"], A["C13"] = "Tax rate", 0.25
    A["A14"], A["C14"] = "Interest rate on debt", 0.065
    A["A15"], A["C15"] = "Interest rate on cash", 0.03
    A["A16"], A["C16"] = "Mandatory amortisation (% of opening)", 0.05
    A["A17"], A["C17"] = "Minimum cash", 50
    for r, f in ((13, PCT), (14, PCT), (15, PCT), (16, PCT), (17, NUM)):
        A.cell(r, 3).number_format = f
        A.cell(r, 3).font = BLUE
    name(wb, "TaxRate" + suffix, f"{a}!$C$13")
    name(wb, "DebtRate" + suffix, f"{a}!$C$14")
    name(wb, "CashRate" + suffix, f"{a}!$C$15")
    name(wb, "Amort" + suffix, f"{a}!$C$16")
    name(wb, "MinCash" + suffix, f"{a}!$C$17")

    header(IS, "Income statement")
    hist_rev = [round(base * (1.1 ** k), 1) for k in H]
    line(IS, 4, "Revenue", hist_rev + [f"={col(k - 1)}4*(1+{a}!{col(k)}4)" for k in P], NUM, bold=True, inputs=True)
    line(IS, 5, "Cost of goods sold", [round(-v * 0.39, 1) for v in hist_rev] +
         [f"=-{col(k)}4*(1-{a}!{col(k)}5)" for k in P], NUM, inputs=True)
    line(IS, 6, "Gross profit", [f"={col(k)}4+{col(k)}5" for k in range(len(YEARS))], NUM, bold=True, top=True)
    line(IS, 7, "SG&A", [round(-v * 0.32, 1) for v in hist_rev] +
         [f"=-{col(k)}4*{a}!{col(k)}6" for k in P], NUM, inputs=True)
    line(IS, 8, "EBITDA", [f"={col(k)}6+{col(k)}7" for k in range(len(YEARS))], NUM, bold=True, top=True)
    line(IS, 9, "D&A", [round(-v * 0.04, 1) for v in hist_rev] +
         [f"=-{col(k)}4*{a}!{col(k)}7" for k in P], NUM, inputs=True)
    line(IS, 10, "EBIT", [f"={col(k)}8+{col(k)}9" for k in range(len(YEARS))], NUM, bold=True, top=True)
    line(IS, 11, "Interest expense", [-30.0, -28.0, -26.0] + [f"=-{d}!{col(k)}12" for k in P], NUM, inputs=True)
    line(IS, 12, "Interest income", [1.0, 1.2, 1.5] + [f"={d}!{col(k)}20" for k in P], NUM, inputs=True)
    line(IS, 13, "Pre-tax income", [f"=SUM({col(k)}10:{col(k)}12)" for k in range(len(YEARS))], NUM, bold=True, top=True)
    line(IS, 14, "Taxes", [f"=-MAX(0,{col(k)}13)*TaxRate{suffix}" for k in range(len(YEARS))], NUM)
    line(IS, 15, "Net income", [f"={col(k)}13+{col(k)}14" for k in range(len(YEARS))], NUM, bold=True, top=True)
    line(IS, 17, "EBITDA margin", [f"=IFERROR({col(k)}8/{col(k)}4,0)" for k in range(len(YEARS))], PCT)
    line(IS, 18, "Revenue growth", [None] + [f"={col(k)}4/{col(k - 1)}4-1" for k in range(1, len(YEARS))], PCT)

    header(BS, "Balance sheet")
    line(BS, 4, "Cash", [120.0, 135.0, 150.0] + [f"={c}!{col(k)}21" for k in P], NUM, inputs=True)
    line(BS, 5, "Accounts receivable", [round(v * 45 / 365, 1) for v in hist_rev] +
         [f"={i_}!{col(k)}4*{a}!{col(k)}9/365" for k in P], NUM, inputs=True)
    line(BS, 6, "Inventory", [round(v * 0.39 * 60 / 365, 1) for v in hist_rev] +
         [f"=-{i_}!{col(k)}5*{a}!{col(k)}10/365" for k in P], NUM, inputs=True)
    line(BS, 7, "PP&E, net", [600.0, 620.0, 640.0] +
         [f"={col(k - 1)}7-{c}!{col(k)}12-{c}!{col(k)}5" for k in P], NUM, inputs=True)
    line(BS, 8, "Total assets", [f"=SUM({col(k)}4:{col(k)}7)" for k in range(len(YEARS))], NUM, bold=True, top=True)
    line(BS, 10, "Accounts payable", [round(v * 0.39 * 40 / 365, 1) for v in hist_rev] +
         [f"=-{i_}!{col(k)}5*{a}!{col(k)}11/365" for k in P], NUM, inputs=True)
    line(BS, 11, "Debt", [500.0, 470.0, 440.0] + [f"={d}!{col(k)}9" for k in P], NUM, inputs=True)
    line(BS, 12, "Total liabilities", [f"={col(k)}10+{col(k)}11" for k in range(len(YEARS))], NUM, bold=True, top=True)
    eq_h = []
    for k in H:
        eq_h.append(f"={col(k)}8-{col(k)}12")
    line(BS, 13, "Shareholders' equity", eq_h + [f"={col(k - 1)}13+{i_}!{col(k)}15" for k in P], NUM)
    line(BS, 14, "Total liabilities & equity", [f"={col(k)}12+{col(k)}13" for k in range(len(YEARS))], NUM, bold=True, top=True)
    line(BS, 16, "Balance check", [f"=ROUND({col(k)}8-{col(k)}14,3)" for k in range(len(YEARS))], NUM)
    BS.conditional_formatting.add(f"C16:{col(len(YEARS) - 1)}16",
                                  CellIsRule(operator="notEqual", formula=["0"], fill=PatternFill("solid", fgColor="FFC7CE")))
    line(BS, 17, "Net working capital", [f"={col(k)}5+{col(k)}6-{col(k)}10" for k in range(len(YEARS))], NUM)

    header(CF, "Cash flow statement")
    line(CF, 4, "Net income", [None] * 3 + [f"={i_}!{col(k)}15" for k in P], NUM)
    line(CF, 5, "D&A", [None] * 3 + [f"=-{i_}!{col(k)}9" for k in P], NUM)
    line(CF, 6, "Change in NWC", [None] * 3 + [f"={b}!{col(k - 1)}17-{b}!{col(k)}17" for k in P], NUM)
    line(CF, 7, "Cash from operations", [None] * 3 + [f"=SUM({col(k)}4:{col(k)}6)" for k in P], NUM, bold=True, top=True)
    line(CF, 12, "Capex", [None] * 3 + [f"=-{i_}!{col(k)}4*{a}!{col(k)}8" for k in P], NUM)
    line(CF, 13, "Cash from investing", [None] * 3 + [f"={col(k)}12" for k in P], NUM, bold=True, top=True)
    line(CF, 15, "Debt repayment", [None] * 3 + [f"=-{d}!{col(k)}7-{d}!{col(k)}8" for k in P], NUM)
    line(CF, 16, "Cash from financing", [None] * 3 + [f"={col(k)}15" for k in P], NUM, bold=True, top=True)
    line(CF, 18, "Net change in cash", [None] * 3 + [f"={col(k)}7+{col(k)}13+{col(k)}16" for k in P], NUM, bold=True)
    line(CF, 20, "Beginning cash", [None] * 3 + [f"={b}!{col(k - 1)}4" for k in P], NUM)
    line(CF, 21, "Ending cash", [None] * 3 + [f"={col(k)}20+{col(k)}18" for k in P], NUM, bold=True, top=True)

    header(D, "Debt schedule (interest on average balances: circular)")
    line(D, 4, "Opening debt", [None] * 3 + [f"={b}!{col(k - 1)}11" for k in P], NUM)
    line(D, 5, "Cash available for debt repayment", [None] * 3 +
         [f"={b}!{col(k - 1)}4+{c}!{col(k)}7+{c}!{col(k)}13-MinCash{suffix}" for k in P], NUM)
    line(D, 7, "Mandatory amortisation", [None] * 3 + [f"=MIN({col(k)}4,{col(k)}4*Amort{suffix})" for k in P], NUM)
    line(D, 8, "Optional prepayment (sweep)", [None] * 3 +
         [f"=MAX(0,MIN({col(k)}4-{col(k)}7,{col(k)}5-{col(k)}7))" for k in P], NUM)
    line(D, 9, "Closing debt", [None] * 3 + [f"={col(k)}4-{col(k)}7-{col(k)}8" for k in P], NUM, bold=True, top=True)
    line(D, 12, "Interest expense", [None] * 3 + [f"=AVERAGE({col(k)}4,{col(k)}9)*DebtRate{suffix}" for k in P], NUM)
    line(D, 20, "Interest income", [None] * 3 +
         [f"=AVERAGE({b}!{col(k - 1)}4,{b}!{col(k)}4)*CashRate{suffix}" for k in P], NUM)
    return wb


# ---------------------------------------------------------------------------------------------------- DCF


def dcf():
    wb = Workbook()
    I = wb.active
    I.title = "Inputs"
    rows = [("Share price ($)", 42.50, '$0.00'), ("Diluted shares (m)", 310.0, NUM), ("Net debt ($m)", 1850.0, NUM),
            ("Risk-free rate", 0.042, PCT), ("Equity risk premium", 0.055, PCT), ("Levered beta", 1.15, '0.00'),
            ("Pre-tax cost of debt", 0.061, PCT), ("Tax rate", 0.24, PCT), ("Terminal growth", 0.025, PCT),
            ("Exit EV/EBITDA", 11.0, MULT), ("Valuation date", None, 'yyyy-mm-dd')]
    for r, (lbl, v, f) in enumerate(rows, start=3):
        I.cell(r, 1, lbl)
        c = I.cell(r, 2, v)
        c.number_format = f
        c.font = BLUE
    I["B13"] = "=DATE(2026,12,31)"
    I["A15"], I["B15"] = "Market cap", "=B3*B4"
    I["A16"], I["B16"] = "Cost of equity (CAPM)", "=B6+B8*B7"
    I["A17"], I["B17"] = "After-tax cost of debt", "=B9*(1-B10)"
    I["A18"], I["B18"] = "WACC", "=(B15*B16+B5*B17)/(B15+B5)"
    for r, f in ((15, NUM), (16, PCT), (17, PCT), (18, PCT)):
        I.cell(r, 2).number_format = f
        I.cell(r, 2).font = BOLD
    I.column_dimensions["A"].width = 28
    I.column_dimensions["B"].width = 14
    for nm, ref in (("Shares", "$B$4"), ("NetDebt", "$B$5"), ("TaxRateDCF", "$B$10"), ("ValDate", "$B$13")):
        name(wb, nm, f"Inputs!{ref}")
    I["B12"] = "=Sensitivity!B23"
    I["B12"].font = Font()
    name(wb, "ExitMultiple", "Sensitivity!$B$23")
    # A data table's input cells must sit on its own sheet, so the valuation reads growth and WACC from there.
    I["B11"] = "=Sensitivity!B20"
    I["B11"].font = Font()
    name(wb, "TGR", "Sensitivity!$B$20")
    name(wb, "WACC", "Sensitivity!$B$21")

    D = wb.create_sheet("DCF")
    D["A1"] = "Unlevered free cash flow"
    D["A1"].font = Font(bold=True, size=14)
    years = list(range(2027, 2032))
    for k, y in enumerate(years):
        c = D.cell(3, 3 + k, f"FY{y}E")
        c.font, c.fill = HDR_FONT, HDR_FILL
    rev = [4800, 5280, 5755, 6215, 6650]
    data = [("Revenue", rev, NUM), ("EBITDA margin", [0.24, 0.245, 0.25, 0.252, 0.255], PCT),
            ("D&A % revenue", [0.035] * 5, PCT), ("Capex % revenue", [0.045, 0.045, 0.042, 0.04, 0.04], PCT),
            ("Change in NWC % change in revenue", [0.12] * 5, PCT)]
    for r, (lbl, vals, f) in enumerate(data, start=4):
        D.cell(r, 1, lbl)
        for k, v in enumerate(vals):
            c = D.cell(r, 3 + k, v)
            c.number_format, c.font = f, BLUE
    calc = [
        ("EBITDA", "={c}4*{c}5"), ("D&A", "={c}4*{c}6"), ("EBIT", "={c}10-{c}11"),
        ("Taxes on EBIT", "=-{c}12*TaxRateDCF"), ("NOPAT", "={c}12+{c}13"), ("Plus: D&A", "={c}11"),
        ("Less: capex", "=-{c}4*{c}7"),
        ("Less: change in NWC", "=-({c}4-{p}4)*{c}8"),
        ("Unlevered FCF", "={c}14+{c}15+{c}16+{c}17"),
        ("Year fraction (mid-year)", "=YEARFRAC(ValDate,DATE({y},12,31))-0.5"),
        ("Discount factor", "=1/(1+WACC)^{c}19"), ("PV of FCF", "={c}18*{c}20"),
    ]
    for r, (lbl, f) in enumerate(calc, start=10):
        D.cell(r, 1, lbl).font = BOLD if lbl in ("EBITDA", "Unlevered FCF", "PV of FCF") else Font()
        for k, y in enumerate(years):
            c, p = L(3 + k), L(3 + k - 1) if k else None
            ff = f.format(c=c, p=p, y=y)
            if p is None and "{p}" in f:
                ff = f"=-{c}4*0.1*{c}8"  # first year: change vs last actual (approximated as 10% growth)
            cell = D.cell(r, 3 + k, ff)
            cell.number_format = '0.000' if r in (19, 20) else NUM
    D["A24"], D["C24"] = "Sum of PV of FCF", "=SUM(C21:G21)"
    D["A25"], D["C25"] = "Terminal value (Gordon growth)", "=G18*(1+TGR)/(WACC-TGR)"
    D["A26"], D["C26"] = "Terminal value (exit multiple)", "=G10*ExitMultiple"
    D["A27"], D["C27"] = "PV of TV (Gordon)", "=C25/(1+WACC)^(G19+0.5)"
    D["A28"], D["C28"] = "PV of TV (exit)", "=C26/(1+WACC)^(G19+0.5)"
    D["A29"], D["C29"] = "Enterprise value (Gordon)", "=C24+C27"
    D["A30"], D["C30"] = "Enterprise value (exit)", "=C24+C28"
    D["A31"], D["C31"] = "Implied share price (Gordon)", "=(C29-NetDebt)/Shares"
    D["A32"], D["C32"] = "Implied share price (exit)", "=(C30-NetDebt)/Shares"
    D["A33"], D["C33"] = "Upside / (downside) vs current", "=AVERAGE(C31:C32)/Inputs!B3-1"
    D["A34"], D["C34"] = "TV as % of EV (Gordon)", "=C27/C29"
    D["A35"], D["C35"] = "Implied exit multiple from Gordon TV", "=C25/G10"
    for r in range(24, 36):
        D.cell(r, 3).number_format = {31: '$0.00', 32: '$0.00', 33: PCT, 34: PCT, 35: MULT}.get(r, NUM)
        D.cell(r, 3).font = BOLD
    D.column_dimensions["A"].width = 38
    for k in range(5):
        D.column_dimensions[L(3 + k)].width = 12

    S = wb.create_sheet("Sensitivity")
    S["A1"] = "Implied share price (Gordon): WACC (down) x terminal growth (across)"
    S["A1"].font = Font(bold=True, size=12)
    # Excel data table: the corner holds the output, row/column inputs feed Inputs!B11 (TGR) and a WACC override.
    S["B3"] = "=DCF!C31"
    growth = [0.015, 0.020, 0.025, 0.030, 0.035]
    waccs = [0.075, 0.080, 0.085, 0.090, 0.095]
    for k, g in enumerate(growth):
        S.cell(3, 3 + k, g).number_format = PCT
    for k, w in enumerate(waccs):
        S.cell(4 + k, 2, w).number_format = PCT
    # Grid filled by formulas that rebuild the price for each pair (works in every engine)
    S["A11"] = "Same grid by formula (no data table)"
    S["A11"].font = BOLD
    for k, g in enumerate(growth):
        S.cell(12, 3 + k, g).number_format = PCT
    for j, w in enumerate(waccs):
        S.cell(13 + j, 2, w).number_format = PCT
        for k in range(5):
            gc = f"{L(3 + k)}$12"
            wc = f"$B{13 + j}"
            pv = "+".join(f"DCF!{L(3 + t)}18/(1+{wc})^DCF!{L(3 + t)}19" for t in range(5))
            tv = f"DCF!G18*(1+{gc})/({wc}-{gc})/(1+{wc})^(DCF!G19+0.5)"
            S.cell(13 + j, 3 + k, f"=({pv}+{tv}-NetDebt)/Shares").number_format = '$0.00'
    S["A23"], S["B23"] = "Exit multiple used", 11.0
    S["B23"].number_format = MULT
    S["B23"].font = BLUE
    # One-input data table down a column: implied price (exit method) by exit multiple, J5:J9, input B23.
    S["I3"] = "Exit price by exit multiple"
    S["I3"].font = BOLD
    S["J4"] = "=DCF!C32"
    S["K4"] = "Same by formula"
    for k, m in enumerate([9.0, 10.0, 11.0, 12.0, 13.0]):
        S.cell(5 + k, 9, m).number_format = MULT
        S.cell(5 + k, 11, f"=(DCF!$C$24+DCF!$G$10*I{5 + k}/(1+WACC)^(DCF!$G$19+0.5)-NetDebt)/Shares").number_format = '$0.00'
    S["A20"], S["B20"] = "Terminal growth used", 0.025
    S["A21"], S["B21"] = "WACC used (computed: Inputs!B18)", 0.085
    S["A22"], S["B22"] = "Computed WACC minus WACC used", "=Inputs!B18-B21"
    for r in (20, 21, 22):
        S.cell(r, 2).number_format = PCT
    S["B20"].font = BLUE
    S["B21"].font = BLUE
    S.column_dimensions["A"].width = 34
    S.conditional_formatting.add("C13:G17", ColorScaleRule(start_type="min", start_color="F8696B",
                                                           mid_type="percentile", mid_value=50, mid_color="FFEB84",
                                                           end_type="max", end_color="63BE7B"))
    props(wb, "DCF")
    return wb


def in_column_order(row_xml):
    """Excel repairs a row whose cells are out of column order, so sort the cells after splicing new ones in."""
    cells = re.findall(r'<c r="([A-Z]+)\d+"(?:[^>]*/>|.*?</c>)', row_xml)
    parts = re.findall(r'<c r="[A-Z]+\d+"(?:[^>]*/>|.*?</c>)', row_xml)
    assert "".join(parts) == row_xml, "unexpected row content"
    key = lambda col: (len(col), col)
    return "".join(x for _, x in sorted(zip(cells, parts), key=lambda t: key(t[0])))


def add_data_table(path):
    """Write the 5x5 TABLE() block on Sensitivity!C4:G8 as Excel stores a two-variable data table: one master
    cell with t=dataTable, r1 = row input (TGR, Inputs!B11), r2 = column input (WACC override cell)."""
    tmp = path + ".tmp"
    with zipfile.ZipFile(path) as zin, zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as zout:
        for item in zin.infolist():
            data = zin.read(item.filename)
            if item.filename.endswith("sheet3.xml"):
                s = data.decode()
                cells = []
                for r in range(4, 9):
                    row = []
                    for c in "CDEFG":
                        if (r, c) == (4, "C"):
                            row.append('<c r="C4"><f t="dataTable" ref="C4:G8" dt2D="1" dtr="1" r1="B20" r2="B21"/></c>')
                        else:
                            row.append(f'<c r="{c}{r}"/>')
                    cells.append((r, "".join(row)))
                cells.append((5, '<c r="J5"><f t="dataTable" ref="J5:J9" dt2D="0" dtr="0" r1="B23"/></c>'))
                for r in range(6, 10):
                    cells.append((r, f'<c r="J{r}"/>'))
                for r, xml in cells:
                    s = re.sub(rf'(<row r="{r}"[^>]*>)(.*?)(</row>)', lambda m: m.group(1) + in_column_order(m.group(2) + xml) + m.group(3), s, count=1)
                data = s.encode()
            item.date_time = (2026, 12, 19, 12, 0, 0)
            zout.writestr(item, data)
    os.replace(tmp, path)


# ---------------------------------------------------------------------------------------------------- LBO


def lbo():
    wb = Workbook()
    S = wb.active
    S.title = "Transaction"
    S["A1"] = "LBO: transaction and returns"
    S["A1"].font = Font(bold=True, size=14)
    S["A3"], S["B3"] = "LTM EBITDA", 250.0
    S["A4"], S["B4"] = "Entry multiple", 10.5
    S["A5"], S["B5"] = "Enterprise value", "=B3*B4"
    S["A6"], S["B6"] = "Fees & expenses", "=B5*0.02"
    S["A8"], S["B8"], S["C8"] = "Sources", "Amount", "x EBITDA"
    for r, (lbl, mult) in enumerate((("Term loan B", 4.0), ("Senior notes", 2.0), ("Revolver draw", 0.0)), start=9):
        S.cell(r, 1, lbl)
        S.cell(r, 3, mult).font = BLUE
        S.cell(r, 2, f"=C{r}*$B$3")
    S["A12"], S["B12"] = "Sponsor equity", "=B16-SUM(B9:B11)"
    S["C12"] = "=B12/$B$3"
    S["A13"], S["B13"] = "Total sources", "=SUM(B9:B12)"
    S["A15"] = "Uses"
    S["A16"], S["B16"] = "Purchase EV + fees", "=B5+B6"
    S["A18"], S["B18"] = "Scenario (1 base, 2 upside, 3 downside)", 1
    S["B18"].font = BLUE
    S["A19"], S["B19"] = "Scenario name", '=CHOOSE(B18,"Base","Upside","Downside")'
    S["A20"], S["B20"] = "Exit multiple", "=INDEX({10.5,12,9},B18)"
    S["A21"], S["B21"] = "EBITDA growth", "=INDEX({0.06,0.09,0.02},B18)"
    for r, f in ((3, NUM), (4, MULT), (5, NUM), (6, NUM), (9, NUM), (10, NUM), (11, NUM), (12, NUM), (13, NUM),
                 (16, NUM), (20, MULT), (21, PCT)):
        S.cell(r, 2).number_format = f
    for r in range(9, 13):
        S.cell(r, 3).number_format = MULT
    name(wb, "ScenarioGrowth", "Transaction!$B$21")

    O = wb.create_sheet("Operations")
    O["A1"] = "Operating model and debt schedule"
    O["A1"].font = Font(bold=True, size=14)
    for k in range(6):
        c = O.cell(3, 2 + k, f"Year {k}")
        c.font, c.fill = HDR_FONT, HDR_FILL
    O["A4"] = "EBITDA"
    O["B4"] = "=Transaction!B3"
    O["A5"] = "Less: capex"
    O["A6"] = "Less: cash interest"
    O["A7"] = "Less: cash taxes"
    O["A8"] = "Free cash flow"
    O["A10"] = "Term loan B (1% amort, 100% sweep)"
    O["A11"] = "Senior notes (bullet)"
    O["A12"] = "Total debt"
    O["A13"] = "Net leverage (x)"
    O["A15"] = "Cash"
    O["B10"] = "=Transaction!B9"
    O["B11"] = "=Transaction!B10"
    O["B15"] = 25
    O["B12"] = "=B10+B11"
    O["B13"] = "=(B12-B15)/B4"
    for k in range(1, 6):
        c, p = L(2 + k), L(1 + k)
        O[f"{c}4"] = f"={p}4*(1+ScenarioGrowth)"
        O[f"{c}5"] = f"=-{c}4*0.15"
        O[f"{c}6"] = f"=-({p}10*0.075+{p}11*0.0825)"
        O[f"{c}7"] = f"=-MAX(0,({c}4+{c}6-{c}4*0.18)*0.26)"
        O[f"{c}8"] = f"=SUM({c}4:{c}7)"
        O[f"{c}10"] = f"=MAX(0,{p}10-Transaction!$B$9*0.01-MAX(0,{c}8-Transaction!$B$9*0.01))"
        O[f"{c}11"] = f"={p}11"
        O[f"{c}12"] = f"={c}10+{c}11"
        O[f"{c}15"] = f"={p}15+{c}8-({p}10-{c}10)"
        O[f"{c}13"] = f"=({c}12-{c}15)/{c}4"
    for r in range(4, 16):
        for k in range(6):
            O.cell(r, 2 + k).number_format = MULT if r == 13 else NUM
    O.column_dimensions["A"].width = 34

    R = wb.create_sheet("Returns")
    R["A1"] = "Sponsor returns"
    R["A1"].font = Font(bold=True, size=14)
    R["A3"], R["B3"] = "Exit EBITDA", "=Operations!G4"
    R["A4"], R["B4"] = "Exit EV", "=B3*Transaction!B20"
    R["A5"], R["B5"] = "Less: net debt at exit", "=Operations!G12-Operations!G15"
    R["A6"], R["B6"] = "Exit equity", "=B4-B5"
    R["A7"], R["B7"] = "MOIC", "=B6/Transaction!B12"
    R["A8"], R["B8"] = "IRR", "=IRR(B11:G11)"
    R["A9"], R["B9"] = "XIRR", "=XIRR(B11:G11,B12:G12)"
    R["A11"] = "Equity cash flows"
    R["B11"] = "=-Transaction!B12"
    for k in range(1, 6):
        R.cell(11, 2 + k, "=B6" if k == 5 else 0)
    R["A12"] = "Dates"
    R["B12"] = "=DATE(2026,12,31)"
    for k in range(1, 6):
        R.cell(12, 2 + k, f"=EDATE(B12,{12 * k})")
    for r, f in ((3, NUM), (4, NUM), (5, NUM), (6, NUM), (7, MULT), (8, PCT), (9, PCT)):
        R.cell(r, 2).number_format = f
    for k in range(6):
        R.cell(11, 2 + k).number_format = NUM
        R.cell(12, 2 + k).number_format = "mmm-yy"
    props(wb, "LBO")
    return wb


# -------------------------------------------------------------------------------------------------- comps


def comps():
    wb = Workbook()
    C = wb.active
    C.title = "Comps"
    rnd = random.Random(5)
    heads = ["Company", "Ticker", "Price", "Shares", "Market cap", "Debt", "Cash", "EV", "Revenue", "EBITDA",
             "EPS", "EV/Revenue", "EV/EBITDA", "P/E", "EBITDA margin"]
    for k, h in enumerate(heads):
        C.cell(4, 1 + k, h)
    names = ["Apex Software", "Brightline Data", "Cobalt Systems", "Delta Analytics", "Everest Cloud",
             "Fjord Labs", "Granite AI", "Harbor Tech", "Ion Networks", "Juniper Metrics", "Keystone Apps",
             "Lumen Analytics"]
    for r, nm in enumerate(names, start=5):
        price = round(rnd.uniform(20, 180), 2)
        sh = round(rnd.uniform(15, 90), 1)
        rev = round(rnd.uniform(400, 4000), 1)
        C.cell(r, 1, nm)
        C.cell(r, 2, nm[:3].upper())
        C.cell(r, 3, price)
        C.cell(r, 4, sh)
        C.cell(r, 5, "=Comps[[#This Row],[Price]]*Comps[[#This Row],[Shares]]")
        C.cell(r, 6, round(rnd.uniform(0, 2000), 1))
        C.cell(r, 7, round(rnd.uniform(50, 900), 1))
        C.cell(r, 8, "=Comps[[#This Row],[Market cap]]+Comps[[#This Row],[Debt]]-Comps[[#This Row],[Cash]]")
        C.cell(r, 9, rev)
        C.cell(r, 10, round(rev * rnd.uniform(0.12, 0.38), 1))
        C.cell(r, 11, round(rnd.uniform(0.5, 6), 2))
        C.cell(r, 12, "=Comps[[#This Row],[EV]]/Comps[[#This Row],[Revenue]]")
        C.cell(r, 13, "=Comps[[#This Row],[EV]]/Comps[[#This Row],[EBITDA]]")
        C.cell(r, 14, "=IFERROR(Comps[[#This Row],[Price]]/Comps[[#This Row],[EPS]],\"n.m.\")")
        C.cell(r, 15, "=Comps[[#This Row],[EBITDA]]/Comps[[#This Row],[Revenue]]")
        for k, f in ((3, '$0.00'), (4, NUM), (5, NUM), (6, NUM), (7, NUM), (8, NUM), (9, NUM), (10, NUM),
                     (11, '$0.00'), (12, MULT), (13, MULT), (14, MULT), (15, PCT)):
            C.cell(r, k).number_format = f
    last = 4 + len(names)
    tab = Table(displayName="Comps", ref=f"A4:O{last}")
    tab.tableStyleInfo = TableStyleInfo(name="TableStyleMedium2", showRowStripes=True)
    C.add_table(tab)
    stats = [("Mean", "AVERAGE"), ("Median", "MEDIAN"), ("25th percentile", "_xlfn.QUARTILE.INC|1"),
             ("75th percentile", "_xlfn.QUARTILE.INC|3"), ("90th percentile", "_xlfn.PERCENTILE.INC|0.9"), ("High", "MAX"),
             ("Low", "MIN")]
    for i, (lbl, fn) in enumerate(stats):
        r = last + 2 + i
        C.cell(r, 1, lbl).font = BOLD
        for k, colname in ((12, "EV/Revenue"), (13, "EV/EBITDA"), (14, "P/E"), (15, "EBITDA margin")):
            f, arg = (fn.split("|") + [None])[:2]
            ref = f"Comps[{colname}]"
            C.cell(r, k, f"={f}({ref},{arg})" if arg else f"={f}({ref})").number_format = PCT if k == 15 else MULT
    r0 = last + 11
    C.cell(r0, 1, "Implied valuation of target").font = Font(bold=True, size=12)
    C.cell(r0 + 1, 1, "Target")
    C.cell(r0 + 1, 2, "Lumen Analytics").font = BLUE
    C.cell(r0 + 2, 1, "Target EBITDA (INDEX/MATCH)")
    C.cell(r0 + 2, 2, f"=INDEX(Comps[EBITDA],MATCH(B{r0 + 1},Comps[Company],0))")
    C.cell(r0 + 3, 1, "Peer median EV/EBITDA (ex target)")
    C.cell(r0 + 3, 2, f"=MEDIAN(IF(Comps[Company]<>B{r0 + 1},Comps[EV/EBITDA]))")
    C.cell(r0 + 4, 1, "Implied EV")
    C.cell(r0 + 4, 2, f"=B{r0 + 2}*B{r0 + 3}")
    C.cell(r0 + 5, 1, "Size-weighted EV/EBITDA (SUMPRODUCT)")
    C.cell(r0 + 5, 2, "=SUMPRODUCT(Comps[EV/EBITDA],Comps[Market cap])/SUM(Comps[Market cap])")
    C.cell(r0 + 6, 1, "Peers above 15x EV/EBITDA")
    C.cell(r0 + 6, 2, '=COUNTIF(Comps[EV/EBITDA],">15")')
    C.cell(r0 + 7, 1, "Average margin of large caps (> $10bn)")
    C.cell(r0 + 7, 2, '=AVERAGEIFS(Comps[EBITDA margin],Comps[Market cap],">10000")')
    C.cell(r0 + 8, 1, "Target rank by EV/EBITDA")
    C.cell(r0 + 8, 2, f"=_xlfn.RANK.EQ(INDEX(Comps[EV/EBITDA],MATCH(B{r0 + 1},Comps[Company],0)),Comps[EV/EBITDA])")
    for r, f in ((r0 + 2, NUM), (r0 + 3, MULT), (r0 + 4, NUM), (r0 + 5, MULT), (r0 + 6, '0'), (r0 + 7, PCT),
                 (r0 + 8, '0')):
        C.cell(r, 2).number_format = f
    # MEDIAN(IF(...)) is an array formula in pre-dynamic Excel.
    from openpyxl.worksheet.formula import ArrayFormula
    C.cell(r0 + 3, 2).value = ArrayFormula(f"B{r0 + 3}", C.cell(r0 + 3, 2).value)
    C.conditional_formatting.add(f"M5:M{last}", ColorScaleRule(start_type="min", start_color="63BE7B",
                                                               end_type="max", end_color="F8696B"))
    C.column_dimensions["A"].width = 30
    for k in range(2, 16):
        C.column_dimensions[L(k)].width = 12
    C["A1"] = "Trading comparables: application software"
    C["A1"].font = Font(bold=True, size=14)
    C["A2"] = "($ in millions, except per-share data; prices as of Dec-18-2026)"
    props(wb, "Comps")
    return wb


def large_model(units=30):
    """Monthly 3-statement-style logic for many business units on one sheet each, plus a consolidation."""
    wb = Workbook()
    wb.remove(wb.active)
    months = 60
    rnd = random.Random(3)
    cons = wb.create_sheet("Consolidated")
    for u in range(units):
        ws = wb.create_sheet(f"BU{u + 1:02d}")
        ws["A1"] = f"Business unit {u + 1}"
        labels = ["Revenue", "Growth (m/m)", "COGS", "Gross profit", "Opex", "EBITDA", "D&A", "EBIT", "Tax",
                  "NOPAT", "Capex", "Change in NWC", "FCF", "Cumulative FCF", "Cash"]
        for i, lb in enumerate(labels):
            ws.cell(3 + i, 1, lb)
        ws.cell(3, 2, round(rnd.uniform(5, 50), 2))
        ws.cell(4, 2, round(rnd.uniform(0.002, 0.02), 4))
        for m in range(1, months + 1):
            c, p = L(2 + m), L(1 + m)
            ws[f"{c}3"] = f"={p}3*(1+{p}4)"
            ws[f"{c}4"] = f"={p}4*0.995"
            ws[f"{c}5"] = f"=-{c}3*0.41"
            ws[f"{c}6"] = f"={c}3+{c}5"
            ws[f"{c}7"] = f"=-{c}3*0.22"
            ws[f"{c}8"] = f"={c}6+{c}7"
            ws[f"{c}9"] = f"=-{c}3*0.03"
            ws[f"{c}10"] = f"={c}8+{c}9"
            ws[f"{c}11"] = f"=-MAX(0,{c}10)*0.25"
            ws[f"{c}12"] = f"={c}10+{c}11"
            ws[f"{c}13"] = f"=-{c}3*0.04"
            ws[f"{c}14"] = f"=-({c}3-{p}3)*0.1"
            ws[f"{c}15"] = f"={c}12-{c}9+{c}13+{c}14"
            ws[f"{c}16"] = f"=SUM($C15:{c}15)"
            ws[f"{c}17"] = f"=IF({c}16<0,0,{c}16)+{p}17*0.001"
    cons["A1"] = "Consolidated"
    for i, lb in enumerate(["Revenue", "EBITDA", "FCF"]):
        cons.cell(3 + i, 1, lb)
        src = [3, 8, 15][i]
        for m in range(1, months + 1):
            c = L(2 + m)
            cons[f"{c}{3 + i}"] = f"=SUM(BU01:BU{units:02d}!{c}{src})"
    props(wb, "Large model")
    return wb


def add_large_table(path, n=10):
    """A 10x10 two-input data table on BU01 (C31:L40): month-60 cash (BJ17) by opening revenue (B3, down the
    side) and monthly growth (B4, across the top). Each of its 100 cells recalculates BU01's 900 formulas."""
    tmp = path + ".tmp"
    with zipfile.ZipFile(path) as zin, zipfile.ZipFile(tmp, "w", zipfile.ZIP_DEFLATED) as zout:
        for item in zin.infolist():
            data = zin.read(item.filename)
            if item.filename == "xl/worksheets/sheet2.xml":
                rows = ['<row r="30"><c r="B30"><f>BJ17</f></c>' + "".join(
                    f'<c r="{L(3 + j)}30"><v>{0.002 * (j + 1):g}</v></c>' for j in range(n)) + "</row>"]
                for i in range(n):
                    r = 31 + i
                    cells = f'<c r="B{r}"><v>{10 + 5 * i}</v></c>'
                    for j in range(n):
                        cells += (f'<c r="C{r}"><f t="dataTable" ref="C31:{L(2 + n)}{30 + n}" dt2D="1" dtr="1" '
                                  f'r1="B4" r2="B3"/></c>') if (i, j) == (0, 0) else f'<c r="{L(3 + j)}{r}"/>'
                    rows.append(f'<row r="{r}">{cells}</row>')
                data = data.decode().replace("</sheetData>", "".join(rows) + "</sheetData>").encode()
            item.date_time = (2026, 12, 19, 12, 0, 0)
            zout.writestr(item, data)
    os.replace(tmp, path)


def main():
    out = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
        os.path.dirname(__file__), "..", "..", "..", "fixtures", "product-test", "xlsx")
    os.makedirs(out, exist_ok=True)
    wb = three_statement()
    props(wb, "Three-statement model")
    p = os.path.join(out, "three_statement.xlsx")
    wb.save(p)
    iterate_on(p)
    p = os.path.join(out, "dcf.xlsx")
    dcf().save(p)
    add_data_table(p)
    for nm, make in (("lbo", lbo), ("comps", comps), ("large_model", large_model)):
        p = os.path.join(out, nm + ".xlsx")
        make().save(p)
        fix_order(p)
        if nm == "large_model":
            add_large_table(p)
    for f in sorted(os.listdir(out)):
        print(f, os.path.getsize(os.path.join(out, f)))


if __name__ == "__main__":
    main()
