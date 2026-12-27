// Air on the model: smoke lines that move, and coloured slices, of a stored flow() result.
//
// The page reaches this file only through `app.flow` (made at the end). It draws and it holds
// the data; the list, the dock, the scale and the buttons belong to simpanel.js.
//
// A smoke line is one ribbon that faces the eye. The engine gives each of its points the time
// the air needs to get there, so a streak drawn where that time matches the clock moves as fast
// as the air does: slow air crawls, a wake turns on the spot. The clock is far slower than life.
import { app, changed, load } from "./app.js";
import { about } from "./api.js";

const HEAD = `#version 300 es
precision highp float;
precision highp int;
`;
const RAMP = `
uniform vec3 uRamp[3];
vec3 ramp(float t) { t = clamp(t, 0.0, 1.0); return t < 0.5 ? mix(uRamp[0], uRamp[1], 2.0 * t) : mix(uRamp[1], uRamp[2], 2.0 * t - 1.0); }
`;

// One instance per stretch between two points; it also sees the point before and the one after,
// so that neighbours share their corners and the ribbon has no gaps at a bend.
const LINE_VS = HEAD + `
layout(location=0) in vec3 before;
layout(location=1) in vec4 a;    // place, speed
layout(location=2) in vec4 aa;   // time in streaks, way from the start, whole length, line
layout(location=3) in vec4 b;
layout(location=4) in vec4 bb;
layout(location=5) in vec3 after;
uniform mat4 uView, uProj;
uniform vec2 uSize; uniform vec3 uWidth; // half width in mm, and its least and most in pixels
uniform float uFade; uniform vec2 uDepth; // where the haze begins, and how deep it is
out float vSide, vHalf, vSpeed, vFade, vHaze; out float vPhase;
vec2 screen(vec4 p) { return p.xy / p.w * uSize * 0.5; }
void main() {
  gl_Position = vec4(2.0, 2.0, 2.0, 1.0); vSide = 0.0; vHalf = 1.0; vSpeed = 0.0; vFade = 0.0; vHaze = 0.0; vPhase = 0.0;
  if (aa.w != bb.w || bb.y <= aa.y) return;
  vec4 pa = uProj * (uView * vec4(a.xyz, 1.0)), pb = uProj * (uView * vec4(b.xyz, 1.0));
  if (pa.w <= 1e-4 || pb.w <= 1e-4) return;
  bool end = gl_VertexID > 1;
  vec2 sa = screen(pa), sb = screen(pb), d = sb - sa;
  float l = length(d);
  d = l > 1e-4 ? d / l : vec2(1, 0);
  vec4 pn = uProj * (uView * vec4(end ? after : before, 1.0));
  vec2 t = d;
  if (pn.w > 1e-4) {
    vec2 e = end ? screen(pn) - sb : sa - screen(pn);
    float m = length(e);
    if (m > 1e-3 && dot(e / m, d) > -0.6) t = normalize(d + e / m);
  }
  vec4 p = end ? pb : pa;
  float side = float(gl_VertexID & 1) * 2.0 - 1.0;
  vHalf = clamp(uWidth.x * uProj[1][1] * uSize.y * 0.5 / p.w, uWidth.y, uWidth.z);
  float reach = vHalf + 1.0;
  vec2 n = vec2(-t.y, t.x);
  p.xy += n * side * reach / max(dot(n, vec2(-d.y, d.x)), 0.6) * 2.0 / uSize * p.w;
  gl_Position = p;
  vSide = side * reach;
  vec4 q = end ? bb : aa;
  vSpeed = end ? b.w : a.w;
  vPhase = q.x;
  float f = min(uFade, 0.3 * q.z);
  vFade = smoothstep(0.0, f, q.y) * smoothstep(0.0, f, q.z - q.y);
  vHaze = clamp((uDepth.x - (uView * vec4(end ? b.xyz : a.xyz, 1.0)).z) / uDepth.y, 0.0, 1.0);
}`;

