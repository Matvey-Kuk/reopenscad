// Simulations: what there is, how far a running one is, and the result shown on the model.
//
// Everything a solver needs to appear on the page is its entry in SOLVERS. The list, the dock,
// the progress and the animated views only use that entry and `pose`, so a new kind of solver
// (airflow, a lightened part) adds an entry and a way to draw it, not a new panel.
import { app, changed, part, placed, settle, setState, setHeat, load, visibleBox, findings, makePart, shown } from "./app.js";
import { api } from "./api.js";
import { measured, holds, times } from "./words.js";
import { runningOf, inHand, fallen } from "./share.js";
import * as M from "./math.js";
export { inHand, fallen };

/** How much larger than life movement is drawn, unless the person or the design says otherwise. */
export const EXAGGERATE = 10;

/** Part of `app`: made in app.js, described here.
 *  scale   the person's choice, 1 or EXAGGERATE, kept from one result to the next
 *  runs    the records of `progress`, with the time they came
 *  shut    the run whose progress the person closed
 *  watched setups seen while they were being solved */
const BEND = "reopenscad.bending";
/** How bending is drawn: "play", "large" or "true". One choice for all results, kept across visits. */
const chosen = () => { try { const b = localStorage.getItem(BEND); if (["play", "large", "true"].includes(b)) return b; } catch { /* private mode */ } return matchMedia("(prefers-reduced-motion: reduce)").matches ? "large" : "play"; };
const choose = (b) => { app.sim.play = b === "play"; app.sim.scale = b === "true" ? 1 : EXAGGERATE; try { localStorage.setItem(BEND, b); } catch { /* private mode */ } };

export const blank = () => ({ scale: chosen() === "true" ? 1 : EXAGGERATE, play: chosen() === "play", runs: [], at: 0, shut: null, watched: new Set(), last: null });

const near = (x, n = 2) => (x === null || x === undefined ? "?" : Math.abs(x) >= 100 ? String(Math.round(x)) : String(+x.toPrecision(n)));
export const factor = near;
const cap1 = (s) => s.charAt(0).toUpperCase() + s.slice(1);

// ---------- numbers in words ----------

const between = (s, say = near, unit = "") => (near(s.low) === near(s.high) ? "" : ` (between ${say(s.low)} and ${say(s.high)}${unit})`);
const kmh = (v) => `${near(3.6 * v)} km/h`;
/** What a stress or a pressure is like, for the tooltips. */
export const like = (v, unit) => (unit === "MPa" ? `, a pull or push of ${near(v, 3)} N on each mm² of plastic` : unit === "m/s" ? `, that is ${kmh(v)}` : unit === "Pa" ? ". 100 Pa is what 1 cm of water weighs on its floor" : "");

/** What a check measured, in words. */
export const inWords = (c) => measured(c, (v) => { const e = c.setups?.length === 1 && study(c.setups[0]); return e && solved(e) && e.safety?.value && near(e.safety.value) === near(v) ? e.safety : null; });

// ---------- solvers ----------

/** The words the engine has for ways to break, for someone who does not know them. */
const WAYS = [
  [/between/, "layers would pull apart"], [/along/, "plastic would tear along the layers"], [/yield/, "it would bend for good"],
  [/screw|seat|head/, "plastic under the screw head would give way"], [/crush|bear/, "plastic would be crushed"],
];
const way = (mode) => WAYS.find(([re]) => re.test(mode || ""))?.[1] || null;

