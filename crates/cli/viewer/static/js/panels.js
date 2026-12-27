// The panels around the model. Each function rebuilds one of them from `app`.

import { api } from "./api.js";
import { banner, feed, replay } from "./agent.js";
import { relatedBanner, studies } from "./related.js";
import { animations, playing, held, play, pause, resume, stop as stopAnimation } from "./anim.js";
import { app, changed, part, shown, seen, placeable, asMade, hide, hideGroup, frame, isolate, showAll, hideAll, setState, stateNames, hasPrint, PRINT, findings, focusFinding, lookUnder, leaveFocus, setSection, sectionRange, measureGap, loadComments, wholes, piecesOf, owner, scans, explode, setHeat, compare, heatSide, heatOn, heatRange, lookAt } from "./app.js";
import { list as simulations, dock, popover, tick as simTick } from "./simpanel.js";
import { running, study, solver, waits, onRequest, guideFor } from "./sim.js";
import { really } from "./words.js";
import { retitle } from "./title.js";
import { inWords as hanging, leftOut, rule, area, above } from "./hang.js";
import { setTab, drawTabs } from "./tabs.js";
import * as M from "./math.js";
import { h, fill, pane, icon, EYE, EYE_OFF, EYE_SOME, SOLO, plural, mm, short, fileName, ago, KINDS, kindIcon } from "./dom.js";

const $ = (id) => document.getElementById(id);
const show = (n, on) => { if (n.hidden === on) n.hidden = !on; };

export function toast(text) {
  const t = $("toast");
  t.textContent = text; t.classList.add("on");
  clearTimeout(t.timer);
  t.timer = setTimeout(() => t.classList.remove("on"), 2200);
}

/** `file:line`, which copies itself: the way back to the text editor. */
function place(file, line, column) {
  if (!file || !line) return null;
  const text = `${fileName(file)}:${line}${column ? `:${column}` : ""}`;
  return h("button.place", { type: "button", title: `${file}:${line}. Click to copy`, "aria-label": `Copy ${text}`, "data-key": `at:${text}`, onclick: async (e) => {
    e.stopPropagation();
    try { await navigator.clipboard.writeText(text); toast(`Copied ${text}`); } catch { toast("The browser did not allow copying"); }
  } }, h("span", null, fileName(file)), h("b", null, text.slice(fileName(file).length))); // a long name is cut, never the line
}

// ---------- top line ----------

const plain = (s) => (s < 10 ? s.toFixed(1) : s.toFixed(0));

/** What the design comes to, in a few words. The parts, the simulations and the checks that still
 *  wait stand in their own sections, so the header does not say them again. */
function top() {
  const d = app.design, st = app.status, file = d?.file || "ReOpenSCAD";
  if ($("file").textContent !== file) { $("file").textContent = file; $("file").title = d?.path || ""; }
  retitle();
  document.body.classList.toggle("building", !!st?.building);

  const names = stateNames(), bad = new Map(); // which checks fail in a state; with only one state that says nothing new
  if (names.length > 1) for (const f of findings()) if (f.status === "fail") bad.set(f.state, [...(bad.get(f.state) || []), f.message]);
  const all = hasPrint() ? [...names, PRINT] : names, films = animations(), now = playing();
  const PLAY = () => { const i = icon("M4 2.500 L13 8 L4 13.500 Z"); i.classList.add("play"); return i; };
  const PAUSE = () => { const i = icon("M4 2.500h3v11H4z M9.500 2.500h3v11h-3z"); i.classList.add("play"); return i; };
  const tab = (n) => h("button", {
    type: "button", "data-key": `state:${n}`, "aria-pressed": String(!now && n === app.state), class: n === PRINT ? "print" : "",
    title: n === PRINT ? "Every part the way it is printed" : bad.has(n) ? `Fails here: ${bad.get(n).join(", ")}` : "", onclick: () => { if (!now && n === app.state) asMade(); else { stopAnimation(); setState(n); } changed(); },
  }, n, bad.has(n) && h("i.bad", null, h("span.sr", null, " (a check fails)")));
  // the icon is what a click on it does: pause while it plays, play while it is held or not open.
  // On a held film it is a button of its own, and the only thing that goes on with it
  const film = (a) => {
    const on = now === a.name, stands = on && held();
    const tab = h("button.film", {
      type: "button", "data-key": `film:${a.name}`, "aria-pressed": String(on), title: stands ? "Paused. The play icon goes on" : on ? "Pause" : "Play",
      onclick: () => (on ? pause() : play(a.name)),
    }, !stands && (on ? PAUSE() : PLAY()), a.name);
    return stands ? h("span.held", null, h("button.resume", { type: "button", "data-key": `resume:${a.name}`, title: "Play", "aria-label": `Play ${a.name}`, onclick: resume }, PLAY()), tab) : tab;
  };
  show($("states"), all.length + films.length > 1);
  $("states").classList.toggle("many", all.length + films.length > 9);
  fill($("states"), [...films.map(film), ...names.map(tab), ...(hasPrint() ? [tab(PRINT)] : [])]);
  $("toggle-left").setAttribute("aria-expanded", String(app.left));
  $("toggle-right").setAttribute("aria-expanded", String(app.right));
  document.body.classList.toggle("no-left", !app.left);
  document.body.classList.toggle("no-right", !app.right);
}

// ---------- parts ----------

