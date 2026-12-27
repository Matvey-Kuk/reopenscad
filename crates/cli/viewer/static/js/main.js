// Starts the page: wiring, keyboard, and what is remembered between visits.

import { api, file } from "./api.js";
import { home } from "./home.js";
import { Renderer } from "./renderer.js";
import { onActivity } from "./agent.js";
import { onBuild } from "./pace.js";
import { onRelated } from "./related.js";
import { start as startTitle } from "./title.js";
import { app, changed, onChange, load, loadComments, restore, fit, setState, stateNames, hasPrint, PRINT, stateInfo, setSection, settle, hide, isolate, showAll, hideAll, findings, focusFinding, leaveFocus, follow, covered, shown, seen, visibleBox, part, wholes, scans, explode, setHeat, heatRange } from "./app.js";
import { onProgress } from "./sim.js";
import "./flow.js";
import { toggleStudy, toggleLast, start as startSims } from "./simpanel.js";
import { VIEWS } from "./camera.js";
import * as view from "./view.js";
import { stack } from "./stack.js";
import { setTab, start as startTabs } from "./tabs.js";
import { draw, help, openThread, toast, grow } from "./panels.js";
import * as M from "./math.js";

stack(document.getElementById("left"), "parts");
stack(document.getElementById("on-checks"), "checks", [], { sims: 196 });
stack(document.getElementById("on-general"), "activity", ["numbers"]);
stack(document.getElementById("on-comments"), "comments");

const $ = (id) => document.getElementById(id);
const cam = app.camera;

// ---------- remembered per design ----------

// Kept in cookies, because they are shared by all ports of 127.0.0.1 and `open` may pick another
// port next time. Paths and names are stored as hashes: other local servers see cookies too.
const hash = (s) => { let a = 0x811c9dc5, b = 0x1234567; for (const c of s) { a = Math.imul(a ^ c.codePointAt(0), 0x01000193); b = Math.imul(b ^ c.codePointAt(0), 0x5bd1e995) ^ (b >>> 13); } return ((a >>> 0).toString(36) + (b >>> 0).toString(36)); };
const store = {
  all: () => document.cookie.split("; ").filter((c) => c.startsWith("ros_")).map((c) => { const i = c.indexOf("="); return [c.slice(0, i), c.slice(i + 1)]; }),
  key: () => `ros_${hash(app.design?.path || "")}`,
  read() { try { return JSON.parse(atob(this.all().find(([k]) => k === this.key())[1])); } catch { return {}; } },
  write() {
    if (!app.model) return;
    const s = app.section, c = cam.move ? cam.move.to : cam.get(), n = (x) => +x.toFixed(3);
    const v = {
      t: Math.round(Date.now() / 1000),
      camera: { target: c.target.map(n), az: n(c.az), el: n(c.el), height: n(c.height), persp: c.persp },
      state: hash(app.state), hidden: [...app.hidden].slice(0, 40).map(hash),
      left: app.left, right: app.right, edges: app.edges, scrollPans: app.scrollPans, folds: [...app.folds],
      section: s.on ? { on: true, axis: s.axis, at: n(s.at), sign: s.sign } : null,
    };
    const old = this.all().filter(([k]) => k !== this.key()).map(([k, x]) => { try { return [k, JSON.parse(atob(x)).t || 0]; } catch { return [k, 0]; } }).sort((a, b) => b[1] - a[1]);
    for (const [k] of old.slice(9)) document.cookie = `${k}=; Max-Age=0; Path=/; SameSite=Strict`; // the ten latest designs
    document.cookie = `${this.key()}=${btoa(JSON.stringify(v))}; Max-Age=31536000; Path=/; SameSite=Strict`;
  },
};
let saving = 0;
const remember = () => { clearTimeout(saving); saving = setTimeout(() => store.write(), 300); };
app.onLook = remember;

