// The two places of the page that are about simulations: the list in the right column and the
// dock under the model. What they say comes from sim.js; nothing here knows a solver.
import { app, changed, flyToSpot, part, setState, stateNames } from "./app.js";
import { filmSims } from "./anim.js";
import { studies, study, solver, solved, tell, rely, worst, running, summary, inHand, elapsed, fallen, stepName, factor, setField, setScale, playField, growField, clampScale, fieldValue, modesOf, firstKind, over, lacking, flaw, doubt, like, apart, relying, EXAGGERATE } from "./sim.js";
import { ranOn } from "./share.js";
import { setTab } from "./tabs.js";
import { toGo } from "./related.js";
import { resultWait, resultHere } from "./pace.js";
import { h, fill, pane, KINDS, kindIcon } from "./dom.js";

const $ = (id) => document.getElementById(id);
const chip = (t) => h(`b.chip.${t.tone}`, null, t.chip);
const named = (e) => [solver(e).title(e), e.solver !== "lighten" && (e.part || "airflow")].filter(Boolean).join(", ");
/** Small and grey, in the dock only: it changes how long a flow takes, not what it says. */
const ran = (x) => { const t = ranOn(x); return t && h("span.ran", { title: t }, t); };
const secs = (x) => { const s = Math.round(x); return s < 60 ? `${s} s` : `${Math.floor(s / 60)} min ${s % 60} s`; };
const about = (s) => (s < 10 ? `${Math.max(1, Math.round(s))} s` : s < 90 ? `${Math.round(s / 5) * 5} s` : `${Math.round(s / 60)} min`);

/** Time so far, against the engine's guess. */
function clock(s) {
  const t = elapsed(s);
  if (s.status !== "running") return "";
  const more = toGo(app.agent?.entries.get(running()?.id)?.progress, s); // the command knows its own pace
  if (more) return `${secs(t)} so far. ${more}`;
  return s.estimate > 1 && t <= s.estimate * 1.5 ? `${secs(t)}, about ${about(s.estimate)} expected` : t > s.estimate * 1.5 && s.estimate > 1 ? `${secs(t)}, longer than expected` : secs(t);
}

// ---------- the list ----------

let from = null; // the state of the model before a simulation took it to its own
/** Opens a simulation the way it was last looked at, or closes it and goes back to the state from before. */
export function toggleStudy(setup) {
  const f = app.field;
  if (f && !f.film && f.setup === setup) {
    setField();
    if (from && app.state === from.shown && stateNames().includes(from.state)) setState(from.state);
    // the camera goes back too, unless the person has moved it since
    const to = app.sim.flown, now = app.camera.move?.to || app.camera.get();
    if (from?.camera && to && Math.abs(now.height / to.height - 1) < 1e-3 && Math.abs(now.az - to.az) + Math.abs(now.el - to.el) < 0.1 && Math.hypot(...to.target.map((x, k) => x - now.target[k])) < 1e-3 * to.height) app.camera.go(from.camera, 420);
    from = null;
    return;
  }
  const e = study(setup), before = f && !f.film && from ? from : { state: app.state, camera: app.camera.move?.to || app.camera.get() };
  if (!e) return;
  if (before !== from) app.sim.flown = null;
  setField(setup, firstKind(e));
  from = { state: before.state, camera: before.camera, shown: app.state };
}
export function toggleLast() {
  if (app.field && !app.field.film) return toggleStudy(app.field.setup);
  const all = studies(), e = study(app.sim.last) || all.find((x) => rely(x).tone === "fail") || all[0];
  if (e) toggleStudy(e.setup);
}

/** Opens Checks on the ones that rely on a simulation. */
export function toChecks(e) {
  app.sift = { setup: e.setup };
  app.right = true;
  setTab("checks");
  changed();
  requestAnimationFrame(() => { $("checks").scrollIntoView({ block: "nearest" }); $("checks").querySelector(".findings button")?.focus({ preventScroll: true }); });
}
/** `3 checks: 2 pass, 1 unknown`, which goes to them. */
function relies(e, key) {
  const r = rely(e);
  return r.text && h("button.rely", { type: "button", "data-key": `${key}:${e.setup}`, class: r.tone, title: "The checks that rely on this simulation. Click to see them", onclick: () => toChecks(e) }, h("i.dot"), r.text);
}