/** `PETG · 3 walls · 40 %`: what a part is made of, when the design says so. */
export function madeOf(m) {
  if (!m) return "";
  return [m.name + (m.dry ? ", dry" : ""), m.walls !== null && plural(m.walls, "wall"), m.infill !== null && `${short(m.infill)} %`].filter(Boolean).join(" · ");
}
const GIVEN = { E: "stiffness", E_z: "stiffness across layers", S: "strength", S_z: "strength across layers", density: "density" };
function material(p, m, button) {
  const pair = (a, b, unit) => (m.layered ? [h("dd", null, `${a} ${unit} along the layers`), h("dd", null, `${b} ${unit} across them`)] : h("dd", null, `${a} ${unit}`));
  const n = (x) => +x.toPrecision(3), own = m.given.map((k) => GIVEN[k] || k);
  popover(button, `Material of ${p.name}`,
    h("dl", null,
      h("dt", null, madeOf(m)), m.layered && h("dd", null, `Layers of ${short(m.layer)} mm${m.infill !== null ? `, ${short(m.infill)} % infill` : ""}`), !m.layered && h("dd", null, "Solid, the same in every direction"),
      m.missing.length > 0 && h("dd.warn", null, `The design does not give ${m.missing.join(" and ")}, so its strength is not known.`),
      h("dt", null, "Stiffness"), pair(n(m.e / 1000), n(m.e_z / 1000), "GPa"),
      h("dt", null, "Strength"), pair(n(m.s), n(m.s_z), "MPa"),
      h("dt", null, "Density"), h("dd", null, `${n(m.density)} g/cm³`),
      h("dt", null, "Where the numbers come from"),
      h("dd", null, !m.builtin ? "All given by the design." : own.length ? `The design gives its own ${own.join(", ")}. The rest are table values, not measured on your prints.` : "Table values, not measured on your prints.")));
}

const color = (p) => `rgb(${p.color.map((c) => Math.round(c * 255)).join(" ")})`;


// ---------- the tree of parts ----------

const shutKey = () => `reopenscad.closed:${app.design?.path || ""}`;
let shut = null, shutFor = null;
/** The assemblies the person closed in this design, kept from one visit to the next. */
function closed() {
  if (shutFor === shutKey()) return shut;
  shutFor = shutKey();
  try { shut = new Set(JSON.parse(localStorage.getItem(shutFor)) || []); } catch { shut = new Set(); }
  return shut;
}
function unfold(names, on = true) {
  for (const n of names) if (on) closed().delete(n); else closed().add(n);
  try { localStorage.setItem(shutKey(), JSON.stringify([...closed()])); } catch { /* private mode */ }
}

/** Rows in the order of the file: a part, or an assembly followed by what is in it when it is open. */
function tree(parts) {
  const groups = new Map((app.model.assemblies || []).map((a) => [a.name, a])), top = { rows: [], sub: new Map() };
  // an assembly stands where its first part does, with all of its parts after it
  for (const p of parts) {
    let at = top;
    for (const n of (p.info.assembly || []).filter((n) => groups.has(n))) {
      if (!at.sub.has(n)) { const g = { group: groups.get(n), rows: [], sub: new Map() }; at.sub.set(n, g); at.rows.push(g); }
      at = at.sub.get(n);
    }
    at.rows.push(p);
  }
  const lay = (node, depth) => node.rows.flatMap((r) => (r.group ? [groupRow(r.group, depth), ...(closed().has(r.group.name) ? [] : lay(r, depth + 1))] : [partRow(r, depth)]));
  return lay(top, 0);
}
function groupRow(a, depth) {
  const names = a.all_parts.filter(part), can = names.filter(placeable), off = can.filter((n) => !seen(n)).length, isOpen = !closed().has(a.name);
  const eye = off === 0 ? [EYE, "Hide", "true"] : off === can.length ? [EYE_OFF, "Show", "false"] : [EYE_SOME, "Show", "mixed"];
  const alone = off === 0 && can.length > 0 && names.length < wholes().length && wholes().every((q) => names.includes(q.name) || !seen(q.name));
  return h("li.group", { class: off === can.length ? "off" : "", "data-group": a.name, "data-parent": a.parent || "", style: { "--depth": depth }, onpointerenter: () => { app.group = new Set(names); app.redraw(); }, onpointerleave: () => { app.group = null; app.redraw(); } },
    h("div.head", null,
      h("button.turn", { type: "button", tabindex: "-1", "data-key": `turn:${a.name}`, onclick: () => { unfold([a.name], !isOpen); changed(); } }, icon("M6 4l4 4-4 4", `${isOpen ? "Close" : "Open"} ${a.name}`)),
      h("button.name", { type: "button", "data-key": `group:${a.name}`, "aria-expanded": String(isOpen), title: "Bring it into view", onclick: () => frame(names) }, h("span", null, a.name), h("small", null, String(names.length), h("span.sr", null, " parts"))),
      can.length > 0 && h("button.tool", { type: "button", "data-key": `solo-group:${a.name}`, "aria-pressed": String(alone), title: alone ? "Back to all parts of this view" : "Show only this assembly", onclick: () => isolate(...names) }, icon(SOLO, `Show only ${a.name}`)),
      can.length > 0 && h("button.tool", { type: "button", "data-key": `eye-group:${a.name}`, "aria-pressed": eye[2], title: eye[2] === "mixed" ? `Show (${off} of ${can.length} hidden)` : eye[1], onclick: () => hideGroup(can, off === 0) }, icon(eye[0], `${eye[1]} ${a.name}`))));
}
/** Up and down go through the rows, right opens an assembly, left closes it or goes to the one around. */
function walk(e) {
  const at = e.target.closest?.("li"), rows = [...$("parts").querySelectorAll(".parts > li")], i = rows.indexOf(at);
  if (i < 0 || !e.target.matches(".name")) return;
  const go = (row) => row?.querySelector(".name").focus(), name = at.dataset.group, isOpen = name && !closed().has(name);
  if (e.key === "ArrowDown") go(rows[i + 1]);
  else if (e.key === "ArrowUp") go(rows[i - 1]);
  else if (e.key === "Home") go(rows[0]);
  else if (e.key === "End") go(rows.at(-1));
  else if (e.key === "ArrowRight" && name) { if (isOpen) go(rows[i + 1]); else { unfold([name]); changed(); } }
  else if (e.key === "ArrowLeft" && isOpen) { unfold([name], false); changed(); }
  else if (e.key === "ArrowLeft" && at.dataset.parent) go(rows.find((r) => r.dataset.group === at.dataset.parent));
  else return;
  e.preventDefault(); e.stopPropagation();
}