app.onFirstModel = () => {
  const s = store.read();
  for (const k of ["left", "right", "edges", "scrollPans"]) if (k in s) app[k] = s[k];
  if (innerWidth < 900) app.left = app.right = false; // the panels cover the model there
  document.body.classList.toggle("no-left", !app.left); document.body.classList.toggle("no-right", !app.right);
  view.resize();
  if (Array.isArray(s.folds)) app.folds = new Set(s.folds);
  app.hidden = new Set(wholes().map((p) => p.name).filter((n) => s.hidden?.includes(hash(n))));
  app.state = [...stateNames(), ...(hasPrint() ? [PRINT] : [])].find((n) => hash(n) === s.state) || app.state;
  settle(0);
  if (s.camera?.target?.every(Number.isFinite)) cam.set(s.camera); else fit(VIEWS.iso, 0);
  if (s.section?.on) setSection(s.section);
};

// ---------- comments ----------

app.openThread = openThread;
app.toast = toast;
app.lookAtComment = (c) => {
  if (c.state !== app.state && stateInfo(c.state)) setState(c.state);
  leaveFocus();
  if (c.part && part(c.part) && !seen(c.part)) hide(c.part, false);
  const at = follow(c.point, c.state, c.part, true)?.point || c.point, box = visibleBox(), size = box ? M.len(M.sub(box[1], box[0])) : 100;
  const to = { target: at, height: Math.min(cam.height, size * 0.7) };
  if (c.normal && (M.dot(c.normal, cam.axes().d) < 0.25 || covered(at, c.normal))) { // turn to face the surface
    const v = M.unit(M.add(M.mul(c.normal, 1.2), M.add(M.mul(cam.axes().d, 0.35), [0, 0, c.normal[2] < -0.5 ? 0 : 0.35])));
    to.az = (Math.atan2(v[1], v[0]) * 180) / Math.PI; to.el = (Math.asin(M.clamp(v[2], -1, 1)) * 180) / Math.PI;
  } else { to.az = cam.az; to.el = cam.el; }
  cam.go(to, 380);
};

const box = $("composer-text");
app.onCompose = () => { requestAnimationFrame(() => { box.focus({ preventScroll: true }); grow(box); }); };
const cancel = () => { app.composer = null; box.value = ""; $("gl").focus({ preventScroll: true }); changed(); };

async function pin(e) {
  e?.preventDefault();
  const text = box.value.trim();
  if (!text || !app.composer || box.disabled) return;
  box.disabled = true;
  try {
    const { comment } = await api.comment({ ...view.composeTarget(), text });
    box.value = ""; app.composer = null;
    await loadComments();
    setTab("comments");
    toast(`Comment ${comment.id} pinned`);
    $("gl").focus({ preventScroll: true });
  } catch (err) { toast(err.message); } finally { box.disabled = false; changed(); if (app.composer) box.focus(); }
}

// ---------- commands ----------

const TOOL = "reopenscad.tool"; // the tool in use, or "" for none: kept across visits
/** Takes a tool; choosing the one in use puts it down, and then a click on the model only selects. */
function useTool(t) {
  app.tool = t === app.tool ? null : t;
  try { localStorage.setItem(TOOL, app.tool || ""); } catch { /* private mode */ }
  app.points = []; app.composer = null;
  view.dropRim();
  if (app.tool !== "gap") app.gap = { a: null, b: null, result: null, error: null };
  leaveFocus(); changed();
}
const look = (name) => { const v = VIEWS[name]; if (v) { app.pauseFilm(); fit(v); remember(); } };
const under = () => view.hoverPart() || app.hovered || app.selected;

function escape() {
  if (app.composer) return cancel();
  if (app.points.length) app.points = [];
  else if (app.dev.spot) app.dev.spot = null;
  else if (app.gap.a) app.gap = { a: null, b: null, result: null, error: null };
  else if (app.focus) leaveFocus(true);
  else if (app.field && !app.field.film) toggleStudy(app.field.setup);
  else if (app.thread) app.thread = null;
  else if (app.tool && app.tool !== "comment") return useTool(app.tool);
  else if (app.section.on) setSection({ on: false });
  else if (app.selected) app.selected = null;
  else if (app.tool) return useTool(app.tool);
  changed();
}

