// Raw WebGL2. Meshes stay indexed as the server sent them; the flat normal of a facet
// comes from the slope of its own surface on screen, so nothing is copied or expanded.

import { mat, inverse, turn, dot, add, mul, point } from "./math.js";

const HEAD = `#version 300 es
precision highp float;
precision highp int;
`;

const MESH_VS = HEAD + `
layout(location=0) in vec3 pos;
layout(location=1) in float dev;
layout(location=2) in float edge; // mm to the zones that are not judged, negative inside
layout(location=3) in vec3 move;
uniform float uBend;
uniform mat4 uView, uProj;
uniform vec4 uCut;
uniform vec3 uEye; uniform float uLift, uPersp;
out vec3 vPos, vHome; out float vCut, vDev, vEdge;
void main() {
  vec3 at = pos + uBend * move;
  vec4 v = uView * vec4(at, 1.0);
  vPos = v.xyz; vHome = pos; vDev = dev; vEdge = edge;
  vCut = dot(uCut.xyz, at) + uCut.w;
  v.xyz += uLift * mix(vec3(0,0,1), normalize(uEye - v.xyz), uPersp);
  gl_Position = uProj * v;
}`;

const HANG = [0.93, 0.27, 0.25]; // what hangs in the air when printed

const MESH_FS = HEAD + `
in vec3 vPos, vHome; in float vCut, vDev, vEdge;
uniform float uMix, uPitch; uniform vec3 uPlain, uHatch; // a simulation: how much of its colour shows, and the zones not judged
uniform vec3 uInside, uZero, uOutside; uniform vec3 uGap; uniform float uOnlyGaps; // surface the scan does not reach: hatched; or draw nothing else
uniform vec4 uColor; uniform float uHeat; // half the width of the colour scale in mm; 0 shows the plain colour
uniform float uStale, uUnlit; uniform vec3 uPaper;
out vec4 frag;
void main() {
  if (vCut > 0.0) discard;
  vec3 c = uColor.rgb;
  // Negative scale selects the one-sided structural palette.
  if (uHeat < 0.0) {
    float t = vDev / -uHeat;
    vec3 mid = vec3(30,185,162);
    c = t > 1.0 ? vec3(230,42,57)
      : t < 0.5 ? mix(vec3(35,91,202), mid, 2.0*t) : mix(mid, vec3(255,194,57), 2.0*t-1.0);
    c /= 255.0;
    float w = max(fwidth(vEdge), 1e-5), s = dot(vHome, vec3(0.62, 0.54, 0.57)) / uPitch, sw = fwidth(s);
    float stripe = (1.0 - smoothstep(0.5 * sw, 1.5 * sw, abs(fract(s) - 0.5))) * (1.0 - smoothstep(0.25, 0.6, sw));
    vec3 none = mix(uPlain, uHatch, 0.5 * stripe);
    c = mix(none, c, smoothstep(-0.75 * w, 0.75 * w, vEdge));
    c = mix(uColor.rgb, c, uMix);
  } else if (uHeat > 0.0) {
    if (abs(vDev) > 1e3) c = mix(uGap, uZero, step(0.5, fract((gl_FragCoord.x + gl_FragCoord.y) / 14.0)));
    else if (uOnlyGaps > 0.5) discard;
    else {
      float t = clamp(vDev / uHeat, -1.0, 1.0);
      c = mix(uZero, t < 0.0 ? uInside : uOutside, abs(t));
    }
  }
  if (uUnlit < 0.5) {
    vec3 n = cross(dFdx(vPos), dFdy(vPos));
    float l = length(n);
    n = l > 0.0 ? n / l : vec3(0,0,1);
    float key = max(dot(n, normalize(vec3(-0.42, 0.62, 0.66))), 0.0);
    float fill = max(dot(n, normalize(vec3(0.75, -0.1, 0.45))), 0.0);
    float light = 0.34 + 0.62 * key + 0.17 * fill;
    c = pow(c, vec3(2.2)) * light;
    if (!gl_FrontFacing) c *= 0.45;
    c = pow(c, vec3(1.0 / 2.2));
  }
  float g = dot(c, vec3(0.3, 0.59, 0.11));
  c = mix(c, mix(vec3(g), uPaper, 0.35), uStale);
  frag = vec4(c * uColor.a, uColor.a);
}`;

