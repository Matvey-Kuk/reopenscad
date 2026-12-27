// Animated views: a design's animation("name") { shot(...) ... } played in a loop. Each shot
// is a complete picture (state, camera, zoom, hidden parts); between two shots the parts
// travel as they do between states and the camera flies. The last shot equals the first
// (the language insists), so the loop has no jump. A touch of the model, or a click on the
// tab, holds it where it is and leaves the view to the person; only the play icon goes on.
// A shot may name a simulation (`sim`, `show`, `exaggerate`): its colours fade in and out and
// the bending goes from the one shot's exaggeration to the next one's. Nothing here depends on
// the solver: `pose` draws whatever kind of result the setup has.
import { app, changed, placed, stateInfo, owner, settle, solidity } from "./app.js";
import { study, pose, clearField, fetchField, fetchShape, firstKind, windRoom, solved, EXAGGERATE } from "./sim.js";
import * as M from "./math.js";

export const animations = () => app.model?.animations || [];
const there = (f) => !!(f?.gpu || f?.ghost || f?.forms || f?.air?.ready || f?.air?.error);
export const playing = () => app.anim?.name || null;
export const held = () => !!app.anim && app.anim.paused !== null;

const smooth = (x) => x * x * (3 - 2 * x);
const BACK = 700; // ms for the camera to come back to a held film
const turnTo = (a, b) => ((((b - a) % 360) + 540) % 360) - 180; // degrees, the short way round

/** The camera of a shot: the whole model as it stands in that shot, then zoom and aim. */
function cameraOf(shot) {
  const cam = app.camera, az = shot.view[0] - 90, el = shot.view[1], gone = new Set(shot.hide);
  const pts = [];
  for (const p of app.parts) {
    if (p.host || !p.info.bounds || gone.has(owner(p))) continue;
    const at = placed(p, shot.state);
    if (!at.hidden) for (const c of M.corners(p.info.bounds)) pts.push(M.point(at.matrix, c));
  }
  const windy = shot.zoom === 1 && shot.show !== "off" && study(shot.sim)?.wind && pts.length;
  const f = cam.framing(windy ? windRoom(pts.reduce(M.grow, M.emptyBox())) : pts, az, el);
  return { target: shot.at || f.target, az, el, height: f.height / shot.zoom };
}

function segment(a, b) {
  const sa = stateInfo(a.state), sb = stateInfo(b.state), ha = new Set(a.hide), hb = new Set(b.hide);
  const parts = app.parts.map((p) => {
    const from = placed(p, a.state), to = placed(p, b.state);
    const of = (s) => (s ? s.moves.filter((v) => v.kind === "move" && v.part === p.name) : []);
    let path = M.motion(from.matrix, to.matrix), round = false;
    if (a.state !== b.state && sa && sb && !p.host) { const play = M.playPath(of(sa), of(sb)); if (M.close(play(0), from.matrix) && M.close(play(1), to.matrix)) { path = play; round = M.turnsRound(of(sa), of(sb)); } }
    const same = from.matrix.every((x, i) => Math.abs(x - to.matrix[i]) < 1e-12);
    return { p, path: same && !round ? null : path, still: to.matrix, a0: from.hidden || ha.has(owner(p)) ? 0 : 1, a1: to.hidden || hb.has(owner(p)) ? 0 : 1 };
  });
  return { parts, sa: simOf(a), sb: simOf(b), ca: cameraOf(a), cb: cameraOf(b), turn: b.view[0] - a.view[0], ms: b.seconds * 1000 };
}

/** The result a shot shows: `{ setup, kind, scale }`, or null. */
function simOf(shot) {
  if (!shot.sim || shot.show === "off") return null;
  return { setup: shot.sim, kind: shot.show || firstKind(study(shot.sim)), scale: shot.exaggerate ?? EXAGGERATE };
}
const same = (a, b) => a && b && a.setup === b.setup && a.kind === b.kind;
const part01 = (x, a, b) => Math.max(0, Math.min(1, (x - a) / (b - a)));