function partRow(p, depth = 0) {
  const i = p.info, on = seen(p.name), can = placeable(p.name), open = app.selected === p.name;
  const b = i.bounds, size = b && [0, 1, 2].map((k) => { const x = b[1][k] - b[0][k]; return x < 1 ? short(x) : String(+x.toFixed(1)); }), exact = b && [0, 1, 2].map((k) => short(b[1][k] - b[0][k])).join(" × ");
  const alone = wholes().length > 1 && on && wholes().every((q) => q === p || !seen(q.name));
  return h("li", { class: [open && "open", !on && "off"].filter(Boolean).join(" "), "data-part": p.name, "data-parent": i.assembly?.at(-1) || "", style: { "--depth": depth }, onpointerenter: () => { app.hovered = p.name; app.redraw(); }, onpointerleave: () => { app.hovered = null; app.redraw(); } },
    h("div.head", null,
      h("button.name", { type: "button", "data-key": `part:${p.name}`, "aria-expanded": String(open), onclick: () => { app.selected = open ? null : p.name; changed(); } },
        h("i.swatch", { style: { background: color(p) }, class: i.ref ? "ref" : "" }), h("span", null, p.name)),
      app.changed.has(p.name) && h("span.tag.new", null, "changed"),
      can && h("button.tool", { type: "button", "data-key": `solo:${p.name}`, "aria-pressed": String(alone), title: alone ? "Back to all parts of this view" : "Show only this part", onclick: () => isolate(p.name) }, icon(SOLO, `Show only ${p.name}`)),
      can && h("button.tool", { type: "button", "data-key": `eye:${p.name}`, "aria-pressed": String(on), title: on ? "Hide" : "Show", onclick: () => hide(p.name) }, icon(on ? EYE : EYE_OFF, `${on ? "Hide" : "Show"} ${p.name}`))),
    !on && !app.anim && !app.hidden.has(p.name) ? h("p.sub", null, h("span", null, guideFor(p.name) ? "Solver's shape, not printed" : "Not in this arrangement")) : h("p.sub", null, guideFor(p.name) && h("span", null, "not printed"), i.ref && h("span", { title: "Bought or existing, such as a bolt: shown and checked against, never printed or exported" }, "not printed"), h("span", { title: exact ? `${exact} mm` : "" }, size ? `${size.join(" × ")} mm` : "empty"), i.material && h("button.made", { type: "button", "data-key": `made:${p.name}`, "aria-haspopup": "dialog", title: `${madeOf(i.material)}. Click for the numbers`, onclick: (e) => material(p, i.material, e.currentTarget) }, i.material.name)),
    open && p.split && h("p.sub", null, h("span", null, `Printed in ${piecesOf(p.name).length} pieces`), app.state !== PRINT && !app.dev.on && h("button.link", { type: "button", "data-key": `explode:${p.name}`, onclick: () => explode() }, app.exploded ? "Close up" : "Pull apart")),
    open && h("dl", null, facts(p)));
}

function facts(p) {
  const i = p.info, b = i.bounds, rows = [];
  if (b) "xyz".split("").forEach((a, k) => rows.push([a, `${short(b[0][k])} to ${short(b[1][k])} mm`]));
  if (i.dimension === 3) rows.push(["Volume", `${(i.volume / 1000).toLocaleString("en", { maximumFractionDigits: 2 })} cm³`]);
  rows.push(["Surface", `${(i.area / 100).toLocaleString("en", { maximumFractionDigits: 2 })} cm²`]);
  if (i.print) rows.push(["Printed", `turned ${i.print.map(short).join(", ")}°`]);
  rows.push(["Triangles", i.triangles.toLocaleString("en")]);
  if (p.T > 1e6) rows.push(["Display", "No edge lines or cut fill above 1M triangles"]);
  if (i.line) rows.push(["Source", place(i.file, i.line)]);
  for (const q of piecesOf(p.name)) {
    const b = q.info.bounds, pins = [q.info.pegs && plural(q.info.pegs, "peg"), q.info.holes && plural(q.info.holes, "hole")].filter(Boolean).join(", ");
    rows.push([q.name, `${[0, 1, 2].map((k) => short(b[1][k] - b[0][k])).join(" × ")} mm${pins ? `, ${pins}` : ""}`]);
  }
  return rows.flatMap(([k, v]) => [h("dt", { title: k }, k), h("dd", null, v)]);
}

let shownPart = null;
function left() {
  if (!app.model) return;
  const off = wholes().filter((p) => placeable(p.name) && !seen(p.name)).length, picked = app.selected !== shownPart && app.selected;
  shownPart = app.selected;
  if (picked) unfold(part(picked)?.info.assembly || []); // picked on the model: its row must be there
  pane($("parts"),
    h("h2", null, "Parts", h("span.bulk", null,
      off ? h("button.link", { type: "button", "data-key": "all", onclick: showAll }, `Show all (${off} hidden)`) : null,
      wholes().some((p) => seen(p.name)) ? h("button.link", { type: "button", "data-key": "none", onclick: hideAll }, "Hide all") : null)),
    h("ul.parts", { onkeydown: walk }, tree(wholes())));
  if (picked) $("parts").querySelector("li.open")?.scrollIntoView({ block: "nearest" });
}

/** A block that opens and closes, and stays that way when the panel is rebuilt. */
function fold(key, title, ...body) {
  return h("section.fold", null, foldHead(key, title), !app.folds.has(key) && body);
}
function foldHead(key, title) {
  const open = !app.folds.has(key);
  return h("h2", null, h("button", { type: "button", "data-key": `fold:${key}`, "aria-expanded": String(open), onclick: () => { if (open) app.folds.add(key); else app.folds.delete(key); changed(); } }, title));
}

// ---------- comparing with a scan ----------

const signed = (x, d = 2) => (x > 0 ? "+" : "") + mm(x, d);