const LINE_VS = HEAD + `
layout(location=0) in vec3 a;
layout(location=1) in vec3 b;
layout(location=2) in vec4 n1;
layout(location=3) in vec4 n2;
uniform mat4 uView, uProj;
uniform vec4 uCut;
uniform vec3 uEye, uEyeLocal; // the eye in view space; in part space (a direction when orthographic)
uniform float uPersp, uLift, uWidth, uSoft;
uniform vec2 uSize;
out float vCut, vSide, vFade;
void main() {
  gl_Position = vec4(2.0, 2.0, 2.0, 1.0); vCut = 0.0; vSide = 0.0; vFade = 0.0;
  if (uSoft > 0.5) {
    vec3 e = uPersp > 0.5 ? uEyeLocal - a : uEyeLocal;
    if (dot(n1.xyz, e) * dot(n2.xyz, e) > 0.0) return;
  }
  vec4 va = uView * vec4(a, 1.0), vb = uView * vec4(b, 1.0);
  va.xyz += uLift * mix(vec3(0,0,1), normalize(uEye - va.xyz), uPersp);
  vb.xyz += uLift * mix(vec3(0,0,1), normalize(uEye - vb.xyz), uPersp);
  vec4 pa = uProj * va, pb = uProj * vb;
  if (pa.w <= 0.0 || pb.w <= 0.0) return;
  vec2 sa = pa.xy / pa.w * uSize * 0.5, sb = pb.xy / pb.w * uSize * 0.5;
  vec2 d = sb - sa; float l = length(d);
  d = l > 1e-4 ? d / l : vec2(1, 0);
  float end = float(gl_VertexID >> 1), side = float(gl_VertexID & 1) * 2.0 - 1.0;
  float half_ = uWidth * 0.5 + 0.7;
  vec4 p = mix(pa, pb, end);
  vec2 off = vec2(-d.y, d.x) * side * half_ + d * (end * 2.0 - 1.0) * uWidth * 0.3;
  p.xy += off * 2.0 / uSize * p.w;
  gl_Position = p;
  vSide = side * half_;
  vFade = mix(0.28, 1.0, smoothstep(0.6, 5.0, l));
  vec3 m = mix(a, b, end);
  vCut = dot(uCut.xyz, m) + uCut.w;
}`;

const LINE_FS = HEAD + `
in float vCut, vSide, vFade;
uniform vec4 uColor; uniform float uWidth;
out vec4 frag;
void main() {
  if (vCut > 1e-4) discard;
  float a = uColor.a * vFade * clamp(uWidth * 0.5 + 0.5 - abs(vSide), 0.0, 1.0);
  frag = vec4(uColor.rgb * a, a);
}`;

const QUAD_VS = HEAD + `
uniform mat4 uView, uProj;
uniform vec3 uO, uU, uV; uniform float uLift;
out vec2 vUV;
void main() {
  vec2 q = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1)) * 2.0 - 1.0;
  vec3 p = uO + uU * q.x + uV * q.y;
  vUV = vec2(dot(p, normalize(uU)), dot(p, normalize(uV)));
  vec4 v = uView * vec4(p, 1.0); v.z += uLift;
  gl_Position = uProj * v;
}`;

// The cut face, hatched the way a drawing shows cut material.
const CAP_FS = HEAD + `
in vec2 vUV;
uniform vec3 uColor, uInk, uPaper; uniform float uPitch, uSlope, uStale;
out vec4 frag;
void main() {
  float s = (vUV.x + vUV.y * uSlope) * 0.70710678 / uPitch;
  float w = fwidth(s);
  float line = 1.0 - smoothstep(0.55 * w, 1.55 * w, abs(fract(s) - 0.5));
  vec3 c = mix(uColor, uInk, line * 0.62);
  float g = dot(c, vec3(0.3, 0.59, 0.11));
  c = mix(c, mix(vec3(g), uPaper, 0.35), uStale);
  frag = vec4(c, 1.0);
}`;