function nextFinding() {
  const bad = findings().filter((f) => f.status !== "pass" && f.status !== "waiting");
  if (!bad.length) return toast("Nothing fails");
  focusFinding(bad[(bad.findIndex((f) => f.key === app.focus?.key) + 1) % bad.length]);
}
function stepState(by) {
  const all = hasPrint() ? [...stateNames(), PRINT] : stateNames(), i = all.indexOf(app.state);
  if (all.length > 1) setState(all[(i + by + all.length) % all.length]);
}
const toggles = {
  persp: () => { cam.set({ ...cam.get(), persp: !cam.persp }); changed(); },
  xray: () => { app.xray = !app.xray; settle(200); },
  left: () => { app.left = !app.left; if (innerWidth < 900) app.right = false; changed(); },
  right: () => { app.right = !app.right; if (innerWidth < 900) app.left = false; changed(); },
};

const keys = {
  0: () => look("iso"), 1: () => look("front"), 2: () => look("right"), 3: () => look("top"), 4: () => look("back"), 5: () => look("left"), 6: () => look("bottom"),
  f: () => { app.pauseFilm(); fit(); }, p: toggles.persp, x: toggles.xray, e: () => { app.edges = !app.edges; changed(); },
  c: () => useTool("comment"), m: () => useTool("measure"), g: () => useTool("gap"),
  s: () => setSection({ on: !app.section.on }), S: () => app.section.on && setSection({ sign: -app.section.sign }),
  l: toggleLast, n: nextFinding, ",": () => stepState(-1), ".": () => stepState(1),
  b: () => (app.parts.some((p) => p.split) && app.state !== PRINT && !app.dev.on ? explode() : toast("Nothing to pull apart here")),
  h: () => { const n = under(); if (n) hide(n); }, i: () => { const n = under(); if (n) isolate(n); }, a: showAll, A: hideAll,
  "[": toggles.left, "]": toggles.right, "?": help, Escape: escape,
};
const nudges = {
  ArrowLeft: () => cam.orbit(-10, 0), ArrowRight: () => cam.orbit(10, 0), ArrowUp: () => cam.orbit(0, 10), ArrowDown: () => cam.orbit(0, -10),
  "+": () => cam.zoom(0.8), "=": () => cam.zoom(0.8), "-": () => cam.zoom(1.25),
};

function onKey(e) {
  if (document.querySelector("[popover]:popover-open")) return; // Esc closes that first
  if (e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey || $("help").open) return;
  const t = e.target, typing = t.matches?.("textarea, select, input:not([type=range]):not([type=checkbox])");
  if (typing) { if (e.key === "Escape") { t.blur(); $("gl").focus({ preventScroll: true }); } return; }
  const nudge = nudges[e.key];
  if (nudge && !t.matches?.("input")) { e.preventDefault(); app.pauseFilm(); nudge(); remember(); app.redraw(); return; }
  if (e.key === "Enter" && t.id === "gl") { e.preventDefault(); view.clickAt(cam.w / 2, cam.h / 2); return; }
  const f = keys[e.key] || (e.key.length === 1 && !e.shiftKey && keys[e.key.toLowerCase()]);
  if (f && app.model) { e.preventDefault(); f(); }
}

// ---------- start ----------

function wire() {
  try { const t = localStorage.getItem(TOOL); if (["", "comment", "measure", "gap"].includes(t)) app.tool = t || null; } catch { /* private mode */ }
  for (const b of document.querySelectorAll("[data-tool]")) b.addEventListener("click", () => useTool(b.dataset.tool));
  for (const b of document.querySelectorAll("[data-view]")) b.addEventListener("click", () => look(b.dataset.view));
  $("fit").addEventListener("click", () => { app.pauseFilm(); fit(); remember(); });
  $("persp").addEventListener("click", toggles.persp);
  $("xray").addEventListener("click", toggles.xray);
  $("section-toggle").addEventListener("click", keys.s);
  $("help-open").addEventListener("click", help);
  $("toggle-left").addEventListener("click", toggles.left);
  $("toggle-right").addEventListener("click", toggles.right);
  $("composer").addEventListener("submit", pin);
  box.addEventListener("input", () => grow(box));
  box.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); pin(); }
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); cancel(); }
  });
  addEventListener("keydown", onKey);
  addEventListener("pagehide", () => store.write());
  startSims();
  startTitle();
  startTabs();
  onChange(draw); onChange(remember);
}