function heat() {
  const all = scans(), d = app.dev;
  if (!all.length) return null;
  const solid = wholes().filter((p) => !p.info.ref && !p.info.scan && p.info.dimension === 3), r = d.data, range = heatRange();
  const spot = (list, kind) => list.map((g, i) => h("li", null, h("button.row", { type: "button", "data-key": `${kind}${i}`, "aria-pressed": String(d.spot?.kind === kind && d.spot.at.join() === g.at.join()), onclick: () => lookAt(g, kind) },
    kind === "region" ? h("b", null, `${signed(g.signed_max)} mm`) : h("b.warn", null, "Not scanned"), h("span", null, `${g.area >= 100 ? `${short(g.area / 100)} cm²` : `${short(g.area)} mm²`}`))));
  return h("section.heat", null,
    h("h2", null, "Compare with scan", h("button", { type: "button", "data-key": "heat", "aria-pressed": String(d.on), title: "Colour by distance (D)", onclick: () => setHeat(!d.on) }, d.on ? "On" : "Off")),
    !d.on ? h("p.empty", null, "Colours the surface by the distance between the scan and the model.") : [
      h("div.pad", null,
        all.length > 1 && h("label", null, "Scan", h("select", { "data-key": "dev-scan", onchange: (e) => compare({ scan: e.target.value }) }, all.map((p) => h("option", { value: p.name, selected: d.scan === p.name }, p.name)))),
        h("label", null, "Colour", h("select", { "data-key": "dev-side", onchange: (e) => heatSide(e.target.value) },
          h("option", { value: "", selected: d.side === "scan" }, "the scan"), solid.map((p) => h("option", { value: p.name, selected: d.side === "part" && d.part === p.name }, p.name)))),
        h("label", null, "Scale ±", h("input", { type: "number", min: "0.001", step: "any", "data-key": "dev-range", "aria-label": "Half width of the colour scale in millimetres", value: String(range),
          onchange: (e) => { const v = +e.target.value; d.range = v > 0 ? v : null; changed(); } }), "mm"),
        d.range !== null && h("button.link", { type: "button", "data-key": "dev-auto", onclick: () => { d.range = null; changed(); } }, "Fit to the data")),
      d.busy && h("p.empty", { role: "status" }, r ? "Working out which of the model was scanned" : "Comparing. A large scan takes a while the first time."),
      d.error && h("p.problem", null, d.error),
      r && r.count < 3000 && h("p.empty", null, `The scan has only ${plural(r.count, "point")}. Colours between them are blended, so trust the list below more.`),
      r?.status === "unknown" && h("p.problem", null, `No statistics: ${r.reason}`),
      r?.status === "ok" && h("dl.stats", { "aria-busy": String(d.busy) },
        h("dt", { title: `${r.p} percent of the scan lies closer than this` }, `p${short(r.p)}`), h("dd", null, `${mm(r.value, 3)} mm`),
        h("dt", null, "Median"), h("dd", null, `${mm(r.median, 3)} mm`),
        h("dt", null, "RMS"), h("dd", null, `${mm(r.rms, 3)} mm`),
        h("dt", null, "Most inside"), h("dd", null, h("button.link", { type: "button", "data-key": "dev-min", onclick: () => lookAt({ at: r.min.at, bounds: [r.min.at, r.min.at], signed_max: r.min.value }, "point") }, `${signed(r.min.value, 3)} mm`)),
        h("dt", null, "Most outside"), h("dd", null, h("button.link", { type: "button", "data-key": "dev-max", onclick: () => lookAt({ at: r.max.at, bounds: [r.max.at, r.max.at], signed_max: r.max.value }, "point") }, `${signed(r.max.value, 3)} mm`))),
      r?.status === "ok" && h("h3", null, r.regions.length ? `Off by more than ${short(r.region_threshold)} mm` : `Nowhere off by more than ${short(r.region_threshold)} mm`),
      r?.regions?.length > 0 && h("ul.spots", null, spot(r.regions, "region"), r.regions_left_out > 0 && h("li.empty", null, `and ${r.regions_left_out} smaller`)),
      r?.uncovered?.length > 0 && [h("h3", null, "Model the scan does not cover"), h("ul.spots", null, spot(r.uncovered, "uncovered"), r.uncovered_left_out > 0 && h("li.empty", null, `and ${r.uncovered_left_out} smaller`))],
    ]);
}

/** The colour scale, over the model. */
function legend() {
  const box = $("legend"), on = heatOn() && !app.field;
  show(box, on);
  if (!on) return;
  const r = heatRange(), t = (x) => (x ? signed(+x.toPrecision(3), r < 0.1 ? 3 : 2) : "0");
  const gaps = app.dev.data.parts.some((n) => part(n)?.fine) && app.dev.data.uncovered_area > 0;
  fill(box, h("div.ends", null, h("span", null, "Scan inside the model"), h("span", null, "outside")), h("i.bar"),
    h("div.ends", null, h("span", null, t(-r)), h("span", null, t(-r / 2)), h("span", null, "0"), h("span", null, t(r / 2)), h("span", null, `${t(r)} mm`)),
    gaps && h("div.none", null, h("i"), "Model the scan does not cover"));
}

// ---------- checks ----------

const MARK = { fail: "✕", unknown: "?", pass: "✓", waiting: "–" };

/** `Size`, `Print`: what a check of the shape is about. */
const sortTag = (f) => h("span.sort", { title: `${(KINDS[f.sort] || KINDS.geometry)[1]}` }, kindIcon(f.sort), (KINDS[f.sort] || KINDS.geometry)[0]);

/** The simulations a check relies on. A click goes to the result it was read from. */
function sources(f) {
  const from = (f.setups || []).map(study).filter(Boolean);
  return from.map((e) => h("button.sort.from", { type: "button", "data-key": `from:${f.key}:${e.setup}`, title: `Relies on the simulation "${e.setup}". Click to see its result`,
    onclick: () => { focusFinding(f, true, e.setup); requestAnimationFrame(() => $("sims").querySelector("li.on")?.scrollIntoView({ block: "nearest" })); } },
    kindIcon(solver(e).kind), h("span", null, "from ", h("u", null, solver(e).title(e)))));
}