const LINE_FS = HEAD + RAMP + `
in float vSide, vHalf, vSpeed, vFade, vHaze; in float vPhase;
uniform float uClock, uTop, uMix, uStill, uSolid;
out vec4 frag;
const float LONG = 0.82; // of the way from one streak to the next
void main() {
  float ph = vPhase - uClock, w = max(fwidth(ph), 1e-6), f = fract(ph);
  float k = clamp((f - 1.0 + LONG) / LONG, 0.0, 1.0);      // 0 at the tail, 1 at the head
  float lit = k * k;
  float tip = min((1.0 - f) / w / max(vHalf, 1.0), 1.0);   // the head is round
  float round_ = sqrt(max(0.0, 1.0 - (1.0 - tip) * (1.0 - tip)));
  float blur = smoothstep(0.12, 0.45, w);                  // streaks closer than pixels: their mean
  lit = mix(lit * (k > 0.0 ? round_ : 1.0), 0.3, max(blur, uStill));
  float half_ = vHalf * mix(0.42, 1.0, lit) * mix(0.7, 1.0, smoothstep(0.0, 0.5, vSpeed / uTop)); // a wake is dense: finer lines
  float cover = clamp(half_ - abs(vSide) + 0.5, 0.0, 1.0);
  float a = cover * vFade * uMix * mix(0.36, 1.0, lit) * mix(1.0, 0.5, vHaze);
  if (uSolid > 0.5) { if (a < 0.3) discard; frag = vec4(0.0); return; }
  if (a < 0.003) discard;
  float x = clamp(abs(vSide) / max(half_, 0.5), 0.0, 1.0), up = sqrt(1.0 - x * x);
  vec3 c = ramp(vSpeed / uTop);
  c = c * mix(1.0, 0.62 + 0.46 * up, smoothstep(1.0, 2.2, half_)) + 0.16 * lit * lit * up;
  frag = vec4(min(c, vec3(1.0)) * a, a);
}`;

const SLICE_VS = HEAD + `
uniform mat4 uView, uProj; uniform vec3 uO, uU, uV;
out vec2 vUV;
void main() {
  vUV = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
  gl_Position = uProj * (uView * vec4(uO + uU * vUV.x + uV * vUV.y, 1.0));
}`;

const SLICE_FS = HEAD + RAMP + `
in vec2 vUV;
uniform sampler2D uTex; uniform vec2 uCells; uniform float uMix, uSolid, uQuiet; // uQuiet: where undisturbed air is on the scale
out vec4 frag;
// Cubic, from sixteen cells and by hand: the card's own filter works in steps that show in the
// level lines. A coarse grid then shows no squares and no creases. Value, and how much is air.
vec2 smooth_(vec2 uv) {
  vec2 p = uv * uCells - 0.5, f = fract(p), g = 1.0 - f;
  ivec2 i = ivec2(floor(p)), last = ivec2(uCells) - 1;
  vec2 w[4] = vec2[4](g * g * g / 6.0, (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0, (4.0 - 6.0 * g * g + 3.0 * g * g * g) / 6.0, f * f * f / 6.0);
  vec2 sum = vec2(0.0);
  for (int y = 0; y < 4; y++) for (int x = 0; x < 4; x++) {
    vec2 c = texelFetch(uTex, clamp(i + ivec2(x, y) - 1, ivec2(0), last), 0).rg;
    float near = max(0.0, 1.0 - abs(f.x + 1.0 - float(x))) * max(0.0, 1.0 - abs(f.y + 1.0 - float(y)));
    sum += c * vec2(w[x].x * w[y].y, near);
  }
  return sum;
}
void main() {
  vec2 here = smooth_(vUV);
  float air = here.g, w = max(fwidth(air), 1e-4);
  float in_ = smoothstep(0.28 - w, 0.28 + w, air); // a little into the wall: the part hides the rest
  vec2 e = min(vUV, 1.0 - vUV) / max(fwidth(vUV), vec2(1e-6));
  float rim = 1.0 - smoothstep(0.8, 1.8, min(e.x, e.y));
  float t = here.r, stir = smoothstep(0.01, 0.15, abs(t - uQuiet)); // still air is faint, the flow stands out
  float a = in_ * uMix * max(mix(0.2, 0.86, stir), 0.5 * rim);
  if (uSolid > 0.5) { if (a < 0.4) discard; frag = vec4(0.0); return; }
  if (a < 0.003) discard;
  float s = t * 12.0, sw = fwidth(s);
  float level = (1.0 - smoothstep(0.4 * sw, 1.4 * sw, abs(fract(s - 0.5) - 0.5))) * (1.0 - smoothstep(0.15, 0.5, sw));
  vec3 c = ramp(t) * (1.0 - 0.2 * level);
  c = mix(c, c * 0.5 + 0.25, 0.6 * rim);
  frag = vec4(c * a, a);
}`;