/** Colour and bending at `x` of the way between two shots; `e` is the same, eased. */
function simAt(a, b, x, e, first) {
  const light = (s) => s && study(s.setup)?.solver === "lighten";
  if (light(b) || light(a) && (!b || x < 0.5)) { // no colours: one form turns into the other
    const s = light(b) ? b : a, plain = ["suggest", "over"].includes(study(s.setup)?.mode) ? 0 : 1, end = (q) => (!q || q.setup !== s.setup ? plain : q.kind === "before" ? 0 : 1);
    const grows = light(b) && b.kind === "growing" && (first || !same(a, b));
    return { ...s, mix: 1, grow: grows ? x : M.mix(end(a), end(b), e) };
  }
  if (same(a, b)) return { ...a, scale: M.mix(a.scale, b.scale, e), mix: 1 };
  if (a && b && a.setup === b.setup) { // another kind of the same result: through the plain part, without a jump of the shape
    const scale = M.mix(a.scale, b.scale, e);
    return x < 0.5 ? { ...a, scale, mix: 1 - part01(x, 0.25, 0.5) } : { ...b, scale, mix: part01(x, 0.5, 0.75) };
  }
  if (a && b) return x < 0.5 ? { ...a, scale: a.scale * (1 - smooth(2 * x)), mix: 1 - part01(x, 0.2, 0.5) } : { ...b, scale: b.scale * smooth(2 * x - 1), mix: part01(x, 0.5, 0.8) };
  if (b) return { ...b, scale: b.scale * e, mix: part01(x, 0, 0.35) };
  if (a) return { ...a, scale: a.scale * (1 - e), mix: 1 - part01(x, 0.65, 1) };
  return null;
}

/** Results the shots will want, asked for before they are due. */
function prefetch(shots) {
  for (const s of shots.map(simOf)) if (s && solved(study(s.setup)) && study(s.setup).solver !== "airflow") study(s.setup).solver === "lighten" ? fetchShape(s.setup) : fetchField(s.setup, s.kind);
}
/** Does this animated view show simulations at all? The dock then stays for all of it. */
export const filmSims = () => (app.anim ? app.anim.sims : false);

export function play(name) {
  const a = animations().find((x) => x.name === name);
  if (!a) return;
  clearField();
  app.bared.clear();
  for (const p of app.parts) { p.move = null; p.fade = null; }
  app.focus = null; app.composer = null; app.points = [];
  app.anim = { name, paused: null, last: 0, back: null, camera: null, sims: a.shots.some(simOf), shots: a.shots, start: performance.now(), at: -1, seg: null, total: a.shots.slice(1).reduce((t, s) => t + s.seconds * 1000, 0) };
  prefetch(a.shots);
  changed();
}

/** Holds the film at the picture on screen: camera, parts, colours and bending. True if it was running. */
export function pause() {
  const an = app.anim;
  if (!an || an.paused !== null) return false;
  Object.assign(an, { paused: an.last, back: null, eyes: new Map() });
  app.camera.move = null;
  changed();
  return true;
}
/** Goes on from the held picture: first the camera glides from where the person left it, then the scene runs. */
export function resume() {
  const an = app.anim, to = an?.camera, from = app.camera.get();
  if (!an || an.paused === null) return;
  app.focus = null; app.composer = null; app.points = [];
  const away = !to || M.len(M.sub(from.target, to.target)) > 1e-3 * to.height || Math.abs(turnTo(from.az, to.az)) > 0.1 || Math.abs(from.el - to.el) > 0.1 || Math.abs(from.height / to.height - 1) > 1e-3;
  const ms = away && !matchMedia("(prefers-reduced-motion: reduce)").matches ? BACK : 1;
  Object.assign(an, { paused: null, eyes: null, back: { ...from, start: performance.now(), ms } });
  changed();
}

/** Leaves the film for the state it was showing; the camera stays where it is. */
export function stop() {
  const an = app.anim;
  if (!an) return;
  app.anim = null;
  for (const p of app.parts) { p.goal = p.matrix; p.goalAlpha = -1; }
  app.state = an.state || "assembled";
  app.camera.move = null;
  clearField();
  settle(360);
}