const UNFINISHED = "The solver had not finished: with more rounds the shape could still change";
/** Two lines, chosen or not: what it is, and its number. The rest stands in the dock. */
function row(e) {
  const t = tell(e), v = solver(e), on = app.field?.setup === e.setup, number = v.short(e) || (t.tone === "warn" ? t.chip.toLowerCase() : "");
  return h("li", { class: on ? "on" : "" },
    h("button.sim", { type: "button", "data-key": `sim:${e.setup}`, "aria-pressed": String(on), title: over(e) && solved(e) ? (on ? "Hide the solver's shape" : `Lay the solver's shape over ${over(e)}`) : on ? "Back to the plain model" : solved(e) ? "Show the result on the model" : "", onclick: () => { if (innerWidth < 900) app.right = false; toggleStudy(e.setup); } },
      h("i.sim-dot", { class: t.tone === "none" ? (solved(e) ? "done" : "old") : t.tone, title: [t.chip, !solved(e) && t.line].filter(Boolean).join(". ") }), h("span.name", null, v.title(e), h("span.sr", null, `, ${t.chip}`)),
      h("span.about", null, kindIcon(v.kind), h("span.bits", { title: [v.about(e), v.hint?.(e)].filter(Boolean).join("\n") }, v.about(e).split(" · ").map((t) => h("span", null, t))), number && h("span.last", { class: solved(e) ? "" : "was", title: v.tip?.(e) || "" }, number)),
      flaw(e) && h("span.flaw", { title: UNFINISHED }, flaw(e)),
      t.solve && h("i.thin", { "data-bar": e.setup })));
}

export function list() {
  const box = $("sims"), all = studies(), sum = summary(), slow = all.filter((e) => e.manual && !solved(e) && tell(e).tone === "none").map((e) => `“${e.setup}”`);
  box.hidden = !all.length;
  if (all.length) pane(box, [h("h2", null, "Simulations"), sum && h("p.sum", null, sum, all.some((e) => !solved(e) && !e.manual && tell(e).tone === "none") && [". The agent runs ", h("code", null, "reopenscad check"), "."]), slow.length > 0 && h("p.sum", null, `${slow.join(", ")}: slow, so only on request. Ask the agent to run ${slow.length > 1 ? "them" : "it"}.`)], h("ul", null, all.map(row)), app.model?.revision ?? 0);
  const b = $("sims-open"), t = worst();
  b.hidden = !all.length || app.right;
  b.setAttribute("aria-pressed", String(!!app.field));
  if (b.dataset.tone !== t) b.dataset.tone = t;
}

// ---------- the dock ----------

const X = () => h("button.quiet.x", { type: "button", "data-key": "dock-x", "aria-label": "Close", title: "Close (Esc)", onclick: close }, "✕");
function close() {
  if (app.field) return toggleStudy(app.field.setup);
  app.sim.shut = running()?.id || null;
  changed();
}
/** What the dock is about now. */
function subject() {
  const f = app.field, run = running();
  if (app.anim) {
    if (!filmSims()) return null;
    const e = f ? f.entry : study(app.anim.said) || study(app.anim.shots.find((s) => s.sim)?.sim);
    if (f) app.anim.said = f.setup;
    return { kind: "film", f, e: e || null, setup: app.anim.shots.find((s) => s.sim)?.sim };
  }
  if (f && solved(f.entry)) return { kind: "result", f, e: f.entry };
  const s = run && (f ? run.solves.find((x) => x.setup === f.setup && x.status === "running") : run.id !== app.sim.shut && inHand(run));
  if (s) return { kind: "progress", run, s, e: study(s.setup) };
  return f ? { kind: "missing", f, e: f.entry } : null;
}

let signature = "", spoken = "";
export function dock() {
  const box = $("dock"), s = subject();
  if (box.hidden !== !s) box.hidden = !s;
  if (!s) { signature = ""; return; }
  // rebuilt only when something other than the moving numbers changes
  const f = s.f, now = JSON.stringify([s.kind, app.model?.revision, f?.setup, f?.kind, !!f?.gpu, !!f?.forms, !!f?.ghost, f?.air && [f.air.ready, f.air.min, f.air.max, f.air.axis, f.air.playing, f.air.slow], f?.error, app.sim.scale, !!f?.play, s.e?.setup, s.e && tell(s.e).chip, s.e && tell(s.e).line, s.e && rely(s.e).text, f?.check && app.focus?.key, s.run?.id, s.s?.pass, s.s?.stage, s.s?.status, s.s?.again, ranOn(s.s || s.e || {})]);
  if (now !== signature) {
    signature = now;
    box.className = s.kind + (s.kind === "film" && !f ? " idle" : "");
    fill(box, s.kind === "progress" ? progress(s) : s.kind === "missing" || !solved(s.e) ? missing(s) : result(s));
  }
  move();
}

