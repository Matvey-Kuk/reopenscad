// The 3D view: mouse, trackpad and touch, the frame loop, and what is drawn over the model.

import { app, PRINT, visibleBox, boxOf, changed, advance, cut, hitRay, corner3, covered, follow, findings, focusFinding, lookUnder, storable, measureGap, part, owner, heatOn, heatRange, heatPart, distanceAt } from "./app.js";
import * as M from "./math.js";
import { h, mm } from "./dom.js";
import { planeOf } from "./renderer.js";
import { marksNow, planesNow } from "./agent.js";
import { really } from "./words.js";
import { area, above } from "./hang.js";
import { stepAnimation, stop as stopAnimation, pause } from "./anim.js";
import { fieldValue, stepField, stepAir, probe, bent, pinTo, lacking, over, ofDrawn } from "./sim.js";

const $ = (id) => document.getElementById(id);
const canvas = $("gl"), ink = $("ink"), pen = ink.getContext("2d"), pins = $("pins"), view = $("view");
const cam = app.camera;
let rim = null; // the circle last touched while measuring
let theme = null, dirty = true, scheduled = false, lastFrame = 0, cursor = null, hover = null, drag = null;
const pinNodes = new Map();

app.stopFilm = stopAnimation;
app.pauseFilm = pause;
app.redraw = () => { dirty = true; if (!scheduled) { scheduled = true; requestAnimationFrame(frame); } };

function readTheme() {
  const s = getComputedStyle(document.documentElement), v = (n) => s.getPropertyValue(n).trim();
  const c = (n) => [1, 3, 5].map((i) => parseInt(v(n).slice(i, i + 2), 16) / 255);
  theme = {
    plain: c("--unjudged"), hatch: c("--unjudged-line"),
    paper: c("--paper"), edge: c("--edge"), grid: c("--grid"), ghost: c("--ghost"), dye: c("--dye"), x: c("--axis-x"), y: c("--axis-y"), z: c("--axis-z"),
    inside: c("--inside"), zero: c("--zero"), outside: c("--outside"), gap: c("--gap"),
    css: { ink: v("--ink"), ink2: v("--ink-2"), paper: v("--paper"), dye: v("--dye"), fail: v("--fail"), warn: v("--warn"), x: v("--axis-x"), y: v("--axis-y"), z: v("--axis-z"), panel: v("--panel") },
  };
  app.redraw();
}

export function resize() {
  const w = view.clientWidth, hh = view.clientHeight;
  if (!w || !hh) return;
  cam.w = w; cam.h = hh;
  const ratio = Math.min(2, devicePixelRatio || 1);
  app.renderer.resize(w, hh, ratio);
  ink.width = Math.round(w * ratio); ink.height = Math.round(hh * ratio);
  app.redraw();
}

// ---------- frame ----------

const gridFloor = () => (app.state === PRINT ? 0 : Math.min(0, app.model?.parts.reduce((z, p) => Math.min(z, p.bounds?.[0][2] ?? 0), 0) ?? 0));
function gridScene(centre, radius) {
  const px = cam.mmpp, step = 10 ** Math.ceil(Math.log10(px * 6));
  const fine = M.clamp((Math.log10(step / px) - Math.log10(6)) / 0.45, 0, 1);
  const { d } = cam.axes(), floor = gridFloor();
  if (Math.abs(d[2]) > 0.05 || cam.persp) {
    return { o: [centre[0], centre[1], floor], u: [1, 0, 0], v: [0, 1, 0], radius: radius * 2.4, step, fine, cu: theme.x, cv: theme.y, ground: true };
  }
  const k = Math.abs(d[0]) > Math.abs(d[1]) ? 0 : 1, o = [...centre]; // seen from the side: a sheet behind the model
  o[k] -= Math.sign(d[k]) * radius * 1.1;
  return k ? { o, u: [1, 0, 0], v: [0, 0, 1], radius: radius * 2.4, step, fine, cu: theme.x, cv: theme.z } : { o, u: [0, 1, 0], v: [0, 0, 1], radius: radius * 2.4, step, fine, cu: theme.y, cv: theme.z };
}

let bounds = { centre: [0, 0, 0], radius: 50 };
function measureScene() {
  const b = M.emptyBox();
  for (const p of app.parts) {
    if (!p.info.bounds || (p.alpha < 0.01 && p.goalAlpha < 0.01)) continue;
    for (const m of [p.matrix, p.goal]) for (const c of M.corners(p.info.bounds)) M.grow(b, M.point(m, c));
  }
  if (b[0][0] <= b[1][0]) bounds = { centre: M.mul(M.add(b[0], b[1]), 0.5), radius: Math.max(1, M.len(M.sub(b[1], b[0])) / 2) };
}

/** The air goes further than the parts: nothing of it may be cut off by the depth of the picture. */
function airReach() {
  const b = app.field?.air?.ready && app.field.entry.box;
  return b ? Math.max(...M.corners(b).map((c) => M.len(M.sub(c, bounds.centre)))) : 0;
}

function scene() {
  measureScene();
  return {
    camera: cam, ...bounds, cut: cut(), theme, stale: app.status?.out_of_date || app.offline ? 0.8 : 0, edges: app.edges,
    grid: gridScene(bounds.centre, bounds.radius),
    reach: airReach(),
    air: app.field?.air?.ready && app.flow ? app.flow.draw : null,
  };
}

const LACK = "#ffb056";
const GHOST = [0.96, 0.55, 0.16]; // the suggested shape over a part drawn by hand

function drawList() {
  const { d } = cam.axes(), look = app.hovered || app.selected, hot = heatOn() ? heatPart() : null;
  return app.parts.map((p) => {
    const b = p.info.bounds, c = b ? M.point(p.matrix, M.mul(M.add(b[0], b[1]), 0.5)) : [0, 0, 0], size = b ? M.len(M.sub(b[1], b[0])) : 0;
    const f = hot === p && app.field?.gpu ? app.field : null, field = f?.gpu;
    const lit = (app.group ? app.group.has(owner(p)) : owner(p) === look) && !heatOn();
    return {
      name: p.name, gpu: field || p.gpu, hang: !!app.focus?.hang?.parts.has(p.name), matrix: p.matrix, alpha: app.field?.shell ? p.alpha * M.mix(1, 0.3, app.field.mix) : p.alpha, open: p.open, flat: p.info.dimension === 2, flash: p.flash,
      field: f, home: f && p.gpu,
      heat: field ? 0 : hot === p ? heatRange() : 0, fine: !app.field && hot && p.fine, onlyGaps: !app.field && hot && hot !== p && !!p.fine,
      color: lit ? p.color.map((x, i) => M.mix(x, theme.dye[i], 0.12)) : p.color, ink: lit ? theme.dye : null,
      // small parts before the big ones that may enclose them, otherwise far before near
      order: size * 4 + M.dot(c, d) * 0.01,
    };
  }).flatMap((q) => {
    const g = app.field?.ghost;
    if (g && app.field.part === q.name) return [q, { ...q, gpu: g.gpu, open: g.open, alpha: 0.5 * q.alpha * app.field.mix, order: q.order + 1, color: GHOST, ink: null, flash: 0, heat: 0, fine: null }];
    // the form that comes, whole, and over it the one that goes: it fades, and what was taken away goes with it
    const f = app.field, w = f?.forms && f.part === q.name && f.forms;
    if (!w) return [q];
    const at = f.show * (w.length - 1), k = Math.min(w.length - 1, Math.floor(at)), t = at - k, form = (s, alpha, order) => ({ ...q, gpu: s.gpu, open: s.open, alpha: q.alpha * alpha, order: q.order + order, flash: s.name === q.name ? q.flash : 0 });
    return t > 0 ? [form(w[k + 1], 1, 0), form(w[k], 1 - t, 1)] : [form(w[k], 1, 0)];
  });
}