const STREAKS = 3.4;      // between the two ends of the picture, in air of the usual speed
const CROSSING = 5;     // seconds such air takes from end to end on the screen, more or less
const MOST_LINES = 5000, MOST_POINTS = 260000, KEEP = 12;
const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

let now_ = null;               // what is shown: { setup, kind, mix, film }
let results = new Map();       // by setup, kind, and place of the slice
const chosen = new Map();      // by setup: the slice the person moved to, { axis, at: { axis: mm } }
let playing = null;            // null: nobody has said, so it depends on the system's setting
let clock = 0, last = 0, programs = null, colours = null;

const usable = (s) => app.model?.fields?.find((e) => e.setup === s);
const isPlaying = () => playing ?? !reduced();

// ---------- data ----------

async function get(query) {
  let r;
  try { r = await fetch(about(`/api/flow?${new URLSearchParams(query)}`)); } catch { throw new Error("The viewer server does not answer."); }
  if (!r.ok) throw new Error((await r.json().catch(() => null))?.error?.message || `The server answered ${r.status}.`);
  const buf = await r.arrayBuffer(), h = new DataView(buf), word = h.getUint32(0, false);
  if (h.getUint32(4, true) !== 1) throw new Error("The air flow has an unknown format. Reload the page.");
  const rest = (at) => JSON.parse(new TextDecoder().decode(new Uint8Array(buf, at)));
  if (word === 0x5253414c) { // RSAL
    const lines = h.getUint32(8, true), points = h.getUint32(12, true), at = 16 + 4 * lines;
    return { ...rest(at + 20 * points), counts: new Uint32Array(buf, 16, lines), points: new Float32Array(buf, at, 5 * points) };
  }
  if (word !== 0x52534153) throw new Error("The air flow has an unknown format. Reload the page."); // RSAS
  const n = [h.getUint32(12, true), h.getUint32(16, true)], m = n[0] * n[1];
  return {
    ...rest(52 + 5 * m), n, position: h.getFloat64(20, true), origin: [h.getFloat64(28, true), h.getFloat64(36, true)], dx: h.getFloat64(44, true),
    values: new Float32Array(buf, 52, m), solid: new Uint8Array(buf, 52 + 4 * m, m),
  };
}

/**
 * The engine leaves out points where a line is nearly straight. Seen from near its bends then
 * have corners, so they are drawn as curves through the points; the time between two points is
 * shared out evenly. Same layout as the engine's: x, y, z, speed, time.
 */