function onState(s) {
  // another build of the viewer serves now: its page takes the place of this one, once nothing is being written
  const was = app.program;
  app.program = was || s.program?.built;
  if (was && s.program && s.program.built !== was && !app.composer && !app.thread) return location.reload();
  // taken up anew, by this server or the next one: its revisions count from the start again
  if (app.status?.run && app.status.run !== s.run && app.model) app.model.revision = -1;
  app.status = s;
  onBuild(s);
  if (app.design) Object.assign(app.design, { status: s.status });
  if (!app.design || (s.model_revision && s.model_revision !== app.model?.revision)) load();
  changed();
}

function boot() {
  try { app.renderer = new Renderer($("gl")); } catch (e) {
    const b = $("blank"); b.hidden = false;
    b.textContent = e.message === "no-webgl2" ? "This browser cannot draw 3D: WebGL2 is missing or switched off. Turn on hardware acceleration, or open the page in a current Chrome, Firefox or Safari." : `The 3D view could not start: ${e.message}`;
    return;
  }
  $("gl").addEventListener("webglcontextlost", (e) => e.preventDefault());
  $("gl").addEventListener("webglcontextrestored", restore);
  wire();
  view.start();
  draw();
  api.listen({
    state: onState,
    comments: loadComments,
    activity: onActivity,
    progress: onProgress,
    related: onRelated,
    up: () => { if (app.offline) { app.offline = false; if (app.model) app.model.revision = -1; } },
    down: () => { if (!app.offline) { app.offline = true; changed(); } },
  });
}

// ---------- read-only window for tests ----------

const r3 = (v) => v.map((x) => +x.toFixed(4));
window.__viewer = {
  state: () => ({
    camera: cam.get(), size: [cam.w, cam.h], state: app.state, tool: app.tool, status: app.status, offline: app.offline,
    model: app.model && { revision: app.model.revision, result: app.model.result },
    parts: app.parts.map((p) => ({ name: p.name, host: p.host, scan: !!p.info.scan, rims: p.lines?.rims.length / 8, heat: !!p.gpu.heat, fine: p.fine ? { points: p.fine.values.length, uncovered: p.fine.values.reduce((n, x) => n + !Number.isFinite(x), 0) } : null, shown: shown(p), alpha: +p.alpha.toFixed(3), triangles: p.T, ready: !!p.tree, edges: p.gpu.nSharp, softEdges: p.gpu.nSoft, open: p.open, changedTriangles: p.gpu.nFlash / 3, flash: p.flash, moving: !!p.move, matrix: r3(p.matrix), color: r3(p.color) })),
    section: { ...app.section, result: app.section.result?.parts.map((p) => ({ part: p.unit, area: p.area, loops: p.loops.length })) },
    points: app.points, gap: app.gap, focus: app.focus && { key: app.focus.key, at: app.focus.at, parts: app.focus.parts, marks: app.focus.marks }, hover: view.pointerInfo(), rim: view.rimInfo(), exploded: app.exploded,
    dev: { ...app.dev, range: heatRange(), pinned: app.dev.range, data: app.dev.data && { ...app.dev.data, values: app.dev.data.values.length } },
    field: app.field && { setup: app.field.setup, kind: app.field.kind, scale: app.field.scale, mix: app.field.mix, cap: app.field.cap, show: app.field.show, forms: app.field.forms?.length, shown: !!(app.field.gpu || app.field.ghost || app.field.forms || app.field.air?.ready), air: app.field.air, error: app.field.error, film: app.field.film }, sim: { ...app.sim, watched: [...app.sim.watched] },
    composer: app.composer, thread: app.thread, comments: app.comments.length, fps: +app.fps.toFixed(1),
  }),
  project: (p) => cam.project(p).slice(0, 2),
  pick: (x, y) => { const t = view.target(x, y); return t && { part: t.part.name, point: r3(t.point), normal: r3(t.normal), snap: t.snap || null, cut: t.tri < 0 }; },
  /** Draws a frame and returns the colours at css positions of the canvas. */
  sample: (points) => { view.render(); return app.renderer.read(points); },
  /** Turns the model once in n steps and returns ms per frame, waiting for the GPU each time. */
  bench: (n = 60) => {
    const keep = cam.get(), ms = [];
    for (let i = 0; i < n; i++) { cam.orbit(-360 / n, 0); const t = performance.now(); view.render(); app.renderer.read([[1, 1]]); ms.push(performance.now() - t); }
    cam.set(keep); app.redraw(); ms.sort((a, b) => a - b);
    return { median: +ms[n >> 1].toFixed(2), p95: +ms[Math.floor(n * 0.95)].toFixed(2), calls: app.renderer.calls };
  },
};