const GRID_FS = HEAD + `
in vec2 vUV;
uniform vec3 uInk, uAxisU, uAxisV; uniform vec2 uCentre; uniform float uStep, uFine, uRadius;
out vec4 frag;
float lines(vec2 p, float step_) {
  vec2 q = p / step_, w = fwidth(q);
  vec2 d = abs(fract(q - 0.5) - 0.5) / max(w, vec2(1e-6));
  vec2 k = (1.0 - smoothstep(0.35, 1.15, d)) * (1.0 - smoothstep(0.2, 0.6, w));
  return max(k.x, k.y);
}
void main() {
  float fade = 1.0 - smoothstep(0.55, 1.0, length(vUV - uCentre) / uRadius);
  float a = max(lines(vUV, uStep) * 0.10 * uFine, lines(vUV, uStep * 10.0) * 0.19);
  vec3 c = uInk;
  vec2 w = fwidth(vUV);
  float u = 1.0 - smoothstep(0.5, 1.4, abs(vUV.y) / max(w.y, 1e-9)), v = 1.0 - smoothstep(0.5, 1.4, abs(vUV.x) / max(w.x, 1e-9));
  if (u > 0.0) { c = uAxisU; a = max(a, u * 0.8); }
  if (v > 0.0 && v > u) { c = uAxisV; a = max(a, v * 0.8); }
  a *= fade;
  frag = vec4(c * a, a);
}`;

const UNCUT = [0, 0, 0, -1];

export class Renderer {
  constructor(canvas) {
    this.canvas = canvas;
    const gl = this.gl = canvas.getContext("webgl2", { antialias: true, stencil: true, alpha: false, powerPreference: "high-performance" });
    if (!gl) throw new Error("no-webgl2");
    this.setup();
  }

  setup() {
    this.mesh = this.program(MESH_VS, MESH_FS);
    this.line = this.program(LINE_VS, LINE_FS);
    this.cap = this.program(QUAD_VS, CAP_FS);
    this.grid = this.program(QUAD_VS, GRID_FS);
    this.none = this.gl.createVertexArray();
  }