/** What usually helps a part that is too weak, without the words of the language. */
const helping = (t) => t.replace(/ \([^()]*=\)/g, "").replace(/\ba print= that/, "a print direction that");

/** The bridges and holes that a print check left out, failed or passed. */
function notCounted(f) {
  const x = leftOut([...(f.hangs || []), ...(f.managed || [])]);
  return x && h("small.managed", { title: x.title }, x.text);
}

function finding(f) {
  const on = app.focus?.key === f.key;
  return h(`li.${f.status}`, { class: on ? "on" : "" },
    h("button.row", { type: "button", "data-key": f.key, "aria-pressed": String(on), title: [f.condition, f.raw !== f.detail && f.status !== "waiting" && f.raw].filter(Boolean).join("\n"), onclick: () => (on ? leaveFocus(true) : focusFinding(f)) },
      h("i.mark", { "aria-hidden": "true", title: f.status === "waiting" ? waits(f) : "" }, MARK[f.status]), h("span.sr", null, f.status === "waiting" ? `no answer yet, ${waits(f)}` : f.status),
      h("span.what", null, f.message, !f.study && sortTag(f), f.hangs?.length ? f.hangs.map((g) => h("small.hang", { title: rule(g) }, hanging(g))) : on && h("small", null, f.status === "waiting" ? onRequest(f) ? `${waits(f)}. ${onRequest(f)}` : waits(f) === "Out of date" ? "Results out of date. The agent runs reopenscad check." : `${waits(f)}. It has an answer when its simulation is done.` : f.detail || (f.status === "pass" ? "" : "No detail given")), on && really(f) && h("small.managed", null, `That is the number of the solver's cubes; ${really(f)}.`), on && f.helps && h("small.managed", null, `What helps: ${helping(f.helps)}`), notCounted(f))),
    f.study && sources(f),
    on && under(),
    // the measured values, the state and the source line only for the check that was clicked
    on && h("p.meta", null, f.state !== "assembled" && h("span.tag", null, f.state), f.file && place(f.file, f.line)));
}

/** The numbered places of a check that found something hanging, as on the model. */
function under() {
  const g = app.focus.hang;
  if (!g) return null;
  const several = g.parts.size > 1;
  return h("div.places", null, g.spots.map((s) => h("button.at", { type: "button", "data-key": `hang:${s.n}`, "aria-pressed": String(g.on === s.n), title: "Look at this place", onclick: () => lookUnder(s.n) },
    h("b", null, String(s.n)), h("span", null, several && `${s.part}, `, area(s.area)), h("span", null, above(s.height)))),
    g.more > 0 && h("p", null, `and ${g.more.toLocaleString("en")} smaller, ${area(g.rest)} together`));
}

function checks() {
  const box = $("checks");
  if (!app.model) return fill(box);
  const all = findings(), n = (s) => all.filter((f) => f.status === s).length;
  const say = (k, el, text) => k > 0 && h(el, null, text);
  const old = all.filter((f) => f.status === "waiting" && waits(f) === "Out of date").length, failed = n("fail"), unknown = n("unknown"), passed = n("pass");
  const count = [say(failed, "b.bad", `${failed} failed`), say(unknown, "b.warn", `${unknown} unknown`), say(old, "span", `${old} out of date`), say(n("waiting") - old, "span", `${n("waiting") - old} waiting`), say(passed, "span", `${passed} passed`)];
  numbers(app.measurements);
  // which of them: all, those that rely on a simulation, those measured on the shape, those of one simulation
  let by = app.sift || null;
  if (by?.setup && !study(by.setup)) by = app.sift = null;
  const sims = all.filter((f) => f.study), shape = all.length - sims.length, pick = (v) => { app.sift = v; changed(); };
  const list = !by ? all : by.setup ? all.filter((f) => f.setups?.includes(by.setup)) : all.filter((f) => !!f.study === (by === "sim"));
  const one = (v, name, k, title) => h("button", { type: "button", "data-key": `sift:${name}`, "aria-pressed": String(by === v), title, onclick: () => pick(v) }, name, h("small", null, String(k)));
  const sift = sims.length > 0 && (shape > 0 || by?.setup) && h("div.sift", { role: "group", "aria-label": "Which checks" }, by?.setup
    ? h("button.only", { type: "button", "data-key": "sift:only", "aria-pressed": "true", title: "Show all checks again", onclick: () => pick(null) }, kindIcon(solver(study(by.setup)).kind), h("span", null, solver(study(by.setup)).title(study(by.setup))), h("small", null, "✕"))
    : [one(null, "All", all.length, "Every check"), one("sim", "Simulation", sims.length, "Checks that rely on a simulation"), one("shape", "Shape", shape, "Checks measured on the shape itself")]);
  pane(box, [h("h2", null, "Checks", h("span.count", null, count)), sift], [
    app.model.errors?.map((e) => h("p.problem", null, `${e.simulation}: ${e.message}`)),
    all.length ? h("ul.findings", null, list.map(finding))
      : h("p.empty", null, "This design has no checks. Ask the agent to add some, such as a wall thickness or a gap between two parts."),
    app.model.warnings.length > 0 && fold("warnings", plural(app.model.warnings.length, "warning"), h("ul.plain", null, app.model.warnings.map((w) => h("li", null, w)))),
  ], app.model.revision);
  if (app.focus && app.focus.key !== shownFocus) box.querySelector("li.on")?.scrollIntoView({ block: "nearest" });
  shownFocus = app.focus?.key;
}
let shownFocus = null;

// The headline numbers of the measurement file's display(...) lines. Its row() table is
// the agent's (`reopenscad measure`) and is not shown here.
function numbers(m) {
  const box = $("numbers"), there = m?.exists && (m.error || m.displayed?.length);
  box.hidden = !there;
  if (!there) return;
  pane(box, h("h2", null, "Key numbers"), m.error ? h("p.problem", null, m.error.message, " ", place(m.error.file, m.error.line)) : h("dl.numbers", null, m.displayed.map((d) => [h("dt", null, d.label), h("dd", { class: d.value && d.value.unknown ? "warn" : "", title: d.value?.unknown || "" }, d.text.replaceAll(" x ", " × "))])), 0);
}
const short3 = (x) => String(+x.toFixed(3)).replace("-", "\u2212");

