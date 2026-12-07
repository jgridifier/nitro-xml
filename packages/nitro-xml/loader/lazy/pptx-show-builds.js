// SPDX-License-Identifier: MIT
/**
 * Slide Show build steps (`p:timing` main sequence). Rust parses the timing tree into click steps
 * (`host-slideshow`); this plays them on the slide's shape elements with the Web Animations API,
 * composited properties only (opacity, the `translate`/`scale`/`rotate` longhands, clip-path).
 *
 * Ordering follows PowerPoint: one click plays one step (all its effects at their own start offsets);
 * Back rewinds one step; a shape with an entrance effect is hidden until then, a shape whose first
 * effect is an exit is visible until then. An effect this player cannot draw still takes its end
 * state at its time (entrance shows, exit hides), never stuck or invisible. Original code.
 */
import { splitFrames } from "./pptx-show-transition.js";

const FLY = { 1: "top", 2: "right", 4: "bottom", 8: "left", 3: "right", 6: "right", 9: "left", 12: "left" };
const OPP = { top: "bottom", bottom: "top", left: "right", right: "left" };
const INSET = { top: "100% 0 0 0", right: "0 0 0 100%", bottom: "0 0 100% 0", left: "0 100% 0 0" };
const BIT = { top: 1, right: 2, bottom: 4, left: 8 };
const SPLIT_IN = { 21: [true, true], 26: [false, true], 5: [false, false], 10: [true, false], 37: [true, false], 42: [false, false] };
const DEFAULT_MS = 500;
const FLOAT_PX = 60;

const keyOf = (fx, para) => fx.spid + (para == null ? "" : `:${para}`);
const isVis = (f) => ({ visibility: "visible", ...f });

/** Entrance keyframes for `fx` (exits reverse them). `geom` measures a fly distance from an edge. */
function entrance(fx, geom) {
  const sub = fx.sub;
  switch (fx.preset) {
    case 10:
    case 29:
      return [{ opacity: 0 }, { opacity: 1 }];
    case 2:
    case 7:
    case 51: {
      const edge = FLY[sub] || (fx.preset === 51 ? "right" : "bottom");
      const [dx, dy] = geom(edge);
      return [{ translate: `${dx}px ${dy}px` }, { translate: "0px 0px" }];
    }
    case 22: {
      const edge = FLY[sub] || "bottom";
      return [{ clipPath: `inset(${INSET[OPP[edge]]})` }, { clipPath: "inset(0 0 0 0)" }];
    }
    case 16: {
      const [vert, inward] = SPLIT_IN[sub] || [true, false];
      return splitFrames(vert, inward);
    }
    case 23:
      return [{ scale: "0" }, { scale: "1" }];
    case 53:
      return [{ scale: "0.2", opacity: 0 }, { scale: "1", opacity: 1 }];
    case 42:
    case 30:
      return [{ translate: `0px ${FLOAT_PX}px`, opacity: 0 }, { translate: "0px 0px", opacity: 1 }];
    case 47:
      return [{ translate: `0px -${FLOAT_PX}px`, opacity: 0 }, { translate: "0px 0px", opacity: 1 }];
    default:
      return null;
  }
}

/** Frames for an effect, or null when it only changes visibility. */
function frames(fx, geom, reduced) {
  if (fx.cls === "emph") {
    if (reduced) return null;
    if (fx.preset === 26) return { kf: [{ scale: "1" }, { scale: "1.1" }, { scale: "1" }], keep: false };
    if (fx.preset === 8 && fx.rot != null) return { kf: [{ rotate: "0deg" }, { rotate: `${fx.rot}deg` }], keep: { rotate: fx.rot } };
    if (fx.preset === 6 && fx.scale) {
      const [sx, sy] = fx.scale;
      return { kf: [{ scale: "1 1" }, { scale: `${sx} ${sy}` }], keep: { scale: [sx, sy] } };
    }
    return null;
  }
  if (reduced || fx.preset === 1) return null;
  let kf = entrance(fx, geom);
  if (!kf) kf = [{ opacity: 0 }, { opacity: 1 }]; // unknown effect: a plain fade at its time
  if (fx.cls === "exit") {
    // Wipe out conceals from the named edge, so it plays the opposite edge's entrance backwards.
    if (fx.preset === 22) kf = entrance({ ...fx, sub: BIT[OPP[FLY[fx.sub] || "bottom"]] }, geom);
    kf = [...kf].reverse();
  }
  return { kf, keep: false };
}