/** Puts the parts and the camera where the animation is now. True while one plays; a held one keeps its parts and leaves the camera to the person. */
export function stepAnimation(now) {
  const an = app.anim;
  if (!an) return false;
  if (!animations().some((x) => x.name === an.name && x.shots === an.shots)) { // the design was saved again
    const again = animations().find((x) => x.name === an.name);
    if (!again) { stop(); return false; }
    prefetch(again.shots);
    Object.assign(an, { shots: again.shots, sims: again.shots.some(simOf), at: -1, total: again.shots.slice(1).reduce((t, s) => t + s.seconds * 1000, 0) });
  }
  const held = an.paused !== null;
  if (!held && !an.back) {
    if (an.tick && now - an.tick > 250) an.start += now - an.tick - 50; // nothing was drawn for a while: the film waited, no scene is lost
    an.last = Math.max(0, now - an.start) % an.total;
  }
  an.tick = now;
  let t = an.last % an.total, i = 0;
  while (i < an.shots.length - 2 && t >= an.shots[i + 1].seconds * 1000) { t -= an.shots[i + 1].seconds * 1000; i++; }
  if (i !== an.at || an.parts !== app.parts) { an.at = i; an.parts = app.parts; an.seg = segment(an.shots[i], an.shots[i + 1]); }
  const s = an.seg, x = Math.min(1, t / s.ms), e = smooth(x), c = 0.5 * x + 0.5 * e; // the camera eases less, so a long turn over several shots stays even
  for (const q of s.parts) {
    q.p.move = null; q.p.fade = null; q.p.glow = 0; q.p.flash = 0; // what a new build changed is not marked in a film
    q.p.matrix = q.path ? q.path(e) : q.still;
    q.p.goal = q.p.matrix;
    // a part that appears or leaves does so in the first or last third of the way
    q.p.alpha = q.a0 === q.a1 ? q.a0 : q.a1 > q.a0 ? Math.min(1, x * 3) : Math.max(0, 1 - x * 3);
    // what the person hides or shows while it is held
    const off = held ? an.eyes.get(owner(q.p)) : undefined;
    if (off !== undefined) q.p.alpha = off || (q.p.host ? !app.exploded : q.p.split && app.exploded) ? 0 : 1;
    q.p.alpha *= solidity(q.p); // as in the states
    if (held && app.xray) q.p.alpha = Math.min(q.p.alpha, 0.34);
    q.p.goalAlpha = q.p.alpha;
  }
  const seen = s.parts.map((q) => +(q.p.alpha > 0)).join("");
  if (seen !== an.seen) { an.seen = seen; changed(); } // the eyes in the list follow
  an.state = an.shots[x < 0.5 ? i : i + 1].state;
  const show = simAt(s.sa, s.sb, x, e, i === 0), was = app.field, kind = was?.kind, had = there(was);
  if (show) pose(show.setup, show.kind, { mix: show.mix, scale: show.scale, grow: show.grow ?? null, film: true });
  else clearField();
  if (was?.setup !== app.field?.setup || kind !== app.field?.kind || had !== there(app.field)) changed(); // the dock follows
  const to = { target: M.mix3(s.ca.target, s.cb.target, c), az: s.ca.az + s.turn * c, el: M.mix(s.ca.el, s.cb.el, c), height: Math.exp(M.mix(Math.log(s.ca.height), Math.log(s.cb.height), c)) };
  an.camera = to;
  if (held) return false;
  const cam = app.camera, g = an.back, k = g ? smooth(M.clamp((now - g.start) / g.ms, 0, 1)) : 1;
  cam.move = null;
  if (k < 1) Object.assign(cam, { target: M.mix3(g.target, to.target, k), az: g.az + turnTo(g.az, to.az) * k, el: M.mix(g.el, to.el, k), height: Math.exp(M.mix(Math.log(g.height), Math.log(to.height), k)) });
  else { if (g) { an.back = null; an.start = now - an.last; } Object.assign(cam, to); }
  return true;
}