// ---------- comments ----------

export function openThread(id, fly = true) {
  app.thread = id;
  app.composer = null;
  app.right = true;
  setTab("comments");
  const c = app.comments.find((x) => x.id === id);
  if (c && fly) app.lookAtComment(c);
  changed();
  requestAnimationFrame(() => $("comments").querySelector("li.on")?.scrollIntoView({ block: "nearest" }));
}

async function act(work) {
  try { await work(); await loadComments(); return true; } catch (e) { toast(e.message); return false; }
}

function sendReply(c) {
  const text = (app.drafts.get(c.id) || "").trim();
  if (!text) return;
  act(() => api.reply(c.id, text)).then((ok) => { if (ok) { app.drafts.delete(c.id); app.comments = [...app.comments]; changed(); } });
}

function message(m) {
  return h("div.msg", { class: m.author === "agent" ? "agent" : "" }, h("p.by", null, m.author === "agent" ? "Agent" : "You", h("time", { datetime: m.created, title: new Date(m.created).toLocaleString() }, ago(m.created))), h("p.text", null, m.text));
}

function thread(c) {
  const on = c.id === app.thread, last = c.replies[c.replies.length - 1], gone = c.part && !part(c.part);
  const answered = last?.author === "agent" && !c.resolved;
  if (!on) {
    return h("li", { class: c.resolved ? "done" : "" }, h("button.row", { type: "button", "data-key": `c${c.id}`, onclick: () => openThread(c.id) },
      h("i.num", { "aria-hidden": "true" }, String(c.id)),
      h("span.what", null, c.text, h("small", null, [c.part, c.state !== "assembled" && c.state].filter(Boolean).join(", ") || "In space", answered ? h("b.dye", null, "Agent replied") : c.replies.length ? h("span", null, plural(c.replies.length, "reply").replace("replys", "replies")) : null))));
  }
  return h("li.on", null,
    h("button.row", { type: "button", "data-key": `c${c.id}`, "aria-expanded": "true", title: "Close", onclick: () => { app.thread = null; changed(); } },
      h("i.num", { "aria-hidden": "true" }, String(c.id)), h("span.what", null, c.part || "In space", h("small", null, `${c.point.map((x) => mm(x)).join(", ")} mm`, c.state !== "assembled" && h("span.tag", null, c.state)))),
    gone && h("p.problem", null, `The design has no part "${c.part}" any more.`),
    message(c), c.replies.map(message),
    !c.resolved && h("textarea", { rows: "1", "data-key": `reply${c.id}`, "aria-label": `Reply to comment ${c.id}`, placeholder: "Reply", value: app.drafts.get(c.id) || "",
      oninput: (e) => { app.drafts.set(c.id, e.target.value); grow(e.target); },
      onkeydown: (e) => { if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); sendReply(c); } } }),
    h("div.acts", null,
      c.resolved ? h("button", { type: "button", "data-key": "reopen", onclick: () => act(() => api.resolve(c.id, false)) }, "Reopen")
        : h("button", { type: "button", "data-key": "resolve", onclick: () => act(() => api.resolve(c.id, true)).then((ok) => { if (ok) { app.thread = null; toast(`Comment ${c.id} resolved`); changed(); } }) }, "Resolve"),
      h("button.danger", { type: "button", "data-key": "delete", onclick: (e) => {
        const b = e.currentTarget;
        if (b.dataset.sure) act(() => api.remove(c.id)).then((ok) => ok && toast(`Comment ${c.id} deleted`));
        else { b.dataset.sure = "1"; b.textContent = "Delete for good?"; setTimeout(() => { if (b.isConnected) { delete b.dataset.sure; b.textContent = "Delete"; } }, 3000); }
      } }, "Delete")));
}
export const grow = (t) => { t.style.height = "auto"; t.style.height = `${Math.min(180, t.scrollHeight + 2)}px`; };

function comments() {
  const box = $("comments"), open = app.comments.filter((c) => !c.resolved), done = app.comments.filter((c) => c.resolved);
  if (!app.model && !app.comments.length) return fill(box);
  pane(box, h("h2.sr", null, "Comments"), [
    app.commentsError && h("p.problem", null, app.commentsError),
    open.length ? h("ul.threads", null, open.map(thread)) : !app.commentsError && h("p.empty", null, app.tool === "comment" ? "Nothing open. Click" : "Nothing open. Switch on Comment, click", " a point on the model, type, and press Enter. The agent reads it with ", h("code", null, `reopenscad comments ${app.design?.file || "FILE"}`), "."),
    done.length > 0 && h("button.link.fold", { type: "button", "data-key": "resolved", "aria-expanded": String(app.showResolved), onclick: () => { app.showResolved = !app.showResolved; changed(); } }, `${app.showResolved ? "Hide" : "Show"} ${done.length} resolved`),
    (app.showResolved || done.some((c) => c.id === app.thread)) && h("ul.threads", null, done.map(thread))], app.comments);
  box.querySelectorAll("textarea").forEach(grow);
}

// ---------- tools ----------

function tools() {
  for (const b of document.querySelectorAll("[data-tool]")) {
    const on = b.dataset.tool === app.tool, title = (b.dataset.title ??= b.title) + (on ? ". Click again to switch it off" : "");
    b.setAttribute("aria-pressed", String(on));
    if (b.title !== title) b.title = title;
  }
  $("section-toggle").setAttribute("aria-pressed", String(app.section.on));
  $("persp").setAttribute("aria-pressed", String(app.camera.persp));
  $("xray").setAttribute("aria-pressed", String(app.xray));
  const rows = [app.tool === "measure" && points(), app.tool === "gap" && gap(), app.section.on && section(), app.focus && focusNote()].filter(Boolean);
  show($("tray"), rows.length > 0 && !!app.model);
  fill($("tray"), rows);
}

const three = (v) => v.map((x) => mm(x)).join(", ");

