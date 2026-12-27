// The three tabs of the right panel. What is chosen is kept in this browser, for all designs.
import { app, changed } from "./app.js";

const KEY = "reopenscad.tab", NAMES = ["checks", "general", "comments"];
const $ = (id) => document.getElementById(id);
const read = () => { try { const t = localStorage.getItem(KEY); return NAMES.includes(t) ? t : NAMES[0]; } catch { return NAMES[0]; } };

/** Shows a tab; does not open the panel when it is closed. */
export function setTab(name) {
  if (app.tab === name) return;
  app.tab = name;
  try { localStorage.setItem(KEY, name); } catch { /* private mode */ }
  changed();
}

export function start() {
  app.tab = read();
  for (const b of $("tabs").children) b.onclick = () => setTab(b.dataset.tab);
  $("tabs").onkeydown = (e) => {
    const i = NAMES.indexOf(app.tab), to = { ArrowLeft: i + 2, ArrowRight: i + 1, Home: 0, End: 2 }[e.key];
    if (to === undefined || e.metaKey || e.ctrlKey || e.altKey) return;
    e.preventDefault();
    setTab(NAMES[to % 3]);
    $(`tab-${app.tab}`).focus();
  };
}

const count = (name, n, title) => {
  const b = $(`tab-${name}`).querySelector("b"), text = n ? String(n) : "";
  if (b.textContent !== text) b.textContent = text;
  b.hidden = !n; b.title = n ? title : "";
};

/** The numbers are quiet: they say where to look, the verdict stands in the panel. `failed`: checks; `open`: comments; `working`: the agent runs a command now. */
export function drawTabs({ failed, open, working }) {
  for (const n of NAMES) {
    const on = n === app.tab, b = $(`tab-${n}`), p = $(`on-${n}`);
    if (b.getAttribute("aria-selected") !== String(on)) { b.setAttribute("aria-selected", String(on)); b.tabIndex = on ? 0 : -1; }
    if (p.hidden === on) p.hidden = !on;
  }
  count("checks", failed, `${failed} failed`);
  count("comments", open, `${open} open`);
  const dot = $("tab-general").querySelector("i");
  dot.hidden = !working; dot.title = working ? "The agent is working" : "";
}
