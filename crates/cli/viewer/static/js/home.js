// The page without a design: what has been opened in this viewer, to go to with a click.
import { api, link, file } from "./api.js";
import { h, ago, plural } from "./dom.js";
import { countTitle, whileHidden } from "./title.js";

const box = document.getElementById("home");

/** What its last build came to: the words, and their tone. */
function result({ last, building }) {
  if (building) return ["Building", ""];
  const s = last?.summary;
  if (last?.result === "error") return ["Does not build", "bad"];
  if (!s) return ["Not built yet", ""];
  if (!s.checks) return [`${plural(s.parts, "part")}, no checks`, ""];
  const of = (n, one, many) => `${n} of ${plural(s.checks, "check")} ${n === 1 ? one : many}`;
  if (s.failed) return [of(s.failed, "fails", "fail"), "bad"];
  if (s.out_of_date) return ["Results out of date", ""];
  if (s.not_simulated) return [of(s.not_simulated, "waits for a simulation", "wait for a simulation"), ""];
  if (s.unknown) return [of(s.unknown, "is unknown", "are unknown"), "warn"];
  return [`${plural(s.passed, "check")} passed`, "good"];
}

const row = (d, all) => {
  const under = all.filter((x) => parent(x, all) === d);
  const [text, tone] = result(d);
  return h("li", null, h("a", { href: link(d.path), title: d.path },
    h("strong", null, d.name), h("span.result", { class: tone }, text),
    h("span.folder", null, d.folder.replace(/^\/(Users|home)\/[^/]+/, "~")), h("time", { datetime: d.opened, title: new Date(d.opened).toLocaleString() }, `opened ${ago(d.opened)}`)),
    under.length > 0 && h("ul.under", { "aria-label": `Studies of ${d.name}` }, under.map((x) => row(x, all))));
};

/** The design that a study belongs under: the last one on the way, so that there is one step. */
function parent(d, all) {
  let p = d;
  for (let i = 0; i < 9; i++) { const q = p.of && all.find((x) => x.path === p.of); if (!q) return p === d ? null : p; if (q === d) return null; p = q; }
  return null;
}

/** The command for the agent, to copy; the page turns into the design once it has run. */
const run = (command) => h("div.run", null, h("code", null, command), h("button", { type: "button", onclick: async (e) => {
  const b = e.currentTarget;
  try { await navigator.clipboard.writeText(command); b.textContent = "Copied"; } catch { b.textContent = "Not allowed"; }
  setTimeout(() => { b.textContent = "Copy"; }, 2000);
} }, "Copy"));

let shown = "", why = null, program = null;
/** Which build serves the page: the start of `reopenscad --version`, and when it was built. */
const served = (p) => p && h("p.served", { title: "The build of ReOpenSCAD that runs this viewer" }, `ReOpenSCAD ${p.id}, built ${new Date(1000 * p.built).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}`);
async function draw() {
  if (document.hidden && shown) return;
  let body, text;
  try {
    const { designs, program: now } = await api.designs();
    if (program && now && program.built !== now.built) return location.reload();
    program = now || program;
    if (why && designs.some((d) => d.path === file)) return location.reload();
    text = JSON.stringify(designs) + Math.floor(Date.now() / 60000);
    body = designs.length ? [designs.some((d) => d.last?.summary?.out_of_date && !d.last.summary.failed) && h("p.note", null, "Results out of date: the design or ReOpenSCAD changed since they were simulated. The agent runs ", h("code", null, "reopenscad check"), "."), h("ul", null, designs.filter((d) => !parent(d, designs)).map((d) => row(d, designs)))] : h("p", null, "Nothing is open yet. Ask the agent to open a design; it appears here.");
  } catch (e) {
    text = e.message;
    body = h("p", null, "The viewer has stopped. Ask the agent to open a design; this page reconnects by itself.");
  }
  if (text === shown) return;
  shown = text;
  const at = [...box.querySelectorAll("a")].indexOf(document.activeElement);
  box.replaceChildren(...[why && h("div.refused", { role: "alert" }, h("h2", null, why.title), h("p", null, why.text), why.command && run(why.command)), h("h2", null, "Designs opened here"), body, served(program)].flat().filter(Boolean));
  if (at >= 0) box.querySelectorAll("a")[at]?.focus();
}

/** Shows the list. `refusal`: why the design of the address is not shown. */
export function home(refusal) {
  why = refusal || null;
  document.body.classList.add("at-home");
  box.hidden = false;
  countTitle();
  draw();
  setInterval(() => { draw(); if (!document.hidden) countTitle(); }, 2000);
  whileHidden(countTitle);
  document.addEventListener("visibilitychange", draw);
}