/**
 * @param {() => Element|null} root slide element (re-read on every call: the paint may be replaced)
 * @param {{steps:object[], targets:Record<string,string>}} model
 * @param {{reduced:boolean, debug:(s:string)=>void}} o
 */
export function createBuilds(root, model, o) {
  const steps = model.steps;
  const noted = new Set();
  const note = (s) => {
    if (!noted.has(s)) {
      noted.add(s);
      o.debug(s);
    }
  };
  /** Elements an effect targets now (paragraphs for text builds). */
  const elsOf = (fx) => {
    const r = root();
    const id = model.targets[fx.spid];
    if (!r || !id) {
      note(`build target spid ${fx.spid} has no painted shape; its effect is skipped`);
      return [];
    }
    const el = r.querySelector(`[data-element-id="${CSS.escape(id)}"]`);
    if (!el) {
      note(`build target spid ${fx.spid} is not in the slide DOM; its effect is skipped`);
      return [];
    }
    if (!fx.para) return [el];
    const ps = [...el.querySelectorAll("p.pptxv-para")].slice(fx.para[0], fx.para[1] + 1);
    if (!ps.length) note(`build paragraph ${fx.para[0]}-${fx.para[1]} of spid ${fx.spid} not found; whole shape used`);
    return ps.length ? ps : [el];
  };
  const keysOf = (fx) => (fx.para ? Array.from({ length: fx.para[1] - fx.para[0] + 1 }, (_, i) => keyOf(fx, fx.para[0] + i)) : [keyOf(fx)]);
  // Initial visibility per key: hidden iff the first effect that touches it is an entrance.
  const first = new Map();
  for (const s of steps) for (const fx of s.fx) for (const k of keysOf(fx)) if (!first.has(k)) first.set(k, fx.cls);
  for (const s of steps) for (const fx of s.fx) if (fx.cls !== "entr" && fx.cls !== "exit" && fx.cls !== "emph") note(`effect class "${fx.cls}" (preset ${fx.preset}) is not played; the shape stays as is`);

  let idx = 0;
  let running = [];
  let doneP = Promise.resolve();
  let played = 0;
  const unsupportedNoted = (fx) => {
    const known = fx.cls === "emph" ? [6, 8, 26] : fx.cls === "entr" || fx.cls === "exit" ? [1, 2, 7, 10, 16, 22, 23, 29, 30, 42, 47, 51, 53] : [];
    if (!known.includes(fx.preset)) note(`${fx.cls} preset ${fx.preset} is not drawn; ${fx.cls === "emph" ? "no change" : "fade at its time"}`);
  };

  /** Put every target in the state after `k` completed steps (no animation). */
  function settle(k) {
    for (const a of running) a.cancel();
    running = [];
    const vis = new Map();
    const rot = new Map();
    const scl = new Map();
    for (const [key, cls] of first) vis.set(key, cls !== "entr");
    for (let i = 0; i < k; i++) {
      for (const fx of steps[i].fx) {
        for (const key of keysOf(fx)) {
          if (fx.cls === "entr") vis.set(key, true);
          else if (fx.cls === "exit") vis.set(key, false);
          else if (fx.cls === "emph") {
            const f = frames(fx, () => [0, 0], o.reduced);
            if (f && f.keep && f.keep.rotate != null) rot.set(key, (rot.get(key) || 0) + f.keep.rotate);
            if (f && f.keep && f.keep.scale) {
              const p = scl.get(key) || [1, 1];
              scl.set(key, [p[0] * f.keep.scale[0], p[1] * f.keep.scale[1]]);
            }
          }
        }
      }
    }
    for (const s of steps) {
      for (const fx of s.fx) {
        const els = elsOf(fx);
        const keys = keysOf(fx);
        els.forEach((el, i) => {
          const key = keys[Math.min(i, keys.length - 1)];
          el.style.visibility = vis.get(key) ? "" : "hidden";
          if (rot.has(key)) el.style.rotate = `${rot.get(key)}deg`;
          else el.style.removeProperty("rotate");
          if (scl.has(key)) el.style.scale = scl.get(key).join(" ");
          else el.style.removeProperty("scale");
        });
      }
    }
  }

  function geomFor(el) {
    return (edge) => {
      const r = root();
      const sr = r.getBoundingClientRect();
      const b = el.getBoundingClientRect();
      const k = sr.width / r.offsetWidth;
      if (edge === "left") return [-(b.right - sr.left) / k, 0];
      if (edge === "right") return [(sr.right - b.left) / k, 0];
      if (edge === "top") return [0, -(b.bottom - sr.top) / k];
      return [0, (sr.bottom - b.top) / k];
    };
  }

  function start(k) {
    running = [];
    for (const fx of steps[k].fx) {
      unsupportedNoted(fx);
      for (const el of elsOf(fx)) {
        const f = frames(fx, geomFor(el), o.reduced);
        const dur = fx.dur || (fx.preset === 1 ? 0 : DEFAULT_MS);
        const exit = fx.cls === "exit";
        const hid = { visibility: "hidden" };
        const vis = { visibility: "visible" };
        const kf = f ? f.kf.map((x) => (fx.cls === "emph" ? x : isVis(x))) : exit ? [vis, hid] : [hid, vis];
        const a = el.animate(kf, { duration: f ? Math.max(1, dur) : 1, delay: fx.start, easing: "ease", fill: "both" });
        running.push(a);
      }
    }
    const mine = running.slice();
    played = mine.length;
    doneP = Promise.all(mine.map((a) => a.finished)).then(
      () => {
        // Only commit if nothing else rewound or replaced this step meanwhile.
        if (running.length === mine.length && running.every((a, i) => a === mine[i])) settle(idx);
      },
      (x) => {
        if (!x || x.name !== "AbortError") throw x;
      },
    );
    return doneP;
  }

  const api = {
    get count() {
      return steps.length;
    },
    get index() {
      return idx;
    },
    get busy() {
      return running.length > 0;
    },
    hasNext: () => idx < steps.length,
    /** Play the next step; resolves when it has finished. */
    next() {
      if (idx >= steps.length) return Promise.resolve();
      return start(idx++);
    },
    /** Jump a running step to its end state. */
    finish() {
      if (!running.length) return;
      for (const a of running) a.finish();
      settle(idx);
    },
    /** Undo one step instantly (Back). */
    back() {
      idx = Math.max(0, idx - 1);
      settle(idx);
    },
    /** Set the state after `k` steps (all of them when omitted). */
    jump(k = steps.length) {
      idx = Math.max(0, Math.min(steps.length, k));
      settle(idx);
    },
    /** Re-apply the current state after the paint was replaced. */
    sync() {
      // A step in flight whose shapes were swapped out lost its animations with them: take its end state now,
      // so the step is over for the next key as well as for the eye (it would otherwise stay "busy" unseen).
      if (!running.length || running.some((a) => !a.effect.target.isConnected)) settle(idx);
    },
    /** Animations the last played step started. */
    get played() {
      return played;
    },
    /** Remove every inline build style (the show ended; the editor shows the slide as authored). */
    clear() {
      for (const a of running) a.cancel();
      running = [];
      for (const st of steps) for (const fx of st.fx) for (const el of elsOf(fx)) for (const p of ["visibility", "rotate", "scale"]) el.style.removeProperty(p);
    },
    firstStepAuto: () => steps.length > 0 && steps[0].auto,
    get done() {
      return doneP;
    },
  };
  settle(0);
  return api;
}
