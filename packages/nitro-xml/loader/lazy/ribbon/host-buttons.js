// SPDX-License-Identifier: MIT
// The host's own buttons (`el.ribbon.add`, `registerCommand`) on the Home tab of the frame an element draws itself. A
// button joins the group its command names, or a new group at the end of the tab ("Actions" when it names none). The
// element runs it: a press sends `cmd` with its id, like the embedded toolbar's.

import { bigLabel } from "./big-label.js";
import { ICONS } from "./icons.js";

/** The icon of a command: a node the extension API checked, or SVG path data from `ribbon.add` (never parsed as HTML). */
function icon(cmd) {
  if (cmd.iconNode) return cmd.iconNode.cloneNode(true);
  const NS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(NS, "path");
  // A command with no icon gets a plain square, so its label lines up with its neighbours'.
  path.setAttribute("d", cmd.icon ? String(cmd.icon) : "M5 5h14v14H5z");
  svg.append(path);
  return svg;
}

function button(cmd, edit) {
  const b = document.createElement("button");
  b.type = "button";
  b.className = "rb lg";
  b.tabIndex = -1;
  b.dataset.hcmd = String(cmd.id);
  b.dataset.testid = "ribbon-command-" + cmd.id;
  b.setAttribute("aria-label", String(cmd.label));
  b.title = String(cmd.tooltip || cmd.label) + (cmd.shortcut ? ` (${cmd.shortcut})` : "");
  if (cmd.menu) b.setAttribute("aria-haspopup", "menu");
  b.disabled = !edit && cmd.editing !== false;
  b.innerHTML = bigLabel(cmd.label);
  b.prepend(icon(cmd));
  return b;
}

function group(name, chevron) {
  const g = document.createElement("div");
  g.className = "rg";
  g.setAttribute("role", "group");
  g.setAttribute("aria-label", name);
  g.innerHTML = `<button type="button" class="rgc" aria-haspopup="true" aria-expanded="false"><svg viewBox="0 0 24 24" aria-hidden="true">${ICONS.more}</svg>${bigLabel(name, chevron)}</button><div class="rr"></div><div class="gl" aria-hidden="true"></div>`;
  g.querySelector(".rgc").setAttribute("aria-label", name);
  g.querySelector(".gl").textContent = name;
  return g;
}

/** Add the host's buttons to `body`, the Home tab just drawn. `chevron` is the markup of the folded group's arrow. */
export function mountHostButtons(body, el, edit, chevron) {
  const adds = el._rbAdds ? el._rbAdds() : [];
  const seen = new Set();
  for (const cmd of adds) {
    if (seen.has(String(cmd.id))) continue;
    seen.add(String(cmd.id));
    const name = String(cmd.group || "Actions");
    let g = [...body.querySelectorAll(".rg")].find((x) => x.getAttribute("aria-label").toLowerCase() === name.toLowerCase());
    if (!g) body.append((g = group(name, chevron)));
    g.querySelector(".rr").append(button(cmd, edit));
  }
  // `enabled` and `pressed` callbacks of registered commands (ext-ui.js paints every place a command shows).
  if (el._ext && el._ext.cmds.size) import("../ext.js").then((m) => m.refresh(el)).catch((e) => el._emitError(e));
}