function missing({ e, kind, setup }) {
  if (!e) return h("div.first", null, h("b.chip.none", null, "No simulation"), h("p.say", null, h("strong", null, `The design has no loads("${setup}")`)));
  const t = tell(e), v = solver(e);
  return h("div.first", null, chip(t), h("p.say", null, h("strong", null, named(e)), h("span", null, t.line, v.asked && ` ${v.asked(e)}`), kind !== "film" && relies(e, "dock-rely")), kind !== "film" && X());
}

/** The numbers, and one line of controls. A chosen check says its own words in its row. */
function result({ f, e, kind }) {
  if (f?.error || f?.air?.ready || f?.forms || f?.gpu || f?.ghost) resultHere();
  const v = solver(e), film = kind === "film", modes = modesOf(e), mode = f?.kind || firstKind(e), r = rely(e);
  const d = !film && doubt(e);
  return [h("div.strip", { class: over(e) ? "over" : "" },
    h("p.say", { title: [v.asked && v.more(e), v.sure(e), f?.air?.note && !f.air.note.startsWith("estimated") && `The picture: ${f.air.note}.`].filter(Boolean).join("\n") }, kindIcon(v.kind), h("strong", null, v.title(e)), flaw(e) && h("b.flaw", { title: UNFINISHED }, flaw(e)), (v.more(e) || v.asked) && h("span", null, !film && v.asked?.(e) || v.more(e)), !film && ran(e), !film && f?.gpu && apart(f) && h("span", { title: APART }, `${relying(e).length ? "The check reads" : "The solver gives"} ${apart(f)}; the surface shows up to ${fieldValue(f, f.shown)}`), film ? r.text && h("b.rely", { class: r.tone }, h("i.dot"), r.text) : relies(e, "dock-rely")),
    over(e) ? legend(e) : film ? h("b.mode", null, mode === "growing" ? "Lightening" : modes.find(([k]) => k === mode)?.[1])
      : h("div.seg.what", { role: "group", "aria-label": "What is shown" }, modes.map(([k, name, title]) => h("button", { type: "button", "data-key": `mode:${k}`, title, "aria-pressed": String(k === (f.kind === "growing" ? "after" : f.kind)), onclick: () => setField(e.setup, k, f.check) }, name))),
    f?.error ? h("p.wait", null, f.error === "missing" ? "" : f.error) : f?.air?.ready ? airScale(f, v) : f?.forms ? massScale(e, f.kind === "before") : f?.gpu ? scale(f, v) : f?.ghost ? null : film ? h("p.wait") : resultWait(e, f),
    f?.air?.ready ? !film && airControl(f) : f?.forms ? !film && h("div.seg.bend", null, h("button", { type: "button", "data-key": "grow", title: "Watch the plastic go, round by round", "aria-pressed": String(f.kind === "growing"), onclick: growField }, "Play")) : f?.gpu && bending(f, e, film),
    !film && X()), d && h("p.doubt", { title: d.said }, d.text)];
}