export const SOLVERS = {
  structure: {
    kind: "strength",
    title: (e) => (guideFor(e.part) ? `${cap1(e.setup.replace(/, suggested$/, ""))}, on the solver's shape` : cap1(e.setup)),
    about: (e) => ["Strength", guideFor(e.part) ? "a guide, not printed" : e.part, /sustained|long|perm/.test(e.lasting) ? "always loaded" : e.lasting === "short" && "short load"].filter(Boolean).join(" · "),
    /** The one number that a row has room for; what it was when there is no result now. */
    short: (e) => (solved(e) ? holds(e.safety, "load") : e.last_safety ? `held ${times(e.last_safety)} load` : ""),
    tip: (e) => (solved(e) ? `The part would start to give way at about ${near(e.safety.value)} times this load. It needs ${times(e.factor)}.` : "What it held before the design changed"),
    modes: [["strength", "Strength", "How much of its strength each place uses: at 100 % the plastic gives way"], ["movement", "Movement", "How far each place moves"], ["stress", "Stress", "How hard the plastic is pulled or pushed inside, in MPa: newtons on each mm²"]],
    /** The numbers a person asks for, short. They judge nothing: that is for the checks. */
    line: (e) => `${cap1(holds(e.safety))}, moves up to ${near(e.deflection.value)} mm`,
    more: (e) => `${cap1(holds(e.safety))}${between(e.safety, times)}, needs ${times(e.factor)}. Moves up to ${near(e.deflection.value)} mm`,
    spot: { strength: "Weakest spot", movement: "Moves most", stress: "Highest stress" },
    steps: ["Rough grid", "Fine grid", "Extra grid"],
    /** How sure the answer is, for the tooltip of the numbers. */
    sure(e) {
      const s = e.safety, w = way(e.mode);
      return [`The part would start to give way at about ${near(s.value)} times this load. The range, ${near(s.low)} to ${near(s.high)}, is how sure the calculation is; a check uses its low end.`,
        `Needs ${times(e.factor)}: the margin that the design asks for, or the usual one if it asks for none.`,
        `The place that moves most moves ${near(e.deflection.value)} mm, somewhere from ${near(e.deflection.low)} to ${near(e.deflection.high)}.`,
        w && s.value < 50 && `If it broke, ${w}.`,
        e.sharp && "It has a sharp inner corner; a small fillet makes the part and the answer better.",
        !e.calibrated && "The strength of the plastic is from a table, not from a test of your prints.", ...e.warnings].filter(Boolean).join("\n");
    },
  },
  airflow: {
    kind: "airflow",
    title: (e) => cap1(e.setup),
    about: (e) => (e.wind ? `Airflow · wind ${near(Math.hypot(...e.wind))} m/s` : "Airflow"),
    short: (e) => (!solved(e) ? "" : e.distrust ? "not reliable" : `air up to ${near(e.fastest)} m/s`),
    tip: (e) => (e.distrust ? cap1(e.distrust) : `The fastest air anywhere in the simulation, ${kmh(e.fastest)}`),
    hint: (e) => (e.wind ? `Wind of ${kmh(Math.hypot(...e.wind))}` : ""),
    modes: [["streamlines", "Streamlines", "The way the air goes, coloured by its speed"], ["speed", "Speed", "How fast the air is, on a slice"], ["pressure", "Pressure", "How much the air presses more or less than outside, in Pa, on a slice"], ["temperature", "Temperature", "How warm the air is, on a slice"]],
    line: (e) => (e.distrust ? cap1(e.distrust) : [`Fastest air ${near(e.fastest)} m/s`, ...flowNumbers(e).slice(0, 1)].join(", ")),
    more: (e) => (e.distrust ? `Do not trust these numbers. ${cap1(e.distrust)}` : cap1(flowNumbers(e).join(", "))), // the fastest air stands on the scale
    spot: { streamlines: "Fastest", speed: "Fastest", pressure: "Highest pressure", temperature: "Warmest" },
    steps: ["Rough flow", "Fine flow"],
    sure: (e) => [...flowRanges(e), `Calculated on cubes of ${near(e.grid)} mm. ${e.turbulent ? "The air swirls (it is turbulent), so the numbers are estimates." : "The air flows smoothly."}`, !e.settled && "The flow had not settled when the simulation ended.", e.typical_fan && "The fan is a typical one of its size, not the one you will buy.", ...e.warnings].filter(Boolean).join("\n"),
  },
};
/** What a person asks of a flow: how much goes through, and how warm it gets. */
/** Whether the new shape carries what it was made for: only the solves on that shape say so. */
const held = (e) => {
  const l = e.asked.loads || [], done = e.safety.filter((s) => s.after);
  if (!solved(e)) return l.length > 1 ? `for ${l.length} loads` : l.length ? `for ${l[0]}` : "";
  if (!done.length) return "strength not tested";
  if (done.length < l.length) return `${done.length} of ${l.length} loads tested`;
  if (done.some((s) => s.after.value < s.factor)) return "too weak";
  return l.length > 1 ? `holds ${l.length} loads` : `holds ${l[0]}`;
};
const heldTip = (e) => { const w = held(e); return !solved(e) || !w ? "" : w === "strength not tested" ? "The lighter shape was not simulated with its loads, so nobody knows yet what it holds" : /tested$/.test(w) ? "The other loads were not simulated on the lighter shape" : w === "too weak" ? "The lighter shape holds less than it needs for at least one load" : "Simulated again on the lighter shape: it holds its loads with the margin it needs"; };
/** What makes a lightened shape a rough one, in a few words for the row and the dock; "" for a finished one. */
export const flaw = (e) => {
  if (e.solver !== "lighten" || !solved(e)) return "";
  const said = (re) => e.warnings.map((w) => w.match(re)).find(Boolean), at = said(/round (\d+) of at most (\d+)/), cut = said(/(\d+) solves? of the design loop ran out/);
  return e.early ? `Unfinished shape: stopped ${at ? `at round ${at[1]} of ${at[2]}` : "early"}` : !e.settled ? `Unfinished shape: still changing${e.iterations ? ` after ${e.iterations} rounds` : ""}` : cut ? `Unfinished shape: ${cut[1]} calculations cut short` : "";
};

