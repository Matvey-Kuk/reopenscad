// What the agent is doing on this design, acted out: a banner and a sweep while one of its
// commands runs, then its verdict, the parts it touched lighting up, the places it measured
// pulsing on the model with a line between the two ends, and the planes it cut drawn in
// place. The server sends the newest commands with every `activity` event (see API.md).
import { app, changed, part } from "./app.js";

// A command is over in a fraction of a second: it is shown working for at least SHOW ms,
// then its findings hold for HOLD ms and fade over FADE ms.
const SHOW = 1500, HOLD = 10000, FADE = 2500, STALE = 600;
export const DOING = { check: "checking the design", measure: "measuring", render: "looking at the model", export: "exporting files", compare: "comparing", info: "reading the design", comments: "reading comments", scan: "reading the scan" };
const DID = { check: "checked the design", measure: "measured", render: "looked at the model", export: "exported files", compare: "compared", info: "read the design", comments: "read the comments", scan: "read the scan" };
const RESULT = { pass: "all good", fail: "found problems", error: "did not build", usage: "wrong command" };

const agent = app.agent = { entries: new Map(), loaded: false, last: null };
let ticking = false;

export function onActivity(data) {
  const first = !agent.loaded, now = performance.now();
  agent.loaded = true;
  for (const e of data.entries) {
    const item = agent.entries.get(e.id) || { old: first };
    const was = item.status;
    Object.assign(item, e);
    // a command that never reported its end (killed) is not "working" for ever
    item.stale = e.status === "running" && data.now - e.started > STALE;
    if (!item.old && item.seen === undefined) item.seen = now;
    if (e.status === "done" && was !== "done" && !item.old) item.ended = Math.max(now, item.seen + SHOW);
    agent.entries.set(e.id, item);
  }
  for (const id of [...agent.entries.keys()].slice(0, -40)) agent.entries.delete(id);
  changed();
  tick();
}

// the record of a solving command tells when its process is gone
const killed = (e) => app.sim.runs.some((r) => r.id === e.id && r.status === "lost");
const isWorking = (e, now) => !e.old && !e.stale && !killed(e) && (e.status === "running" ? now - e.seen < STALE * 1000 : now < e.ended);
export const working = () => { const now = performance.now(); return [...agent.entries.values()].filter((e) => isWorking(e, now)); };

/** 1 while an ended command's findings hold, down to 0 over the fade; 0 before it is shown. */
const level = (e, now) => (e.ended === undefined || now < e.ended ? 0 : Math.max(0, Math.min(1, (HOLD + FADE - (now - e.ended)) / FADE)));

const inState = (s) => (s || "assembled") === app.state;

/** The places to draw now: [{ at, to, label, kind, fade, age }]. */
export function marksNow() {
  const now = performance.now(), out = [];
  for (const e of agent.entries.values()) {
    const fade = level(e, now);
    if (fade > 0) for (const m of e.marks || []) if (inState(m.state)) out.push({ ...m, fade, age: now - e.ended });
  }
  return out;
}

/** Section planes of the commands shown now: [{ axis, at, fade, age, busy }]. */
export function planesNow() {
  const now = performance.now(), out = [];
  for (const e of agent.entries.values()) {
    const busy = isWorking(e, now), fade = busy ? 1 : level(e, now);
    if (fade > 0) for (const p of e.planes || []) out.push({ ...p, fade, busy, age: now - e.seen });
  }
  return out;
}

export function banner() {
  const now = performance.now(), busy = working(), last = agent.last && level(agent.last, now) > 0 ? agent.last : null;
  if (busy.length) { const e = busy[busy.length - 1]; return { busy: true, text: `Agent is ${DOING[e.command] || e.command}`, title: `reopenscad ${e.command} ${e.args}` }; }
  if (last) return { busy: false, result: last.result, text: `Agent ${DID[last.command] || last.command}: ${RESULT[last.result] || last.result}`, title: `reopenscad ${last.command} ${last.args}` };
  return null;
}

/** The newest commands, newest first, for the list in the panel. */
export function feed(n = 6) {
  const now = performance.now(), solves = (e) => app.sim.runs.some((r) => r.id === e.id && r.status === "running"); // may take longer than STALE
  return [...agent.entries.values()].slice(-n).reverse().map((e) => ({
    id: e.id, busy: isWorking(e, now) || (e.status === "running" && (!e.stale || solves(e)) && !killed(e)), result: e.result, text: `${e.command} ${e.args.replace(/^\S+\.reopenscad\S*\s*/, "").replace(/\s*(-o|--out)[ =]\S+/, "")}`.trim(), title: `reopenscad ${e.command} ${e.args}`,
    finished: e.finished, count: (e.marks || []).length + (e.planes || []).length,
  }));
}

/** Show a command's findings again. */
export function replay(id) {
  const e = agent.entries.get(id);
  if (!e || e.status !== "done") return;
  Object.assign(e, { old: false, seen: performance.now() - SHOW, ended: performance.now(), lit: false });
  tick();
}

// The parts a command named or measured light up once, when its findings appear.
function light(e) {
  e.lit = true;
  agent.last = e;
  const names = new Set([...(e.parts || []), ...(e.marks || []).filter((m) => m.kind !== "pass").flatMap((m) => m.parts || [])]);
  // a passing run lights nothing but what it was pointed at; a measurement lights what it measured
  if (e.command === "measure") for (const m of e.marks || []) for (const n of m.parts || []) names.add(n);
  const now = performance.now();
  for (const n of names) {
    const p = part(n);
    if (p?.gpu) { p.gpu.flash = p.gpu.vao; p.gpu.nFlash = p.gpu.count; p.glow = now; p.flash = 1; }
  }
}

function tick() {
  if (ticking) return;
  ticking = true;
  let shown = "";
  const step = () => {
    const now = performance.now();
    let live = false;
    for (const e of agent.entries.values()) {
      if (isWorking(e, now)) live = true;
      if (e.ended !== undefined && !e.old && now >= e.ended && !e.lit) light(e);
      if (level(e, now) > 0) live = true;
    }
    const b = banner(), key = b ? b.text : "";
    if (key !== shown) { shown = key; changed(); }
    app.redraw?.();
    if (live) requestAnimationFrame(step); else { ticking = false; changed(); }
  };
  requestAnimationFrame(step);
}