function rounded(counts, p) {
  const out = [], sizes = new Uint32Array(counts.length);
  let from = 0;
  counts.forEach((n, i) => {
    const at = (k) => 5 * (from + Math.min(n - 1, Math.max(0, k))), way = (a, b) => Math.hypot(p[b] - p[a], p[b + 1] - p[a + 1], p[b + 2] - p[a + 2]) || 1e-9;
    const slope = (k) => { // direction of the curve at a point, per mm: nearer neighbours count more
      const a = at(k - 1), b = at(k), c = at(k + 1), u = way(a, b), v = way(b, c);
      if (a === b || b === c) return [0, 1, 2].map((q) => (p[c + q] - p[a + q]) / (a === b ? v : u));
      return [0, 1, 2].map((q) => ((p[b + q] - p[a + q]) / u * v + (p[c + q] - p[b + q]) / v * u) / (u + v));
    };
    const before = out.length;
    for (let k = 0; k + 1 < n; k++) {
      const a = at(k), b = at(k + 1), l = way(a, b), s = slope(k), t = slope(k + 1);
      const bend = Math.max(...[s, t].map((x) => Math.hypot(...[0, 1, 2].map((q) => x[q] - (p[b + q] - p[a + q]) / l))));
      const steps = Math.min(8, Math.max(1, Math.ceil(bend / 0.06)));
      for (let j = 0; j < steps; j++) {
        const x = j / steps, y = x * x, z = y * x, h = [2 * z - 3 * y + 1, (z - 2 * y + x) * l, 3 * y - 2 * z, (z - y) * l];
        for (let q = 0; q < 3; q++) out.push(h[0] * p[a + q] + h[1] * s[q] + h[2] * p[b + q] + h[3] * t[q]);
        out.push(p[a + 3] + (p[b + 3] - p[a + 3]) * x, p[a + 4] + (p[b + 4] - p[a + 4]) * x);
      }
    }
    for (let q = 0; q < 5 && n; q++) out.push(p[at(n - 1) + q]);
    sizes[i] = (out.length - before) / 5;
    from += n;
  });
  return { counts: sizes, points: Float32Array.from(out) };
}

/** The points of all lines, ready for the shader: 8 numbers each, the ends doubled. */
function ribbons(d) {
  const skip = Math.max(1, Math.ceil(d.counts.length / MOST_LINES)), thin = Math.max(1, Math.ceil(d.points.length / 5 / skip / MOST_POINTS)), p = d.points;
  const lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity], speeds = [], kept = [];
  let from = 0, total = 0, top = -1;
  d.counts.forEach((n, i) => {
    const start = from;
    from += n;
    if (i % skip || n < 2) return;
    const pick = [];
    for (let k = 0; k < n; k++) if (k % thin === 0 || k === n - 1) pick.push(start + k);
    kept.push([i, pick]);
    total += pick.length + 2;
    for (const k of pick) {
      for (let c = 0; c < 3; c++) { lo[c] = Math.min(lo[c], p[5 * k + c]); hi[c] = Math.max(hi[c], p[5 * k + c]); }
      if (top < 0 || p[5 * k + 3] > p[5 * top + 3]) top = k;
    }
    speeds.push(p[5 * pick[pick.length >> 1] + 3]);
  });
  const span = kept.length ? Math.max(...hi.map((x, c) => x - lo[c]), 1e-3) : 1;
  const usual = Math.max(speeds.sort((a, b) => a - b)[speeds.length >> 1] || 0, 1e-3 * d.range[1], 1e-9);
  const cross = span / 1000 / usual, beat = cross / STREAKS; // seconds of the air: through the picture, and to the next streak
  const slower = [1, 2, 5].flatMap((n) => [-3, -2, -1, 0, 1, 2, 3, 4, 5].map((p) => n * 10 ** p)).reduce((a, b) => (Math.abs(Math.log(b * cross / CROSSING)) < Math.abs(Math.log(a * cross / CROSSING)) ? b : a)); // a round number, to be told
  const data = new Float32Array(8 * total);
  let o = 0;
  for (const [i, pick] of kept) {
    const own = (i * 0.61803399) % 1, first = o;
    let way = 0, was = null;
    const put = (k) => { data.set([p[5 * k], p[5 * k + 1], p[5 * k + 2], p[5 * k + 3], p[5 * k + 4] / beat + own, way, 0, i], o); o += 8; };
    put(pick[0]);
    for (const k of pick) {
      if (was !== null) way += Math.hypot(p[5 * k] - p[5 * was], p[5 * k + 1] - p[5 * was + 1], p[5 * k + 2] - p[5 * was + 2]);
      put(k); was = k;
    }
    put(was);
    for (let q = first; q < o; q += 8) data[q + 6] = way;
  }
  return { data, count: total, span, slow: 1 / slower, rate: 1 / (beat * slower), top: top < 0 ? null : [p[5 * top], p[5 * top + 1], p[5 * top + 2]] };
}