const request = ({ asked: a }) => cap1([a.to && `asked to keep ${near(100 * a.to)} % of the plastic`, a.min && `walls at least ${near(a.min)} mm`, a.symmetry > 0 && "symmetric", a.overhang && `overhangs up to ${near(a.overhang)}°`].filter(Boolean).map((t) => t.replace(/ (?=mm|%)/g, "\u00a0")).join(" · "));
const suggested = (e) => e.mode === "suggest";
/** The part is drawn by hand after the shape the solver suggests: that shape lies over it and never takes its place. */
export const over = (e) => (e?.mode === "over" ? e.over : null);
/** The drawn part that this part is only a guide for: the shape a solver worked out, never printed. */
export const guideFor = (name) => over(studies().find((e) => over(e) && e.part === name));
/** A volume as a share of the whole drawn part. */
export function ofDrawn(e, v) {
  const x = (100 * v) / part(over(e))?.info.volume;
  return !Number.isFinite(x) ? "" : x < 0.1 ? "under 0.1 %" : `${x < 10 ? +x.toFixed(1) : Math.round(x)} %`;
}
/** Where the drawn part lacks plastic of the suggestion: the few places that matter, and the rest in one sum. */
export function lacking(e) {
  const all = e.drawn?.lacking || [], sum = (l) => l.reduce((n, x) => n + x.volume, 0), least = 0.05 * sum(all);
  const main = all.filter((x) => x.volume >= least).slice(0, 5), rest = all.filter((x) => !main.includes(x));
  return { main, rest: rest.length ? `${main.length ? "The pins show where the solver suggested more material. Not pinned:" : "Solver suggested more material in"} ${rest.length}${all.length >= 10 ? " or more" : ""} ${main.length ? "smaller" : "small"} ${rest.length === 1 ? "place" : "places"}, ${ofDrawn(e, sum(rest))}${rest.length === 1 ? "" : " in all"}` : "" }; // the engine names ten
}
const covering = (e) => (e.drawn ? `${over(e)} has plastic in ${Math.round(100 * e.drawn.covers)} % of the solver's shape. ${Math.round(100 * e.drawn.excess)} % of ${over(e)} lies outside that shape` : "");
const least = (l) => l.filter(Boolean).reduce((a, b) => (!a || b.value < a.value ? b : a), null);
const lighter = (e) => { const known = e.mass.before && e.mass.after, x = Math.round(100 * (1 - (known ? e.mass.after / e.mass.before : e.kept))); return `${Math.abs(x)} % ${known ? (x < 0 ? "heavier" : "lighter") : `${x < 0 ? "more" : "less"} plastic`}`; };
const grams = (e) => e.mass.before && e.mass.after && `${near(e.mass.before, 3)} → ${near(e.mass.after, 3)} g`;
const flowNumbers = (e) => {
  const o = ["outlet", "gate", "fan", "inlet"].map((k) => e.openings.findLast((x) => x.rate && x.kind === k)).find(Boolean), t = e.temperatures.filter((x) => x.temperature).sort((a, b) => b.temperature.value - a.temperature.value)[0];
  return [t && `${t.name} reaches about ${near(t.temperature.value)} °C`, o && `about ${near(Math.abs(o.rate.value))} m³ of air an hour through "${o.name}"`].filter(Boolean);
};
/** The same numbers with how sure they are. */
const flowRanges = (e) => {
  const size = (r) => [r.low, r.high].map(Math.abs).sort((a, b) => a - b);
  return [...e.temperatures.filter((x) => x.temperature).map((x) => `${x.name}: ${near(x.temperature.value)} °C, somewhere from ${near(x.temperature.low)} to ${near(x.temperature.high)}.`),
    ...e.openings.filter((x) => x.rate).map((x) => { const [a, b] = size(x.rate); return `Through "${x.name}": ${near(Math.abs(x.rate.value))} m³ an hour, somewhere from ${near(a)} to ${near(b)}; that is ${near(Math.abs(x.rate.value) / 3.6)} litres a second.`; })];
};
/** The kinds a solved entry has, in the order of its solver. */
export const modesOf = (e) => over(e) ? [] : solver(e).modes.filter(([k]) => !solved(e) || e.solver !== "airflow" || e.kinds.includes(k));
export const firstKind = (e) => (e && (solver(e).first || solver(e).modes[0]?.[0])) || "strength";
SOLVERS.lighten = {
  kind: "lightening",
  title: (e) => (over(e) ? `Solver's shape for ${over(e)}` : cap1(e.setup)),
  about: (e) => (over(e) ? "A guide, not printed" : suggested(e) ? "Lightening · not applied to the part" : `Lightening · ${!e.setup.includes(e.part) ? e.part : held(e) || "whole part"}`),
  short: (e) => (!solved(e) ? "" : over(e) ? e.drawn ? `matches ${Math.round(100 * e.drawn.covers)} %` : "" : lighter(e)),
  tip: (e) => (!solved(e) ? "" : over(e) ? covering(e) : grams(e) ? `The part went from ${grams(e).replace("→", "to")}` : "How much of the plastic is gone"),
  hint: (e) => (over(e) || suggested(e) ? "" : heldTip(e)),
  asked: (e) => (over(e) && solved(e) ? `Computed for the same loads, as a guide. Only the drawn ${over(e)} is printed.` : solved(e) ? "" : request(e)), // solved, the result says more than the request
  modes: [["before", "Before", "The part as it is drawn"], ["after", "After", "What is left when the plastic that carries little is gone"]],
  first: "after",
  line: (e) => over(e) ? covering(e) || "The solver's shape is ready" : [lighter(e), grams(e), least(e.safety.map((s) => s.after)) && holds(least(e.safety.map((s) => s.after)))].filter(Boolean).join(", "),
  more(e) {
    if (over(e)) return [covering(e) && `${covering(e)}.`, request(e) && `${request(e)}.`].filter(Boolean).join("\n");
    const [a, b] = ["before", "after"].map((k) => least(e.safety.map((s) => s[k])));
    return [lighter(e), b && holds(b) + (a ? ` (${times(a.value)} before)` : "")].filter(Boolean).join(", ");
  },
  spot: {},
  steps: ["Original", "Taking away", "New shape", "Test"],
  sure: (e) => [!over(e) && request(e) && `${request(e)}.${e.asked.to ? " That is a share of the solid volume, with the zones it must not touch. The grams are of the printed part, with its walls and infill." : ""}`, (e.asked.grid || e.grid) && `Calculated on cubes of ${near(e.asked.grid || e.grid)} mm.`, e.thinnest && `The thinnest place is ${near(e.thinnest)} mm.`, ...e.safety.filter((s) => s.after).map((s) => `${cap1(s.load)}: ${holds(s.after)}${between(s.after, times)}, needs ${times(s.factor)}${s.before ? `; ${times(s.before.value)} before it was lightened` : ""}.`), over(e) ? "" : suggested(e) ? "The part in the design is still the original." : !e.checked && "The new shape was not tested for all of its loads.", !e.settled && !e.early && !e.warnings.some((w) => w.includes("had not settled")) && "It had not settled when the rounds were over.", ...e.warnings.map(cap1)].filter(Boolean).join("\n"),
};
/** A solver this page does not know still gets its row. */
const OTHER = { title: (e) => cap1(e.setup), about: (e) => e.part || "", short: () => "", modes: [], line: () => "", more: () => "", spot: {}, steps: [], sure: () => "" };
export const solver = (e) => SOLVERS[e.solver] || OTHER;

// ---------- what there is ----------

export const studies = () => app.model?.fields || [];
export const study = (setup) => studies().find((e) => e.setup === setup);
export const solved = (e) => e?.status === "solved";

/** The command that is solving this design now, as saved or as a variant. */
export function running() {
  return runningOf(app.sim.runs);
}
export const elapsed = (s) => s.elapsed + (s.status === "running" ? (performance.now() - app.sim.at) / 1000 : 0);