export function render() {
  app.renderer.draw(drawList(), scene());
}

function frame(now) {
  scheduled = false;
  if (!dirty || !theme) return;
  dirty = false;
  const acting = stepAnimation(now), flying = !acting && cam.step(now), settling = !acting && advance(now), bending = stepField(now), blowing = stepAir(now), moving = acting || settling || bending || blowing;
  if (lastFrame && now - lastFrame < 200) app.fps = app.fps ? app.fps * 0.9 + (1000 / Math.max(1, now - lastFrame)) * 0.1 : 1000 / Math.max(1, now - lastFrame);
  render();
  if (cursor && !drag && !acting) aim(); else if (acting) hover = null;
  overlay();
  placePins();
  placeComposer();
  foot();
  if (flying || moving) { lastFrame = now; app.redraw(); } else lastFrame = drag ? now : 0;
  app.onFrame?.();
}

// ---------- over the model ----------

const line = (a, b, color, width = 1.5, dash = []) => {
  const p = cam.project(a), q = cam.project(b);
  pen.beginPath(); pen.moveTo(p[0], p[1]); pen.lineTo(q[0], q[1]);
  pen.strokeStyle = color; pen.lineWidth = width; pen.setLineDash(dash); pen.stroke(); pen.setLineDash([]);
};
/** A distance: a stick with a cap at each end, drawn over whatever hides it. A short one has arrows from outside. */
function stick(a, b, color, width = 2) {
  const p = cam.project(a), q = cam.project(b), dx = q[0] - p[0], dy = q[1] - p[1], l = Math.hypot(dx, dy);
  if (!(l > 1)) return dotAt(a, color);
  const ux = dx / l, uy = dy / l, cap = 8;
  const path = () => {
    pen.beginPath(); pen.moveTo(p[0], p[1]); pen.lineTo(q[0], q[1]);
    for (const [x, y, k] of [[p[0], p[1], -1], [q[0], q[1], 1]]) {
      pen.moveTo(x - uy * cap, y + ux * cap); pen.lineTo(x + uy * cap, y - ux * cap);
      if (l < 34) { // the arrow points at the cap
        pen.moveTo(x + k * ux * 26, y + k * uy * 26); pen.lineTo(x + k * ux * 3, y + k * uy * 3);
        for (const s of [-1, 1]) { pen.moveTo(x + k * ux * 3, y + k * uy * 3); pen.lineTo(x + k * ux * 10 - s * uy * 4, y + k * uy * 10 + s * ux * 4); }
      }
    }
  };
  pen.lineCap = "round";
  for (const [c, w] of [[theme.css.paper, width + 3], [color, width]]) { path(); pen.strokeStyle = c; pen.lineWidth = w; pen.stroke(); }
  pen.lineCap = "butt";
}

/** A small picture of the whole model beside a view that is too near to know where it is. */
function locator(f) {
  const s = f.stick, box = visibleBox(f.parts.map(part)), mid = M.mul(M.add(s.a, s.b), 0.5);
  if (!box || cam.w < 560 || cam.height > 0.35 * M.len(M.sub(box[1], box[0]))) return;
  const W = 190, H = Math.round((W * cam.h) / cam.w), x = cam.w - W - 14, y = cam.h - H - 46;
  if (!s.map || s.map.w !== cam.w || s.map.h !== cam.h) {
    const c = Object.assign(Object.create(cam), cam.get(), cam.framing(M.corners(box), s.side.az, M.clamp(s.side.el, 15, 60)), { move: null });
    app.renderer.draw(drawList(), { ...scene(), camera: c, cut: null, grid: null });
    const pic = new OffscreenCanvas(2 * W, 2 * H), g = pic.getContext("2d");
    g.imageSmoothingQuality = "high"; g.drawImage($("gl"), 0, 0, ...app.renderer.size, 0, 0, 2 * W, 2 * H);
    render();
    const [px, py] = c.project(mid);
    s.map = { pic, w: cam.w, h: cam.h, at: [(px * W) / cam.w, (py * W) / cam.w] };
  }
  pen.drawImage(s.map.pic, x, y, W, H);
  pen.strokeStyle = theme.css.ink; pen.globalAlpha = 0.35; pen.lineWidth = 1; pen.strokeRect(x + 0.5, y + 0.5, W, H); pen.globalAlpha = 1;
  pen.strokeStyle = theme.css.paper; pen.lineWidth = 4; pen.beginPath(); pen.arc(x + s.map.at[0], y + s.map.at[1], 8, 0, 7); pen.stroke();
  pen.strokeStyle = theme.css.ink; pen.lineWidth = 2; pen.stroke();
  labels.push([x + W / 2, y + H / 2, W]);
}
const labels = []; // drawn in this frame, so that none covers another
const dotAt = (p, color, r = 3.5) => {
  const [x, y] = cam.project(p);
  pen.beginPath(); pen.arc(x, y, r, 0, 7); pen.fillStyle = color; pen.fill();
  pen.lineWidth = 1.5; pen.strokeStyle = theme.css.paper; pen.stroke();
};
function label(text, x, y, color = theme.css.ink, bold = true) {
  pen.font = `${bold ? 600 : 400} 12px ${getComputedStyle(document.body).fontFamily}`;
  const w = pen.measureText(text).width;
  x = M.clamp(x, w / 2 + 8, cam.w - w / 2 - 8); y = M.clamp(y, 14, cam.h - 14);
  const hits = (at) => labels.some((l) => Math.abs(l[0] - x) < (l[2] + w) / 2 + 14 && Math.abs(l[1] - at) < 22);
  if (hits(y)) { const free = [...Array(20).keys()].map((i) => (i % 2 ? -1 : 1) * (1 + (i >> 1))).map((k) => y + k * 12).find((at) => at > 14 && at < cam.h - 14 && !hits(at)); if (free) y = free; }
  labels.push([x, y, w]);
  pen.fillStyle = theme.css.panel; pen.beginPath(); pen.roundRect(x - w / 2 - 6, y - 10, w + 12, 20, 3); pen.fill();
  pen.fillStyle = color; pen.textAlign = "center"; pen.textBaseline = "middle"; pen.fillText(text, x, y + 0.5);
}

