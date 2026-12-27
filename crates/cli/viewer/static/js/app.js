// What the page knows, and the operations on it. The panels and the 3D view both read this object.

import { api } from "./api.js";
import { Renderer, planeOf } from "./renderer.js";
import { stickOf, across, cutAlong } from "./stick.js";
import { Camera } from "./camera.js";
import { raycast } from "./bvh.js";
import { Painter, valueAt } from "./refine.js";
import { blank, setField, clearField, dropFields, arrived, bent, fetchField, solved, study as simulation, inWords } from "./sim.js";
import { faces, anchor, spots } from "./hang.js";
import { wake } from "./pace.js";
import { setTab } from "./tabs.js";
import * as M from "./math.js";

export const PRINT = "print pose"; // shown like a state, but made here from the parts' print matrices
const HUGE = 1_000_000; // triangles: above this a part gets no edge lines and no change highlight
const SCAN = [0.83, 0.85, 0.85];
const PALETTE = ["#7d9cb8", "#c8a65a", "#86a98a", "#bd8583", "#9b90bd", "#66a3a3", "#b58fae", "#a3a56b"];
const REF = [0.56, 0.6, 0.62];
const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);

export const app = {
  status: null, design: null, model: null, offline: false, fatal: null, loading: "",
  parts: [], // in the model's order, then the pieces of split parts
  state: "assembled",
  hidden: new Set(), // parts the person hid
  bared: new Set(), // parts the person shows although the arrangement hides them, until it changes
  selected: null, hovered: null,
  group: null, // the parts of the assembly under the pointer in the list
  focus: null, // a check being looked at: {key, item, parts, at}
  tool: "comment", // or "measure", "gap", null for none
  section: { on: false, axis: 2, at: 0, sign: 1, result: null, busy: false, error: null },
  points: [], // measured points, at most two
  gap: { a: null, b: null, result: null, error: null },
  comments: [], thread: null, showResolved: false, drafts: new Map(), commentsError: null,
  measurements: null,
  exploded: false,
  dev: { on: false, scan: null, side: "scan", part: null, p: 95, range: null, data: null, busy: false, error: null, spot: null },
  sim: blank(), field: null, // simulations, and the result on the model: sim.js
  folds: new Set(), // closed blocks; everything starts open
  composer: null, // {point, normal, part}: where the new comment goes, in the shown arrangement
  xray: false, edges: true, scrollPans: false,
  left: true, right: true,
  changed: new Map(),
  camera: new Camera(),
  renderer: null,
  fps: 0,
};

const listeners = new Set();
let queued = false;
export const onChange = (f) => listeners.add(f);
/** Tells the panels to redraw, once per turn, and asks for a frame. */
export function changed() {
  app.redraw?.();
  if (queued) return;
  queued = true;
  queueMicrotask(() => { queued = false; for (const f of listeners) f(); });
}

// ---------- parts ----------

export const part = (name) => app.parts.find((p) => p.name === name);
export const stateInfo = (name) => app.model?.states.find((s) => s.name === name);
export const stateNames = () => (app.model ? app.model.states.map((s) => s.name) : []);
export const hasPrint = () => app.parts.some((p) => !p.info.ref);
export const wholes = () => app.parts.filter((p) => !p.host);
export const piecesOf = (name) => app.parts.filter((p) => p.host === name);
/** The part a name belongs to: a piece is hidden, commented and checked as its part. */
export const owner = (p) => p.host || p.name;
export const scans = () => app.parts.filter((p) => p.info.scan);
const inPieces = () => app.state === PRINT || app.exploded;

/** Matrices of the print layout: every printed part on the bed, side by side. */
function printLayout() {
  const out = new Map(), rows = [];
  const kept = new Set(app.model?.states[0]?.parts.filter((x) => x.hidden).map((x) => x.part)); // alternatives are not printed unless asked for
  for (const p of app.parts) {
    if (p.info.ref || p.split || !p.pos.length || kept.has(owner(p))) continue;
    if (!p.printBox) {
      const m = p.info.print_matrix, b = M.emptyBox(), q = p.pos;
      for (let i = 0; i < q.length; i += 3) M.grow(b, M.point(m, [q[i], q[i + 1], q[i + 2]]));
      p.printBox = b;
    }
    rows.push(p);
  }
  let x = 0;
  for (const p of rows) {
    const [a, b] = p.printBox, m = [...p.info.print_matrix];
    m[3] += x - a[0]; m[7] -= (a[1] + b[1]) / 2; m[11] -= a[2];
    x += b[0] - a[0] + 8;
    out.set(p.name, m);
  }
  app.shift = new Map();
  for (const p of rows) {
    const m = out.get(p.name), k = p.info.print_matrix;
    m[3] -= (x - 8) / 2;
    app.shift.set(p.name, [m[3] - k[3], m[7] - k[7], m[11] - k[11]]); // from the part's own print coordinates to the row
  }
  return out;
}

/** Where a part sits in an arrangement: `{matrix, hidden}`. */
export function placed(p, state) {
  if (state === PRINT) {
    app.layout ||= printLayout();
    const m = app.layout.get(p.name);
    return { matrix: m || M.IDENTITY, hidden: !m };
  }
  let own = stateInfo(state)?.parts.find((x) => x.part === owner(p)) || { matrix: M.IDENTITY, hidden: false };
  // also the part whose result is on the model stands there, for as long as that is chosen
  if (own.hidden && state === app.state && (app.bared.has(owner(p)) || app.field && !app.field.film && app.field.part === owner(p))) own = { ...own, hidden: false };
  if (!p.host) return p.split && app.exploded ? { matrix: own.matrix, hidden: true } : own;
  if (!app.exploded) return { matrix: own.matrix, hidden: true };
  const away = apart(p);
  return { matrix: M.mat(own.matrix, [1, 0, 0, away[0], 0, 1, 0, away[1], 0, 0, 1, away[2], 0, 0, 0, 1]), hidden: own.hidden };
}