/** Value (0 to 1 on the scale) and air or not for each cell; values reach a few cells into walls. */
function sheet(d) {
  const [w, h] = d.n, [lo, hi] = ends(d), k = 1 / Math.max(hi - lo, 1e-12), warm = d.unit === "°C";
  let v = Float32Array.from(d.values, (x) => (x - lo) * k);
  const data = new Float32Array(2 * w * h);
  for (let i = 0; i < w * h; i++) {
    const air = Number.isFinite(v[i]) && (warm || !d.solid[i]);
    data[2 * i + 1] = air ? 1 : 0;
    if (!air) v[i] = NaN;
  }
  for (let round = 0; round < 4; round++) {
    const next = v.slice();
    for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
      if (!Number.isNaN(v[x + w * y])) continue;
      let sum = 0, n = 0;
      for (let b = Math.max(0, y - 1); b <= Math.min(h - 1, y + 1); b++) for (let a = Math.max(0, x - 1); a <= Math.min(w - 1, x + 1); a++) {
        const q = v[a + w * b];
        if (!Number.isNaN(q)) { sum += q; n++; }
      }
      if (n) next[x + w * y] = sum / n;
    }
    v = next;
  }
  for (let i = 0; i < w * h; i++) data[2 * i] = Number.isNaN(v[i]) ? 0 : v[i];
  return data;
}
/** The two ends of the scale. Speed starts at still air. */
/** Speeds run from 0 to the fastest air of the whole flow, the number the list says, in every view. */
const ends = (d) => (d.unit === "m/s" ? [0, d.fastest || d.range[1]] : d.range);

/** Still air, outside pressure, the coolest air: 0 to 1 on the scale. */
const quiet = (d) => { const [lo, hi] = ends(d); return d.unit === "Pa" ? Math.min(1, Math.max(0, -lo / Math.max(hi - lo, 1e-12))) : 0; };

function keyOf(setup, kind) {
  if (kind === "streamlines") return { key: `${setup}\n${kind}`, query: { setup, kind } };
  const c = chosen.get(setup), axis = c?.axis, at = c?.at[axis];
  return { key: [setup, kind, axis ?? "", at ?? ""].join("\n"), query: { setup, kind, ...(axis === undefined ? {} : { axis }), ...(at === undefined ? {} : { at }) } };
}

/** Fetches once. One slice at a time: while a slider moves, places passed meanwhile are left out. */
let fetching = false;
function result(setup, kind) {
  const { key, query } = keyOf(setup, kind), had = results.get(key);
  if (had) { results.delete(key); results.set(key, had); return had; }
  if (kind !== "streamlines" && fetching) return null;
  const r = { setup, kind, key, data: null, error: null, gpu: null, dead: false };
  results.set(key, r);
  if (kind !== "streamlines") fetching = true;
  get(query).then((d) => {
    if (r.dead) return;
    if (d.revision !== app.model?.revision) { results.delete(key); load(); return; }
    if (d.counts && d.points.length < 5 * MOST_POINTS / 3) Object.assign(d, rounded(d.counts, d.points));
    if (d.counts) Object.assign(d, ribbons(d), { counts: null, points: null });
    d.fastest = usable(setup)?.fastest;
    r.data = d;
  }).catch((e) => { r.error = e.message; }).finally(() => { if (kind !== "streamlines") fetching = false; changed(); });
  for (const [k, x] of results) { // the oldest slices go
    if (results.size <= KEEP) break;
    if (x === r || !x.data || x.kind === "streamlines") continue;
    release(x); results.delete(k);
  }
  return r;
}
/** What to draw and to tell: the place asked for, or the last one that is there. */
let latest = null;
function current(setup, kind) {
  const r = result(setup, kind);
  if (r?.data) latest = r;
  if (r?.data || r?.error) return r;
  return latest && !latest.dead && latest.setup === setup && latest.kind === kind ? latest : r;
}

