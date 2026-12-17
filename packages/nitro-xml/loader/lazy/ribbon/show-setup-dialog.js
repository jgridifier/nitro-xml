// SPDX-License-Identifier: MIT
// PowerPoint's Set Up Slide Show (Slide Show > Set Up, #1443): the show type, its options, which slides play and how
// they advance. It starts from the deck's saved setup (the chrome's `data-pshow`) and only builds
// `slideshow.setup=<json>`; the engine checks the values and owns the refusal text, which stays in the dialog.

const TYPES = [
  ["speaker", "Presented by a speaker (full screen)"],
  ["browse", "Browsed by an individual (window)"],
  ["kiosk", "Browsed at a kiosk (full screen)"],
];

/** The dialog's starting values from the chrome (defaults when it has none). */
export function currentSetup(ch) {
  const n = ch?.querySelector("[data-pshow]");
  let j = {};
  try {
    j = n?.dataset.pshow ? JSON.parse(n.dataset.pshow) : {};
  } catch {
    j = {};
  }
  const count = Number(j.count) || 1;
  return {
    kind: TYPES.some((t) => t[0] === j.kind) ? j.kind : "speaker",
    loop: !!j.loop,
    timings: j.timings !== false,
    animations: j.animations !== false,
    from: Number(j.from) || null,
    to: Number(j.to) || null,
    count,
  };
}

/** The command's arguments from the dialog's fields. */
export function setupArgs(f) {
  const args = { kind: f.kind, loop: f.kind === "kiosk" ? true : !!f.loop, animations: !!f.animations, timings: !!f.timings };
  if (f.all) args.all = true;
  else Object.assign(args, { from: Math.trunc(Number(f.from)), to: Math.trunc(Number(f.to)) });
  return args;
}

/**
 * @param {Element} root the ribbon root the dialog is placed in
 * @param {(id: string) => Promise<unknown>} apply runs a command id
 * @param {HTMLElement} [opener] gets focus back when the dialog closes
 * @param {Element} [ch] the chrome element with `data-pshow`
 */
export function openShowSetupDialog(root, apply, opener, ch) {
  root.querySelector(".cfd")?.remove();
  const cur = currentSetup(ch);
  const all = cur.from == null;
  const el = document.createElement("div");
  el.className = "cfd";
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  el.setAttribute("aria-label", "Set Up Show");
  el.dataset.testid = "show-setup-dialog";
  const radio = (name, value, label, on, tid) =>
    `<label><input type="radio" name="${name}" value="${value}"${on ? " checked" : ""} data-testid="${tid}">${label}</label>`;
  el.innerHTML = `<div class="cfd-b">
  <h2>Set Up Show</h2>
  <fieldset><legend>Show type</legend>${TYPES.map((t) => radio("nxss-kind", t[0], t[1], cur.kind === t[0], "show-kind-" + t[0])).join("")}</fieldset>
  <fieldset><legend>Show options</legend>
  <label><input type="checkbox" data-k="loop" data-testid="show-loop"${cur.loop || cur.kind === "kiosk" ? " checked" : ""}>Loop continuously until 'Esc'</label>
  <label><input type="checkbox" data-k="noanim" data-testid="show-noanim"${cur.animations ? "" : " checked"}>Show without animation</label></fieldset>
  <fieldset><legend>Show slides</legend>${radio("nxss-range", "all", "All", all, "show-all")}${radio("nxss-range", "range", "From", !all, "show-range")}
  <label>From<input type="number" min="1" max="${cur.count}" step="1" value="${cur.from || 1}" data-k="from" data-testid="show-from"></label>
  <label>To<input type="number" min="1" max="${cur.count}" step="1" value="${cur.to || cur.count}" data-k="to" data-testid="show-to"></label></fieldset>
  <fieldset><legend>Advance slides</legend>${radio("nxss-adv", "manual", "Manually", !cur.timings, "show-manual")}${radio("nxss-adv", "timings", "Using timings, if present", cur.timings, "show-timings")}</fieldset>
  <p class="cfd-e" role="alert" data-e></p>
  <div class="cfd-a"><button type="button" data-a="ok" data-testid="show-ok">OK</button><button type="button" data-a="cancel" data-testid="show-cancel">Cancel</button></div></div>`;
  root.appendChild(el);
  const err = el.querySelector("[data-e]");
  const q = (s) => el.querySelector(s);
  const loop = q('[data-k="loop"]');
  const from = q('[data-k="from"]');
  const to = q('[data-k="to"]');
  // A kiosk always loops (PowerPoint greys the box out ticked); the range boxes only count with From picked.
  const sync = () => {
    const kiosk = q('input[name="nxss-kind"]:checked')?.value === "kiosk";
    if (kiosk) loop.checked = true;
    loop.disabled = kiosk;
    const ranged = q('input[name="nxss-range"]:checked')?.value === "range";
    from.disabled = to.disabled = !ranged;
  };
  sync();
  el.addEventListener("change", sync);
  for (const box of [from, to]) box.addEventListener("focus", () => (q('[data-testid="show-range"]').checked = true, sync()));
  const close = () => {
    el.remove();
    opener?.focus();
  };
  const ok = async () => {
    const args = setupArgs({
      kind: q('input[name="nxss-kind"]:checked')?.value || "speaker",
      loop: loop.checked,
      animations: !q('[data-k="noanim"]').checked,
      timings: q('input[name="nxss-adv"]:checked')?.value === "timings",
      all: q('input[name="nxss-range"]:checked')?.value !== "range",
      from: from.value,
      to: to.value,
    });
    try {
      await apply("slideshow.setup=" + JSON.stringify(args));
    } catch (e) {
      err.textContent = e && e.message ? e.message : String(e);
      return;
    }
    close();
  };
  el.addEventListener("click", (e) => {
    e.stopPropagation();
    const a = e.target.closest?.("[data-a]")?.dataset.a;
    if (a === "cancel") close();
    else if (a === "ok") ok();
  });
  el.addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && e.target.tagName !== "BUTTON") {
      e.preventDefault();
      ok();
    }
  });
  q('input[name="nxss-kind"]:checked').focus();
}