const middle = (b) => M.mul(M.add(b[0], b[1]), 0.5);
/** How far an exploded piece stands from its place in the part. */
function apart(p) {
  const b = part(p.host)?.info.bounds;
  return b && p.info.bounds ? M.mul(M.sub(middle(p.info.bounds), middle(b)), 0.55) : [0, 0, 0];
}

/** Is it in the view now? A film draws its own shots, whatever the person hid in the arrangements. */
export const shown = (p) => (app.anim ? p.alpha > 0 : !app.hidden.has(owner(p)) && !placed(p, app.state).hidden);
/** The same for a whole part, which may stand there in pieces: what the eyes and the hidden count in the list say. */
export const seen = (name) => app.parts.some((p) => owner(p) === name && shown(p));
/** Can it be shown at all? The print pose has no place for what is not printed. */
export const placeable = (name) => !!app.anim || app.state !== PRINT || app.parts.some((p) => owner(p) === name && !placed(p, PRINT).hidden);

export function boxOf(p, matrix = p.goal) {
  const b = M.emptyBox();
  if (p.info.bounds) for (const c of M.corners(p.info.bounds)) M.grow(b, M.point(matrix, c));
  return b;
}
export function visibleBox(list = app.parts.filter(shown)) {
  const b = M.emptyBox();
  for (const p of list) if (p.info.bounds) for (const c of M.corners(boxOf(p))) M.grow(b, c);
  return b[0][0] <= b[1][0] ? b : null;
}

/** How solid a part is when nothing else asks for less: its own colour says it. A scan is there to compare with. */
export const solidity = (p) => (p.info.scan ? 0.4 : Math.max(0.15, p.info.color?.[3] ?? 1));

function goalAlpha(p) {
  if (!shown(p)) return 0;
  if (heatOn()) {
    if (heatPart() === p) return 1;
    return p.info.ref && !p.info.scan ? 0.12 : p.info.scan ? 0 : 0.12;
  }
  if (app.field?.forms) return part(app.field.part) === p ? 1 : 0.12;
  if (app.focus?.hang) return app.focus.hang.parts.has(p.name) ? 1 : 0.1; // whole, so that its lower side reads
  if (app.focus) return app.focus.parts.length && !app.focus.parts.includes(owner(p)) ? 0.1 : app.focus.stick?.cut ? 1 : 0.42; // a cut shows material, so it is whole
  if (app.xray) return 0.34;
  return solidity(p);
}

/** What is drawn and hit for a part: itself, or the form of its lightening that shows now. */
export const shapeOf = (p) => { const f = app.field, n = f?.forms; return n && f.part === p.name ? n[Math.round(f.show * (n.length - 1))] : p; };

/** The heatmap is on the model right now. */
export const heatOn = () => !!app.field?.gpu || app.dev.on && !!app.dev.data && app.state !== PRINT;
/** The part that wears the colours: the scan, or the chosen part once its colours are worked out. */
export const heatPart = () => {
  if (app.field?.gpu) return part(app.field.part);
  const { side, data, scan } = app.dev, own = side === "part" && part(app.dev.part);
  return !data ? null : own && own.fine ? own : part(scan);
};
/** The compared distance at a point of the coloured surface; NaN where the scan does not reach. */
export function distanceAt(hit) {
  if (app.field) return null;
  const p = heatPart(), d = app.dev.data, s = part(app.dev.scan);
  if (hit.part !== p || !s?.tree || hit.tri < 0) return null;
  return valueAt(s, d.values, M.inverse(s.matrix), hit.point, p === s ? Infinity : d.cover_distance || 1, p === s ? null : hit.normal);
}

/** Starts moving parts to where the shown state wants them; `from` names the state just left. */
export function settle(ms = 520, from = null) {
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) ms = 0;
  const now = performance.now();
  for (const p of app.parts) {
    const { matrix, hidden } = placed(p, app.state), alpha = goalAlpha(p);
    if (!p.matrix) { p.matrix = p.goal = matrix; p.alpha = alpha; p.goalAlpha = alpha; continue; }
    const moves = p.goal.some((x, i) => Math.abs(x - matrix[i]) > 1e-9) || !!from && rounds(p, from);
    if (moves) {
      if (p.alpha < 0.01 || hidden) p.move = hidden ? null : { path: () => matrix, start: now, ms: 1 };
      else p.move = { path: route(p, from, matrix), start: now, ms: Math.max(1, ms) };
      p.goal = matrix;
      if (!p.move && !hidden) p.matrix = matrix;
    } else if (!p.move && !hidden) p.matrix = matrix; // it was hidden when it went there
    if (alpha !== p.goalAlpha || p.alpha !== alpha) { p.goalAlpha = alpha; p.fade = { from: p.alpha, start: now, ms: Math.max(1, Math.min(ms, 260)) }; }
  }
  changed();
}

/** Between the states a part turns by the angle that is written, also when that is whole turns. */
function rounds(p, from) {
  const a = stateInfo(from), b = stateInfo(app.state), of = (s) => s.moves.filter((v) => v.kind === "move" && v.part === p.name);
  return !!a && !!b && !p.host && M.turnsRound(of(a), of(b));
}

function route(p, from, matrix) {
  const a = from && stateInfo(from), b = stateInfo(app.state);
  if (a && b && !p.host) {
    const of = (s) => s.moves.filter((v) => v.kind === "move" && v.part === p.name), path = M.playPath(of(a), of(b));
    if (M.close(path(0), p.matrix) && M.close(path(1), matrix)) return path;
  }
  return M.motion(p.matrix, matrix); // interrupted, or not a move between states
}

