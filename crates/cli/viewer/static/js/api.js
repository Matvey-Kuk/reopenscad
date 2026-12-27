// The server's API (crates/cli/viewer/API.md). Every failure becomes an Error with a readable message.

/** The design this page is about: the path in its address, `/?file=/Users/me/case.reopenscad`. */
export const file = new URLSearchParams(location.search).get("file");
/** The address of a page for a design. The slashes stay, so that it can be read. */
export const link = (path) => `/?file=${encodeURIComponent(path).replaceAll("%2F", "/")}`;
/** An address of the server, about this page's design. */
export const about = (url) => (file === null ? url : `${url}${url.includes("?") ? "&" : "?"}file=${encodeURIComponent(file)}`);

async function ask(url, options) {
  let r;
  try { r = await fetch(about(url), options); } catch { throw Object.assign(new Error("The viewer server does not answer."), { code: "offline" }); }
  if (r.ok) return r;
  let e = { code: `http_${r.status}`, message: `The server answered ${r.status}.` };
  try { e = (await r.json()).error || e; } catch { /* keep the plain message */ }
  throw Object.assign(new Error(e.message), { code: e.code, status: r.status, command: e.command });
}
const get = async (url) => (await ask(url)).json();
const post = async (url, body) => (await ask(url, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) })).json();
const query = (o) => Object.entries(o).flatMap(([k, v]) => [v].flat().map((x) => `${k}=${encodeURIComponent(x)}`)).join("&");

export const api = {
  designs: () => get("/api/designs"),
  running: () => get("/api/running"),
  status: () => get("/api/status"),
  design: () => get("/api/design"),
  text: async (path) => (await ask(`/api/file?${query({ path })}`)).text(),
  measurements: () => get("/api/measurements"),
  gap: (a, b, state) => get(`/api/gap?${query({ a, b, state })}`),
  section: (origin, normal, where, part) => get(`/api/section?${query({ origin: origin.join(","), normal: normal.join(","), ...where, part })}`),

  /** Signed distances per vertex, and the statistics that go with them. */
  async deviation(q) {
    const r = await ask(`/api/deviation?${query(q)}`), buf = await r.arrayBuffer(), h = new DataView(buf);
    if (h.getUint32(0, false) !== 0x52444556 || h.getUint32(4, true) !== 1) throw new Error("The comparison has an unknown format. Reload the page.");
    const n = h.getUint32(8, true), bytes = h.getUint32(12, true);
    return { ...JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 16 + 4 * n, bytes))), values: new Float32Array(buf, 16, n) };
  },

  async field(q) {
    const buf = await (await ask(`/api/field?${query(q)}`)).arrayBuffer();
    const h = new DataView(buf), n = h.getUint32(8, true), t = h.getUint32(12, true);
    const base = 44 + 12 * n + 16 * t;
    return {
      ...JSON.parse(new TextDecoder().decode(new Uint8Array(buf, base + 24 * n))),
      edge: new Float32Array(buf, base + 16 * n, n), filled: new Float32Array(buf, base + 20 * n, n),
      pos: new Float32Array(buf, 44, 3 * n), idx: new Uint32Array(buf, 44 + 12 * n, 3 * t),
      values: new Float32Array(buf, base, n), moves: new Float32Array(buf, base + 4 * n, 3 * n),
    };
  },

  async mesh(part, revision) {
    const r = await ask(part.mesh.url);
    const etag = r.headers.get("ETag");
    if (etag && etag !== part.mesh.etag) throw Object.assign(new Error("The model changed while loading."), { code: "moved", revision });
    const buf = await r.arrayBuffer();
    const h = new DataView(buf);
    if (h.getUint32(0, false) !== 0x524d5348 || h.getUint32(4, true) !== 1) throw new Error("The mesh has an unknown format. Reload the page.");
    return buf;
  },

  /** The part of a lightening before or after it, or on the way (`step`, `at` a round), as a mesh like those of the parts. */
  shape: async (setup, kind, at) => (await ask(`/api/lighten?${query(at === undefined ? { setup, kind } : { setup, kind, at })}`)).arrayBuffer(),

  comments: () => get("/api/comments"),
  comment: (c) => post("/api/comments", c),
  reply: (id, text) => post(`/api/comments/${id}/replies`, { text }),
  resolve: (id, resolved) => post(`/api/comments/${id}/resolve`, { resolved }),
  remove: async (id) => (await ask(`/api/comments/${id}`, { method: "DELETE" })).json(),

  /** Hears of every change. A browser lets all tabs of one address hold only six connections
   *  together, so a page that nobody sees lets go of its own; it gets the state anew when it is shown. */
  listen({ state, comments, activity, progress, related, up, down }) {
    let s = null, later = 0;
    const rest = () => { later = setTimeout(() => { s?.close(); s = null; }, 3000); };
    const open = (first) => {
      if (s || (document.hidden && !first)) return;
      s = new EventSource(about("/api/events"));
      s.addEventListener("state", (e) => { up(); state(JSON.parse(e.data)); });
      s.addEventListener("comments", (e) => comments(JSON.parse(e.data)));
      s.addEventListener("activity", (e) => activity?.(JSON.parse(e.data)));
      s.addEventListener("progress", (e) => progress?.(JSON.parse(e.data)));
      s.addEventListener("related", (e) => related?.(JSON.parse(e.data)));
      s.onerror = () => { down(); if (s?.readyState === EventSource.CLOSED) { s = null; later = setTimeout(open, 2000); } };
    };
    document.addEventListener("visibilitychange", () => {
      clearTimeout(later);
      if (document.hidden) rest(); else open();
    });
    // a tab opened behind another one still loads its design
    open(true);
    if (document.hidden) rest();
  },
};
