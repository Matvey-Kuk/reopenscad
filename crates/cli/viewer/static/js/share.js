// How far a running simulation is, from the records of `progress` alone. No page is needed for it,
// so that the title of a tab in the background can say it too.
import { clamp } from "./math.js";

const LIVE = ["running", "waiting", "queued"];
/** The command of these that is solving now, as saved or as a variant. */
export const runningOf = (runs) => runs.findLast((r) => r.status === "running" && r.solves.some((s) => LIVE.includes(s.status))) || null;
/** The solve in hand of a run. */
export const inHand = (run) => run?.solves.find((s) => s.status === "running") || run?.solves.find((s) => s.status === "waiting") || run?.solves.find((s) => s.status === "queued") || null;

/** 0 to 1: how far the error of the pass in hand has fallen, on a log scale. Air is averaged over
 *  time instead: it needs its least number of steps, and then goes on until it settles. */
export function fallen(s) {
  if (s.solver === "lighten") return s.stage === "optimise" && s.lighten ? s.lighten.iteration / Math.max(1, s.lighten.of) : s.stage === "optimise" ? 0 : 1;
  if (s.flow && s.stage !== "results") {
    const { step, min_steps: least, max_steps: most } = s.flow;
    return step < least ? (0.85 * step) / least : clamp(0.85 + (0.15 * (step - least)) / Math.max(1, most - least), 0, 1);
  }
  const end = Math.log10(s.target), c = s.curve;
  if (s.stage === "grid" || !c.length) return 0;
  if (s.stage === "results") return 1;
  const top = Math.max(0, c[0]);
  return clamp((top - Math.min(...c.slice(-3))) / (top - end), 0, 1);
}

/** What calculated a flow, running or done, and why it was not the graphics processor. Nothing for
 *  results from before this was told, and for solvers that do not tell. */
export function ranOn({ ran_on: on, fell_back: why }) {
  const where = { gpu: "on the graphics processor", processor: "on the processor" }[on];
  return !where ? "" : why ? `${where}: ${why}` : where;
}

/** The percent of a run: that of the bar in the dock, and of all its simulations when it has several.
 *  Results that were there before the run count for nothing. `null` while nothing can be counted. */
export function percent(run) {
  const all = run.solves.filter((s) => s.status !== "stored"), done = all.filter((s) => !LIVE.includes(s.status)).length, s = inHand(run);
  const counts = s?.status === "running" && (s.stage === "solve" || s.stage === "optimise"), x = counts ? fallen(s) : 0;
  const share = (done + (Number.isFinite(x) ? x : 0)) / Math.max(1, all.length);
  return share > 0 ? Math.min(99, Math.round(100 * share)) : null;
}

/** `42 % · case.reopenscad` while a simulation of these runs, `… · case.reopenscad` before it can be
 *  counted, the plain name otherwise: the only status that the title of the tab may have. */
export function titled(name, ...files) {
  const run = files.map(runningOf).find(Boolean), p = run && percent(run);
  return run ? `${p === null ? "…" : `${p}\u00a0%`} · ${name}` : name;
}