/** Moves the running animations on; true while something still moves. */
export function advance(now) {
  let busy = false;
  for (const p of app.parts) {
    if (p.move) {
      const x = M.clamp((now - p.move.start) / p.move.ms, 0, 1);
      p.matrix = x === 1 ? p.goal : p.move.path(x * x * (3 - 2 * x));
      if (x === 1) p.move = null;
      busy = true;
    }
    if (p.fade) {
      const x = M.clamp((now - p.fade.start) / p.fade.ms, 0, 1);
      p.alpha = M.mix(p.fade.from, p.goalAlpha, x);
      if (x === 1) p.fade = null;
      busy = true;
    }
    if (p.glow) {
      const t = (now - p.glow) / 1000;
      p.flash = t < 1.2 ? 1 : Math.max(0, 1 - (t - 1.2) / 1.4);
      if (!p.flash) p.glow = 0;
      busy = true;
    }
  }
  return busy;
}

// ---------- loading ----------

class Workers {
  constructor(n) { this.idle = Array.from({ length: n }, () => null); this.queue = []; this.wait = new Map(); this.next = 1; }
  run(data, give, done) {
    const id = this.next++;
    this.wait.set(id, done);
    this.queue.push([{ ...data, id }, give]);
    this.pump();
  }
  pump() {
    while (this.queue.length && this.idle.length) {
      const w = this.idle.pop() || this.make();
      const [data, give] = this.queue.shift();
      w.job = data.id;
      w.postMessage(data, give);
    }
  }
  make() {
    const w = new Worker(new URL("./mesh-worker.js", import.meta.url), { type: "module" });
    const free = () => { this.wait.delete(w.job); this.idle.push(w); this.pump(); };
    w.onmessage = ({ data }) => { this.wait.get(data.id)?.(data); if (data.last) free(); };
    w.onerror = (e) => { console.error("mesh worker", e.message); free(); };
    return w;
  }
}
const workers = new Workers(Math.min(4, Math.max(1, (navigator.hardwareConcurrency || 4) - 2)));

function take(p, buf) {
  const h = new DataView(buf), V = h.getUint32(8, true), T = h.getUint32(12, true);
  p.buf = buf;
  p.T = T;
  p.pos = new Float32Array(buf, 44, 3 * V);
  p.idx = new Uint32Array(buf, 44 + 12 * V, 3 * T);
  p.src = new Uint32Array(buf, 44 + 12 * (V + T), T);
}

/** `grown`: the shape comes out of a lightening. */
export function makePart(info, buf, old, grown = false) {
  const p = { name: info.name, info, grown, etag: info.mesh.etag, tree: null, lines: null, open: false, flash: 0, glow: 0, matrix: null, alpha: 0, goalAlpha: 0 };
  take(p, buf);
  p.gpu = app.renderer.upload(p.pos, p.idx);
  if (!p.T) return p;
  const noisy = info.scan && p.T > 20000; // creases of a raw scan are noise, not shape
  const huge = p.T > HUGE;
  // A huge mesh is lent to the worker instead of being copied; until it returns the part cannot be picked.
  const before = !huge && old?.tree && old.T <= HUGE ? { buf: old.buf, tree: old.tree } : null;
  workers.run({ buf, keep: huge, wantEdges: !huge && !noisy, grown, old: before }, huge ? [buf] : [], (r) => {
    if (r.buf) take(p, r.buf);
    if (r.tree) p.tree = r.tree;
    if (r.lines) { p.lines = r.lines; p.open = r.lines.open > 0; app.renderer.uploadLines(p.gpu, r.lines); r.lines.data = null; }
    if (huge || info.scan) p.open = true; // a scan is a surface, not material: its cut stays unfilled, the outline still shows
    if (r.changed?.length) { app.renderer.uploadFlash(p.gpu, r.changed); p.glow = performance.now(); p.flash = 1; }
    if (p.dead) app.renderer.free(p.gpu);
    changed();
  });
  if (huge) { p.pos = new Float32Array(0); p.idx = new Uint32Array(0); }
  return p;
}

/** Uploads everything again after the browser dropped the graphics context. */
export function restore() {
  app.renderer.setup();
  const shown_ = app.field; dropFields(); clearField();
  for (const p of app.parts) {
    if (!p.pos.length) continue;
    p.gpu = app.renderer.upload(p.pos, p.idx); p.fine = null;
    if (p.T <= HUGE) workers.run({ buf: p.buf, keep: false, wantEdges: !(p.info.scan && p.T > 20000), grown: p.grown, old: null }, [], (r) => { if (r.lines) { app.renderer.uploadLines(p.gpu, r.lines); r.lines.data = null; } changed(); });
  }
  if (shown_ && !shown_.film) setField(shown_.setup, shown_.kind);
  if (app.dev.on) compare();
  changed();
}

let running = false, again = false;

/** Fetches the design, and the meshes that changed; swaps them in together. */
export async function load() {
  if (running) { again = true; return; }
  running = true;
  try {
    do {
      again = false;
      try { await loadOnce(); app.fatal = null; } catch (e) {
        if (e.code === "moved") { again = true; await new Promise((r) => setTimeout(r, 60)); }
        else if (e.code !== "offline") { app.fatal = e.message; console.error(e); }
      }
    } while (again);
  } finally { running = false; app.loading = ""; changed(); }
}

