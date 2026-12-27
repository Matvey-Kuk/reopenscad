// The studies of this design: files of their own that include it and add loads or air. What the
// agent does on them is told here too, with a way there; their geometry stays theirs.
import { app, changed } from "./app.js";
import { link } from "./api.js";
import { h, pane, plural, kindIcon } from "./dom.js";
import { inHand, fallen, solver } from "./sim.js";
import { DOING } from "./agent.js";

const $ = (id) => document.getElementById(id);
export function onRelated({ files }) { app.related = files; app.relatedAt = performance.now(); changed(); }

const WORK = { airflow: "simulating air", structure: "simulating loads", lighten: "lightening a part" };
const live = (f) => f.runs.findLast((r) => r.status === "running") || null;
const since = (t) => { const s = Math.max(0, Date.now() / 1000 - t); return s < 60 ? `${Math.max(1, Math.round(s))} s` : `${Math.floor(s / 60)} min`; };
/** `Fine flow: about 2 min to 11 min more`, as the command itself says it: the time is that of the stage
 *  in hand. A line from the stage before, whose steps were further, says nothing of this one. */
export function toGo(text, s) {
  const more = text?.includes(`"${s.setup}"`) && text.match(/(?:about|at most) [^,:;]*? more\b/)?.[0], step = +text?.match(/step (\d+)/)?.[1];
  if (!more || s.flow && step > s.flow.step) return "";
  const stage = s.solver !== "lighten" && solver(s).steps[s.pass - 1];
  return stage ? `${stage}: ${more}` : more;
}
/** What the agent does on a file now: `{ what, long, more, share }`. */
function doing(f) {
  const run = live(f), s = run && inHand(run), c = f.command;
  if (!run && !(c && Date.now() / 1000 - c.started < 600)) return null;
  const start = run?.started ?? c.started;
  return { what: s ? WORK[s.solver] || "simulating" : DOING[c?.command] || "working", long: `${since(start)} so far`, more: s ? toGo(c?.progress, s) : "", s, run, title: c ? `reopenscad ${c.command} ${c.args}` : "" };
}

/** For the pill over the model, when nothing runs on this file itself. */
export function relatedBanner() {
  for (const f of app.related || []) {
    const d = doing(f);
    if (!d) continue;
    const name = f.opened ? h("a", { href: link(f.path), "data-key": "study-now" }, f.name) : f.name;
    return { busy: true, elsewhere: true, title: d.title, text: ["Agent is ", d.what, " in ", name, f.study ? ", a study of this design" : ", which this design uses", ` · ${d.long}`] };
  }
  return null;
}

/** `Air` for round-dryer-air next to round-dryer. */
function called(f) {
  const stem = (n) => n.replace(/\.reopenscad$/, ""), own = stem(app.design?.file || ""), s = stem(f.name);
  const x = own && s.startsWith(own) && /^[-_. ]./.test(s.slice(own.length)) ? s.slice(own.length + 1) : s;
  return (x.charAt(0).toUpperCase() + x.slice(1)).replace(/[-_]/g, " ");
}
function standing(f, d) {
  if (d) return [d.s ? "simulating" : "agent at work", "live"];
  const l = f.last, s = l?.summary;
  if (l?.result === "error") return ["does not build", "fail"];
  if (!s) return ["", ""];
  if (s.failed) return [`${plural(s.failed, "check")} ${s.failed === 1 ? "fails" : "fail"}`, "fail"];
  if (s.out_of_date) return ["out of date", ""];
  return s.not_simulated ? ["not simulated", ""] : ["", ""];
}
function row(f) {
  const d = doing(f), [text, tone] = standing(f, d), n = f.last?.summary?.simulations, s = d?.s;
  return h("li", null, h("a.study", { href: link(f.path), "data-key": `study:${f.path}`, title: `Open ${f.path}` },
    h("span.name", null, called(f)), text && h("span.last", { class: tone }, text),
    h("span.about", null, s && kindIcon(solver(s).kind), h("span", null, [f.name, n > 0 && plural(n, "simulation")].filter(Boolean).join(" · "))),
    s && h("span.about.run", null, `${d.run.solves.length > 1 ? `${d.run.solves.indexOf(s) + 1} of ${d.run.solves.length}, ` : ""}${s.setup}, ${[d.long, d.more].filter(Boolean).join(", ")}`),
    s && h("i.thin", { style: { "--part": `${Math.max(3, Math.round(100 * fallen(s)))}%` } })));
}
export function studies() {
  const box = $("studies"), l = (app.related || []).filter((f) => f.study && f.opened);
  box.hidden = !l.length;
  if (l.length) pane(box, h("h2", { title: "Files of their own that include this design" }, "Studies"), h("ul", null, l.map(row)), 0);
}