export function stepName(e, s) {
  if (s.solver === "lighten") return { envelope: "Testing the original", optimise: "Taking plastic away", shape: "Drawing the new shape", verify: "Testing the new shape" }[s.stage] || "Starting";
  const steps = solver(e || { solver: s.solver }).steps, name = steps[Math.min(s.pass, steps.length) - 1] || "Starting";
  return s.stage === "results" ? "Reading the results" : s.stage === "grid" ? `${name}: laying the cubes` : `${name}: solving`;
}

/** Solved a moment ago, and the page does not have the new model yet. */
const landing = (e) => !solved(e) && performance.now() - app.sim.at < 8000 && app.sim.watched.has(e.setup)
  && app.sim.runs.findLast((r) => !r.variant && r.solves.some((x) => x.setup === e.setup))?.solves.find((x) => x.setup === e.setup).status === "solved";

/** Of a slow simulation (manual=true), which no plain check starts. */
const ASK = "It is slow, so it runs only on request: ask the agent to run it.";
/** Does a check wait for one of these? The words for it. */
export const onRequest = (f) => (waits(f) !== "Simulating" && (f.setups || []).map(study).some((e) => e && e.manual && !solved(e)) ? ASK : "");

/** How the run of a simulation stands: one word, its colour, and a line. Never a verdict. */
export function tell(e) {
  const say = (key, chip, tone, line) => ({ key, chip, tone, line });
  const run = running(), s = run && !run.variant && run.solves.find((x) => x.setup === e.setup);
  if (s?.status === "running") return { ...say("running", "Simulating", "live", stepName(e, s)), solve: s };
  if (s?.status === "waiting") return say("waiting", "Queued", "live", "Waiting for another simulation to end");
  if (s?.status === "queued" && !solved(e)) return say("queued", "Queued", "live", "Waiting for its turn");
  if (landing(e)) return say("running", "Simulating", "live", "Reading the results");
  if (e.status === "unknown") return say("unknown", "Failed to run", "warn", cap1(e.missing || "The simulation gave no answer."));
  if (!solved(e)) {
    const old = app.sim.runs.findLast((r) => !r.variant && r.solves.some((x) => x.setup === e.setup && !["stored", "solved"].includes(x.status)));
    const was = old && !running() && old.solves.find((x) => x.setup === e.setup);
    if (old?.status === "lost") return say("stopped", "Stopped", "none", e.solver === "lighten" ? "Stopped before it was done. The next run goes on from there." : "Stopped before it was done.");
    if (was?.status === "stopped") return say("stopped", "Stopped", "none", cap1(was.reason || "The last simulation was stopped."));
    const last = e.last_safety ? ` Before, it held ${times(e.last_safety)} the load.` : "";
    const ask = e.manual ? ` ${ASK}` : "";
    if (e.why === "changed") return say("stale", "Out of date", "none", `The design changed since it was simulated.${last}${ask}`);
    if (e.why === "version") return say("stale", "Out of date", "none", `Simulated by another version of ReOpenSCAD.${e.old_shape ? " The shape shown is the older one." : ""}${last}${ask}`);
    const from = e.why === "shape" && studies().find((x) => x.solver === "lighten" && !solved(x) && (!e.part || x.part === e.part));
    if (["changed", "version"].includes(from?.why)) return say("stale", "Out of date", "none", "Waits for the lighter shape, which is out of date.");
    if (e.why === "shape") return say("never", "Not simulated", "none", "Waits for the lighter shape.");
    return say("never", "Not simulated", "none", `Not simulated yet.${ask}`);
  }
  if (e.distrust) return say("doubt", "Not reliable", "warn", solver(e).line(e));
  if (flaw(e)) return say("rough", "Unfinished", "warn", solver(e).line(e));
  return say("solved", "Simulated", "none", solver(e).line(e));
}

/** One line for all simulations without a result, so that the rows need not repeat it. */
export function summary() {
  const l = studies().map((e) => ({ e, t: tell(e) })).filter(({ e, t }) => !solved(e) && t.tone !== "live");
  if (!l.length) return "";
  const by = new Map();
  for (const { t } of l) by.set(t.chip, (by.get(t.chip) || 0) + 1);
  return [...by].map(([chip, n]) => `${n} ${chip.charAt(0).toLowerCase()}${chip.slice(1)}`).join(", ");
}

/** The checks that rely on a simulation. */
export const relying = (e) => findings().filter((f) => f.setups?.includes(e.setup));
/** What they say together, in a few words, and the tone of the worst. */
export function rely(e) {
  const l = relying(e), n = (s) => l.filter((f) => f.status === s).length;
  const words = [["fail", n("fail") === 1 ? "fails" : "fail"], ["unknown", "unknown"], ["waiting", n("waiting") === 1 ? "waits" : "wait"], ["pass", n("pass") === 1 ? "passes" : "pass"]].filter(([s]) => n(s));
  const total = `${l.length} check${l.length === 1 ? "" : "s"}`;
  const tone = { fail: "fail", unknown: "warn", waiting: "none", pass: "pass" }[words[0]?.[0]] || "none";
  return { list: l, tone, text: !l.length ? "" : words.length === 1 ? `${total} ${words[0][1]}` : `${total}: ${words.map(([s, w]) => `${n(s)} ${w}`).join(", ")}` };
}
/** Why a check has no answer yet, in words, by the simulation it waits for. */
export function waits(f) {
  const t = (f.setups || []).map(study).filter((e) => e && !solved(e)).map(tell).find((x) => x) || {};
  return t.key === "stale" ? "Out of date" : ["running", "waiting", "queued"].includes(t.key) ? "Simulating" : "Waiting for simulation";
}
/** The state that asks for most, for the button that stands in for the list. */
export const worst = () => ["live", "warn", "none"].find((t) => studies().some((e) => tell(e).tone === t)) || "none";