async function loadOnce() {
  const design = await api.design();
  const first = !app.model;
  app.design = design;
  if (!design.model) { changed(); return; }
  if (app.model && design.model.revision === app.model.revision) { changed(); return; }
  const model = design.model;
  // Pieces travel with the parts; only `host` tells them apart. Their area is not reported.
  model.units = [...model.parts, ...(model.pieces || []).map((q, k) => ({ ...q, index_in: k, host: q.part, ref: false, scan: false, dimension: 3, color: model.parts[q.part_index]?.color ?? null, index: null }))];
  const fresh = model.units.filter((i) => part(i.name)?.etag !== i.mesh.etag);
  const bytes = fresh.reduce((n, i) => n + i.mesh.bytes, 0);
  app.loading = bytes > 2e6 ? `Loading ${(bytes / 1e6).toFixed(0)} MB of geometry` : first ? "Loading the model" : "";
  app.got = [0, bytes || 1];
  if (app.loading) { wake(); changed(); }
  const got = new Map(await Promise.all(fresh.map(async (i) => { const m = await api.mesh(i, model.revision); app.got[0] += i.mesh.bytes; return [i.name, m]; })));

  const old = new Map(app.parts.map((p) => [p.name, p])), names = [];
  const previous = app.field?.film ? null : app.field;
  dropFields(); clearField();
  app.model = model;
  app.layout = null;
  app.parts = model.units.map((info, i) => {
    const was = old.get(info.name);
    let p = was;
    if (got.has(info.name)) {
      p = makePart(info, got.get(info.name), was, model.fields.some((e) => e.solver === "lighten" && e.part === info.name && e.status === "solved" && e.mode !== "suggest"));
      if (was) {
        Object.assign(p, { matrix: was.matrix, goal: was.goal, alpha: was.alpha, goalAlpha: was.goalAlpha, move: was.move, fade: was.fade });
        was.dead = true; app.renderer.free(was.gpu); if (was.fine) app.renderer.freeFine(was.fine);
      } else if (!first) { p.gpu.flash = p.gpu.vao; p.gpu.nFlash = p.gpu.count; p.glow = performance.now(); p.flash = 1; }
      if (!first) names.push(info.host || info.name);
    }
    old.delete(info.name);
    p.info = info;
    p.printBox = null;
    p.host = info.host || null;
    p.split = !p.host && model.units.some((u) => u.host === info.name);
    const at = p.host ? info.part_index : i;
    p.color = info.color ? info.color.slice(0, 3) : info.scan ? SCAN : info.ref ? REF : rgb(PALETTE[at % PALETTE.length]);
    if (p.host) p.color = p.color.map((c) => M.clamp(c * (info.index_in % 2 ? 0.86 : 1.08), 0, 1));
    return p;
  });
  for (const p of old.values()) { p.dead = true; app.renderer.free(p.gpu); if (p.fine) app.renderer.freeFine(p.fine); }
  app.changed = new Map(names.map((n) => [n, model.revision]));
  if (app.state !== PRINT && !stateInfo(app.state)) app.state = "assembled";
  if (app.selected && !part(app.selected)) app.selected = null;
  if (app.focus) { // the numbers behind the focused check are new: find it again or leave it
    const f = app.focus; app.focus = null;
    const next = findings().find((x) => x.key === f.key) || f.hang && findings().find((x) => x.message === f.item.message && x.state === f.item.state); // its limit may have been rewritten
    if (next && next.status !== "pass" && next.status !== "waiting") { focusFinding(next, false); if (app.focus && f.before) app.focus.before = f.before; }
    else if (next?.status === "pass" && f.hang) { // nothing left to see from under the bed
      app.focus = f; leaveFocus(true);
      app.toast?.(`Passes now: ${next.message}`);
    }
  }
  app.points = [];
  if (!app.parts.some((p) => p.host)) app.exploded = false;
  settle(first ? 0 : 300);
  if (first) app.onFirstModel?.();
  if (previous && !app.field) setField(previous.setup, previous.kind);
  arrived();
  if (app.dev.on) compare();
  if (app.gap.a && app.gap.b) measureGap();
  outline();
  api.measurements().then((m) => { app.measurements = m; changed(); }).catch(() => {});
  changed();
}

let commentsTicket = 0;
export async function loadComments() {
  const mine = ++commentsTicket;
  try {
    const r = await api.comments();
    if (mine !== commentsTicket) return; // a later request knows more
    app.comments = r.comments;
    app.commentsError = null;
    if (app.thread && !r.comments.some((c) => c.id === app.thread)) app.thread = null;
  } catch (e) { if (e.code !== "offline") app.commentsError = e.message; }
  changed();
}

// ---------- looking ----------

/** True if every shown part lies inside the view, where the parts are heading. */
const inView = () => app.parts.filter(shown).every((p) => M.corners(boxOf(p)).every((c) => {
  const [x, y] = app.camera.project(c);
  return x >= 0 && y >= 0 && x <= app.camera.w && y <= app.camera.h;
}));

export function setState(name, ms) {
  app.stopFilm?.();
  if (name === app.state || (name !== PRINT && !stateInfo(name))) return;
  clearField();
  const whole = inView(), from = app.state;
  app.state = name;
  app.bared.clear();
  app.points = [];
  app.composer = null;
  const under = app.focus?.hang && app.focus.state !== name && app.focus.before; // from under the bed back to where the person was
  if (app.focus && app.focus.state !== name) app.focus = null;
  settle(ms, from);
  if (app.dev.on && name !== PRINT) compare();
  if (under) app.camera.go({ ...under }, 420);
  else if (whole && !inView()) fit(undefined, 520); // someone looking at the whole model keeps seeing all of it
  app.gap.result = null;
  if (app.gap.a && app.gap.b) measureGap();
  outline();
}

/** Hides or shows parts. In a film this holds the picture and lasts until the film goes on. */
function veil(names, on) {
  app.pauseFilm?.();
  for (const n of names) {
    if (app.anim) app.anim.eyes.set(n, on);
    else if (on) { app.hidden.add(n); app.bared.delete(n); }
    else { app.hidden.delete(n); if (!seen(n)) app.bared.add(n); }
  }
  if (app.anim) changed(); else { settle(160); outline(); }
}
export const hide = (name, on = seen(name)) => veil([name], on);
/** Shows or hides the parts of an assembly. */
export const hideGroup = veil;
/** Brings the parts of an assembly into view, from where the camera looks. */
export function frame(names) {
  const all = names.map(part).filter((p) => p?.info.bounds), seen = all.filter(shown), list = seen.length ? seen : all;
  if (!list.length) return;
  app.pauseFilm?.();
  app.camera.go(app.camera.framing(list.flatMap((p) => M.corners(p.info.bounds).map((c) => M.point(p.goal || p.matrix, c)))), 420);
  changed();
}
/** Hidden parts as the arrangement has them, without what the person did to them. */
export function asMade() {
  app.hidden.clear(); app.bared.clear(); app.anim?.eyes?.clear();
  veil([], false);
}
/** Only this part, or only the parts of this assembly; a second time goes back to the arrangement as it is made. */
export function isolate(...names) {
  const others = wholes().filter((p) => !names.includes(p.name)).map((p) => p.name);
  if (names.every(seen) && !others.some(seen)) asMade();
  else { veil(others, true); veil(names, false); }
}
export function explode(on = !app.exploded) {
  const whole = inView();
  app.exploded = on;
  settle(300);
  if (whole && !inView()) fit(undefined, 300);
  outline();
}
export const hideAll = () => veil(wholes().map((p) => p.name), true);
export const showAll = () => veil(wholes().map((p) => p.name).filter(placeable), false);

