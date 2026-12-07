// SPDX-License-Identifier: MIT
/**
 * Slide Show transitions: a transition model from Rust (`host-slideshow`) becomes two stacked layers
 * (the outgoing and the incoming slide, DOM snapshots of the same paint) animated with the Web
 * Animations API. Only composited properties move: opacity, transform and clip-path. Direction
 * tokens follow upstream ooxml (`slide-transition-css`): push and cover/uncover name the motion, wipe
 * names the opposite edge. Original code, not a port.
 *
 * Unsupported types play a cross-fade and are listed in `plan().unsupported` (the player reports them
 * as a debug note). Morph is a cross-fade by design.
 */
const V = { l: [-1, 0], r: [1, 0], u: [0, -1], d: [0, 1], lu: [-1, -1], ld: [-1, 1], ru: [1, -1], rd: [1, 1] };
const EASE = "ease";
const REDUCED_FADE_MS = 150;
const tx = (x, y) => `translate(${x * 100}%,${y * 100}%)`;
const pct = (n) => `${+(n * 100).toFixed(3)}%`;
const poly = (pts) => `polygon(${pts.map(([x, y]) => `${pct(x)} ${pct(y)}`).join(",")})`;
const S = 10;
const steps = (f) => Array.from({ length: S + 1 }, (_, i) => f(i / S));
const clamp01 = (n) => Math.max(0, Math.min(1, n));

/** Types drawn faithfully, approximated by a close effect, and everything else (cross-fade + debug note). */
export const APPROX = new Set(["dissolve", "comb", "pull", "doors", "window", "pan", "newsflash", "morph", "random", "reveal", "flash", "vortex"]);

// Seeded so a deck's random bars look the same every time it is shown.
function rng(seed) {
  let s = seed >>> 0 || 1;
  return () => ((s = (Math.imul(s, 1664525) + 1013904223) >>> 0) / 4294967296);
}

/** Bars growing one band at a time; `starts[i]` in [0,1) staggers them (blinds: all 0, random bars: spread). */
function bars(n, columns, starts) {
  const span = 1 - Math.max(...starts) || 1;
  return steps((t) => {
    const pts = [];
    for (let i = 0; i < n; i++) {
      const a = i / n;
      const b = (i + 1) / n;
      const e = clamp01((t - starts[i]) / span);
      if (columns) pts.push([a, 0], [a, e], [b, e], [b, 0]);
      else pts.push([0, a], [e, a], [e, b], [0, b]);
    }
    return { clipPath: poly(pts) };
  });
}

/** Clockwise sweep from 12 o'clock (wheel) or opening both ways from the top (wedge). */
function sweep(wedge) {
  const N = 48;
  return steps((t) => {
    const total = t * 360;
    const pts = [[0.5, 0.5]];
    for (let k = 0; k <= N; k++) {
      const a = (wedge ? -total / 2 + (k / N) * total : (k / N) * total) * (Math.PI / 180);
      pts.push([0.5 + 1.5 * Math.sin(a), 0.5 - 1.5 * Math.cos(a)]);
    }
    return { clipPath: poly(pts) };
  });
}

function plusFrames() {
  return steps((t) => {
    const a = 0.5 * t * t;
    const b = 0.5 * t;
    const c = 0.5;
    return {
      clipPath: poly([[c - a, c - b], [c + a, c - b], [c + a, c - a], [c + b, c - a], [c + b, c + a], [c + a, c + a], [c + a, c + b], [c - a, c + b], [c - a, c + a], [c - b, c + a], [c - b, c - a], [c - a, c - a]]),
    };
  });
}

/** Split frames: bands open from the centre (`inward` false) or grow from both edges toward it. `vert` is a vertical divider. */
export function splitFrames(vert, inward) {
  if (!inward) return [{ clipPath: `inset(${vert ? "0% 50% 0% 50%" : "50% 0% 50% 0%"})` }, { clipPath: "inset(0%)" }];
  // One polygon of two bands (same vertex count at every sample, so it interpolates).
  return steps((t) => {
    const a = t * 0.5;
    return {
      clipPath: vert
        ? poly([[0, 0], [a, 0], [a, 1], [1 - a, 1], [1 - a, 0], [1, 0], [1, 1], [0, 1]])
        : poly([[0, 0], [0, a], [1, a], [1, 1 - a], [0, 1 - a], [0, 0], [1, 0], [1, 1]]),
    };
  });
}

const fade = (dur) => ({ dur, old: [{ opacity: 1 }, { opacity: 0 }], neu: null, oldTop: true });

/**
 * Resolve a transition to layer keyframes.
 * @returns {{dur:number, old:object[]|null, neu:object[]|null, oldTop:boolean, bg?:string, unsupported?:string, approx?:string}}
 */