// ---------- the graphics card ----------

let gl_ = null;
function release(r) {
  if (!gl_ || !r.gpu) return;
  if (r.gpu.vao) gl_.deleteVertexArray(r.gpu.vao);
  if (r.gpu.buf) gl_.deleteBuffer(r.gpu.buf);
  if (r.gpu.tex) gl_.deleteTexture(r.gpu.tex);
  r.gpu = null;
}

function program(gl, vs, fs) {
  const p = gl.createProgram();
  for (const [type, src] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]]) {
    const s = gl.createShader(type);
    gl.shaderSource(s, src); gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS) && !gl.isContextLost()) throw new Error(gl.getShaderInfoLog(s));
    gl.attachShader(p, s); gl.deleteShader(s);
  }
  gl.linkProgram(p);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS) && !gl.isContextLost()) throw new Error(gl.getProgramInfoLog(p));
  const u = {};
  for (let i = 0, n = gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS); i < n; i++) { const { name } = gl.getActiveUniform(p, i); u[name] = gl.getUniformLocation(p, name); }
  return { p, u };
}

function uploadLines(gl, d) {
  const vao = gl.createVertexArray(), buf = gl.createBuffer();
  gl.bindVertexArray(vao); gl.bindBuffer(gl.ARRAY_BUFFER, buf); gl.bufferData(gl.ARRAY_BUFFER, d.data, gl.STATIC_DRAW);
  [[3, 0], [4, 32], [4, 48], [4, 64], [4, 80], [3, 96]].forEach(([n, off], i) => {
    gl.enableVertexAttribArray(i); gl.vertexAttribPointer(i, n, gl.FLOAT, false, 32, off); gl.vertexAttribDivisor(i, 1);
  });
  gl.bindVertexArray(null);
  return { vao, buf, count: Math.max(0, d.count - 3) };
}
function uploadSlice(gl, d) {
  const tex = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RG32F, d.n[0], d.n[1], 0, gl.RG, gl.FLOAT, sheet(d));
  for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.NEAREST], [gl.TEXTURE_MAG_FILTER, gl.NEAREST], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
  gl.bindTexture(gl.TEXTURE_2D, null);
  return { tex, vao: gl.createVertexArray() };
}

function ramp() {
  const css = getComputedStyle(document.documentElement);
  return new Float32Array([0, 1, 2].flatMap((i) => {
    const hex = css.getPropertyValue(`--ramp-${i}`).trim().slice(1);
    return [0, 2, 4].map((k) => parseInt(hex.slice(k, k + 2), 16) / 255);
  }));
}

/** Colour first, then depth alone: thin smoke never cuts a hole in what is behind it, and still
 *  stands in front of the see-through parts that are drawn next. */
function twice(gl, u, call) {
  gl.depthMask(false); gl.uniform1f(u.uSolid, 0); call();
  gl.depthMask(true); gl.colorMask(false, false, false, false); gl.uniform1f(u.uSolid, 1); call();
  gl.colorMask(true, true, true, true);
}

