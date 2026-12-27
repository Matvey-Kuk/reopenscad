// The title of the tab. A page that nobody sees holds no connection of its own (see `listen` in api.js),
// so there it asks every few seconds what runs, which wakes no design.
import { app } from "./app.js";
import { api, file } from "./api.js";
import { titled, runningOf } from "./share.js";

let behind = null; // what ran when a hidden page last asked: `[own, studies]`
export function retitle() {
  const name = app.design?.file || file?.split("/").pop() || "ReOpenSCAD";
  const l = app.offline ? [] : behind || [app.sim.runs, ...(app.related || []).filter((f) => f.study).map((f) => f.runs)];
  const t = titled(name, ...l);
  if (document.title !== t) document.title = t;
}

let worker = null;
/** Calls `f` every few seconds while the page is hidden. */
export function whileHidden(f) {
  const turn = () => {
    if (document.hidden === !!worker) return;
    if (worker) { worker.terminate(); worker = null; } else { worker = new Worker("/js/beat.js"); worker.onmessage = f; }
  };
  document.addEventListener("visibilitychange", turn);
  turn();
}

export function start() {
  document.addEventListener("visibilitychange", () => { if (!document.hidden) { behind = null; retitle(); } });
  whileHidden(async () => {
    let l = [];
    try { l = (await api.running()).running; } catch { /* the viewer has stopped: nothing runs that it knows of */ }
    if (!document.hidden) return;
    const path = app.design?.path || file;
    behind = [...l.filter((r) => r.path === path), ...l.filter((r) => r.about.includes(path))].map((r) => r.runs);
    retitle();
  });
}

/** For the list of designs: how many have a simulation that runs. */
export async function countTitle() {
  let n = 0;
  try { n = (await api.running()).running.filter((r) => runningOf(r.runs)).length; } catch { /* as above */ }
  const t = n ? `${n} running · ReOpenSCAD` : "ReOpenSCAD";
  if (document.title !== t) document.title = t;
}