function points() {
  const [a, b] = app.points;
  if (!a) return h("div", null, h("p", null, "Click the first point. Corners and edges catch the cursor; touch a round edge to get its centre."));
  if (!b) return h("div", null, h("p", null, "Click the second point."), h("dl", null, h("dt", null, "From"), h("dd", null, `${three(a.point)} mm`)));
  const d = M.sub(b.point, a.point);
  return h("div", null,
    h("p.big", null, `${mm(M.len(d))} mm`),
    h("dl.axes", null, h("dt.x", null, "dx"), h("dd", null, mm(d[0])), h("dt.y", null, "dy"), h("dd", null, mm(d[1])), h("dt.z", null, "dz"), h("dd", null, mm(d[2]))),
    h("p.fine", null, `${a.part} ${a.kind} to ${b.part} ${b.kind}`),
    h("button.link", { type: "button", "data-key": "clear", onclick: () => { app.points = []; changed(); } }, "Clear"));
}

function gap() {
  const g = app.gap, names = wholes().filter((p) => p.info.dimension === 3).map((p) => p.name);
  const sel = (k, text) => h("label", null, text, h("select", { "data-key": `gap-${k}`, onchange: (e) => { g[k] = e.target.value || null; measureGap(); } },
    h("option", { value: "" }, "Click or choose"), names.map((n) => h("option", { value: n, selected: g[k] === n, disabled: g[k === "a" ? "b" : "a"] === n }, n))));
  const r = g.result, words = { contact: "They touch.", a_inside_b: `${g.a} is inside ${g.b}.`, b_inside_a: `${g.b} is inside ${g.a}.` };
  return h("div", null, h("div.pair", null, sel("a", "From"), sel("b", "To")),
    g.error && h("p.problem", null, g.error),
    r?.status === "unknown" && h("p.problem", null, `Unknown: ${r.reason}`),
    r?.status === "ok" && [h("p.big", null, `${mm(r.distance, 3)} mm`), words[r.relation] && h("p", null, words[r.relation]),
      h("p.fine", null, `${three(r.point_a)} to ${three(r.point_b)}`)],
    g.a && g.b && !r && !g.error && h("p.fine", null, "Measuring"));
}

function section() {
  const s = app.section, [lo, hi] = sectionRange(), clampAt = (v) => M.clamp(v, lo, hi);
  return h("div.cut", null,
    h("div.line", null,
      h("div.seg", { role: "group", "aria-label": "Cut across" }, ["X", "Y", "Z"].map((n, k) => h("button", { type: "button", "data-key": `axis${k}`, "aria-pressed": String(s.axis === k), onclick: () => setSection({ axis: k }) }, n))),
      h("input", { type: "range", "data-key": "cut", "aria-label": "Position of the cut", min: String(lo), max: String(hi), step: "0.1", value: String(s.at), onpointerdown: () => { holding = true; }, oninput: (e) => { $("cut-at").value = e.target.value; setSection({ at: +e.target.value }); } }),
      h("label.num", null, h("input", { id: "cut-at", type: "number", "data-key": "cut-at", "aria-label": "Position in millimetres", step: "0.1", value: String(+s.at.toFixed(3)), onchange: (e) => { if (e.target.value !== "") setSection({ at: clampAt(+e.target.value) }); } }), "mm"),
      h("button", { type: "button", "data-key": "flip", title: "Keep the other side", onclick: () => setSection({ sign: -s.sign }) }, "Flip")),
    cutNote());
}

function cutNote() {
  const s = app.section;
  const areas = s.result?.parts.filter((p) => !part(p.unit)?.info.scan).map((p) => [h("dt", null, p.unit), h("dd", null, `${p.area.toLocaleString("en", { maximumFractionDigits: 2 })} mm²`, p.open_chains > 0 && h("span.warn", null, ` ${p.open_chains} open`))]);
  return s.error ? h("p.problem", null, s.error)
        : h("dl.areas", { "aria-busy": String(s.busy) }, areas?.length ? areas : [h("dt", null, s.busy ? "Cutting" : app.exploded ? "No areas while pieces are pulled apart" : "The plane misses every part"), h("dd", null, "")]);
}
let holding = false; // the slider is held: rebuilding the panel now would drop it
addEventListener("pointerup", () => { if (holding) { holding = false; changed(); } }, true);

function focusNote() {
  const f = app.focus.item;
  return h("div.note", null, f.condition && (f.raw && f.detail && f.detail !== f.raw && f.status !== "waiting" ? h("p", { title: `${f.condition}\n${f.raw}` }, f.detail) : h("code", null, f.condition)),
    h("button.link", { type: "button", "data-key": "leave", onclick: () => leaveFocus(true) }, "Back to the whole model"));
}

// ---------- notices ----------

let excerptFor = "", excerpt = null;
async function loadExcerpt(e) {
  const key = `${app.status.revision}:${e.file}:${e.line}`;
  if (excerptFor === key) return;
  excerptFor = key; excerpt = null;
  if (!e.file || !e.line || !app.model?.files.some((f) => f.path === e.file)) return;
  try {
    const lines = (await api.text(e.file)).split("\n"), from = Math.max(1, e.line - 2);
    excerpt = lines.slice(from - 1, e.line + 1).map((t, i) => ({ n: from + i, t }));
    changed();
  } catch { /* the message alone is enough */ }
}

function problem(e, title, lead) {
  loadExcerpt(e);
  return [h("h2", null, title), lead && h("p", null, lead), h("p.why", null, e.message),
    excerpt && h("pre", null, excerpt.map((l) => h("span", { class: l.n === e.line ? "here" : "" }, h("i", null, String(l.n)), l.t || " "))),
    (e.file || e.notes?.length > 0) && h("p.meta", null, place(e.file, e.line, e.column), e.part && h("span", null, `Part ${e.part}`), e.joint && h("span", null, `Joint ${e.joint}`)),
    e.notes?.length > 0 && h("ul.plain", null, e.notes.map((n) => h("li", null, n.message, n.location && h("code", null, ` ${n.location}`))))];
}