export function fit(view, ms) {
  const box = visibleBox();
  const to = app.camera.framing(box ? app.parts.filter(shown).flatMap((p) => (p.info.bounds ? M.corners(p.info.bounds).map((c) => M.point(p.goal, c)) : [])) : [], view?.[0], view?.[1]);
  app.camera.go(to, ms);
  changed();
}

/** All checks that the model gives, worst first. */
export function findings() {
  if (!app.model) return [];
  if (app.model.findings) return app.model.findings;
  const rank = { fail: 0, unknown: 1, waiting: 2, pass: 3 };
  const checks = app.model.checks.map((c) => ({
    ...c, detail: inWords(c), raw: c.detail, sort: c.kind, kind: "check", key: `check:${c.message}:${c.state}:${c.condition}`,
    // waits for a simulation: nothing is wrong and nothing is in doubt
    status: c.not_simulated ? "waiting" : c.status,
  }));
  return app.model.findings = checks.sort((a, b) => rank[a.status] - rank[b.status] || !!b.study - !!a.study); // those from simulations before the many small ones
}

/** Goes to what a check is about; `setup` picks one of its simulations. */
export function focusFinding(item, fly = true, setup = null) {
  app.stopFilm?.();
  if (fly) setTab("checks"); // a person asked for it
  // what needs supports is shown the way it is printed
  const hangs = (item.hangs || []).filter((h) => part(h.part) && !placed(part(h.part), PRINT).hidden), to = hangs.length ? PRINT : item.state;
  const back = hangs.length && app.focus?.before || { ...(app.camera.move?.to || app.camera.get()), state: app.state };
  if (to !== app.state) setState(to);
  if (app.dev.on) setHeat(false);
  const kind = { safety: "strength", stress: "stress", deflection: "movement", bend: "movement", displacement: "movement" }[item.function];
  // one that waits for its simulation opens the same place, which says so
  const study = setup || item.setup || item.study;
  if (study && app.model.fields.some((f) => f.setup === study)) setField(study, kind || (/^(thinnest|thickness)/.test(item.raw) && simulation(study)?.kinds?.includes("after") ? "after" : null), true);
  else clearField();
  const known = item.parts.filter((n) => part(n));
  const before = app.focus?.before || (fly ? app.camera.move?.to || app.camera.get() : null);
  app.focus = { key: item.key, item, state: to, parts: known, at: item.at, marks: item.marks || [], before };
  const first = known[0] && part(known[0]), stick = hangs.length || app.field?.setup && kind === "movement" ? null : stickOf(item, first && boxOf(first));
  if (stick) {
    const side = across(stick, app.camera);
    app.focus.stick = { ...stick, side, cut: stick.free ? null : cutAlong(stick, side.d) };
  }
  if (hangs.length) return showHanging(hangs, fly ? back : null);
  app.composer = null;
  for (const n of item.parts) app.hidden.delete(n);
  if (item.at && app.section.on && cutAway(item.at)) app.section.on = false;
  settle(200);
  if (!fly) return;
  const involved = known.map(part);
  const box = visibleBox(involved.length ? involved : undefined);
  if (stick) { // from the side, and so near that the stick is long enough to read
    const long = M.len(M.sub(stick.b, stick.a)), size = involved.length ? Math.min(...involved.map((p) => { const b = boxOf(p); return M.len(M.sub(b[1], b[0])); })) : long;
    const { az, el } = app.focus.stick.side;
    app.camera.go({ target: M.mul(M.add(stick.a, stick.b), 0.5), height: stick.free ? 2 * long + size : Math.max(1.8 * long, Math.min(6.5 * long, 0.85 * size)), az, el }, 700);
  } else if (item.at) {
    const sizes = (involved.length ? involved : app.parts).map((p) => { const b = boxOf(p); return M.len(M.sub(b[1], b[0])); }).filter(Number.isFinite);
    const pts = app.focus.marks.map((m) => m.at), box2 = [item.at, ...pts].reduce(M.grow, M.emptyBox()), span = M.len(M.sub(box2[1], box2[0]));
    app.camera.go({ target: middle(box2), height: span > 1e-3 ? Math.max(1, span * 1.8, Math.min(span * 9, Math.min(...sizes) * 0.85)) : Math.max(4, Math.min(...sizes) * 0.85), ...sideOn(pts) }, 420);
  } else if (box) app.camera.go(app.camera.framing(M.corners(box)), 420);
  // a check of strength is about the weakest spot of the colours: seen from a side where nothing covers it
  if ((kind !== "strength" && kind !== "stress") || !study || !solved(simulation(study))) return;
  const focus = app.focus, see = () => {
    const f = app.field, m = f?.marks?.[0], b = m?.pin && boxOf(part(f.part));
    if (app.focus === focus && b && f.setup === study) faceSpot(M.point(part(f.part).matrix, bent(f, m.pin)), 0.5 * M.len(M.sub(b[1], b[0])), 0);
  };
  Promise.resolve(fetchField(study, kind).wait).then(() => requestAnimationFrame(() => requestAnimationFrame(see)));
}
/** The parts of the focused check on the bed, seen from below: what hangs is coloured, the largest places are numbered. */
function showHanging(hangs, back) {
  const found = new Map(hangs.map((h) => {
    const p = part(h.part), f = faces(p, h);
    app.renderer.uploadHang(p.gpu, f.index);
    return [p.name, f.faces];
  }));
  const { list, more, rest } = spots(hangs);
  const az = back ? sideOf([...found].flatMap(([n, l]) => l.map((f) => [part(n), f]))) : app.camera.az;
  const at = [...found].flatMap(([n, l]) => anchor(l, list.filter((s) => s.part === n), (f) => open(part(n), f, app.camera.axes(az, back ? BELOW : app.camera.el).d) > 0)).sort((a, b) => a.n - b.n);
  app.focus = { ...app.focus, at: null, marks: [], before: back, hang: { parts: found, spots: at, more, rest, on: null } };
  app.composer = null; app.section.on = false;
  for (const h of hangs) app.hidden.delete(owner(part(h.part)));
  settle(520);
  if (!back) return;
  app.camera.go(app.camera.framing(hangs.flatMap((h) => M.corners(boxOf(part(h.part)))), az, BELOW), 520);
}
const BELOW = -38;
/** How much a face of a part looks towards `d`, 0 where the part itself hides it. */
const open = (p, f, d) => { const to = M.turn(M.inverse(p.goal), d), k = M.dot(f.normal, to); return k > 0 && !(p.tree && raycast(p.pos, p.idx, p.tree, M.add(f.at, M.mul(f.normal, 1e-3)), to, 1e-3, Infinity)) ? k : 0; };
/** The side from which, below the bed, most of some faces is seen and not behind the part itself; the side seen now, `az`, if it is about as good. */
function sideOf(list, az = null) {
  const every = Math.ceil(list.length / 240), some = list.filter((_, i) => i % every === 0);
  const seen = (a) => {
    const { d } = app.camera.axes(a, BELOW);
    let s = 0;
    for (const [p, f] of some) s += f.area * open(p, f, d);
    return s;
  };
  const sides = [-45, -135, 45, 135]; // from a corner, so that the depth of the part reads
  return (az === null ? sides : [az, ...sides]).map((a, i) => [a, seen(a) * (az !== null && i === 0 ? 1.5 : 1)]).reduce((a, b) => (b[1] > a[1] * 1.02 ? b : a))[0];
}
/** Goes to one of the numbered places; again, back to the whole part. */
export function lookUnder(n) {
  const g = app.focus?.hang, s = g?.spots.find((x) => x.n === n);
  if (!s) return;
  g.on = g.on === n ? null : n;
  if (!g.on) return focusFinding(app.focus.item);
  const p = part(s.part), m = p.goal, size = M.len(M.sub(...boxOf(p)));
  app.camera.go({ target: M.point(m, s.at), height: M.clamp(M.len(s.size) * 1.6, size * 0.2, size), az: s.normal ? sideOf([[p, { at: s.at, normal: s.normal, area: s.area }]], app.camera.az) : app.camera.az, el: BELOW }, 420);
  changed();
}
/** A direction that shows the line between the marks from the side, if now it is seen end-on. */
function sideOn(pts) {
  const { az, el } = app.camera, line = pts.map((p) => M.sub(p, pts[0])).sort((a, b) => M.len(b) - M.len(a))[0];
  if (!line || M.len(line) < 1e-3) return { az, el };
  const u = M.unit(line), end = (a, e) => Math.abs(M.dot(u, app.camera.axes(a, e).d));
  if (end(az, el) < 0.8) return { az, el };
  return [[az + 45, 30], [az - 45, 30], [az, 12], [az + 90, 12], [az, 60]].map(([a, e]) => ({ az: ((a + 540) % 360) - 180, el: e })).find((v) => end(v.az, v.el) < 0.6) || { az, el };
}
/** Leaves a check; with `back`, returns to the view from before. */
export function leaveFocus(back = false) {
  const f = app.focus;
  if (!f) return;
  app.focus = null;
  if (app.field?.check) clearField();
  if (back === true && f.hang && f.before && f.before.state !== app.state) setState(f.before.state);
  settle(200);
  if (back === true && f.before) app.camera.go(f.before, 380);
}