const APART = "The solver reads its number from the small cubes it calculates with, the colours are those of the surface of the part. The two can differ where the value changes fast.";
const RED = 0.8; // where the limit stands on the bar, when there is one
const along = (f, v) => { const t = v / f.max; return f.limit && !f.spread ? (t <= 1 ? t * RED : RED + (1 - RED) * Math.min(1, t - 1)) : Math.min(1, t); };
/** The colours: from 0, a mark at the highest value (a click flies there) and the limit. */
function scale(f, v) {
  const limited = f.limit && !f.spread, peak = f.shown, at = along(f, peak), name = v.spot[f.kind] || "Highest";
  // the two numbers never meet: when their marks are close, each stands on its own side
  const close = limited && Math.abs(at - RED) < 0.24, past = at > RED, side = !limited || close && !past || at > 0.9 ? "left" : close ? "right" : "";
  const spread = f.spread ? `\nThe limit is ${fieldValue(f, f.limit)}, far above: the colours run to the highest value.` : "";
  return h("div.scale", null,
    h("div.ramp", { class: limited ? "limited" : "" }, h("i.peak", { style: { left: `${100 * at}%` } }), h("i.caret", { hidden: true })),
    h("div.ends", null, h("span", null, "0"),
      h("button.top", { type: "button", "data-key": "spot", class: side, style: { left: `${100 * at}%` }, title: `${name}: ${f.kind === "strength" ? `uses ${fieldValue(f, peak)} of the strength of the plastic there` : fieldValue(f, peak) + like(peak, f.unit)}. Click to look at it${spread}`, disabled: f.film || !f.marks?.length, onclick: flyToSpot }, fieldValue(f, peak) + (f.kind === "strength" ? " used" : "")),
      limited && h("span.limit", { class: close ? (past ? "left" : "right") : "", style: { left: `${100 * RED}%` }, title: f.kind === "strength" ? `Up to ${fieldValue(f, f.limit)} used, the part holds the ${factor(1 / f.limit)}× load it needs. At 100 % it gives way` : "" }, `limit ${fieldValue(f, f.limit)}`)),
    f.zones && f.kind !== "movement" && h("i.hatched", { role: "img", title: "Hatched on the part: not judged. Right beside a mount or a load the numbers depend on how the load is drawn, not on the part.", "aria-label": "Hatched on the part: not judged, beside a mount or a load" }));
}

/** How the movement is drawn. The number on the switch is the one in use, whatever moves now. */
function bending(f, e, film) {
  if (!f.peak) return null;
  if (film) return h("span.bend", null, "Bending ", h("output", { id: "bend-x" }));
  const large = clampScale(f, EXAGGERATE), still = !f.play, real = `It really moves ${factor(e.deflection?.value ?? f.peak)} mm`;
  const one = (name, on, title, act) => h("button", { type: "button", "data-key": `bend:${name}`, "aria-pressed": String(on), title, onclick: act }, name);
  return h("div.seg.bend", { role: "group", "aria-label": "How the bending is drawn" },
    one("True size", still && (app.sim.scale === 1 || large === 1), real, () => setScale(1)),
    large > 1 && one(`×${large}`, still && app.sim.scale !== 1, `Bending drawn ${large} times larger. ${real}`, () => setScale(EXAGGERATE)),
    one("Play", !still, "Bend back and forth", () => playField()));
}

/** Which shape has which colour, and the places too small for a pin. */
function legend(e) {
  const color = part(over(e))?.color, { rest } = lacking(e);
  return h("p.legend", null, h("span", null, h("i", { style: { background: "#f58c29" } }), "Solver's shape, a guide"),
    h("span", null, h("i", { style: { background: color ? `rgb(${color.map((c) => Math.round(255 * c)).join(" ")})` : "" } }), `${over(e)}, printed as drawn`),
    rest && h("span", { title: `Too small for a pin each. The percent is of the volume of ${over(e)}` }, rest));
}

/** The mass that is left, on the mass that was. */
function massScale(e, whole) {
  if (!e.mass.before || !e.mass.after) return h("p.wait", null, "No mass: the part has no material");
  const x = whole ? 100 : 100 * share01(e.mass.after / e.mass.before);
  return h("div.scale", { title: `${factor(e.mass.before - e.mass.after)} g of plastic less` }, h("div.ramp.mass", null, h("i", { style: { width: `${x}%` } })),
    h("div.ends", null, h("span", null, "0"), h("b.top", { class: x > 90 ? "left" : "", style: { left: `${x}%` } }, `${factor(whole ? e.mass.before : e.mass.after, 3)} g`), h("span.limit.left", { style: { left: "100%" } }, x < 82 ? `was ${factor(e.mass.before, 3)} g` : "")));
}
const share01 = (x) => Math.max(0, Math.min(1, x || 0));