// ---------- progress ----------

let ticker = 0;
export function onProgress({ runs }) {
  const s = app.sim;
  s.runs = runs; s.at = performance.now();
  const run = running();
  if (!run) setTimeout(changed, 8100); // if a result never comes, say so
  if (run && !run.variant) for (const x of run.solves) if (x.status === "running") s.watched.add(x.setup);
  // the clock goes on between two records
  if (run && !ticker) ticker = setInterval(() => { if (running()) app.onTick?.(); else { clearInterval(ticker); ticker = 0; } }, 500);
  changed();
}

/** After a new model: a result that the person saw being made opens by itself, if they are not busy. */
export function arrived() {
  const s = app.sim, done = [...s.watched].map(study).find(solved);
  for (const n of [...s.watched]) if (solved(study(n))) s.watched.delete(n);
  const busy = app.field || app.focus || app.composer || app.thread || app.points.length || app.anim || app.section.on || app.gap.a || document.activeElement?.matches?.("textarea, input");
  if (done && !busy) setField(done.setup, firstKind(done));
}

// ---------- results on the model ----------

// Results of this model, by setup and kind: the switch between two of them, and the shots of an
// animated view, do not wait for the server a second time.
let cache = new Map();
export function dropFields() {
  for (const r of cache.values()) { r.dead = true; if (r.data) app.renderer.freeFine(r.data.gpu); for (const x of r.made || []) { x.dead = true; app.renderer.free(x.gpu); } }
  cache = new Map();
  app.flow?.drop();
}

/** `{ data, error, wait }`: fetches a result once. */
export function fetchField(setup, kind) {
  const key = `${setup}\n${kind}`, e = study(setup);
  if (cache.has(key)) return cache.get(key);
  const r = { data: null, error: null, wait: null, at: performance.now() };
  cache.set(key, r);
  if (!solved(e)) { r.error = "missing"; return r; }
  if (!e.kinds.includes(kind)) { r.error = "Nothing on this part is far enough from its mounts and loads to be judged."; return r; }
  r.wait = api.field({ setup, kind, part: e.part }).then((d) => {
    if (r.dead) return;
    if (d.revision !== app.model.revision) { load(); return; }
    r.data = prepare(e, kind, d);
  }).catch((x) => { r.error = x.message; }).then(changed);
  return r;
}

/** Pins a place of the design to the surface, so that it can follow the bent shape. */
export const pinTo = (f, at) => { const q = M.point(M.inverse(part(f.part).matrix), at); return { at: q, k: nearest(f.pos, q) }; };
const nearest = (pos, at) => {
  let best = Infinity, k = 0;
  for (let i = 0; i < pos.length; i += 3) {
    const d = (at[0] - pos[i]) ** 2 + (at[1] - pos[i + 1]) ** 2 + (at[2] - pos[i + 2]) ** 2;
    if (d < best) { best = d; k = i; }
  }
  return k;
};
const NICE = [1, 2, 5];
const niceDown = (x) => { const p = 10 ** Math.floor(Math.log10(x)); return p * NICE.findLast((n) => n * p <= x * 1.0001); };

function prepare(e, kind, d) {
  const p = part(e.part);
  let peak = 0;
  for (let i = 0; i < d.moves.length; i += 3) {
    if (!Number.isFinite(d.moves[i] + d.moves[i + 1] + d.moves[i + 2])) d.moves[i] = d.moves[i + 1] = d.moves[i + 2] = 0;
    peak = Math.max(peak, Math.hypot(d.moves[i], d.moves[i + 1], d.moves[i + 2]));
  }
  const [lo, hi] = p.info.bounds, size = M.len(M.sub(hi, lo));
  d.peak = peak;
  // The colours, the scale and the mark agree: all are of the surface as it is drawn. The number of the
  // checks, `band`, is read by the solver from its own cubes and can be another one.
  let k = -1;
  for (let i = 0; i < d.filled.length; i++) if (d.edge[i] > 0 && Number.isFinite(d.filled[i]) && (k < 0 || d.filled[i] > d.filled[k])) k = i;
  d.shown = k < 0 ? d.band.value : d.filled[k];
  if (k >= 0) d.marks = [{ ...d.marks[0], at: [d.pos[3 * k], d.pos[3 * k + 1], d.pos[3 * k + 2]] }];
  d.top = Math.max(1e-12, d.shown);
  d.limit = kind === "strength" && d.factor > 0 ? 1 / d.factor : null;
  // more than a quarter of its own size is no longer a picture of the part
  d.cap = peak ? Math.max(1, niceDown((0.25 * size) / peak)) : 1;
  const home = M.inverse(placed(p, d.state).matrix);
  const pin = (at) => { const q = M.point(home, at); return { at: q, k: nearest(d.pos, q) }; };
  for (const m of d.marks) m.pin = { at: m.at, k: nearest(d.pos, m.at) };
  for (const l of d.loads) l.pin = pin(l.at);
  for (const s of d.supports) s.pin = pin(s.at);
  d.gpu = app.renderer.uploadField(d);
  return d;
}

/** Where a pinned place is on screen now: it moves with the bent shape. In part coordinates. */
export const bent = (f, { at, k }) => [0, 1, 2].map((i) => at[i] + f.scale * f.moves[k + i]);

const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
export const clampScale = (f, x) => M.clamp(x, 0, f.cap ?? x);

/** Against the limit a strong part is one flat blue: then the colours run to its highest value. */
const spreads = (f) => !!f.limit && f.top < f.limit && f.top < 0.5 * f.limit;
/** The end of the colour scale. */
export const topOf = (f) => (f.limit && !f.spread ? f.limit : f.top);

/**
 * Puts a result on the model, `mix` 0 to 1 of its colour and the shape bent `scale` times.
 * The one way in for the person's choice and for animated views.
 */
