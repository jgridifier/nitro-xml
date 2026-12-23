// SPDX-License-Identifier: MIT
// Chart Design > Chart Titles (PowerPoint and Excel) and Excel's Select Data and Resize Table: a few text fields over the
// selected chart or table, opened filled in. The dialog only builds `chart.titles=<json>` / `chart.range=<A1 range>` /
// `table.resize=<A1 range>`; the engine checks them and
// owns the refusal text, which stays in the dialog.

const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");

/** Chart Titles sends what changed and nothing else, so an untouched title keeps its own formatting in the file. */
export function titlesCommand(chart, next) {
  const args = {};
  for (const [k, v] of Object.entries(next)) if (v !== (chart[k] || "")) args[k] = v;
  return Object.keys(args).length ? "chart.titles=" + JSON.stringify(args) : null;
}

const DIALOGS = {
  titles: {
    heading: "Chart Titles",
    // A pie or doughnut has no axes, so only the chart title.
    fields: (chart) => [["title", "Chart title"], ...(chart.axes ? [["categoryTitle", "Horizontal axis title"], ["valueTitle", "Vertical axis title"]] : [])],
    note: "An empty box takes the title off.",
    command: titlesCommand,
  },
  range: {
    heading: "Select Data",
    fields: () => [["range", "Chart data range"]],
    note: "The first row names the series and the first column the categories.",
    command: (chart, { range }) => (range.trim() === (chart.range || "") ? null : "chart.range=" + range.trim()),
  },
  size: {
    heading: "Resize Table",
    fields: () => [["range", "New data range for the table"]],
    note: "The headers stay in the same row, and the new range must overlap the table.",
    command: (table, { range }) => (range.trim() === table.range ? null : "table.resize=" + range.trim()),
  },
};

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {"titles" | "range" | "size"} which
 * @param {Record<string, unknown> | null} chart the selected chart as the engine describes it
 */
export function openChartLookDialog(root, apply, opener, which, chart) {
  root.querySelector(".cfd")?.remove();
  if (!chart) return void opener?.focus();
  const spec = DIALOGS[which];
  const fields = spec.fields(chart);
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", spec.heading);
  el.dataset.testid = which === "size" ? "table-size-dialog" : `chart-${which}-dialog`;
  // A title's line breaks have no place in a one-line box: they show as spaces, and an untouched box is not sent.
  const shown = Object.fromEntries(fields.map(([k]) => [k, String(chart[k] || "").replace(/\s*\n\s*/g, " ")]));
  el.innerHTML = `<div class="cfd-b">
  <h2>${spec.heading}</h2>
  ${fields.map(([k, label]) => `<label>${label}<input type="text" data-k="${k}" data-testid="cl-${k}" autocomplete="off" maxlength="255" value="${esc(shown[k])}"></label>`).join("")}
  <p>${spec.note}</p>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="cl-ok">OK</button><button type="button" data-a="cancel" data-testid="cl-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const boxes = [...el.querySelectorAll("input")];
  const close = () => {
    el.remove();
    opener?.focus();
  };
  const ok = async () => {
    const next = Object.fromEntries(boxes.map((b) => [b.dataset.k, b.value]));
    const id = spec.command(shown, next);
    try {
      if (id) await apply(id);
    } catch (e) {
      el.querySelector("[data-e]").textContent = e && e.message ? e.message : String(e);
      return;
    }
    close();
  };
  el.addEventListener("click", (e) => {
    e.stopPropagation();
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "ok") ok();
    else if (a === "cancel") close();
  });
  el.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && e.target.tagName === "INPUT") {
      e.preventDefault();
      ok();
    }
  });
  boxes[0].focus();
  boxes[0].select();
}