/** The colours of the air, from its lowest to its highest value. */
function airScale(f, v) {
  const a = f.air, n = (x) => `${factor(x, 3)} ${a.unit === "C" ? "°C" : a.unit}`;
  return h("div.scale", null, h("div.ramp"),
    h("div.ends", null, h("span", null, n(a.min)),
      h("button.top.left", { type: "button", "data-key": "spot", style: { left: "100%" }, title: `${v.spot[f.kind]}: ${n(a.max)}${like(a.max, a.unit)}${a.at ? ". Click to look at it" : ""}`, disabled: f.film || !a.at, onclick: flyToSpot }, n(a.max))));
}
/** Smoke moves or stands; a slice goes to the side a person picks, and slides. */
function airControl(f) {
  const a = f.air;
  const slow = a.slow > 0 && a.slow < 0.95 ? `${factor(1 / a.slow, 1)}× slower` : "Moving", real = a.slow > 0 && a.slow < 0.95 ? "The air drawn that much slower than it really moves" : "";
  if (f.kind === "streamlines") return h("div.seg.bend", { role: "group", "aria-label": "The moving air" },
    [[slow, true], ["Still", false]].map(([name, on]) => h("button", { type: "button", "data-key": `air:${on}`, title: on ? real : "", "aria-pressed": String(a.playing === on), onclick: () => { app.flow.play(on); f.air = app.flow.show(f.setup, f.kind, { mix: 1, film: false }); changed(); } }, name)));
  const p = a.planes?.find((x) => x.axis === a.axis);
  if (!p) return null;
  const go = (axis, at) => { app.flow.slice(axis, at); f.air = app.flow.show(f.setup, f.kind, { mix: 1, film: false }); app.redraw(); };
  return h("div.slice.bend", null,
    h("div.seg", { role: "group", "aria-label": "The direction of the slice" }, a.planes.toSorted((x, y) => x.axis - y.axis).map((x) => h("button", { type: "button", "data-key": `slice:${x.axis}`, title: `A slice across ${"XYZ"[x.axis]}`, "aria-pressed": String(x.axis === a.axis), onclick: () => { go(x.axis); changed(); } }, "XYZ"[x.axis]))),
    h("input", { type: "range", "data-key": "slice-at", "aria-label": "Position of the slice", min: p.lo, max: p.hi, step: (p.hi - p.lo) / 200, value: p.at, oninput: (ev) => go(p.axis, +ev.target.value) }));
}

function progress({ run, s, e }) {
  const light = s.solver === "lighten", names = solver(e || { solver: s.solver }).steps, count = Math.max(2, Math.min(names.length, s.pass)), at = s.stage === "results" ? s.pass : s.pass - 1;
  const steps = light ? names : [...names.slice(0, count), "Results"], here = light ? Math.max(0, ["envelope", "optimise", "shape", "verify"].indexOf(s.stage)) : s.stage === "results" && s.pass >= 2 ? count : Math.max(0, Math.min(at, count - 1));
  return [
    h("div.first", null, h("b.chip.live", null, s.status === "running" ? "Simulating" : "Queued"),
      h("p.say", null, h("strong", null, e ? named(e) : s.setup), h("span", null, run.variant ? "The agent is trying a variant of this design" : s.again ? "Close call: solving again on a finer grid" : run.solves.length > 1 ? `Simulation ${run.solves.indexOf(s) + 1} of ${run.solves.length}` : "The result opens here when it is done"), ran(s)),
      h("span.clock", { id: "sim-clock" }), X()),
    s.status === "running" && h("div.second", null,
      h("ol.steps", null, steps.map((n, i) => h("li", { class: i < here ? "done" : i === here ? "now" : "", "aria-current": i === here ? "step" : null }, n))),
      h("div.solve", null,
        h("div.meter", { id: "sim-meter", role: "progressbar", "aria-label": light ? "Rounds of taking plastic away" : s.solver === "airflow" ? "Steps of this flow" : "Error of this step, falling to its target", "aria-valuemin": "0", "aria-valuemax": "100" }, h("i")),
        h("span", { id: "sim-detail" })),
      s.solver === "structure" && spark()),
  ];
}

const SVG = "http://www.w3.org/2000/svg";
function spark() {
  const s = document.createElementNS(SVG, "svg"), p = document.createElementNS(SVG, "path"), l = document.createElementNS(SVG, "path"), t = document.createElementNS(SVG, "title");
  s.setAttribute("viewBox", "0 0 120 30"); s.setAttribute("class", "spark"); s.id = "sim-spark"; s.setAttribute("aria-hidden", "true");
  l.setAttribute("d", "M0 28 H120"); l.setAttribute("class", "goal");
  t.textContent = "The error of the solution, on a log scale. It is done at the dashed line.";
  s.append(t, l, p);
  return s;
}