// ---------- section ----------

export const cut = () => (app.section.on ? { axis: app.section.axis, at: app.section.at, sign: app.section.sign } : app.focus?.stick?.cut || null);
export const cutAway = (p) => { const c = planeOf(app.section); return M.dot(c, p) + c[3] > 1e-6; };
export function sectionRange() {
  const b = visibleBox(), k = app.section.axis;
  return b ? [Math.floor(b[0][k] * 10) / 10, Math.ceil(b[1][k] * 10) / 10] : [0, 1];
}
/** The middle of the model, or of the solid nearest to it if the middle is empty, as in the row of the print pose. */
function startCut(mid) {
  const k = app.section.axis, spans = app.parts.filter((p) => shown(p) && !p.info.scan && p.info.dimension === 3).map((p) => { const b = boxOf(p); return [b[0][k], b[1][k]]; });
  if (!spans.length || spans.some(([a, b]) => a < mid && mid < b)) return mid;
  const [a, b] = spans.sort((p, q) => Math.abs(p[0] + p[1] - 2 * mid) - Math.abs(q[0] + q[1] - 2 * mid))[0];
  return (a + b) / 2;
}
export function setSection(change) {
  const s = app.section, was = s.on;
  Object.assign(s, change);
  if (s.on && (!was || "axis" in change)) { // open the side that faces the viewer, half way through
    const [lo, hi] = sectionRange();
    if (!("at" in change)) s.at = Math.round(startCut((lo + hi) / 2) * 10) / 10;
    s.sign = app.camera.axes().d[s.axis] >= 0 ? 1 : -1;
  }
  outline(); changed();
}