function overlay() {
  const ratio = app.renderer.ratio, css = theme.css;
  pen.setTransform(ratio, 0, 0, ratio, 0, 0);
  pen.clearRect(0, 0, cam.w, cam.h);
  labels.length = 0;
  if (!app.model) return;
  { const w = $("scale").offsetWidth; labels.push([cam.w - 14 - w / 2, cam.h - 20, w], ...[24, 46, 68, 90].map((y) => [42, cam.h - y, 60])); } // names keep off the scale and the axes
  ticks();
  outlines();

  const [a, b] = app.points;
  if (a && b) {
    const p = a.point, q = b.point, c1 = [q[0], p[1], p[2]], c2 = [q[0], q[1], p[2]];
    line(p, c1, css.x, 1.25, [4, 3]); line(c1, c2, css.y, 1.25, [4, 3]); line(c2, q, css.z, 1.25, [4, 3]);
    stick(p, q, css.dye);
    const s = cam.project(M.mul(M.add(p, q), 0.5));
    label(`${mm(M.len(M.sub(q, p)))} mm`, s[0], s[1] - 16, css.dye);
  } else if (a) {
    dotAt(a.point, css.dye);
    if (hover && app.tool === "measure") {
      const t = hover.snap || hover;
      line(a.point, t.point, css.dye, 1.5, [5, 4]);
      const s = cam.project(M.mul(M.add(a.point, t.point), 0.5));
      label(`${mm(M.len(M.sub(t.point, a.point)))} mm`, s[0], s[1] - 16, css.dye);
    }
  }

  const g = app.gap.result;
  if (g?.status === "ok") {
    stick(g.point_a, g.point_b, css.dye);
    const s = cam.project(M.mul(M.add(g.point_a, g.point_b), 0.5));
    label(g.relation === "contact" ? "Touching, 0 mm" : `${mm(g.distance, 3)} mm`, s[0], s[1] - 18, css.dye);
  }

  if (hover && app.tool && !drag && !app.composer) {
    const t = hover.snap || hover, [x, y] = cam.project(t.point);
    pen.strokeStyle = css.dye; pen.lineWidth = 1.5;
    if (hover.snap?.kind === "corner") pen.strokeRect(x - 5, y - 5, 10, 10);
    else if (hover.snap?.kind === "edge") { pen.beginPath(); pen.moveTo(x - 6, y - 6); pen.lineTo(x + 6, y + 6); pen.moveTo(x + 6, y - 6); pen.lineTo(x - 6, y + 6); pen.stroke(); }
    else if (hover.snap?.kind === "middle") { pen.beginPath(); pen.moveTo(x, y - 6); pen.lineTo(x + 6, y + 5); pen.lineTo(x - 6, y + 5); pen.closePath(); pen.stroke(); }
    else if (hover.snap?.kind !== "centre") ringOn(t.point, hover.normal, 7, css.dye);
  }
  if (app.composer) { ringOn(app.composer.point, app.composer.normal, 9, css.dye); dotAt(app.composer.point, css.dye, 3); }

  rimMark();
  if (app.field?.gpu) fieldMarks(app.field); else regionBoxes();
  const f = app.field?.gpu ? null : app.focus; // the result marks the place itself, on the bent shape
  if ((f?.marks.length || f?.stick) && !app.camera.move) { if (f.stick) locator(f); marks(f); }
  else if (f?.at && !app.camera.move) {
    const [x, y] = cam.project(f.at), color = f.item.status === "pass" ? css.dye : css.fail;
    reticle(x, y, color);
    if (f.item.detail) label(f.item.detail, x, y + 34, color);
  }
  if (app.field?.air?.ready) app.flow?.overlay?.(pen, (p) => cam.project(p));
  agentMarks();
  triad();
}

/** What the agent's commands looked at: the planes they cut, and where they measured. */
function agentMarks() {
  const css = theme.css, box = visibleBox();
  // a section plane: its outline across the model, sweeping in while the command runs
  if (box) for (const p of planesNow()) {
    const k = "xyz".indexOf(p.axis), [u, v] = [0, 1, 2].filter((i) => i !== k), pad = 0.06 * Math.max(box[1][u] - box[0][u], box[1][v] - box[0][v]);
    const grow = p.busy ? Math.min(1, p.age / 700) : 1, mid = (a) => (box[0][a] + box[1][a]) / 2, half = (a) => ((box[1][a] - box[0][a]) / 2 + pad) * grow;
    const at = (su, sv) => { const q = [0, 0, 0]; q[k] = p.at; q[u] = mid(u) + su * half(u); q[v] = mid(v) + sv * half(v); return cam.project(q); };
    const c = [at(-1, -1), at(1, -1), at(1, 1), at(-1, 1)];
    if (c.some((q) => !Number.isFinite(q[0]))) continue;
    pen.save();
    pen.beginPath(); c.forEach((q, i) => (i ? pen.lineTo(q[0], q[1]) : pen.moveTo(q[0], q[1]))); pen.closePath();
    pen.globalAlpha = 0.13 * p.fade; pen.fillStyle = css.dye; pen.fill();
    pen.globalAlpha = 0.9 * p.fade; pen.strokeStyle = css.dye; pen.lineWidth = 1.5; pen.setLineDash([7, 5]); pen.lineDashOffset = -p.age / 40; pen.stroke(); pen.setLineDash([]);
    pen.globalAlpha = p.fade;
    label(`Section ${p.axis} = ${mm(p.at, 1)}`, (c[2][0] + c[3][0]) / 2, Math.min(c[2][1], c[3][1]) - 14, css.dye);
    pen.restore();
  }
  const list = marksNow();
  // a result on the model marks its places itself, on the bent shape
  if (!app.field?.gpu) list.forEach((m, i) => {
    const [x, y] = cam.project(m.at);
    if (!Number.isFinite(x)) return;
    const color = m.kind === "fail" ? css.fail : m.kind === "unknown" ? css.warn : css.dye;
    const wave = (m.age / 900 + i * 0.13) % 1, ring = (px, py) => {
      pen.globalAlpha = m.fade * (1 - wave) * 0.9; pen.strokeStyle = color; pen.lineWidth = 2;
      pen.beginPath(); pen.arc(px, py, 5 + wave * 16, 0, 2 * Math.PI); pen.stroke();
      pen.globalAlpha = m.fade; pen.fillStyle = color;
      pen.beginPath(); pen.arc(px, py, 3.5, 0, 2 * Math.PI); pen.fill();
    };
    pen.save();
    let lx = x, ly = y;
    if (m.to) { // both ends of what was measured, joined as the line draws itself
      const q = cam.project(m.to);
      if (Number.isFinite(q[0])) {
        const t = Math.min(1, m.age / 500), ex = x + (q[0] - x) * t, ey = y + (q[1] - y) * t;
        pen.globalAlpha = m.fade; pen.strokeStyle = color; pen.lineWidth = 2.5;
        pen.beginPath(); pen.moveTo(x, y); pen.lineTo(ex, ey); pen.stroke();
        if (t === 1) ring(q[0], q[1]);
        lx = (x + q[0]) / 2; ly = (y + q[1]) / 2;
      }
    }
    ring(x, y);
    // names only for what went wrong, and for a short list: a full check run would cover the model
    pen.globalAlpha = m.fade;
    if (m.kind !== "pass" || list.length <= 4) label(m.label, lx, ly - 22, color, m.kind === "fail");
    pen.restore();
  });
}

