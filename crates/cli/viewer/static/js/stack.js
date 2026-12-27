// The sections of a side column: each has the height its content needs, or the one a person gave
// it with the divider above it. All that does not fit scrolls inside its own section.
//
// A section is made by `pane`: a heading that stands still and a body that scrolls. Heights a
// person sets are kept in this browser, for all designs.
import { h } from "./dom.js";

const KEY = "reopenscad.panels", ROWS = 56, PEEK = 20; // the least body: about two rows
const read = () => { try { const s = JSON.parse(localStorage.getItem(KEY)); return s && typeof s === "object" ? s : {}; } catch { return {}; } };
const set = Object.fromEntries(Object.entries(read()).filter(([, v]) => Number.isFinite(v) && v > 0));
const write = () => { try { localStorage.setItem(KEY, JSON.stringify(set)); } catch { /* private mode */ } };

/** The highest common ceiling under which these heights fit in `room`; none goes below its least. */
function ceiling(list, room) {
  const sum = (t) => list.reduce((n, s) => n + Math.max(s.least, Math.min(s.want, t)), 0);
  let lo = 0, hi = Math.max(0, ...list.map((s) => s.want));
  if (sum(hi) <= room) return hi;
  for (let i = 0; i < 30; i++) { const t = (lo + hi) / 2; if (sum(t) > room) hi = t; else lo = t; }
  return lo;
}

/** `spare` is the id of the section that takes the room that is left; `firm` the ones that are short and stay whole as long as the others can give way; `rooms` the body a section has at least until a person sets it. */
export function stack(column, spare, firm = [], rooms = {}) {
  const sections = [...column.children], grips = new Map();
  let now = [], drag = null;
  for (const s of sections.slice(1)) {
    const g = h("div.grip", { role: "separator", tabindex: "0", "aria-orientation": "horizontal", "aria-label": "Height of the section above", title: "Drag to change the height. Double-click to fit the content." });
    s.before(g); grips.set(s, g);
    g.onpointerdown = (e) => { if (e.button || g.classList.contains("dead")) return; e.preventDefault(); g.setPointerCapture(e.pointerId); drag = { y: e.clientY, from: now.map((x) => ({ ...x })) }; g.classList.add("on"); document.body.classList.add("sizing"); };
    g.onpointermove = (e) => { if (drag) move(s, e.clientY - drag.y, drag.from); };
    g.onpointerup = g.onpointercancel = g.onlostpointercapture = () => { if (!drag) return; drag = null; g.classList.remove("on"); document.body.classList.remove("sizing"); write(); };
    g.ondblclick = () => reset(s);
    g.onkeydown = (e) => {
      const d = { ArrowUp: -16, ArrowDown: 16 }[e.key];
      if (d) { move(s, d, now.map((x) => ({ ...x }))); write(); } else if (e.key === "Enter") reset(s); else return;
      e.preventDefault(); e.stopPropagation();
    };
  }

  function reset(s) {
    const i = now.findIndex((x) => x.el === s);
    for (const x of [now[i - 1], now[i]]) if (x) delete set[x.el.id];
    write(); arrange();
  }

  /** The divider above `s` goes by `dy` from where the heights were `from`; it pushes the ones behind when it must. */
  function move(s, dy, from) {
    const k = from.findIndex((x) => x.el === s);
    if (k < 1) return;
    const grows = from[dy > 0 ? k - 1 : k], gives = dy > 0 ? from.slice(k) : from.slice(0, k).reverse();
    let left = Math.abs(dy);
    const to = new Map();
    for (const x of gives) { const take = Math.min(left, Math.max(0, x.height - x.least)); left -= take; if (take) to.set(x, x.height - take); }
    to.set(grows, grows.height + Math.abs(dy) - left);
    // in one drag, a section that was pushed comes back when the divider does
    for (const x of from) if (x.first !== undefined) { if (x.first) set[x.el.id] = x.first; else delete set[x.el.id]; }
    for (const x of from) if (to.has(x)) { x.first ??= set[x.el.id] || 0; set[x.el.id] = Math.round(to.get(x)); }
    arrange();
  }

  function arrange() { size(); fade(); }
  function size() {
    const room = column.clientHeight;
    if (!room) return;
    now = sections.filter((s) => !s.hidden && s.firstElementChild).map((el) => {
      const [top, body] = el.children, head = top.offsetHeight, need = head + (body?.scrollHeight || 0), shut = need <= head + 8;
      const least = Math.min(need, head + ROWS), mine = !shut && set[el.id] && (el.id === spare ? Math.min(need, set[el.id]) : set[el.id]); // the spare one is never kept larger than it needs
      return { el, need, shut, least, floor: mine ? least : Math.min(need, head + (rooms[el.id] || ROWS)), mine: !!mine, want: Math.max(least, mine || need) };
    });
    const sum = (l) => l.reduce((n, x) => n + x.height, 0), kind = (x) => (x.mine ? 2 : firm.includes(x.el.id) ? 1 : 0);
    for (const x of now) x.height = x.want;
    for (const k of [0, 1, 2, 3]) { // who gives way first; at the very end, all of them
      if (sum(now) <= room) break;
      const all = k === 3, list = now.filter((x) => all || kind(x) === k), low = (x) => (all ? x.least : x.floor), t = ceiling(list.map((x) => ({ want: x.want, least: low(x) })), room - sum(now.filter((x) => !list.includes(x))));
      for (const x of list) x.height = Math.max(low(x), Math.min(x.want, t));
    }
    for (const x of now) x.height = Math.floor(x.height);
    for (const x of now) if (x.height < x.want && sum(now) < room) x.height++; // what rounding left
    // a list that is cut shows the top of its next row, under the fade
    for (const x of now) if (!x.mine && x.el.id !== spare && x.height < x.want) {
      const [top, body] = x.el.children, from = top.offsetHeight - body.getBoundingClientRect().top + body.scrollTop;
      const fits = [...body.querySelectorAll(".sim")].map((r) => Math.ceil(r.getBoundingClientRect().bottom + from)).map((y) => y + PEEK).filter((y) => y <= x.height && y >= x.least).pop();
      if (fits) x.height = fits;
    }
    const last = now.find((x) => x.el.id === spare);
    if (last) last.height += Math.max(0, room - sum(now));
    for (const x of now) if (x.el.style.height !== `${x.height}px`) x.el.style.height = `${x.height}px`;
    for (const [s, g] of grips) {
      const i = now.findIndex((x) => x.el === s), above = now[i - 1];
      if (g.hidden !== (i < 1)) g.hidden = i < 1;
      if (i < 1) continue;
      g.classList.toggle("dead", now[i].shut || above.shut);
      g.setAttribute("aria-valuenow", String(above.height)); g.setAttribute("aria-valuemin", String(above.least)); g.setAttribute("aria-valuemax", String(room));
    }
  }

  /** A body with more below than it shows fades out at its end. */
  const fade = () => { for (const b of column.querySelectorAll(".scroll")) b.classList.toggle("more", b.scrollHeight - b.scrollTop - b.clientHeight > 4); };
  column.addEventListener("scroll", fade, { capture: true, passive: true });

  // before the next picture, so that nothing is seen to jump
  new MutationObserver(arrange).observe(column, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ["hidden"] });
  new ResizeObserver(arrange).observe(column);
  document.fonts?.ready.then(arrange);
}