export function pose(setup, kind, { mix = 1, scale = null, check = false, film = false, grow = null } = {}) {
  if (study(setup)?.solver === "airflow") return poseAir(setup, kind, mix, check, film);
  if (over(study(setup))) return poseOver(setup, kind, check, film, grow);
  if (study(setup)?.solver === "lighten") return poseSwap(setup, kind, check, film, grow);
  if (app.field?.source === AIR || app.field?.source?.shape) clearField();
  let f = app.field;
  if (!f || f.setup !== setup || f.kind !== kind) {
    const e = study(setup), r = fetchField(setup, kind);
    f = app.field = { setup, kind, entry: e, part: e?.part, source: r, check, film, scale: 0, mix: 0, spread: false, play: null, ease: null };
  }
  if (!f.gpu && f.source.data) { Object.assign(f, f.source.data); f.spread = spreads(f); }
  f.error = f.source.error;
  f.max = f.gpu ? topOf(f) : 1;
  if (f.gpu) { f.mix = mix; if (scale !== null) f.scale = clampScale(f, scale); }
  return f;
}
export function clearField() { if (app.field?.source === AIR) app.flow?.hide(); app.field = null; }

const AIR = {}; // stands for a fetched result: flow.js keeps its own
/** Air is drawn by flow.js, over the plain model. Its walls go see-through, except in a wind: there the air is outside. */
function poseAir(setup, kind, mix, check, film) {
  if (app.field?.source !== AIR) app.field = null;
  let f = app.field;
  if (!f || f.setup !== setup || f.kind !== kind) {
    const e = study(setup);
    f = app.field = { setup, kind, entry: e, part: null, source: AIR, check, film, scale: 0, mix: 0, shell: false, air: null, ease: null, play: null, error: null };
  }
  f.mix = mix;
  if (!solved(f.entry)) f.error = "missing";
  else if (!f.entry.kinds.includes(kind)) f.error = "This flow has no heat, so there is no temperature.";
  else if (!app.flow) f.error = "This page cannot draw air.";
  else { f.air = app.flow.show(setup, kind, { mix, film }); f.error = f.air?.error || null; }
  f.shell = !!f.air?.ready && !f.entry.wind;
  return f;
}
/** The forms of a lightened part, fetched once: the original, the lightened one, and those between. */
export function fetchShape(setup) {
  const key = `${setup}\nshape`, e = study(setup);
  if (cache.has(key)) return cache.get(key);
  const r = { shape: true, forms: null, all: null, ghost: null, made: [], error: solved(e) ? null : "missing" };
  cache.set(key, r);
  if (r.error) return r;
  const own = part(over(e) || e.part), get = async (kind, at) => {
    const s = makePart({ ...own.info, scan: false }, await api.shape(setup, kind, at), null, kind !== "before");
    if (r.dead) { s.dead = true; app.renderer.free(s.gpu); } else r.made.push(s);
    return s;
  };
  if (over(e)) {
    get("after").then((s) => { if (!r.dead) r.ghost = s; }).catch((x) => { r.error = x.message; }).then(changed);
    return r;
  }
  // the part is one of the two ends itself
  const other = suggested(e) ? "after" : "before";
  get(other).then(async (s) => {
    const ends = other === "after" ? [own, s] : [s, own];
    if (r.dead) return;
    r.forms = ends; changed();
    const between = await Promise.all((e.snapshots || []).map((at) => get("step", at)));
    if (!r.dead) r.all = [ends[0], ...between, ends[1]];
  }).catch((x) => { r.error = r.forms ? null : x.message; }).then(changed);
  return r;
}
/** The part before or after its lightening, in its place: `show` is how far on the way it is, over all forms when it is `growing`. */
function poseSwap(setup, kind, check, film, show) {
  if (app.field?.source === AIR) clearField();
  let f = app.field;
  if (!f || f.setup !== setup) {
    const e = study(setup);
    f = app.field = { setup, kind, entry: e, part: e?.part, source: fetchShape(setup), check, film, scale: 0, mix: 1, show: 0, forms: null, ease: null, play: null };
  }
  Object.assign(f, { kind, check, film, forms: kind === "growing" && f.source.all || f.source.forms, error: f.source.error });
  if (show !== null) f.show = show;
  return f;
}
/** A shape whose outline is there too: the worker sends that a little later, and without it the ghost looks like another one. */
const ready = (s) => (s && (s.tree || !s.T) ? s : null);
/** The suggested shape over the drawn part, `mix` 0 to 1 of the way in. */
function poseOver(setup, kind, check, film, mix) {
  if (app.field?.source === AIR) clearField();
  let f = app.field;
  if (!f || f.setup !== setup) {
    const e = study(setup);
    f = app.field = { setup, kind, entry: e, part: over(e), source: fetchShape(setup), scale: 0, mix: 0, ghost: null, ease: null, play: null };
  }
  Object.assign(f, { kind, check, film, ghost: ready(f.source.ghost), error: f.source.error });
  if (mix !== null) f.mix = mix;
  return f;
}
/** The growth of the new form once more. */
export function growField() { if (app.field?.source.shape) setField(app.field.setup, "growing", app.field.check); }

/** The air moves on, unless a showcase is held. True while it moves. */
export function stepAir(now) {
  const f = app.field;
  if (!f?.air?.ready || app.anim && app.anim.paused !== null) return false;
  return !!app.flow.step(now);
}