/** Both ends of what a check measured, with names, and the line between them. */
function marks(f) {
  const css = theme.css, color = f.item.status === "pass" ? css.dye : f.item.status === "unknown" ? css.warn : css.fail;
  const list = f.stick ? f.stick.ends.map((m, i) => ({ ...m, at: i ? f.stick.b : f.stick.a })) : f.marks;
  const [a, b] = list, p = cam.project(a.at), q = b && cam.project(b.at);
  const say = (m) => (m.part && m.label ? `${m.part}, ${m.label}` : m.part || m.label || "");
  if (b && (f.stick || !/^overhang/.test(f.item.raw)) && M.len(M.sub(a.at, b.at)) > 1e-6 && Math.hypot(p[0] - q[0], p[1] - q[1]) > 3) {
    stick(a.at, b.at, color, 2.5);
    const dx = q[0] - p[0], dy = q[1] - p[1], l = Math.hypot(dx, dy), ux = dx / l, uy = dy / l;
    const beside = (x, y, i, j, text) => { const w = pen.measureText(text).width / 2 + 14; label(text, x + i * (Math.abs(i) > 0.35 ? w : 0), y + j * 24, css.ink, false); };
    pen.font = `400 12px ${getComputedStyle(document.body).fontFamily}`;
    beside(p[0], p[1], -ux, -uy, say(a)); beside(q[0], q[1], ux, uy, say(b));
    if (f.item.detail) { // the number stands beside the middle of the line
      pen.font = `600 12px ${getComputedStyle(document.body).fontFamily}`;
      const note = really(f.item) && `The solver's cubes; ${really(f.item)}`, w = Math.max(pen.measureText(f.item.detail).width, note ? pen.measureText(note).width : 0) / 2 + 16;
      label(f.item.detail, (p[0] + q[0]) / 2 + Math.abs(uy) * w, (p[1] + q[1]) / 2 + Math.abs(ux) * 22, color);
      if (note) label(note, (p[0] + q[0]) / 2 + Math.abs(uy) * w, (p[1] + q[1]) / 2 + Math.abs(ux) * 22 + 24, css.ink, false);
    }
    return;
  }
  const [x, y] = p;
  reticle(x, y, color);
  const names = [...new Set(list.map((m) => m.part).filter(Boolean))];
  if (f.item.detail) label(f.item.detail, x, y + 34, color);
  if (names.length) label(`${names.join(" and ")}${a.label ? `: ${a.label}` : ""}`, x, y + 56, css.ink, false);
}

function reticle(x, y, color) {
  pen.strokeStyle = color; pen.lineWidth = 2;
  pen.beginPath(); pen.arc(x, y, 15, 0, 7); pen.stroke();
  pen.beginPath();
  for (const [i, j] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) { pen.moveTo(x + i * 11, y + j * 11); pen.lineTo(x + i * 21, y + j * 21); }
  pen.stroke();
}

/** The circle whose rim was touched, and its centre. */
function rimMark() {
  const r = rim;
  if (!r || app.tool !== "measure") return;
  const a = M.unit(M.cross(r.normal, Math.abs(r.normal[2]) < 0.9 ? [0, 0, 1] : [1, 0, 0])), b = M.cross(r.normal, a);
  pen.beginPath();
  for (let i = 0; i <= 72; i++) {
    const t = (i / 72) * Math.PI * 2, q = cam.project(M.add(r.point, M.add(M.mul(a, Math.cos(t) * r.r), M.mul(b, Math.sin(t) * r.r))));
    if (i) pen.lineTo(q[0], q[1]); else pen.moveTo(q[0], q[1]);
  }
  pen.strokeStyle = theme.css.dye; pen.lineWidth = 1.5; pen.setLineDash([5, 4]); pen.stroke(); pen.setLineDash([]);
  const [x, y] = cam.project(r.point);
  pen.beginPath(); pen.moveTo(x - 7, y); pen.lineTo(x + 7, y); pen.moveTo(x, y - 7); pen.lineTo(x, y + 7); pen.stroke();
  label(`⌀ ${mm(r.r * 2)}`, x, y + 20, theme.css.dye, false);
}

/** A box around the region being looked at. */
function regionBoxes() {
  if (!heatOn()) return;
  const d = app.dev, box = (b, color, width, dash) => {
    const c = M.corners(b);
    for (const [i, j] of [[0, 1], [2, 3], [4, 5], [6, 7], [0, 2], [1, 3], [4, 6], [5, 7], [0, 4], [1, 5], [2, 6], [3, 7]]) line(c[i], c[j], color, width, dash);
  };
  const s = d.spot;
  if (!s || cam.move) return;
  if (s.kind !== "point") box(s.bounds, theme.css.ink, 1.25, [5, 4]);
  const [x, y] = cam.project(s.at);
  reticle(x, y, theme.css.ink);
  if (s.signed_max !== undefined && s.kind !== "uncovered") label(`${signed(s.signed_max)} mm`, x, y + 34);
  else label("Not scanned", x, y + 34, theme.css.warn);
}
const signed = (x) => (x > 0 ? "+" : "") + mm(x);

/** A small circle lying on the surface. */
function ringOn(p, n, r, color) {
  const a = Math.abs(n[2]) < 0.9 ? M.unit(M.cross(n, [0, 0, 1])) : [1, 0, 0], b = M.cross(n, a), k = r * cam.mmpp;
  pen.beginPath();
  for (let i = 0; i <= 24; i++) {
    const t = (i / 24) * Math.PI * 2, q = cam.project(M.add(p, M.add(M.mul(a, Math.cos(t) * k), M.mul(b, Math.sin(t) * k))));
    if (i) pen.lineTo(q[0], q[1]); else pen.moveTo(q[0], q[1]);
  }
  pen.strokeStyle = color; pen.lineWidth = 1.5; pen.stroke();
}

function outlines() {
  const s = app.section;
  if (!s.on || !s.result || app.field?.scale || cam.axes().d[s.axis] * s.sign < 0.02) return;
  pen.lineJoin = "round";
  for (const p of s.result.parts) {
    const q = part(p.unit);
    if (!q || q.alpha < 0.05 || q.move) continue;
    pen.beginPath();
    for (const loop of p.loops) {
      loop.forEach((v, i) => { const [x, y] = cam.project(v); if (i) pen.lineTo(x, y); else pen.moveTo(x, y); });
      pen.closePath();
    }
    pen.strokeStyle = q.info.ref ? theme.css.ink2 : theme.css.ink; pen.lineWidth = 1.4; pen.stroke();
  }
}

const NICE = [1, 2, 5];
function ticks() {
  let step = 10 ** Math.floor(Math.log10(cam.mmpp * 64));
  step *= NICE.find((n) => (step * n) / cam.mmpp >= 64) || 10;
  app.tick = step;
  const { centre, radius } = bounds, { d } = cam.axes(), floor = gridFloor();
  if (Math.abs(d[2]) < 0.12) return;
  const told = $("readout").textContent.length * 7 + 30; // the line under the cursor stands there
  pen.font = `400 11px ${getComputedStyle(document.body).fontFamily}`; pen.textAlign = "center"; pen.textBaseline = "middle"; pen.fillStyle = theme.css.ink2;
  for (const k of [0, 1]) {
    const reach = radius * 1.5, from = Math.ceil((centre[k] - reach) / step), to = Math.floor((centre[k] + reach) / step);
    if (to - from > 60) continue;
    for (let i = from; i <= to; i++) {
      if (!i) continue;
      const p = [0, 0, floor]; p[k] = i * step;
      const side = [0, 0, 0]; side[1 - k] = -13 * cam.mmpp;
      const [x, y] = cam.project(M.add(p, side));
      if (x < 0 || y < 0 || x > cam.w || y > cam.h || y > cam.h - 48 && x > cam.w - 190 || y > cam.h - 104 && x < 84 || y > cam.h - 34 && x < told || hitRay(M.add(p, side), cam.toEye(p), { minAlpha: 0.05 })) continue;
      pen.fillText(String(+(i * step).toFixed(4)), x, y);
    }
  }
}

