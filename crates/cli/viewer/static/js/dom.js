// Small helpers for building the panels.

/** h("button.quiet", {onclick, title}, child, ...) */
export function h(tag, props, ...kids) {
  const [name, ...cls] = tag.split(".");
  const e = document.createElement(name || "div");
  if (cls.length) e.className = cls.join(" ");
  for (const [k, v] of Object.entries(props || {})) {
    if (v === undefined || v === null || v === false) continue;
    if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else if (k === "class") e.className += ` ${v}`;
    else if (k === "style") for (const [p, x] of Object.entries(v)) { if (p.startsWith("--")) e.style.setProperty(p, x); else e.style[p] = x; }
    else if (k === "value") e.value = v;
    else e.setAttribute(k, v === true ? "" : v);
  }
  e.append(...kids.flat(3).filter((k) => k !== null && k !== undefined && k !== false));
  return e;
}

/** Replaces the content and keeps keyboard focus, caret and scroll where they were. Focusable things carry `data-key`. */
export function fill(box, ...kids) {
  const f = document.activeElement, key = box.contains(f) && f.dataset.key;
  const caret = key && "selectionStart" in f ? [f.selectionStart, f.selectionEnd] : null;
  const scroll = box.scrollTop;
  box.replaceChildren(...kids.flat(3).filter((k) => k !== null && k !== undefined && k !== false));
  box.scrollTop = scroll;
  if (!key) return;
  const n = [...box.querySelectorAll("[data-key]")].find((x) => x.dataset.key === key);
  if (n) { n.focus({ preventScroll: true }); if (caret && "setSelectionRange" in n && n.type !== "number" && n.type !== "range") n.setSelectionRange(...caret); }
}

const TIME = /(<time[^>]*>)[^<]*/g;
/**
 * A section whose heading stays and whose body scrolls below it. With a `stamp`, the body is only
 * rebuilt when it or what it shows has changed; times like "3 min ago" are then written in place.
 */
export function pane(box, heading, body, stamp) {
  if (!box.lastElementChild?.classList.contains("scroll")) box.replaceChildren(h("div.fixed"), h("div.scroll"));
  const [top, list] = box.children, next = h("div", null, body);
  fill(top, heading);
  const text = stamp === undefined ? null : next.innerHTML.replace(TIME, "$1");
  if (text !== null && list.stamp === stamp && list.text === text) {
    const now = next.querySelectorAll("time");
    list.querySelectorAll("time").forEach((t, i) => { if (t.textContent !== now[i].textContent) t.textContent = now[i].textContent; });
    return;
  }
  Object.assign(list, { stamp, text });
  fill(list, ...next.childNodes);
}

const NS = "http://www.w3.org/2000/svg";
export function icon(d, title) {
  const s = document.createElementNS(NS, "svg"), p = document.createElementNS(NS, "path");
  s.setAttribute("viewBox", "0 0 16 16"); s.setAttribute("aria-hidden", "true"); s.classList.add("icon");
  p.setAttribute("d", d); s.append(p);
  return title ? [s, h("span.sr", null, title)] : s;
}
export const EYE = "M1.500 8s2.400-4.300 6.500-4.300S14.500 8 14.500 8s-2.400 4.300-6.500 4.300S1.500 8 1.500 8zM8 10a2 2 0 100-4 2 2 0 000 4z";
export const EYE_OFF = "M1.500 8s2.400-4.300 6.500-4.300S14.500 8 14.500 8s-2.400 4.300-6.500 4.300S1.500 8 1.500 8zM2.500 13.500l11-11";
/** An eye with a bar, as in a half-ticked box: some of the group is hidden. */
export const EYE_SOME = "M1.500 8s2.400-4.300 6.500-4.300S14.500 8 14.500 8s-2.400 4.300-6.500 4.300S1.500 8 1.500 8zM5.500 8h5";
export const SOLO = "M8 1.500v3M8 11.500v3M1.500 8h3M11.500 8h3M8 10a2 2 0 100-4 2 2 0 000 4z";

/** The kinds of checks and simulations: name, what it is, a drawing of 16 x 16. */
export const KINDS = {
  geometry: ["Size", "Measured on the shape", "M2.5 5h11v6h-11z M5.5 5v2.5 M8 5v3.5 M10.5 5v2.5"],
  printing: ["Print", "Will it print well: walls and overhangs", "M2.5 13.5h11 M4 10.5h8 M4 7.5h8 M6 2.5h4v1.5l-2 1.5-2-1.5z"],
  strength: ["Strength", "A simulation of loads", "M8 1.5v5.5 M5.8 5L8 7.2 10.2 5 M2 9.5q6 5 12 0 M2 7.5v4 M14 7.5v4"],
  airflow: ["Airflow", "A simulation of air", "M2 6h7.5a2 2 0 1 0-1.8-2.8 M2 9h10a2 2 0 1 1-1.8 2.8 M2 12h4.5"],
  lightening: ["Lightening", "Plastic that carries little is taken away", "M2 12.5h12l-6-9z M5 8h6l-3 4.5z"],
};
export const kindIcon = (kind) => icon((KINDS[kind] || KINDS.geometry)[2]);

export const plural = (n, word) => `${n.toLocaleString("en")} ${word}${n === 1 ? "" : "s"}`;
/** A length in mm: two decimals, and never "-0.00". */
export const mm = (x, d = 2) => { const s = x.toFixed(d); return Number(s) === 0 ? (0).toFixed(d) : s.replace("-", "\u2212"); };
export const short = (x) => String(+x.toFixed(2)).replace("-", "\u2212");
export const fileName = (p) => (p || "").split("/").pop();

export function ago(iso) {
  const s = (Date.now() - Date.parse(iso)) / 1000;
  if (!(s >= 45)) return "just now";
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  return new Date(iso).toLocaleDateString("en", { day: "numeric", month: "short", year: s > 3e7 ? "numeric" : undefined });
}