/** One quiet line for a person about a result that its solver doubts, "" for none: `text`, and what the solver says. */
export function doubt(e) {
  const l = solved(e) ? e.warnings : [], find = (re) => { for (const w of l) { const m = w.match(re); if (m) return [m, w]; } return [null, ""]; };
  let [m, w] = find(/presses against what is behind it \(([\d.,]+) N\)/);
  if (m) return { text: `The part presses on the wall behind it with ${m[1]} N, but this simulation has no wall there: ${/may be false/.test(w) ? "the weakest spot may be false" : "the stress around that screw is false"}`, said: w };
  [m, w] = find(/^keep\(\) is (\d+) % .*leaves (.*?) to design with.*Use to=([\d.]+)/);
  if (m) return { text: `The zones that must stay are ${m[1]} % of the part, so little was left to shape. Keeping ${near(100 * m[3])} % of the plastic or more gives it room`, said: w };
  [m, w] = find(/^thin skins of ([\d.]+) mm/);
  if (m) return { text: `Thin skins of ${m[1]} mm are left beside a zone that must stay empty: too thin to print`, said: w };
  return null;
}

/** Parts in a wind with room round them, as points: from there one sees the air come and go. */
export function windRoom([lo, hi]) {
  const by = 0.45 * M.len(M.sub(hi, lo));
  return M.corners([lo.map((x) => x - by), hi.map((x) => x + by)]);
}

/** The person opens a result (or a check does); without `kind`, closes it. */
/** Brings what a result is about into view, unless it is well in view already: for air the design, not all the air round it. `flown` is where the camera went. */
function look(e) {
  const air = e.solver === "airflow", own = app.parts.filter((p) => p.name === (over(e) || e.part) && p.info.bounds), whole = (l) => air && visibleBox(l), seen = air ? app.parts.filter((p) => p.info.bounds && shown(p)) : [], drawn = seen.filter((p) => !p.info.ref);
  const pts = air ? M.corners(whole(drawn.length ? drawn : seen) || M.emptyBox()).filter((c) => c.every(Number.isFinite)) : own.flatMap((p) => M.corners(p.info.bounds).map((c) => M.point(p.goal || p.matrix, c)));
  if (!pts?.length) return;
  const now = app.camera.move?.to || app.camera.get(), to = app.camera.framing(pts, now.az, now.el, air ? 1.6 : 1.8);
  const small = now.height > 1.5 * to.height, large = now.height < 0.65 * to.height, aside = M.len(M.sub(now.target, to.target)) > 0.35 * now.height;
  if (small || large || aside) app.camera.go(app.sim.flown = to, 650);
}

export async function setField(setup, kind, check = false) {
  const e = study(setup);
  if (e && check && !kind) kind = firstKind(e);
  const was = app.field?.setup === setup && app.field.gpu ? app.field : null, before = app.field?.setup === setup && app.field.forms ? app.field : null;
  app.stopFilm?.();
  if (!check) app.focus = null;
  clearField();
  if (!e || !kind) { settle(180); return; }
  if (app.dev.on) setHeat(false);
  setState(e.state);
  app.exploded = false; app.composer = null;
  if (e.part) app.hidden.delete(over(e) || e.part);
  if (!was && !before && !check && solved(e)) look(e);
  app.sim.last = setup;
  if (e.solver === "airflow") {
    const f = pose(setup, kind, { mix: 0, check });
    f.ease = { start: performance.now(), ms: reduced() ? 1 : 650 };
    settle(180);
    return;
  }
  if (over(e)) {
    pose(setup, kind, { check }).ease = { start: performance.now(), ms: reduced() ? 1 : 350 };
    settle(180);
    return;
  }
  if (e.solver === "lighten") {
    // first the original stands there for a moment, then the new form comes out of it
    const f = pose(setup, before || kind === "before" || (check && kind === "after") ? kind : "growing", { check }), from = before && kind !== "growing" ? before.show : 0;
    f.show = from;
    f.ease = { from, to: kind === "before" ? 0 : 1, start: performance.now() + (from || reduced() ? 0 : 450), ms: reduced() ? 1 : f.kind === "growing" ? 2600 : 350 };
    settle(180);
    return;
  }
  const f = pose(setup, kind, { mix: 0, check });
  settle(180);
  if (f.source.wait && !f.source.data) await f.source.wait;
  if (app.field !== f) return;
  pose(setup, kind, { mix: was ? 1 : 0, scale: was ? was.scale : 0 });
  if (!f.gpu) { changed(); return; }
  if (was?.play) f.play = was.play;
  else if (app.sim.play && f.peak) f.play = { start: performance.now(), shown: performance.now() }; // from the shape at rest, the colours fading in
  else easeTo(f, clampScale(f, app.sim.scale), 1, was ? 200 : 650);
  settle(180);
}

function easeTo(f, scale, mix, ms) {
  if (reduced()) ms = 0;
  f.ease = { from: f.scale, to: scale, m0: f.mix, m1: mix, start: performance.now(), ms: Math.max(1, ms) };
  app.redraw();
}
/** The exaggeration the person asked for. */
const wanted = (f) => clampScale(f, app.sim.scale);
export function setScale(x) {
  const f = app.field;
  choose(x === 1 ? "true" : "large");
  if (!f?.gpu) return;
  f.play = null;
  easeTo(f, clampScale(f, x), 1, 300);
  changed();
}
export function playField() {
  const f = app.field;
  choose("play");
  if (!f?.gpu || f.play) return;
  // starts from where the shape is now
  const t = Math.acos(M.clamp(1 - (2 * f.scale) / wanted(f), -1, 1)) / (2 * Math.PI);
  f.ease = null; f.mix = 1; f.play = { start: performance.now() - t * PERIOD };
  changed();
}
const PERIOD = 2600;