function triad() {
  const { r, u, d } = cam.axes(), x0 = 40, y0 = cam.h - 62, L = 24, css = theme.css;
  const arms = [["X", 0, css.x], ["Y", 1, css.y], ["Z", 2, css.z]].sort((a, b) => d[a[1]] - d[b[1]]);
  for (const [name, k, color] of arms) {
    const x = x0 + r[k] * L, y = y0 - u[k] * L;
    pen.beginPath(); pen.moveTo(x0, y0); pen.lineTo(x, y); pen.strokeStyle = color; pen.lineWidth = 2; pen.stroke();
    if (Math.hypot(r[k], u[k]) < 0.15) continue;
    pen.font = `600 11px ${getComputedStyle(document.body).fontFamily}`; pen.textAlign = "center"; pen.textBaseline = "middle"; pen.fillStyle = color;
    pen.fillText(name, x0 + r[k] * (L + 10), y0 - u[k] * (L + 10));
  }
}

/** What stands over the model already, as boxes in the view: the tools, the axes and the scale. */
function furniture() {
  const v = $("gl").getBoundingClientRect(), of = (n) => { const b = n.getBoundingClientRect(); return [b.left - v.left, b.top - v.top, b.right - v.left, b.bottom - v.top]; };
  return [...document.querySelectorAll("#bars .bar > *, #scale")].map(of).filter((b) => b[2] > b[0]).concat([[0, cam.h - 104, 84, cam.h]]);
}
const room = (boxes, x0, y0, x1, y1) => boxes.every((b) => x0 >= b[2] + 2 || x1 <= b[0] - 2 || y0 >= b[3] + 2 || y1 <= b[1] - 2);

/** Finds room for a pin beside those already placed; a thin line leads back to its point. */
function spread(boxes, x, y, comment, off = null) {
  const mid = comment ? [x + 11, y - 11] : off ? [x + off[0], y + off[1]] : [x, y]; // where the badge itself sits
  const clear = (i, j) => room(boxes, i - 11, j - 11, i + 11, j + 11);
  let [i, j] = mid;
  for (let k = 0; k < 60 && !clear(i, j); k++) {
    const ring = 1 + Math.floor(k / 12), a = ((k % 12) / 12) * Math.PI * 2 - Math.PI / 4;
    i = mid[0] + Math.cos(a) * ring * 26; j = mid[1] + Math.sin(a) * ring * 26;
  }
  boxes.push([i - 11, j - 11, i + 11, j + 11]);
  if (!off && i === mid[0] && j === mid[1]) return [x, y];
  pen.beginPath(); pen.moveTo(x, y); pen.lineTo(i, j); pen.strokeStyle = comment ? theme.css.dye : theme.css.fail; pen.lineWidth = 1.25; pen.stroke();
  pen.beginPath(); pen.arc(x, y, 2.5, 0, 7); pen.fillStyle = pen.strokeStyle; pen.fill();
  return comment ? [i - 11, j + 11] : [i, j];
}

/** Where the drawn part lacks plastic of the suggestion on the model, in the design's coordinates. */
function lacks() {
  const f = app.field, p = f?.ghost && part(f.part);
  return !p || p.alpha < 0.05 || f.mix < 0.5 ? [] : lacking(f.entry).main.map((l) => ({ at: M.point(p.matrix, l.at), lack: ofDrawn(f.entry, l.volume), drawn: over(f.entry) })).filter((l) => l.lack);
}

function placePins() {
  const want = new Map();
  lacks().forEach((l, i) => want.set(`lack${i}`, l));
  if (app.model) {
    for (const c of app.comments) {
      if (c.resolved && c.id !== app.thread) continue;
      const at = follow(c.point, c.state, c.part);
      if (at && !at.hidden) want.set(`c${c.id}`, { at: at.point, normal: c.normal && M.turn(at.matrix, c.normal), comment: c });
    }
    for (const s of app.focus?.hang?.spots || []) { const m = part(s.part)?.matrix; if (m) want.set(`hang${s.n}`, { at: M.point(m, s.at), normal: s.normal && M.turn(m, s.normal), spot: s }); }
    for (const f of findings()) {
      if (heatOn() || ["pass", "waiting"].includes(f.status) || !f.at || f.state !== app.state || app.focus?.key === f.key) continue;
      const at = want.has(f.key) ? null : f.at;
      if (at && lacks().some((l) => M.len(M.sub(l.at, at)) < 0.5)) continue; // its label stands there
      if (at && ![...want.values()].some((w) => w.finding && M.len(M.sub(w.at, at)) < 1e-3)) want.set(f.key, { at, finding: f });
    }
  }
  for (const [k, n] of pinNodes) if (!want.has(k)) { n.remove(); pinNodes.delete(k); }
  const boxes = want.size ? furniture() : [];
  for (const { lack, spot, at } of want.values()) if (lack || spot && spot.wide < 26 * cam.mmpp) { const [x, y] = cam.project(at); boxes.push([x - 5, y - 5, x + 5, y + 5]); }
  for (const [k, w] of want) {
    let n = pinNodes.get(k);
    if (!n) {
      n = w.lack ? h("span.lack") : w.spot ? h("button.flag", { type: "button", onclick: () => lookUnder(w.spot.n) }, String(w.spot.n)) : w.comment ? h("button.pin", { type: "button", onclick: () => app.openThread(w.comment.id, false) }, h("span", null, String(w.comment.id)))
        : h("button.flag", { type: "button", onclick: () => focusFinding(findings().find((f) => f.key === k) || w.finding) }, w.finding.status === "fail" ? "!" : "?");
      pinNodes.set(k, n); pins.append(n);
    }
    let [x, y] = cam.project(w.at);
    const out = !(x > -20 && y > -20 && x < cam.w + 20 && y < cam.h + 20);
    n.hidden = out;
    if (out) continue;
    if (w.lack) {
      const text = `Solver suggested more material here: ${w.lack}`;
      if (n.textContent !== text) {
        n.textContent = text;
        n.title = `The solver carried load through here; in ${w.drawn} other places have to carry it. The missing material is ${w.lack} of the volume of ${w.drawn}.`;
      }
      const wide = n.offsetWidth, inside = ([i, j]) => i >= 4 && j >= 4 && i + wide <= cam.w - 4 && j + 20 <= cam.h - 4;
      const spots = [12, 30, 52, 80, 112, 150].flatMap((d) => [[x + d, y - 16 - d], [x + d, y + d - 4], [x - d - wide, y - 16 - d], [x - d - wide, y + d - 4], [x - wide / 2, y - 24 - d], [x - wide / 2, y + 4 + d]]);
      const [i, j] = spots.find((s) => inside(s) && room(boxes, s[0], s[1], s[0] + wide, s[1] + 20)) || [M.clamp(x + 12, 4, Math.max(4, cam.w - wide - 4)), M.clamp(y - 28, 4, cam.h - 24)];
      boxes.push([i, j, i + wide, j + 20]);
      pen.beginPath(); pen.moveTo(x, y); pen.lineTo(M.clamp(x, i + 4, i + wide - 4), M.clamp(y, j + 1, j + 19)); pen.strokeStyle = LACK; pen.lineWidth = 1.25; pen.stroke();
      pen.beginPath(); pen.arc(x, y, 3.5, 0, 7); pen.fillStyle = LACK; pen.fill();
      n.style.transform = `translate(${i.toFixed(1)}px, ${j.toFixed(1)}px)`;
      continue;
    }
    let off = null;
    if (w.spot && w.spot.wide < 26 * cam.mmpp) { // too narrow for its number, which would stand on the next place
      const b = boxOf(part(w.spot.part)), c = cam.project(M.mul(M.add(b[0], b[1]), 0.5)), l = Math.hypot(x - c[0], y - c[1]) || 1;
      off = [((x - c[0]) / l) * 34, ((y - c[1]) / l) * 34];
    }
    [x, y] = spread(boxes, x, y, !!w.comment, off);
    n.style.transform = `translate(${x.toFixed(1)}px, ${y.toFixed(1)}px)`;
    n.classList.toggle("behind", covered(w.at, w.normal));
    if (w.spot) { n.classList.toggle("on", app.focus.hang.on === w.spot.n); n.title = `${area(w.spot.area)} hangs here, ${above(w.spot.height)}`; n.setAttribute("aria-label", `Place ${w.spot.n}: ${n.title}`); } else if (w.comment) {
      n.classList.toggle("on", w.comment.id === app.thread);
      n.classList.toggle("done", w.comment.resolved);
      n.setAttribute("aria-label", `Comment ${w.comment.id}: ${w.comment.text}`); n.title = w.comment.text;
    } else { n.classList.toggle("unknown", w.finding.status === "unknown"); n.setAttribute("aria-label", `${w.finding.status}: ${w.finding.message}`); n.title = `${w.finding.message}: ${w.finding.detail}`; }
  }
}