let timer = 0, ticket = 0;
/** Asks the server for the exact outline of the cut, once the plane rests. */
function outline() {
  clearTimeout(timer);
  const s = app.section, mine = ++ticket;
  s.result = null; s.error = null; s.busy = false;
  if (!s.on || !app.model) return;
  const print = app.state === PRINT;
  const list = app.parts.filter((p) => shown(p) && p.info.dimension === 3);
  if (!list.length) return;
  s.busy = true;
  const cutting = (at) => { const o = [0, 0, 0], n = [0, 0, 0]; o[s.axis] = at; n[s.axis] = 1; return [o, n]; };
  timer = setTimeout(async () => {
    try {
      const got = print ? await printCuts(list, s.axis, cutting) : await stateCuts(list, cutting);
      if (mine === ticket) s.result = { parts: got };
    } catch (e) { if (mine === ticket) s.error = e.message; }
    if (mine === ticket) { s.busy = false; changed(); }
  }, 110);
}

async function stateCuts(list, cutting) {
  // Exploded pieces stand where the server does not know them; the whole part answers for its pieces only when closed up.
  const whole = list.filter((p) => !p.host).map((p) => p.name);
  if (!whole.length) return [];
  return (await api.section(...cutting(app.section.at), { state: app.state }, whole)).parts.map((p) => ({ ...p, unit: p.part }));
}

/** On the bed every unit is cut in its own coordinates, then moved to its place in the row. */
async function printCuts(list, axis, cutting) {
  const all = await Promise.all(list.map(async (p) => {
    const by = app.shift.get(p.name), box = boxOf(p);
    if (!by || app.section.at < box[0][axis] || app.section.at > box[1][axis]) return [];
    const r = await api.section(...cutting(app.section.at - by[axis]), { pose: "print" }, owner(p)); // the server knows pieces only by their part
    return r.parts.filter((q) => q.name === p.name).map((q) => ({ ...q, unit: p.name, loops: q.loops.map((l) => l.map((v) => M.add(v, by))) }));
  }));
  return all.flat();
}

// ---------- comparing with a scan ----------

let devTicket = 0, painter = null;
export function setHeat(on) {
  if (on) clearField();
  app.dev.on = on; app.dev.spot = null;
  if (on) { app.focus = null; app.exploded = false; if (app.state === PRINT) setState("assembled"); compare(); } else { devTicket++; painter?.stop(); painter = null; app.dev.busy = false; settle(200); }
  changed();
}
export async function compare(change = {}) {
  const d = Object.assign(app.dev, change), mine = ++devTicket, all = scans();
  painter?.stop(); painter = null;
  if (!all.length) { d.on = false; d.data = null; settle(200); return; }
  if (!all.some((p) => p.name === d.scan)) d.scan = all[0].name;
  const solid = app.parts.filter((p) => !p.host && !p.info.ref && !p.info.scan && p.info.dimension === 3 && !placed(p, app.state).hidden).map((p) => p.name);
  if (d.side === "part" && !solid.includes(d.part)) d.part = solid[0] || null;
  if (d.side === "part" && !d.part) d.side = "scan";
  d.busy = true; d.error = null; changed();
  try {
    const q = { scan: d.scan, state: app.state, on: "scan", p: d.p };
    if (d.side === "part") q.part = d.part;
    const data = await api.deviation(q);
    if (mine !== devTicket) return;
    if (data.revision !== app.model.revision) return; // a newer model is on its way and asks again
    const s = part(d.scan);
    if (!s || !s.T) throw new Error("The scan has no surface to colour.");
    d.data = data; d.spot = null;
    app.renderer.uploadHeat(s.gpu, data.values);
    settle(200);
    // Then the model: which of it the scan covers, and with what distance.
    const alive = () => mine === devTicket && app.dev.on;
    while (!s.tree) { await new Promise((r) => setTimeout(r, 80)); if (!alive()) return; }
    for (const p of wholes().filter((x) => x.fine)) { app.renderer.freeFine(p.fine); p.fine = null; }
    painter = new Painter(s, data.values, data.cover_distance || 1);
    for (const name of data.parts) {
      const p = part(name), fine = p && p.pos.length && (await painter.paint(p));
      if (!alive()) return;
      if (fine) { p.fine = app.renderer.uploadFine(fine); changed(); }
    }
  } catch (e) { if (mine === devTicket) { d.error = e.message; d.data = null; console.error(e); } }
  if (mine === devTicket) { painter?.stop(); painter = null; d.busy = false; settle(200); }
}
/** Chooses what wears the colours; both were worked out together. */
export function heatSide(name) {
  Object.assign(app.dev, name ? { side: "part", part: name } : { side: "scan" });
  settle(200);
}
/** Half the width of the colour scale, in mm. */
export function heatRange() {
  if (app.field?.gpu) return app.field.max;
  const { range, data } = app.dev;
  if (range) return range;
  if (!data) return 1;
  const v = Math.abs(data.value ?? 0) || Math.max(Math.abs(data.min?.value ?? 0), Math.abs(data.max?.value ?? 0)) || 0.1;
  const step = 10 ** Math.floor(Math.log10(v)) / 2;
  return +(Math.ceil(v / step - 1e-6) * step).toPrecision(3);
}
export function lookAt(region, kind) {
  app.dev.spot = { ...region, kind };
  faceSpot(region.at, M.len(M.sub(region.bounds[1], region.bounds[0])));
}
/** Flies to the weakest (most moved, most stressed) place of the result on the model. */
export function flyToSpot() {
  const f = app.field, m = f?.marks?.[0];
  if (f?.air?.at) return faceSpot(f.air.at, 0, 0.42);
  if (m) faceSpot(M.point(part(f.part).matrix, bent(f, m.pin)), 0, 0.42);
}
function faceSpot(c, size, least = 0.12) {
  const box = visibleBox(), all = box ? M.len(M.sub(box[1], box[0])) : 100;
  // Turn to a side from which the spot is not covered by the rest of the surface.
  const free = (az, el) => { const e = app.camera.axes(az, el).d; return !hitRay(M.add(c, M.mul(e, all * 0.004)), e, { minAlpha: 0.9 }); };
  const { az, el } = app.camera;
  const v = [[az, el], [-45, 35], [45, 35], [135, 35], [-135, 35], [az, 60], [-90, 60], [0, 60], [180, 60], [90, 60], [-90, 90], [0, 5], [90, 5], [180, 5], [-90, 5], [-45, -35], [135, -35], [az, -80]].find(([a, e]) => free(a, e)) || [az, el];
  app.camera.go({ target: c, height: M.clamp(size * 1.5, all * least, all * 0.9), az: v[0], el: v[1] }, 420);
  changed();
}