/** Only a design that was opened is shown; without one the page is the list of them. */
async function start() {
  if (file === null) {
    // a server from before the list has one design and no name for it
    const old = await api.designs().then(() => false, (e) => e.status === 404);
    return old ? boot() : home();
  }
  try { await api.status(); } catch (e) {
    if (["not_opened", "no_such_file", "file_gone"].includes(e.code)) return home({ title: `${file.split("/").pop()} is not shown`, text: e.message, command: e.command });
  }
  boot();
}
start();

// ---------- counts from GitHub, next to "Report issues" and "Designs" ----------
// Open issues come from GitHub's search, not the repository's open_issues_count, which counts
// pull requests too; shared designs are the folders of the repository's designs directory.
// Without a token GitHub allows few requests: one attempt per 10 minutes across all tabs,
// recorded before it goes out; a failure keeps what was known.
function githubCount({ key, url, id, count, label, alert }) {
  const TTL = 10 * 60 * 1000;
  const read = () => { try { const s = JSON.parse(localStorage.getItem(key)); return { count: Number.isInteger(s?.count) && s.count >= 0 ? s.count : null, at: Number(s?.at) || 0 }; } catch { return { count: null, at: 0 }; } };
  const write = (n, at) => { try { localStorage.setItem(key, JSON.stringify({ count: n, at })); } catch { /* private mode */ } };
  const show = (n) => {
    const b = $(id);
    b.hidden = n === null; b.textContent = n === null ? "" : `(${n})`; b.classList.toggle("open", !!alert && n > 0);
    if (n !== null) b.closest("a").setAttribute("aria-label", label(n));
  };
  const known = read();
  show(known.count);
  if (Date.now() - known.at > TTL) {
    write(known.count, Date.now());
    fetch(url, { headers: { Accept: "application/vnd.github+json" } }).then((r) => (r.ok ? r.json() : null)).then((j) => {
      const n = j === null ? null : count(j);
      if (Number.isInteger(n)) { write(n, Date.now()); show(n); }
    }).catch(() => {});
  }
}
githubCount({
  key: "reopenscad.openIssues", id: "issue-count", alert: true, label: (n) => `Report issues, ${n} open`,
  url: "https://api.github.com/search/issues?q=repo:Matvey-Kuk/reopenscad+type:issue+state:open&per_page=1", count: (j) => j.total_count,
});
githubCount({
  key: "reopenscad.sharedDesigns", id: "design-count", label: (n) => `Designs, ${n} shared`,
  url: "https://api.github.com/repos/Matvey-Kuk/reopenscad/git/trees/HEAD?recursive=1", count: (j) => j.tree?.filter((e) => e.type === "tree" && /^designs\/[^/]+$/.test(e.path)).length || null,
});