/** The numbers that move without a rebuild. Also called with every frame. */
export function move() {
  const f = app.field, x = $("bend-x"); // only a film has it: there the factor itself moves
  if (f?.gpu && x) { const text = `×${f.scale < 1.05 ? 1 : +f.scale.toPrecision(2)}`; if (x.textContent !== text) x.textContent = text; }
  const s = subject();
  if (s?.kind !== "progress") return;
  const { s: v } = s, meter = $("sim-meter"), share = Math.round(100 * fallen(v));
  const put = (id, t) => { const n = $(id); if (n && n.textContent !== t) n.textContent = t; };
  put("sim-clock", clock(v));
  if (!meter) return;
  const counts = v.stage === "solve" || v.stage === "optimise";
  meter.classList.toggle("wait", !counts);
  meter.firstChild.style.width = counts ? `${Math.max(2, share)}%` : "";
  if (counts) meter.setAttribute("aria-valuenow", String(share)); else meter.removeAttribute("aria-valuenow");
  const doing = v.solver === "lighten" ? (v.stage === "optimise" && v.lighten ? `Round ${v.lighten.iteration} of at most ${v.lighten.of}${v.lighten.kept ? `, ${Math.round(100 * v.lighten.kept)} % of the plastic left${v.lighten.target ? `, goal ${Math.round(100 * v.lighten.target)} %` : ""}` : ""}` : stepName(study(v.setup), v)) : v.stage === "grid" ? (v.solver === "airflow" ? "Cutting the air into cubes" : "Cutting the part into cubes") : v.stage === "results" ? "Reading movement and stress" : v.flow ? `${v.flow.cells.toLocaleString("en")} cubes of ${factor(v.flow.grid)} mm, step ${v.flow.step.toLocaleString("en")}${v.flow.step < v.flow.min_steps ? ` of at least ${v.flow.min_steps.toLocaleString("en")}` : ", until it settles"}` : v.solver === "airflow" ? "Preparing the air" : `${v.cells.toLocaleString("en")} cubes of ${factor(v.grid)} mm${v.round > 1 ? `, contact round ${v.round}` : ""}`;
  meter.setAttribute("aria-valuetext", doing);
  put("sim-detail", doing);
  if (!$("sim-spark")) return;
  const c = v.curve, end = Math.log10(v.target), top = Math.max(0.5, c[0] ?? 0);
  $("sim-spark").lastChild.setAttribute("d", c.map((q, i) => `${i ? "L" : "M"}${((i / Math.max(20, c.length - 1)) * 120).toFixed(1)} ${(2 + 26 * Math.max(0, Math.min(1, (top - q) / (top - end)))).toFixed(1)}`).join(""));
}

/** The thin bars of the list, the clock, and what a screen reader hears: steps, not seconds. */
export function tick() {
  move();
  const run = running();
  for (const b of document.querySelectorAll("[data-bar]")) { const s = run?.solves.find((x) => x.setup === b.dataset.bar); if (s) b.style.setProperty("--part", `${Math.max(3, 100 * fallen(s))}%`); }
  const s = inHand(run), e = s && study(s.setup), text = s?.status === "running" ? `Simulating ${s.setup}. ${stepName(e, s)}.` : spoken && !run ? studies().map((x) => `${solver(x).title(x)}: ${tell(x).chip}.`).join(" ") : "";
  if (text && text !== spoken) $("sim-said").textContent = spoken = text;
  if (!run && spoken.startsWith("Simulating")) spoken = "";
}

/** Opens the one popover of the page beside a button, above or below it, wherever there is room. */
export function popover(button, title, ...body) {
  const box = $("pop"), key = button.dataset.key;
  if (box.matches(":popover-open")) { box.hidePopover(); if (box.dataset.for === key) return; }
  box.dataset.for = key;
  box.setAttribute("aria-label", title);
  fill(box, h("h2", null, title), body);
  const r = button.getBoundingClientRect(), w = Math.min(340, innerWidth - 16), above = r.top > innerHeight / 2;
  Object.assign(box.style, { width: `${w}px`, left: `${Math.max(8, Math.min(above ? r.right - w : r.left, innerWidth - w - 8))}px`, top: above ? "auto" : `${r.bottom + 6}px`, bottom: above ? `${innerHeight - r.top + 8}px` : "auto", maxHeight: `${(above ? r.top : innerHeight - r.bottom) - 16}px` });
  box.showPopover();
}

export function start() {
  app.onFrame = move;
  app.onTick = tick;
  app.onProbe = (v) => {
    const c = $("dock").querySelector(".caret"), f = app.field;
    if (!c) return;
    c.hidden = !Number.isFinite(v);
    if (!c.hidden) c.style.left = `${100 * along(f, v)}%`;
  };
  $("sims-open").onclick = toggleLast;
}