// ---------- gap ----------

let gapTicket = 0;
export async function measureGap() {
  const g = app.gap, mine = ++gapTicket;
  g.result = null; g.error = null; changed();
  if (!g.a || !g.b) return;
  if (app.state === PRINT) { g.error = "A gap is measured in a state of the design. Leave the print pose first."; changed(); return; }
  try { const r = await api.gap(g.a, g.b, app.state); if (mine === gapTicket) g.result = r; }
  catch (e) { if (mine === gapTicket) g.error = e.message; }
  changed();
}

// ---------- picking ----------

/** The first surface a ray meets, among parts solid enough to touch. */
export function hitRay(o, d, { from = 1e-7, to = Infinity, minAlpha = 0.2 } = {}) {
  const c = cut() && planeOf(cut());
  let t0 = from, t1 = to, enters = false;
  if (c) {
    const f = M.dot(c, o) + c[3], g = M.dot(c, d), tp = -f / g;
    if (Math.abs(g) < 1e-12) { if (f > 0) return null; }
    else if (g > 0) t1 = Math.min(t1, tp); else if (tp > t0) { t0 = tp; enters = true; }
  }
  let best = null;
  for (const p of app.parts) {
    if (!p.matrix || p.goalAlpha < minAlpha || p.alpha < 0.05) continue;
    const { tree, pos, idx } = shapeOf(p);
    if (!tree) continue;
    const inv = M.inverse(p.matrix), lo = M.point(inv, o), ld = M.turn(inv, d);
    let r = raycast(pos, idx, tree, lo, ld, t0, best ? best.t : t1);
    if (enters && !p.open && p.info.dimension === 3) { // starts inside the material: the cut face itself is hit
      const f = best ? raycast(pos, idx, tree, lo, ld, t0, t1) : r;
      if (f?.back) r = { t: t0, tri: -1, back: false };
    }
    if (r && (!best || r.t < best.t)) best = { ...r, part: p };
  }
  if (!best) return null;
  const at = M.add(o, M.mul(d, best.t));
  let n;
  if (best.tri < 0) n = [c[0], c[1], c[2]];
  else {
    const [a, b, q] = corner3(best.part, best.tri);
    n = M.unit(M.cross(M.sub(b, a), M.sub(q, a)));
    if (M.dot(n, d) > 0) n = M.mul(n, -1);
  }
  return { ...best, point: at, normal: n };
}
export function corner3(p, tri) {
  const { pos, idx } = shapeOf(p);
  return [0, 1, 2].map((k) => { const v = idx[3 * tri + k] * 3; return M.point(p.matrix, [pos[v], pos[v + 1], pos[v + 2]]); });
}

/** True if solid material stands between a point and the viewer. */
export function covered(p, normal) {
  if (app.section.on && cutAway(p)) return true;
  const e = app.camera.toEye(p), lift = Math.max(0.02, app.camera.mmpp * 1.5);
  const o = M.add(p, M.mul(normal ? M.unit(M.add(e, normal)) : e, lift));
  return !!hitRay(o, e, { minAlpha: 0.9 });
}

/** A point stored in one state, moved along with its part to where it is shown now. */
export function follow(p, state, name, settled = false) {
  const whole = name && part(name), q = whole?.split && inPieces() ? pieceAt(whole, p, state) : whole;
  if (!q) return state === app.state ? { point: p, matrix: M.IDENTITY } : null;
  if (!stateInfo(state)) return null;
  const then = stateInfo(state).parts.find((x) => x.part === name)?.matrix || M.IDENTITY; // where the whole part was
  const m = M.mat(settled ? q.goal : q.matrix, M.inverse(then));
  return { point: M.point(m, p), matrix: m, hidden: q.goalAlpha < 0.05 };
}

/** The piece that carries a point of a split part. */
function pieceAt(whole, p, state) {
  const s = stateInfo(state)?.parts.find((x) => x.part === whole.name), q = M.point(M.inverse(s?.matrix || M.IDENTITY), p);
  const far = (u) => Math.hypot(...[0, 1, 2].map((k) => Math.max(u.info.bounds[0][k] - q[k], 0, q[k] - u.info.bounds[1][k])));
  return piecesOf(whole.name).sort((a, b) => far(a) - far(b))[0];
}

/** The state and point to store for a place clicked in the arrangement on screen. */
export function storable({ point, normal, part: name }) {
  const q = part(name);
  let state = app.state, m = M.IDENTITY;
  if (app.anim) { // a held film: the point goes to where the part is in the state that is nearest
    state = app.anim.state;
    m = M.mat(placed(q, state).matrix, M.inverse(q.matrix));
  }
  if (!app.anim && (state === PRINT || q.host)) { // back to where the part sits in the design
    if (state === PRINT) state = "assembled";
    const home = stateInfo(state).parts.find((x) => x.part === owner(q))?.matrix || M.IDENTITY;
    m = M.mat(home, M.inverse(q.goal));
  }
  const r = (v) => v.map((x) => +x.toFixed(4));
  return { point: r(M.point(m, point)), normal: r(M.turn(m, normal)), part: owner(q), state };
}
