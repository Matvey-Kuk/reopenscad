// How far along the building of the design and the loading of a result are, against the times the
// same work took before. The number runs against those times, not against the work: it holds
// short of the end until the result is here, and without an earlier time there is no number.
import { app } from "./app.js";
import { h } from "./dom.js";

const DELAY = 250; // ms: what is over sooner never shows
const $ = (id) => document.getElementById(id);

/** Straight to 90 % at the expected time, then ever slower to 95 %; `null` with nothing to expect. */
export function fraction(ms, expected) {
  if (!(expected > 0)) return null;
  const t = Math.max(0, ms) / (1000 * expected);
  return t <= 1 ? 0.9 * t : Math.min(0.95, 0.9 + 0.05 * (1 - Math.exp(-3 * (t - 1))));
}

const span = (s) => (s < 60 ? `${Math.max(1, Math.round(s))} s` : `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`);
function words(ms, expected) {
  if (!(expected > 0)) return `${span(ms / 1000)} so far, no earlier time to compare`;
  const left = expected - ms / 1000;
  return left > 0 ? `about ${span(left)} left` : `longer than before, ${span(ms / 1000)} so far`;
}

function paint(box, part, note) {
  const bar = box.querySelector(".going");
  box.classList.toggle("unknown", part === null);
  bar.firstChild.style.transform = part === null ? "" : `scaleX(${part.toFixed(4)})`;
  if (part === null) bar.removeAttribute("aria-valuenow"); else bar.setAttribute("aria-valuenow", String(Math.round(100 * part)));
  box.querySelector(".part").textContent = part === null ? "" : `${Math.round(100 * part)} %`;
  box.querySelector(".left").textContent = note;
}
const bar = (label) => [h("div.going", { role: "progressbar", "aria-label": label, "aria-valuemin": "0", "aria-valuemax": "100" }, h("i")), h("span.part", { "aria-hidden": "true" })];

// ---------- the design ----------

const WHY = { first: "Building the design", save: "Rebuilding", results: "Taking in the new results" };
let work = null, ticker = 0, hide = 0; // work: { start, expected, label, shown, part }

/** The server's word on the build; called with every state. */
export function onBuild(s) {
  const now = performance.now();
  // a viewer started before builds were timed says only that it builds
  const b = s.build || s.building && { why: app.model ? "save" : "first", elapsed: work && !work.over ? (now - work.start) / 1000 : 0, expected: null };
  if (b) {
    const start = now - 1000 * b.elapsed;
    if (!work || work.over || Math.abs(work.start - start) > 1000) work = { start, part: 0, shown: work && !work.over && work.shown };
    Object.assign(work, { expected: b.expected, label: WHY[b.why] || WHY.save });
  } else if (work && !work.over && s.status === "error") work = null;
  wake();
}
/** The page fetches a model: after a build, or one that was built before. */
export function wake() {
  if (!work && app.loading) work = { start: performance.now(), label: "", expected: null, part: 0, loads: true };
  if (!ticker && (work || $("result-wait"))) ticker = setInterval(tick, 100);
}

function tick() {
  const now = performance.now(), result = $("result-wait"), box = $("redraw");
  if (result) drawWait(result, now);
  const st = app.status, arrived = !app.offline && st && !st.build && !st.building && !app.loading && (app.model?.revision === st.model_revision);
  if (!work || app.offline) { box.hidden = true; work = null; if (!result) { clearInterval(ticker); ticker = 0; } return; }
  if (arrived && !work.over) {
    work.over = true;
    if (work.shown) { paint(box, 1, ""); box.classList.add("over"); clearTimeout(hide); const w = work; hide = setTimeout(() => { if (work === w) { box.hidden = true; work = null; } }, 400); } else work = null;
    return;
  }
  if (work.over) return;
  const ms = now - work.start;
  if (ms < DELAY) return;
  if (!work.shown) { work.shown = true; box.replaceChildren(h("b"), ...bar("Building the design"), h("span.left")); }
  box.hidden = false; box.classList.remove("over");
  box.classList.toggle("first", !app.model);
  box.querySelector("b").textContent = work.loads ? app.loading : work.label;
  const load = app.got && app.loading ? app.got[0] / app.got[1] : null; // counted, not expected
  if (work.loads) paint(box, load, "");
  else {
    const p = fraction(ms, work.expected);
    work.part = p === null ? null : Math.max(work.part || 0, p);
    paint(box, work.part, st?.building ? words(ms, work.expected) : app.loading || "");
  }
}

// ---------- a result ----------

let waiting = null; // the result that is waited for: { key, start }
/** Stands in the dock until the result `f` of `e` is on the model. */
export function resultWait(e, f) {
  const key = `${e.setup} ${f.kind}`, all = Object.values(e.expected || {});
  if (waiting?.key !== key) waiting = { key, start: f.source?.at ?? performance.now() };
  waiting.expected = e.expected?.[f.kind] ?? (all.length ? Math.max(...all) : null);
  const box = h("div.wait-bar", { id: "result-wait" }, h("span", null, "Loading the result"), ...bar("Loading the result"), h("span.left"));
  drawWait(box, performance.now());
  queueMicrotask(wake);
  return box;
}
export const resultHere = () => { waiting = null; };
function drawWait(box, now) {
  if (!waiting) return;
  const ms = now - waiting.start;
  paint(box, fraction(ms, waiting.expected), words(ms, waiting.expected));
}