function placeComposer() {
  const c = $("composer");
  if (!app.composer) return;
  const [x, y] = cam.project(app.composer.point), w = c.offsetWidth, hh = c.offsetHeight;
  const left = x + 22 + w < cam.w - 8 ? x + 22 : x - 22 - w;
  c.style.transform = `translate(${Math.round(M.clamp(left, 8, Math.max(8, cam.w - w - 8)))}px, ${Math.round(M.clamp(y - 24, 52, Math.max(52, cam.h - hh - 40)))}px)`;
}

function foot() {
  const t = hover && (hover.snap || hover), out = $("readout");
  let text = "";
  if (t) {
    let s = t.point;
    if (hover.home) s = hover.home; // where it is when nothing pulls
    text = `${hover.part.name}   x ${mm(s[0])}   y ${mm(s[1])}   z ${mm(s[2])} mm${hover.snap ? `   ${hover.snap.kind}` : ""}`;
    const v = heatOn() && !app.field && distanceAt(hover);
    if (v !== false && v !== null) text += Number.isFinite(v) ? `   off by ${signed(v)} mm` : (app.dev.side === "part" ? "   not scanned" : "   no value");
  }
  if (out.textContent !== text) out.textContent = text;
  const step = app.tick || 10, bar = $("scale-bar");
  $("scale-text").textContent = `${+step.toFixed(4)} mm`;
  bar.style.width = `${(step / cam.mmpp).toFixed(1)}px`;
}

// ---------- pointing ----------

function pick(x, y) {
  const r = cam.ray(x, y), f = app.field;
  // on the bent shape the eye points at what it sees
  if (f?.gpu && part(f.part)?.goalAlpha > 0.9) return probe(r.o, r.d, cut() && planeOf(cut()));
  return hitRay(r.o, r.d);
}

/** Corner, edge middle or edge near the cursor, on the triangle that was hit. */
function snap(hit, x, y) {
  if (!hit || hit.tri < 0) return null;
  const v = corner3(hit.part, hit.tri), s = v.map((p) => cam.project(p)), bits = hit.part.lines?.bits[hit.tri] ?? 0;
  touchRim(hit, s, x, y);
  let best = null, bd = 10;
  v.forEach((p, i) => { const d = Math.hypot(s[i][0] - x, s[i][1] - y); if (d < bd) { bd = d; best = { point: p, kind: "corner" }; } });
  if (best) return best;
  bd = 8;
  for (let i = 0; i < 3; i++) {
    if (!(bits & (1 << i))) continue;
    const j = (i + 1) % 3, dx = s[j][0] - s[i][0], dy = s[j][1] - s[i][1], l = dx * dx + dy * dy || 1;
    const t = M.clamp(((x - s[i][0]) * dx + (y - s[i][1]) * dy) / l, 0, 1), d = Math.hypot(s[i][0] + t * dx - x, s[i][1] + t * dy - y);
    if (d < bd) { bd = d; const mid = Math.abs(t - 0.5) * Math.sqrt(l) < 9; best = { point: M.mix3(v[i], v[j], mid ? 0.5 : t), kind: mid ? "middle" : "edge" }; }
  }
  return best;
}