function notices() {
  const st = app.status, box = $("notice"), blank = $("blank");
  const stale = !!(st?.out_of_date && app.model);
  $("view").classList.toggle("stale", stale || (app.offline && !!app.model));
  let body = null, empty = null;
  if (app.offline && app.model) body = [h("h2", null, "The viewer has stopped"), h("p", null, "The model may be out of date. Ask the agent to open the design again; this page reconnects by itself.")];
  else if (stale && st.error) body = problem(st.error, "This save does not build", `You are looking at the last good model, built at ${new Date(app.model.built).toLocaleTimeString()}.`);
  else if (app.fatal) body = [h("h2", null, "The model could not be loaded"), h("p.why", null, app.fatal)];
  if (!app.model) {
    if (app.offline) empty = [h("h2", null, "The viewer does not answer"), h("p", null, "Ask the agent to open the design again; this page reconnects by itself.")];
    else if (st?.status === "error" && st.error) empty = [...problem(st.error, "This design does not build yet"), h("p", null, "The model appears here as soon as a save builds.")];
    // while it builds or loads, #redraw says so (pace.js)
  } else if (!app.model.parts.length) empty = [h("h2", null, "The design has no geometry yet"), h("p", null, "Parts appear here as soon as the file defines some.")];
  else if (!app.parts.some(shown)) empty = [h("h2", null, "Every part is hidden"), h("button", { type: "button", "data-key": "unhide", onclick: showAll }, "Show all parts")];
  else if (app.loading && !app.parts.some((p) => p.gpu)) empty = [h("p.wait", null, app.loading)];
  show(box, !!body); if (body) fill(box, body);
  show(blank, !!empty); if (empty) fill(blank, empty);
}

// ---------- composer ----------

function composer() {
  const c = $("composer"), on = !!app.composer;
  show(c, on);
  if (!on) return;
  const text = `Comment on ${app.composer.part}`;
  if ($("composer-where").textContent !== text) $("composer-where").textContent = text;
}

// ---------- help ----------

const KEYS = [
  ["Look", [["Drag", "Turn"], ["Alt drag, middle drag, right drag", "Move"], ["Shift scroll", "Move"], ["Sideways scroll", "Turn"], ["Scroll, pinch", "Zoom"], ["0 1 2 3", "Isometric, front, right, top"], ["4 5 6", "Back, left, bottom"], ["F", "Fit the model"], ["P", "Perspective"], ["← → ↑ ↓", "Turn"], ["+ -", "Zoom"], ["E", "Edge lines"], ["X", "X-ray"]]],
  ["Work", [["C", "Comment on or off: click, type, Enter"], ["Enter", "Click the middle of the view"], ["M", "Measure on or off, between two points"], ["G", "Gap on or off, between two parts"], ["L", "Simulation on the model"], ["S", "Section cut"], ["Shift S", "Flip the cut"], ["N", "Next failing or unknown check"], [", .", "Previous and next state"], ["Esc", "Leave, clear or cancel"]]],
  ["Parts and panels", [["H", "Hide the part under the cursor"], ["I", "Show only that part"], ["A", "Show all parts"], ["Shift A", "Hide all parts"], ["B", "Pull split parts into pieces"], ["[ ]", "Left and right panel"], ["?", "This list"]]],
];
export function help() {
  const d = $("help");
  if (d.open) return d.close();
  fill(d, h("form", { method: "dialog" }, h("h2", { id: "help-title" }, "Keyboard and mouse"), h("button", { value: "close" }, "Close")),
    h("div.keys", null, KEYS.map(([t, rows]) => h("section", null, h("h3", null, t), h("dl", null, rows.map(([k, v]) => [h("dt", null, /drag|scroll/i.test(k) ? k : k.split(" ").map((x) => h("kbd", null, x))), h("dd", null, v)]))))),
    h("label.check", null, h("input", { type: "checkbox", checked: app.scrollPans, onchange: (e) => { app.scrollPans = e.target.checked; app.onLook?.(); } }), "Two-finger scroll moves the view instead of zooming (pinch still zooms)"));
  d.showModal();
}

function agentBanner() {
  const own = running() ? null : banner(), b = running() ? null : own?.busy ? own : relatedBanner() || own, box = $("agent"); // a long solve has its own progress
  box.hidden = !b;
  $("view").classList.toggle("agent-working", !!b?.busy && !b.elsewhere);
  if (!b) return;
  box.className = b.busy ? "busy" : b.result || "";
  box.title = b.title;
  fill(box, h("i", { "aria-hidden": "true" }), h("span", null, b.text));
}

// The agent's latest commands; a click shows what one found again.
function agentFeed() {
  const box = $("activity");
  const list = feed();
  pane(box, h("h2", null, "Agent activity"), !list.length ? h("p.empty", null, "Nothing yet. What the agent checks, measures and renders is listed here.") : h("ul.agent-feed", null, list.map((e) => h("li", { class: e.busy ? "busy" : e.result || "" },
    h("button.row", { type: "button", title: e.title, disabled: e.busy, onclick: () => replay(e.id) },
      h("i.mark", { "aria-hidden": "true" }, e.busy ? "…" : e.result === "pass" ? "✓" : e.result === "fail" ? "✕" : "!"),
      h("span.what", null, h("code", null, e.text), !e.busy && e.finished && h("small", null, h("time", null, ago(new Date(e.finished * 1000).toISOString())), e.count ? `, ${plural(e.count, "place")}` : "")))))), 0);
}

function tabs() {
  const all = app.model ? findings() : [], n = (s) => all.filter((f) => f.status === s).length;
  drawTabs({ failed: n("fail"), open: app.comments.filter((c) => !c.resolved).length, working: !!banner()?.busy });
}

export function draw() {
  tabs();
  agentBanner();
  top(); left(); simulations(); studies(); checks(); agentFeed(); comments(); composer(); notices(); legend(); dock(); simTick();
  if (holding) $("tray").querySelector(".cut")?.lastElementChild.replaceWith(cutNote()); else tools();
}