export function plan(t, reduced, random = Math.random) {
  if (!t || t.type === "none" || t.type === "cut") return { dur: 0, old: null, neu: null, oldTop: false };
  if (reduced) return fade(REDUCED_FADE_MS);
  const d = t.durMs;
  const dir = t.dir;
  const v = V[dir] || V.l;
  const vert = (t.orient || dir) === "vert";
  let type = t.type;
  if (type === "random") type = ["fade", "push", "wipe", "split", "randomBar", "blinds", "circle", "diamond", "cover", "zoom"][Math.floor(random() * 10)];
  const out = (o) => ({ dur: d, oldTop: false, old: null, neu: null, ...o, ...(type !== t.type || APPROX.has(t.type) ? { approx: t.type } : {}) });
  switch (type) {
    case "fade":
    case "dissolve":
    case "morph":
      if (t.thruBlk) return out({ bg: "#000", oldTop: false, old: [{ opacity: 1 }, { opacity: 0, offset: 0.5 }, { opacity: 0 }], neu: [{ opacity: 0 }, { opacity: 0, offset: 0.5 }, { opacity: 1 }] });
      return out({ ...fade(d) });
    case "push":
    case "pan":
      return out({ old: [{ transform: "none" }, { transform: tx(-v[0], -v[1]) }], neu: [{ transform: tx(v[0], v[1]) }, { transform: "none" }] });
    case "wipe": {
      // The token names the direction of travel; the reveal starts at the opposite edge.
      const from = { l: "0 0 0 100%", r: "0 100% 0 0", u: "100% 0 0 0", d: "0 0 100% 0" }[dir] || "0 0 0 100%";
      return out({ neu: [{ clipPath: `inset(${from})` }, { clipPath: "inset(0 0 0 0)" }] });
    }
    case "cover":
      return out({ neu: [{ transform: tx(v[0], v[1]) }, { transform: "none" }] });
    case "uncover":
    case "pull":
    case "reveal":
      return out({ oldTop: true, bg: t.thruBlk ? "#000" : undefined, old: [{ transform: "none" }, { transform: tx(v[0], v[1]) }] });
    case "split":
      return out(t.dir === "in" ? { oldTop: true, old: splitFrames(t.orient === "vert", false).reverse() } : { neu: splitFrames(t.orient === "vert", false) });
    case "doors":
      return out({ neu: splitFrames(true, false) });
    case "window":
      return out({ neu: splitFrames(false, false) });
    case "randomBar": {
      const r = rng(7);
      return out({ neu: bars(24, vert, Array.from({ length: 24 }, () => r() * 0.6)) });
    }
    case "blinds":
    case "comb":
      return out({ neu: bars(8, vert, new Array(8).fill(0)) });
    case "zoom":
      return out(dir === "in" ? { oldTop: true, old: [{ clipPath: "inset(0%)" }, { clipPath: "inset(50%)" }] } : { neu: [{ clipPath: "inset(50%)" }, { clipPath: "inset(0%)" }] });
    case "circle":
      return out({ neu: [{ clipPath: "circle(0% at 50% 50%)" }, { clipPath: "circle(75% at 50% 50%)" }] });
    case "diamond":
      return out({ neu: [{ clipPath: poly([[0.5, 0.5], [0.5, 0.5], [0.5, 0.5], [0.5, 0.5]]) }, { clipPath: poly([[0.5, -0.5], [1.5, 0.5], [0.5, 1.5], [-0.5, 0.5]]) }] });
    case "plus":
      return out({ neu: plusFrames() });
    case "wheel":
      return out({ neu: sweep(false) });
    case "wedge":
      return out({ neu: sweep(true) });
    case "newsflash":
      return out({ neu: [{ transform: "rotate(-540deg) scale(0)", opacity: 0 }, { transform: "none", opacity: 1 }] });
    case "vortex":
      return out({ neu: [{ transform: "scale(.2) rotate(-120deg)", opacity: 0 }, { transform: "none", opacity: 1 }] });
    case "flash":
      return out({ bg: "#fff", old: [{ opacity: 1 }, { opacity: 0, offset: 0.4 }, { opacity: 0 }], neu: [{ opacity: 0 }, { opacity: 0, offset: 0.4 }, { opacity: 1 }] });
    default:
      return { ...fade(d), unsupported: t.type };
  }
}

/**
 * Animate two layers inside `box` (a clipped, same-size container). Resolves when both are done or
 * `finish()` ran. `result.states` is the play state of every animation at the end.
 */
export function play(box, oldLayer, newLayer, p) {
  if (p.bg) box.style.background = p.bg;
  oldLayer.style.zIndex = p.oldTop ? "2" : "1";
  newLayer.style.zIndex = p.oldTop ? "1" : "2";
  const opts = { duration: Math.max(1, p.dur), easing: EASE, fill: "both" };
  const anims = [];
  if (p.old) anims.push(oldLayer.animate(p.old, opts));
  if (p.neu) anims.push(newLayer.animate(p.neu, opts));
  const states = [];
  let done;
  const finished = new Promise((r) => (done = r));
  const end = () => {
    if (done === null) return;
    done();
    done = null;
  };
  Promise.all(anims.map((a) => a.finished)).then(
    () => {
      states.push(...anims.map((a) => a.playState));
      end();
    },
    (x) => {
      // Only our own cancel() (container removed) is an expected rejection.
      if (!x || x.name !== "AbortError") throw x;
      end();
    },
  );
  if (!anims.length) end();
  return {
    finished,
    states,
    count: anims.length,
    finish() {
      for (const a of anims) if (a.playState !== "finished") a.finish();
    },
    cancel() {
      for (const a of anims) a.cancel();
    },
  };
}