  program(vs, fs) {
    const gl = this.gl, p = gl.createProgram();
    for (const [type, src] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]]) {
      const s = gl.createShader(type);
      gl.shaderSource(s, src); gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS) && !gl.isContextLost()) throw new Error(gl.getShaderInfoLog(s));
      gl.attachShader(p, s);
    }
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS) && !gl.isContextLost()) throw new Error(gl.getProgramInfoLog(p));
    const u = {};
    for (let i = 0, n = gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS); i < n; i++) {
      const { name } = gl.getActiveUniform(p, i);
      u[name] = gl.getUniformLocation(p, name);
    }
    return { p, u };
  }

  upload(pos, idx) {
    const gl = this.gl, vao = gl.createVertexArray(), vbo = gl.createBuffer(), ibo = gl.createBuffer();
    gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, vbo); gl.bufferData(gl.ARRAY_BUFFER, pos, gl.STATIC_DRAW);
    gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ibo); gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, idx, gl.STATIC_DRAW);
    gl.bindVertexArray(null);
    return { vao, vbo, ibo, count: idx.length, sharp: null, soft: null, nSharp: 0, nSoft: 0, flash: null, nFlash: 0, extra: [] };
  }

  uploadLines(g, lines) {
    const gl = this.gl, buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf); gl.bufferData(gl.ARRAY_BUFFER, lines.data, gl.STATIC_DRAW);
    const make = (start) => {
      const vao = gl.createVertexArray();
      gl.bindVertexArray(vao); gl.bindBuffer(gl.ARRAY_BUFFER, buf);
      const at = [[3, gl.FLOAT, false, 0], [3, gl.FLOAT, false, 12], [4, gl.INT_2_10_10_10_REV, true, 24], [4, gl.INT_2_10_10_10_REV, true, 28]];
      at.forEach(([n, type, norm, off], i) => {
        gl.enableVertexAttribArray(i); gl.vertexAttribPointer(i, n, type, norm, 32, start * 32 + off); gl.vertexAttribDivisor(i, 1);
      });
      gl.bindVertexArray(null);
      return vao;
    };
    g.sharp = make(0); g.nSharp = lines.sharp;
    g.soft = make(lines.sharp); g.nSoft = lines.soft;
    g.extra.push(buf);
  }

  /** One signed distance per vertex; a vertex without one is marked with a huge number. */
  uploadHeat(g, values) {
    const gl = this.gl, v = values.map((x) => (Number.isFinite(x) ? x : 1e6));
    if (g.heat) { gl.bindBuffer(gl.ARRAY_BUFFER, g.heatBuf); gl.bufferData(gl.ARRAY_BUFFER, v, gl.STATIC_DRAW); g.values = values; return; }
    g.heat = gl.createVertexArray(); g.heatBuf = gl.createBuffer(); g.values = values;
    gl.bindVertexArray(g.heat);
    gl.bindBuffer(gl.ARRAY_BUFFER, g.vbo); gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ARRAY_BUFFER, g.heatBuf); gl.bufferData(gl.ARRAY_BUFFER, v, gl.STATIC_DRAW);
    gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 1, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, g.ibo);
    gl.bindVertexArray(null);
    g.extra.push(g.heatBuf);
  }

  /** A finely cut copy of a part with one value per point. */
  uploadFine({ pos, idx, values }) {
    const g = this.upload(pos, idx);
    this.uploadHeat(g, values);
    return g;
  }

  /**
   * The surface of a simulation: per point a value, the distance to the edge of the zones that
   * are not judged (mm, negative inside them) and how far the point moves. The shader bends
   * the shape and finds the edge, so neither costs anything per frame. No NaN comes here.
   */
  uploadField({ pos, idx, filled, edge, moves }) {
    const gl = this.gl, g = this.upload(pos, idx);
    gl.bindVertexArray(g.vao);
    for (const [at, size, data] of [[1, 1, filled], [2, 1, edge], [3, 3, moves]]) {
      const buf = gl.createBuffer();
      gl.bindBuffer(gl.ARRAY_BUFFER, buf); gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
      gl.enableVertexAttribArray(at); gl.vertexAttribPointer(at, size, gl.FLOAT, false, 0, 0);
      g.extra.push(buf);
    }
    gl.bindVertexArray(null);
    return g;
  }
  freeFine(g) { this.free(g); }

  uploadFlash(g, changed) { Object.assign(g, { flash: this.some(g, changed), nFlash: changed.length }); }
  /** The faces that hang when the part is printed: drawn in a colour of their own. */
  uploadHang(g, index) {
    if (g.hang) this.gl.deleteVertexArray(g.hang);
    Object.assign(g, { hang: this.some(g, index), nHang: index.length });
  }
  /** Some of the triangles of a part. */
  some(g, index) {
    const gl = this.gl, vao = gl.createVertexArray(), ibo = gl.createBuffer();
    gl.bindVertexArray(vao); gl.bindBuffer(gl.ARRAY_BUFFER, g.vbo);
    gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 3, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, ibo); gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, index, gl.STATIC_DRAW);
    gl.bindVertexArray(null);
    g.extra.push(ibo);
    return vao;
  }

  free(g) {
    const gl = this.gl;
    for (const b of [g.vbo, g.ibo, ...g.extra]) gl.deleteBuffer(b);
    for (const v of [g.vao, g.sharp, g.soft, g.flash, g.hang, g.heat]) if (v) gl.deleteVertexArray(v);
  }

  resize(w, h, ratio) {
    const W = Math.max(1, Math.round(w * ratio)), H = Math.max(1, Math.round(h * ratio));
    const c = this.canvas, big = Math.max(H, Math.round(innerHeight * ratio));
    // A new size waits for the graphics process, for seconds when that is busy, and the page stands still.
    // So the canvas keeps room to spare: a panel that opens or closes only changes how much of it is used.
    if (c.width < W || c.height < H || c.width > 1.6 * W || c.height > 1.3 * big || this.ratio !== ratio) { c.width = W; c.height = big; }
    c.style.width = `${c.width / ratio}px`; c.style.height = `${c.height / ratio}px`;
    this.size = [W, H]; // the used part, at the top left
    this.ratio = ratio;
  }

  /**
   * Draws one frame.
   * parts: [{gpu, matrix, color [r,g,b], alpha, flash 0..1, ink, open}]
   * scene: {camera, centre, radius, floor, cut {axis, at, sign}|null, theme, stale, edges, grid}
   */
  draw(parts, scene) {
    const gl = this.gl, { camera: cam, theme } = scene, px = this.ratio;
    const V = cam.view(), eyeV = [0, 0, cam.dist];
    const depth = dot(add(scene.centre, mul(cam.target, -1)), cam.axes().d), reach = Math.max(scene.radius * 2.7, (scene.reach || 0) * 1.1) + cam.mmpp * 10;
    const P = cam.projection(depth - reach, depth + reach);
    const persp = cam.persp ? 1 : 0, eye = cam.persp ? add(cam.target, mul(cam.axes().d, cam.dist)) : cam.axes().d;
    const plane = scene.cut && planeOf(scene.cut);
    const size = this.size;
    this.calls = 0;

    gl.viewport(0, this.canvas.height - size[1], size[0], size[1]);
    gl.clearColor(...theme.paper, 1);
    gl.colorMask(true, true, true, true); gl.depthMask(true); gl.stencilMask(255);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT | gl.STENCIL_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST); gl.depthFunc(gl.LEQUAL); gl.disable(gl.CULL_FACE); gl.disable(gl.STENCIL_TEST);
    gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);

    const use = (prog) => {
      gl.useProgram(prog.p);
      gl.uniformMatrix4fv(prog.u.uProj, true, P);
      return prog.u;
    };
    const cutOf = (m) => { // the plane in the part's own coordinates
      if (!plane) return UNCUT;
      const [a, b, c, d] = plane;
      return [a * m[0] + b * m[4] + c * m[8], a * m[1] + b * m[5] + c * m[9], a * m[2] + b * m[6] + c * m[10], a * m[3] + b * m[7] + c * m[11] + d];
    };
    const list = parts.filter((p) => p.gpu && p.gpu.count && p.alpha > 0.004)
      .map((p) => ({ ...p, mv: mat(V, p.matrix), cut: cutOf(p.matrix) }));

    const solid = (p, color, alpha, lift = 0, unlit = 0, vao = p.gpu.vao, count = p.gpu.count, heat = 0) => {
      const u = use(this.mesh), f = p.field;
      gl.vertexAttrib1f(2, 1); gl.vertexAttrib3f(3, 0, 0, 0);
      if (f && !heat && !unlit) heat = -f.max;
      gl.uniform1f(u.uHeat, heat); gl.uniform1f(u.uBend, f ? f.scale : 0);
      if (heat < 0) { gl.uniform1f(u.uMix, f.mix); gl.uniform1f(u.uPitch, 2 ** Math.round(Math.log2(cam.mmpp * 9))); gl.uniform3fv(u.uPlain, theme.plain); gl.uniform3fv(u.uHatch, theme.hatch); }
      if (heat) { gl.uniform1f(u.uOnlyGaps, p.onlyGaps ? 1 : 0); gl.uniform3fv(u.uGap, theme.gap); gl.uniform3fv(u.uInside, theme.inside); gl.uniform3fv(u.uZero, theme.zero); gl.uniform3fv(u.uOutside, theme.outside); }
      gl.uniformMatrix4fv(u.uView, true, p.mv); gl.uniform4fv(u.uCut, p.cut);
      gl.uniform4f(u.uColor, ...color, alpha); gl.uniform3fv(u.uPaper, theme.paper);
      gl.uniform1f(u.uStale, scene.stale); gl.uniform1f(u.uUnlit, unlit);
      gl.uniform3fv(u.uEye, eyeV); gl.uniform1f(u.uPersp, persp); gl.uniform1f(u.uLift, lift);
      gl.bindVertexArray(vao); gl.drawElements(gl.TRIANGLES, count, gl.UNSIGNED_INT, 0); this.calls++;
    };
    const lines = (p, alpha) => {
      if (!scene.edges || !p.gpu.sharp) return;
      const u = use(this.line), inv = inverse(p.matrix);
      gl.uniformMatrix4fv(u.uView, true, p.mv); gl.uniform4fv(u.uCut, p.cut);
      gl.uniform4f(u.uColor, ...(p.ink || (p.alpha < 0.995 ? theme.ghost : theme.edge)), alpha);
      gl.uniform3fv(u.uEye, eyeV); gl.uniform3fv(u.uEyeLocal, persp ? point(inv, eye) : turn(inv, eye)); gl.uniform1f(u.uPersp, persp);
      gl.uniform1f(u.uLift, cam.mmpp * 1.6); gl.uniform1f(u.uWidth, (p.ink ? 1.7 : 1.05) * px); gl.uniform2fv(u.uSize, size);
      gl.depthMask(false);
      gl.uniform1f(u.uSoft, 0); gl.bindVertexArray(p.gpu.sharp); gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, p.gpu.nSharp);
      gl.uniform1f(u.uSoft, 1); gl.bindVertexArray(p.gpu.soft); gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, p.gpu.nSoft);
      this.calls += 2;
      gl.depthMask(true);
    };

    const full = list.filter((p) => p.alpha >= 0.995), ghosts = list.filter((p) => p.alpha < 0.995);
    for (const p of full) {
      const g = p.fine || p.gpu;
      if (p.heat && g.heat) solid(p, p.color, 1, 0, 0, g.heat, g.count, p.heat);
      else solid(p, p.color, 1);
      if (p.hang && p.gpu.hang) solid(p, HANG, 1, 0, 0, p.gpu.hang, p.gpu.nHang);
    }
    // a bent part keeps the edges of its true shape, as thin lines to compare with
    for (const p of full) if (p.home) lines({ ...p, gpu: p.home, ink: null }, p.field.scale ? 0.4 : 0.85); else lines(p, 0.85);

    for (const p of ghosts) if (p.onlyGaps && p.fine) solid(p, p.color, 1, 0, 0, p.fine.heat, p.fine.count, 1);

    if (plane) {
      gl.enable(gl.STENCIL_TEST);
      list.forEach((p, i) => {
        if (p.open || p.flat || (scene.cut.plane && p.alpha < 0.995)) return; // an open surface has no inside to fill
        gl.colorMask(false, false, false, false); gl.depthMask(false); gl.disable(gl.DEPTH_TEST);
        gl.stencilFunc(gl.ALWAYS, 0, 255);
        gl.stencilOpSeparate(gl.FRONT, gl.KEEP, gl.KEEP, gl.DECR_WRAP);
        gl.stencilOpSeparate(gl.BACK, gl.KEEP, gl.KEEP, gl.INCR_WRAP);
        solid(p, p.color, 1, 0, 1);
        gl.colorMask(true, true, true, true); gl.depthMask(true); gl.enable(gl.DEPTH_TEST);
        gl.stencilFunc(gl.NOTEQUAL, 0, 255); gl.stencilOp(gl.ZERO, gl.ZERO, gl.ZERO);
        const u = use(this.cap), q = quadOn(scene.cut, scene.centre, scene.radius * 1.1);
        gl.uniformMatrix4fv(u.uView, true, V);
        gl.uniform3fv(u.uO, q.o); gl.uniform3fv(u.uU, q.u); gl.uniform3fv(u.uV, q.v); gl.uniform1f(u.uLift, 0);
        gl.uniform3fv(u.uColor, p.color.map((c) => c * 0.72 + 0.28)); gl.uniform3fv(u.uInk, p.color.map((c) => c * 0.3)); gl.uniform3fv(u.uPaper, theme.paper);
        gl.uniform1f(u.uPitch, 2 ** Math.round(Math.log2(cam.mmpp * 7.5)) * (1 + (i % 3) * 0.3)); gl.uniform1f(u.uSlope, i % 2 ? -1 : 1);
        gl.uniform1f(u.uStale, scene.stale);
        gl.bindVertexArray(this.none); gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4); this.calls++;
      });
      gl.disable(gl.STENCIL_TEST);
    }

    if (scene.grid) {
      const g = scene.grid, u = use(this.grid);
      gl.uniformMatrix4fv(u.uView, true, V);
      gl.uniform3fv(u.uO, g.o); gl.uniform3fv(u.uU, g.u.map((x) => x * g.radius)); gl.uniform3fv(u.uV, g.v.map((x) => x * g.radius));
      gl.uniform1f(u.uLift, -cam.mmpp * 1.5);
      gl.uniform2f(u.uCentre, dot(g.o, g.u), dot(g.o, g.v)); gl.uniform1f(u.uRadius, g.radius);
      gl.uniform1f(u.uStep, g.step); gl.uniform1f(u.uFine, g.fine);
      gl.uniform3fv(u.uInk, theme.grid); gl.uniform3fv(u.uAxisU, g.cu); gl.uniform3fv(u.uAxisV, g.cv);
      gl.depthMask(false); gl.bindVertexArray(this.none); gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4); gl.depthMask(true); this.calls++;
    }

    // the air: before the see-through parts, so that these lie over it
    if (scene.air) { scene.air(gl, { V, P, cam, ratio: px, size }); gl.bindVertexArray(null); gl.enable(gl.DEPTH_TEST); gl.depthMask(true); gl.depthFunc(gl.LEQUAL); gl.enable(gl.BLEND); gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA); gl.disable(gl.CULL_FACE); }

    // See-through parts, far to near; a part inside another one goes first.
    ghosts.sort((a, b) => a.order - b.order);
    for (const p of ghosts) {
      const back = cam.mmpp * -1.5; // where it coincides with a solid part, the solid part shows
      gl.colorMask(false, false, false, false); solid(p, p.color, 1, back, 1);
      gl.colorMask(true, true, true, true); gl.depthFunc(gl.EQUAL); solid(p, p.color, p.alpha, back);
      gl.depthFunc(gl.LEQUAL); lines(p, Math.min(0.85, p.alpha * 1.5));
    }

    gl.depthMask(false);
    for (const p of list) if (p.gpu.flash && p.flash > 0) solid(p, theme.dye, 0.82 * p.flash, cam.mmpp * 0.8, 1, p.gpu.flash, p.gpu.nFlash);
    gl.depthMask(true);
    gl.bindVertexArray(null);
  }

  /** Colours at css positions. Only valid right after `draw`, in the same task. */
  read(points) {
    const gl = this.gl, o = new Uint8Array(4);
    return points.map(([x, y]) => {
      gl.readPixels(Math.floor(x * this.ratio), this.canvas.height - 1 - Math.floor(y * this.ratio), 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, o);
      return [o[0], o[1], o[2]];
    });
  }
}

/** The part of space cut away is where this plane is positive. */
export function planeOf({ axis, at, sign, plane }) {
  if (plane) return plane;
  const p = [0, 0, 0, -sign * at];
  p[axis] = sign;
  return p;
}

function quadOn({ axis, at, plane, o: on, u: along, v: up }, centre, r) {
  if (plane) return { o: on, u: mul(along, 2 * r), v: mul(up, 2 * r) };
  const o = [...centre], u = [0, 0, 0], v = [0, 0, 0];
  o[axis] = at; u[(axis + 1) % 3] = r; v[(axis + 2) % 3] = r;
  return { o, u, v };
}