function touchRim(hit, s, x, y) {
  const l = hit.part.lines;
  if (!l?.rims.length) return;
  for (let i = 0; i < 3; i++) {
    const id = l.rimOf[3 * hit.tri + i], a = s[i], b = s[(i + 1) % 3];
    if (id < 0) continue;
    const dx = b[0] - a[0], dy = b[1] - a[1], t = M.clamp(((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy || 1), 0, 1);
    if (Math.hypot(a[0] + t * dx - x, a[1] + t * dy - y) > 9) continue;
    const c = l.rims.subarray(8 * id, 8 * id + 8), m = hit.part.matrix;
    rim = { part: hit.part, matrix: m, point: M.point(m, c), normal: M.turn(m, c.subarray(3, 6)), r: c[6] };
  }
}

/** Picks under the cursor. When measuring, a near miss still finds the edge beside it. */
export function target(x, y) {
  let hit = pick(x, y);
  if (app.tool !== "measure") return hit;
  if (rim) { // its centre often hangs in the air, so it is caught before the surface behind it
    const c = cam.project(rim.point);
    if (part(rim.part.name) !== rim.part || rim.part.matrix !== rim.matrix) rim = null;
    else if (Math.hypot(c[0] - x, c[1] - y) < 11) return { part: rim.part, point: rim.point, normal: rim.normal, tri: -1, snap: { point: rim.point, kind: "centre" } };
  }
  const near = [[6, 0], [-6, 0], [0, 6], [0, -6], [4, 4], [-4, 4], [4, -4], [-4, -4]];
  if (hit) {
    const s = snap(hit, x, y);
    if (!s) for (const [i, j] of near) { const o = pick(x + i, y + j); if (o && o.tri >= 0 && o.tri !== hit.tri) touchRim(o, corner3(o.part, o.tri).map((p) => cam.project(p)), x, y); }
    return { ...hit, snap: s };
  }
  for (const [i, j] of near) {
    hit = pick(x + i, y + j);
    const s = hit && snap(hit, x, y);
    if (s) return { ...hit, snap: s };
  }
  return null;
}

function aim() {
  hover = cursor ? target(cursor[0], cursor[1]) : null;
  canvas.style.cursor = hover ? "crosshair" : "";
}

export function clickAt(x, y) {
  const hit = target(x, y);
  if (app.tool === "measure") {
    if (!hit) { app.points = []; return changed(); }
    const p = { point: (hit.snap || hit).point, part: owner(hit.part), kind: hit.snap?.kind || "surface" };
    app.points = app.points.length === 1 ? [app.points[0], p] : [p];
    return changed();
  }
  if (app.tool === "gap") {
    if (!hit) return;
    const g = app.gap, name = owner(hit.part);
    if (g.a && g.b) { g.a = name; g.b = null; g.result = g.error = null; }
    else if (!g.a) g.a = name;
    else if (g.a !== name) g.b = name;
    return measureGap();
  }
  if (!hit) {
    app.selected = null; app.thread = null;
    if (!$("composer-text").value.trim()) app.composer = null; else $("composer-text").focus();
    return changed();
  }
  app.selected = owner(hit.part); app.thread = null;
  if (!app.tool) return changed();
  app.composer = { point: hit.home || hit.point, normal: hit.normal, part: hit.part.name };
  changed();
  app.onCompose?.();
}

export const composeTarget = () => storable(app.composer);

// ---------- input ----------

const touches = new Map();
const DRAG_TURN = 0.45, SWIPE_TURN = 0.25; // degrees per pixel
function at(e) { const r = canvas.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; }

function onDown(e) {
  if (e.button > 2) return;
  const paused = pause(); // the click that holds the film does nothing else
  canvas.setPointerCapture(e.pointerId);
  const [x, y] = at(e);
  touches.set(e.pointerId, [x, y]);
  // Alt + left drag, a middle drag and a right drag move the view; a plain left drag and
  // Shift + middle drag turn it.
  const pan = (e.button === 0 && e.altKey) || (e.button === 1 && !e.shiftKey) || e.button === 2;
  drag = { x, y, px: x, py: y, far: false, paused, button: e.button, pan, many: touches.size > 1 || drag?.many };
  lastFrame = 0;
  if (e.button === 1) e.preventDefault();
}

function onMove(e) {
  const [x, y] = at(e);
  cursor = e.pointerType === "touch" ? null : [x, y];
  if (!drag || !touches.has(e.pointerId)) { app.redraw(); return; }
  if (touches.size === 2) { // two fingers: pan and pinch together
    const other = [...touches].find(([id]) => id !== e.pointerId)[1], was = touches.get(e.pointerId);
    const c0 = [(was[0] + other[0]) / 2, (was[1] + other[1]) / 2], c1 = [(x + other[0]) / 2, (y + other[1]) / 2];
    const d0 = Math.hypot(was[0] - other[0], was[1] - other[1]), d1 = Math.hypot(x - other[0], y - other[1]);
    cam.pan(c1[0] - c0[0], c1[1] - c0[1]);
    if (d0 > 1 && d1 > 1) cam.zoom(d0 / d1, c1[0], c1[1]);
    touches.set(e.pointerId, [x, y]);
    app.redraw();
    return;
  }
  touches.set(e.pointerId, [x, y]);
  if (!drag.far && Math.hypot(x - drag.x, y - drag.y) < 4) return;
  drag.far = true; hover = null;
  canvas.style.cursor = drag.pan ? "move" : "grabbing";
  if (drag.pan) cam.pan(x - drag.px, y - drag.py); else cam.orbit(-(x - drag.px) * DRAG_TURN, (y - drag.py) * DRAG_TURN);
  drag.px = x; drag.py = y;
  app.redraw();
}

function onUp(e) {
  touches.delete(e.pointerId);
  const d = drag;
  if (touches.size) { const [x, y] = [...touches.values()][0]; Object.assign(drag, { px: x, py: y, many: true, far: true }); return; }
  drag = null;
  canvas.style.cursor = "";
  if (d && !d.far && !d.many && !d.paused && d.button === 0 && e.type === "pointerup") clickAt(d.x, d.y);
  app.onLook?.();
  app.redraw();
}

function onWheel(e) {
  e.preventDefault();
  pause();
  const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 400 : 1;
  const dx = e.deltaX * unit, dy = e.deltaY * unit;
  // Shift + scroll moves the view. A sideways two-finger swipe turns the model. Anything
  // else zooms about the middle of the view, one step per event.
  if (e.shiftKey || (app.scrollPans && !e.ctrlKey)) cam.pan(-dx, -dy);
  else if (Math.abs(dx) > Math.abs(dy)) cam.orbit(dx * SWIPE_TURN, 0);
  else if (dy) cam.zoom(dy > 0 ? 1.1 : 0.9);
  app.onLook?.();
  app.redraw();
}

export function start() {
  readTheme();
  matchMedia("(prefers-contrast: more)").addEventListener("change", readTheme);
  new ResizeObserver(resize).observe(view);
  resize();
  canvas.addEventListener("pointerdown", onDown);
  canvas.addEventListener("pointermove", onMove);
  canvas.addEventListener("pointerup", onUp);
  canvas.addEventListener("pointercancel", onUp);
  canvas.addEventListener("pointerleave", () => { cursor = null; hover = null; app.redraw(); });
  canvas.addEventListener("wheel", onWheel, { passive: false });
  canvas.addEventListener("contextmenu", (e) => e.preventDefault());
}

export const hoverPart = () => (hover && owner(hover.part)) || null;
export const dropRim = () => { rim = null; };
export const rimInfo = () => rim && { part: rim.part.name, centre: rim.point, r: rim.r };
export const pointerInfo = () => hover && { part: hover.part.name, point: (hover.snap || hover).point, normal: hover.normal, snap: hover.snap?.kind || null, triangle: hover.tri };

// ---------- a simulation: what holds the part, what pulls on it, and the governing place ----------

/** An arrow of fixed size on screen, with a light rim so that it reads on any colour. */
function arrow(x, y, angle, length, { width = 2.5, head = 9 } = {}) {
  pen.save(); pen.translate(x, y); pen.rotate(angle); pen.lineCap = pen.lineJoin = "round";
  for (const [color, w] of [[theme.css.paper, width + 3], [theme.css.ink, width]]) {
    pen.strokeStyle = pen.fillStyle = color; pen.lineWidth = w;
    pen.beginPath(); pen.moveTo(-length, 0); pen.lineTo(-head, 0); pen.stroke();
    pen.beginPath(); pen.moveTo(0, 0); pen.lineTo(-head, -head * 0.55); pen.lineTo(-head, head * 0.55); pen.closePath(); pen.stroke(); pen.fill();
  }
  pen.restore();
}
/** Direction on screen of a vector at a point: `{ angle, flat }`, flat 0 when it is seen end-on. */
function heading(at, v) {
  const [x, y] = cam.project(at), u = M.unit(v), [a, b] = cam.project(M.add(at, M.mul(u, cam.mmpp * 40)));
  return { angle: Math.atan2(b - y, a - x), flat: Math.min(1, Math.hypot(a - x, b - y) / 40) };
}
const few = (x) => String(+x.toPrecision(2));
const kilos = (n) => { const kg = n / 9.80665; return kg >= 1 ? `${few(kg)} kg` : `${few(kg * 1000)} g`; };

function loadGlyph(l, at) {
  const [x, y] = cam.project(at), n = M.len(l.vector), css = theme.css;
  if (l.kind === "torque") {
    // an arc round the axis, drawn in space so that it shows which way it turns
    const u = M.unit(l.vector), a = M.unit(M.cross(u, Math.abs(u[2]) < 0.9 ? [0, 0, 1] : [1, 0, 0])), b = M.cross(u, a), r = 26 * cam.mmpp, pts = [];
    for (let i = 0; i <= 40; i++) { const t = (i / 40) * 1.5 * Math.PI; pts.push(cam.project(M.add(at, M.add(M.mul(a, Math.cos(t) * r), M.mul(b, Math.sin(t) * r))))); }
    for (const [color, w] of [[css.paper, 5.5], [css.ink, 2.5]]) { pen.beginPath(); pts.forEach((p, i) => (i ? pen.lineTo(p[0], p[1]) : pen.moveTo(p[0], p[1]))); pen.strokeStyle = color; pen.lineWidth = w; pen.stroke(); }
    const [p, q] = pts.slice(-3).filter((_, i) => i !== 1);
    arrow(q[0], q[1], Math.atan2(q[1] - p[1], q[0] - p[0]), 9);
    return label(`Turns ${few(n)} N·mm, like ${kilos(n / 50)} on a 5 cm lever`, x, y - 42, css.ink, false);
  }
  const text = l.kind === "pressure" ? `Pressure ${few(Math.abs(l.pressure))} MPa, ${few(10 * Math.abs(l.pressure))} bar` : l.kind === "gravity" ? `Own weight${n ? ` ${kilos(n)}` : ""}` : `${few(n)} N, like ${kilos(n)}`;
  if (n < 1e-9) { // a pressure on all sides: no one direction
    if (l.kind === "gravity") return;
    for (let i = 0; i < 6; i++) { const t = (i / 6) * 2 * Math.PI; arrow(x + Math.cos(t) * 9, y + Math.sin(t) * 9, t + Math.PI, 20, { width: 2, head: 7 }); }
    return label(text, x, y - 40, css.ink, false);
  }
  const { angle, flat } = heading(at, l.vector), length = l.kind === "gravity" ? 34 : 52;
  if (flat < 0.18) { // seen end-on: a dot in a ring
    pen.beginPath(); pen.arc(x, y, 8, 0, 7); pen.strokeStyle = css.ink; pen.lineWidth = 2; pen.stroke(); dotAt(at, css.ink);
    return label(text, x, y - 24, css.ink, false);
  }
  const long = Math.max(20, length * flat);
  if (l.kind === "pressure") for (const s of [-13, 0, 13]) arrow(x - Math.sin(angle) * s, y + Math.cos(angle) * s, angle, long * 0.7, { width: 2, head: 7 });
  else arrow(x, y, angle, long);
  label(text, x - Math.cos(angle) * (long + 14), y - Math.sin(angle) * (long + 14), css.ink, false);
}

/** Something solid stands between a point of a surface and the eye. */
const covers = (at) => { const e = cam.toEye(at); return !!hitRay(M.add(at, M.mul(e, 0.004 * cam.height)), e, { minAlpha: 0.9 }); };

function fieldMarks(f) {
  if (f.mix < 0.5) return;
  const m = part(f.part).matrix, css = theme.css, on = (pin) => M.point(m, bent(f, pin));
  const inside = (pin) => { const [x, y] = cam.project(on(pin)); return x > 0 && y > 0 && x < cam.w && y < cam.h; };
  const focus = app.focus?.item, spots = focus?.at && !["safety", "stress"].includes(focus.function) ? [] : f.marks;
  pen.save();
  const held = f.supports.filter((s) => inside(s.pin)).map((s) => ({ name: s.name, at: cam.project(on(s.pin)) }));
  for (const { at: [x, y] } of held) for (const [color, w] of [[css.paper, 5], [css.ink, 2]]) {
    pen.beginPath(); pen.moveTo(x - 11, y); pen.lineTo(x + 11, y);
    for (let i = -8; i <= 10; i += 6) { pen.moveTo(x + i, y); pen.lineTo(x + i - 5, y + 6); }
    pen.strokeStyle = color; pen.lineWidth = w; pen.stroke();
  }
  pen.restore();
  for (const { at: [x, y] } of held) labels.push([x, y - 4, 26], [x, y + 6, 26]); // names keep off the signs
  // and off the arrows of the loads, which are drawn after them
  const arrows = f.loads.filter((l) => inside(l.pin)).flatMap((l) => {
    const at = on(l.pin), [x, y] = cam.project(at);
    if (l.kind === "torque") return [-20, 0, 20].map((k) => [x, y + k, 60]);
    const { angle, flat } = heading(at, l.vector), long = 52 * flat;
    return [0, 0.5, 1].map((k) => [x - Math.cos(angle) * long * k, y - Math.sin(angle) * long * k, 16]);
  });
  labels.push(...arrows);
  for (const s of spots.slice(0, 1).filter((s) => inside(s.pin))) {
    const at = on(s.pin), [x, y] = cam.project(at), hidden = covers(at);
    pen.save();
    if (hidden) { pen.globalAlpha = 0.6; pen.setLineDash([4, 4]); } // seen through the part: the colour around it is not that of the spot
    reticle(x, y, css.ink);
    pen.restore();
    labels.push([x, y - 8, 30], [x, y + 8, 30]); // the other labels keep off it
    label(`${{ strength: "Weakest spot", movement: "Moves most", stress: "Highest stress" }[f.kind] || s.label}: ${fieldValue(f, f.shown)}${f.kind === "strength" ? " of its strength used" : ""}${hidden ? ", behind this side" : ""}`, x, y - 34);
  }
  pen.save();
  for (const { name, at: [x, y] } of held) label(/^(fix|hold|held|clamp)/i.test(name) ? "Held here" : name.replace(/^rest\b/, "Rests").replace(/^./, (c) => c.toUpperCase()), x, y + 29, css.ink, false);
  for (const a of arrows) labels.splice(labels.indexOf(a), 1);
  for (const l of f.loads.filter((l) => inside(l.pin))) loadGlyph(l, on(l.pin));
  pen.restore();
  if (focus?.at && !spots.length) {
    if (app.focus.pinFor !== f.pos) Object.assign(app.focus, { pinFor: f.pos, pin: pinTo(f, focus.at) });
    const [x, y] = cam.project(on(app.focus.pin));
    reticle(x, y, focus.status === "fail" ? css.fail : css.dye);
    const rest = app.focus.pin.at && M.point(m, app.focus.pin.at), r = rest && cam.project(rest), bow = focus.function === "deflection" && r && Math.hypot(r[0] - x, r[1] - y) > 14;
    if (bow) stick(rest, on(app.focus.pin), focus.status === "fail" ? css.fail : css.dye); // from where it is to where it goes, as much larger as the bend is drawn
    if (focus.detail) label(focus.detail, x, y + 34, focus.status === "fail" ? css.fail : css.dye);
  }
  if (hover?.value !== undefined && cursor && !drag && !app.composer) label(fieldValue(f, hover.value) + (f.kind === "strength" && Number.isFinite(hover.value) ? " of its strength used" : ""), cursor[0], cursor[1] - 26);
  app.onProbe?.(hover?.value);
}