function draw(gl, { V, P, cam, ratio, size }) {
  const c = now_, r = c && c.mix > 0.004 ? current(c.setup, c.kind) : null, d = r?.data;
  if (!d) return;
  gl_ = gl;
  programs ||= { line: program(gl, LINE_VS, LINE_FS), slice: program(gl, SLICE_VS, SLICE_FS) };
  colours ||= ramp();
  const lines = c.kind === "streamlines", { p, u } = lines ? programs.line : programs.slice;
  r.gpu ||= lines ? uploadLines(gl, d) : uploadSlice(gl, d);
  gl.useProgram(p);
  gl.uniformMatrix4fv(u.uView, true, V); gl.uniformMatrix4fv(u.uProj, true, P);
  gl.uniform3fv(u["uRamp[0]"], colours); gl.uniform1f(u.uMix, c.mix);
  gl.bindVertexArray(r.gpu.vao);
  if (lines) {
    gl.uniform2f(u.uSize, size[0], size[1]);
    gl.uniform3f(u.uWidth, d.span * 0.0032, 1.05 * ratio, 3.4 * ratio);
    gl.uniform1f(u.uFade, 0.09 * d.span);
    gl.uniform2f(u.uDepth, 0.1 * d.span, 0.7 * d.span);
    gl.uniform1f(u.uTop, Math.max(ends(d)[1], 1e-9)); gl.uniform1f(u.uClock, clock);
    gl.uniform1f(u.uStill, playing === null && reduced() ? 1 : 0);
    twice(gl, u, () => gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, r.gpu.count));
  } else {
    const [a, b] = [0, 1, 2].filter((k) => k !== d.axis), o = [0, 0, 0], x = [0, 0, 0], y = [0, 0, 0];
    o[d.axis] = d.position; o[a] = d.origin[0]; o[b] = d.origin[1];
    x[a] = d.n[0] * d.dx; y[b] = d.n[1] * d.dx;
    gl.uniform3fv(u.uO, o); gl.uniform3fv(u.uU, x); gl.uniform3fv(u.uV, y); gl.uniform2fv(u.uCells, d.n); gl.uniform1f(u.uQuiet, quiet(d));
    gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, r.gpu.tex); gl.uniform1i(u.uTex, 0);
    twice(gl, u, () => gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4));
    gl.bindTexture(gl.TEXTURE_2D, null);
  }
  gl.bindVertexArray(null);
}

// ---------- what the page calls ----------

/** Shows a result; safe to call for every frame. */
function show(setup, kind, { mix = 1, film = false } = {}) {
  now_ = { setup, kind, mix, film };
  const entry = usable(setup), r = entry ? current(setup, kind) : null, d = r?.data, c = chosen.get(setup);
  const [min, max] = d ? ends(d) : [0, 0], axis = c?.axis ?? d?.axis ?? null;
  if (film && d) for (const k of entry.kinds || []) result(setup, k); // the next shots do not wait
  return {
    ready: !!d, error: r?.error || null, min, max, unit: d?.unit || "", note: d?.note || "", at: d?.top || null,
    planes: d && kind !== "streamlines" ? d.planes.map((p) => ({ ...p, at: c?.at[p.axis] ?? p.at })) : [], axis,
    playing: isPlaying(), slow: d?.slow || null,
  };
}
function hide() { now_ = null; }
function drop() {
  for (const r of results.values()) { r.dead = true; release(r); }
  results = new Map(); latest = null; colours = null;
}
/** Moves the smoke on by the time since the last frame. True while it moves. */
function step(now) {
  const dt = Math.min(50, Math.max(0, now - last));
  last = now;
  if (now_?.kind !== "streamlines" || !(now_.film ? playing !== null || !reduced() : isPlaying())) return false;
  const d = current(now_.setup, now_.kind)?.data;
  if (!d) return false;
  clock = (clock + (dt / 1000) * d.rate) % 1; // whole streaks further looks the same
  return true;
}
function play(on = !isPlaying()) { playing = on; changed(); }
/** Moves the slice; without `at` to where that axis was left, or to its middle. */
function slice(axis, at) {
  if (!now_) return;
  const c = chosen.get(now_.setup) || { at: {} };
  c.axis = axis;
  if (Number.isFinite(at)) c.at[axis] = at;
  chosen.set(now_.setup, c);
  changed();
}

document.getElementById("gl")?.addEventListener("webglcontextrestored", () => { for (const r of results.values()) r.gpu = null; programs = null; });

app.flow = { show, hide, step, draw, overlay() {}, play, slice, drop };
