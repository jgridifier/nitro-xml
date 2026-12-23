// SPDX-License-Identifier: MIT
// Chart Design > Edit Data (#1434): the selected chart's sheet as a small grid, like the worksheet PowerPoint opens.
// The first row names the series, the first column the categories; a blank value cell is an empty point. It reads
// the chart through the `pptx-chart` worker op and only builds `chart.edit-data=<json>`; the engine checks the data
// and owns the refusal text, which stays in the dialog.

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

/** The selected chart's data, or null when the selection is not a chart made with Insert > Chart. */
async function readChart(el) {
  const d = el && el._d;
  if (!d) return null;
  d._events && d._events.flushNow && d._events.flushNow();
  const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op: "pptx-chart", arg: "" }));
  return JSON.parse(msg.result).chart || null;
}

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {HTMLElement} el the nitro-pptx element
 */
export async function openChartDataDialog(root, apply, opener, el) {
  root.querySelector(".cfd")?.remove();
  const chart = await readChart(el);
  if (!chart) return void opener?.focus();
  const rows = [["", ...chart.series.map((s) => s.name)], ...chart.categories.map((c, i) => [c, ...chart.series.map((s) => (s.values[i] == null ? "" : String(s.values[i])))])];
  const box = document.createElement("div");
  box.className = "cfd";
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-modal", "true");
  box.setAttribute("aria-label", "Edit Data");
  box.dataset.testid = "chart-data-dialog";
  box.innerHTML = `<div class="cfd-b">
  <h2>Edit Data</h2>
  <label>Chart title<input type="text" data-k="title" data-testid="cd-title" value="${esc(chart.title || "")}"></label>
  <div class="cd-grid" role="grid" aria-label="Chart data" data-g></div>
  <div class="cfd-a"><button type="button" data-a="row" data-testid="cd-add-row">Add Category</button><button type="button" data-a="col" data-testid="cd-add-series">Add Series</button></div>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="cd-ok">OK</button><button type="button" data-a="cancel" data-testid="cd-cancel">Cancel</button></div></div>`;
  root.appendChild(box);
  const grid = box.querySelector("[data-g]");
  const err = box.querySelector("[data-e]");
  const read = () => [...grid.querySelectorAll("[data-r]")].map((r) => [...r.querySelectorAll("input")].map((i) => i.value));
  const paint = (data) => {
    grid.style.gridTemplateColumns = `repeat(${data[0].length}, minmax(64px, 1fr))`;
    grid.innerHTML = data
      .map(
        (r, ri) =>
          `<div role="row" data-r="${ri}" style="display:contents">${r
            .map((v, ci) => {
              const what = ri === 0 ? (ci === 0 ? "" : `Series ${ci} name`) : ci === 0 ? `Category ${ri}` : `Category ${ri}, series ${ci}`;
              return `<input role="gridcell" aria-label="${what}"${ri === 0 && ci === 0 ? " disabled" : ""}${ri && ci ? ' inputmode="decimal"' : ""} value="${esc(v)}">`;
            })
            .join("")}</div>`,
      )
      .join("");
  };
  paint(rows);
  const close = () => {
    box.remove();
    opener?.focus();
  };
  const ok = async () => {
    const data = read();
    const args = {
      title: box.querySelector('[data-k="title"]').value.trim() || null,
      categories: data.slice(1).map((r) => r[0]),
      series: data[0].slice(1).map((name, ci) => ({
        name,
        values: data.slice(1).map((r) => {
          const t = r[ci + 1].trim().replace(/,/g, "");
          return t === "" ? null : Number(t);
        }),
      })),
    };
    const bad = args.series.some((s) => s.values.some((v) => v !== null && !Number.isFinite(v)));
    if (bad) return void (err.textContent = "Each value is a number, or blank for no point.");
    try {
      await apply("chart.edit-data=" + JSON.stringify(args));
    } catch (e) {
      err.textContent = e && e.message ? e.message : String(e);
      return;
    }
    close();
  };
  box.addEventListener("click", (e) => {
    e.stopPropagation();
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "cancel") close();
    else if (a === "ok") ok();
    else if (a === "row") {
      const data = read();
      data.push([`Category ${data.length}`, ...data[0].slice(1).map(() => "")]);
      paint(data);
    } else if (a === "col") {
      const data = read();
      data.forEach((r, i) => r.push(i === 0 ? `Series ${r.length}` : ""));
      paint(data);
    }
  });
  box.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && e.target.tagName === "INPUT") {
      e.preventDefault();
      ok();
    }
  });
  grid.querySelector("input:not([disabled])")?.focus();
}