/** Moves the bending on; true while it still moves. */
export function stepField(now) {
  const f = app.field;
  if (f?.source === AIR && !f.film && f.ease) {
    if (!f.air?.ready) f.ease.start = now; // fades in when it is there
    const x = M.clamp((now - f.ease.start) / f.ease.ms, 0, 1);
    const had = [f.air?.ready, f.error].join();
    pose(f.setup, f.kind, { mix: x, check: f.check });
    if ([f.air?.ready, f.error].join() !== had) changed(); // the dock follows
    if (x === 1 || f.error) f.ease = null;
    return f.air?.ready && !!f.ease;
  }
  if (over(f?.entry)) {
    if (f.film || !f.ease) return false;
    if (!f.ghost) {
      f.ease.start = now; f.ghost = ready(f.source.ghost); f.error = f.source.error;
      if (f.ghost || f.error) changed(); // the dock follows
      if (f.error) f.ease = null;
      return !!f.ease;
    }
    f.mix = M.clamp((now - f.ease.start) / f.ease.ms, 0, 1);
    if (f.mix === 1) f.ease = null;
    return true;
  }
  if (f?.source.shape && !f.film && f.ease) {
    const ready = f.source.forms && (f.kind !== "growing" || f.source.all);
    if (!ready) {
      if (f.source.forms && !f.forms) { pose(f.setup, f.kind, { check: f.check }); settle(180); changed(); }
      f.error = f.source.error; f.ease.start = Math.max(f.ease.start, now + 300);
      if (f.error) f.ease = null;
      return !!f.ease;
    }
    if (f.forms !== (f.kind === "growing" ? f.source.all : f.source.forms)) { pose(f.setup, f.kind, { check: f.check }); settle(180); changed(); }
    const x = M.clamp((now - f.ease.start) / f.ease.ms, 0, 1);
    f.show = M.mix(f.ease.from, f.ease.to, f.kind === "growing" ? x : x * x * (3 - 2 * x));
    if (x === 1) { f.ease = null; if (f.kind === "growing") { pose(f.setup, "after", { check: f.check }); f.show = 1; changed(); } }
    return true;
  }
  if (!f?.gpu || f.film) return false;
  if (f.play) { if (f.mix < 1) f.mix = f.play.shown ? Math.min(1, (now - f.play.shown) / 500) : 1; f.scale = wanted(f) * (0.5 - 0.5 * Math.cos(((now - f.play.start) / PERIOD) * 2 * Math.PI)); return true; }
  if (!f.ease) return false;
  const a = f.ease, x = M.clamp((now - a.start) / a.ms, 0, 1), e = x * x * (3 - 2 * x);
  f.scale = M.mix(a.from, a.to, e); f.mix = M.mix(a.m0, a.m1, Math.min(1, e * 1.6));
  if (x === 1) f.ease = null;
  return true;
}

/** A value in words. */
export function fieldValue(f, v) {
  if (!Number.isFinite(v)) return "not judged";
  return f.kind === "strength" ? `${near(100 * v)} %` : `${near(v, 3)} ${f.unit}`;
}

/** The number the checks read, where it is not the highest one on the surface; "" where they agree. */
export function apart(f) {
  const a = f.band?.value, b = f.shown;
  return !Number.isFinite(a) || !(b > 0) || Math.abs(a - b) <= 0.03 * a || fieldValue(f, a) === fieldValue(f, b) ? "" : fieldValue(f, a);
}

/** The place under a ray on the bent shape: `{ part, point, home, normal, value }`. */
export function probe(o, d, cutPlane) {
  const f = app.field, p = part(f.part), inv = M.inverse(p.matrix), a = M.point(inv, o), u = M.turn(inv, d);
  const { pos, moves, idx, scale: s } = f;
  let best = Infinity, hit = null;
  const v = (i, k) => pos[i + k] + s * moves[i + k];
  for (let t = 0; t < idx.length; t += 3) {
    const i = 3 * idx[t], j = 3 * idx[t + 1], k = 3 * idx[t + 2];
    const x0 = v(i, 0), y0 = v(i, 1), z0 = v(i, 2);
    const e1x = v(j, 0) - x0, e1y = v(j, 1) - y0, e1z = v(j, 2) - z0, e2x = v(k, 0) - x0, e2y = v(k, 1) - y0, e2z = v(k, 2) - z0;
    const px = u[1] * e2z - u[2] * e2y, py = u[2] * e2x - u[0] * e2z, pz = u[0] * e2y - u[1] * e2x, det = e1x * px + e1y * py + e1z * pz;
    if (Math.abs(det) < 1e-14) continue;
    const tx = a[0] - x0, ty = a[1] - y0, tz = a[2] - z0, b1 = (tx * px + ty * py + tz * pz) / det;
    if (b1 < 0 || b1 > 1) continue;
    const qx = ty * e1z - tz * e1y, qy = tz * e1x - tx * e1z, qz = tx * e1y - ty * e1x, b2 = (u[0] * qx + u[1] * qy + u[2] * qz) / det;
    if (b2 < 0 || b1 + b2 > 1) continue;
    const r = (e2x * qx + e2y * qy + e2z * qz) / det;
    if (r >= best) continue;
    if (cutPlane) { const w = M.add(o, M.mul(d, r)); if (M.dot(cutPlane, w) + cutPlane[3] > 0) continue; }
    best = r; hit = { i, j, k, b1, b2, n: [e1y * e2z - e1z * e2y, e1z * e2x - e1x * e2z, e1x * e2y - e1y * e2x] };
  }
  if (!hit) return null;
  const { i, j, k, b1, b2 } = hit, b0 = 1 - b1 - b2, at = (arr, q) => b0 * arr[i / q] + b1 * arr[j / q] + b2 * arr[k / q];
  const home = [0, 1, 2].map((c) => b0 * pos[i + c] + b1 * pos[j + c] + b2 * pos[k + c]);
  let n = M.unit(M.turn(p.matrix, hit.n));
  if (M.dot(n, d) > 0) n = M.mul(n, -1);
  return { part: p, tri: -1, t: best, point: M.add(o, M.mul(d, best)), home: M.point(p.matrix, home), normal: n, value: at(f.edge, 3) > 0 ? at(f.filled, 3) : NaN };
}
