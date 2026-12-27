// What a check measured, as a sentence. The engine writes `gap 0.18 >= 0.17`; a line this file does
// not know stays as it is.

const near = (x, n = 2) => (Math.abs(x) >= 100 ? Math.round(x).toLocaleString("en") : String(+x.toPrecision(n)));
const cap1 = (s) => s.charAt(0).toUpperCase() + s.slice(1);
export const times = (x) => `${near(x)}×`;
/** `holds 3.5× the load`: a safety in words. */
export const holds = (s, load = "the load") => (s.value < 1 ? `gives way at ${times(s.value)} ${load}` : `holds ${times(s.value)} ${load}`);

/** By function: words before the number, its unit, a factor, words after it. */
const MEASURES = {
  deflection: ["Moves", " mm"], displacement: ["Moves", " mm"], bend: ["Tilts", "°"], stress: ["Stress", " MPa"], reaction: ["Pushes back with", " N"], drag: ["The wind pushes with", " N"],
  flow_rate: ["Air passing:", " m³/h"], speed: ["Air speed", " m/s"], max_speed: ["Fastest air", " m/s"], min_speed: ["Slowest air", " m/s"], fan_pressure: ["Fan pressure", " Pa"], pressure_drop: ["Pressure lost", " Pa"], temperature: ["Reaches", " °C"],
  thinnest: ["Thinnest place", " mm"], thickness: ["Thinnest wall", " mm"], gap: ["Gap", " mm"], mass: ["Weighs", " g"], volume: ["Volume", " mm³"], area: ["Surface", " mm²"],
  overhang: ["Hangs in the air:", " mm²"], overlap: ["Shared volume", " mm³"],
  saved: ["Lighter by", " %", 100], covers: ["Has plastic in", " %", 100, " of the solver's shape"], excess: ["Plastic outside the solver's shape:", " %", 100, " of the part"],
};
/** The same line says nothing of a limit when there is none of it at all. */
const NONE = { overhang: "Nothing hangs in the air", overlap: "No shared volume", overlaps: "No overlaps" };

const NUMBER = String.raw`-?[\d.]+(?:e-?\d+)?`;
const LINE = new RegExp(String.raw`^(too close to call: )?(?:([A-Za-z_]\w*) )?(${NUMBER})(?: ± (${NUMBER})| -(${NUMBER})/\+(${NUMBER}))? (>=|<=|==|!=|<|>|against) (${NUMBER})(?: at grid [\d.]+ mm(.*))?$`);

/** What the plastic measures where the solver's cubes made a place look thinner than it is. */
export const really = (f) => f.marks?.map((m) => m.label?.match(/^thinnest by the solver's cubes; (the plastic here measures .*)$/)?.[1]).find(Boolean);

/** What one clause of a check asks for, in the words of the engine (`at least 4`), whether it holds or not. */
const asks = (needs, i, n, x, y) => (needs.length === n ? needs[i] : needs.find((k) => k.value === x && k.limit === y)) || null;

/** `band` is the range of a safety as its simulation gives it: not the same on both sides. */
export function measured({ detail, condition = "", status, needs = [] }, band = () => null) {
  if (detail && !detail.startsWith("too close") && detail.includes("; ")) return detail.split("; ").map((d, i, l) => { const m = d.match(LINE), k = asks(needs, i, l.length, +m?.[3], +m?.[8]); return measured({ detail: d, condition: "", status, needs: k ? [k] : [] }, band); }).join("; ");
  const m = detail?.match(LINE);
  if (!m) return needs.length === 1 && needs[0].what ? `${cap1(needs[0].what.replaceAll("_", " "))} ${needs[0].value}, must be ${needs[0].words}` : detail;
  const [, close, label, x, both, less, more, shown, y, rest] = m, v = +x, limit = +y, need = asks(needs, 0, 1, v, limit), op = need?.op || shown;
  const s = { value: v, low: v - (both || less || 0), high: v + +(both || more || 0) };
  const tail = (close ? ". Too close to call" : "") + (rest || "");
  // `min([...])` of one kind of measurement is that measurement
  let name = label, lead = "";
  if ((label === "min" || label === "max") && condition.startsWith(label)) {
    const inner = [...new Set([...condition.matchAll(/\b([a-z_]+)\(/g)].map((k) => k[1]))].filter((k) => MEASURES[k] || k === "safety");
    if (inner.length === 1) { name = inner[0]; lead = `${label === "min" ? "Lowest" : "Highest"} of several: `; }
  }
  // `at least 4` with the unit of the number; a line too close to call asks for nothing
  const verb = name === "safety" || name === "travel" ? "needs" : "must be";
  const wants = (asked) => (need ? `, ${verb} ${need.words.replace(/ \S+$/, "")} ${asked(limit)}` : shown === "against" ? `, the limit is ${asked(limit)}` : "");
  const say = (words, value, asked = value) => `${lead ? lead + words.charAt(0).toLowerCase() + words.slice(1) : cap1(words)}${op === "==" && status === "pass" ? ", exactly as needed" : wants(asked)}${tail}`;

  if (NONE[name] && v === 0 && status === "pass") return NONE[name];
  if (name === "safety") {
    const b = band(v) || s, wide = times(b.low) === times(b.high) ? "" : ` (between ${times(b.low)} and ${times(b.high)})`;
    return say(holds(b) + wide, times);
  }
  if (name === "overlaps") return `${near(v)} ${v === 1 ? "pair" : "pairs"} of parts overlap${limit ? wants(near) : ", none may"}`;
  if (name === "len" && /^len\(bodies\(/.test(condition)) return v === 1 && status === "pass" ? "One piece" : say(`${near(v)} separate ${v === 1 ? "piece" : "pieces"}`, near);

  // digits: three, or all of them where three would make two different numbers alike
  const digits = (k, unit) => { const f = (n) => (n && Math.abs(k * n) < 1e-3 && limit !== n ? "less than 0.001" : near(k * n, 3)) + unit, same = v !== limit && f(v) === f(limit); return (n) => (same ? +(k * n).toPrecision(8) + unit : f(n)).replace(/^-/, "\u2212"); };
  const range = (n) => (s.low < s.high ? ` (between ${n(s.low)} and ${n(s.high)})` : "");
  if (name === "travel") {
    const turn = /\baround\s*=/.test(condition), n = digits(1, turn ? "°" : " mm"), wide = [">=", ">"].includes(op), go = turn ? "turns" : "moves";
    return say(wide ? (status === "pass" ? `${go} ${n(v)} freely` : `blocked after ${n(v)}`) : ["<=", "<"].includes(op) && status === "pass" ? (v === 0 ? "cannot move" : `stops after ${n(v)}`) : `${go} ${n(v)}`, n);
  }
  if (name === "deviation") { const n = digits(1, " mm"), p = condition.match(/\bp\s*=\s*([\d.]+)/)?.[1] || 95; return say(`${p} % of the scan lies within ${n(v)}`, n); }
  if ((name === "abs" || name === "norm") && /[-+]/.test(condition)) { const n = digits(1, ""); return say(`off by ${n(v)}`, n); }
  if (MEASURES[name]) { const [word, unit, k = 1, after = ""] = MEASURES[name], n = digits(k, unit); return say(`${word} ${n(v)}${after}${range(digits(k, ""))}`, n); }
  // a force in one direction, a sum of the design, a name of the design: no unit is known
  if (!name && /^reaction\([^;]*\)\.[xyz]/.test(condition)) { const n = digits(1, " N"); return say(`force ${n(v)}${range(digits(1, ""))}`, n); }
  const n = digits(1, "");
  return say(`${name ? `${name.replaceAll("_", " ")}:` : "comes to"} ${n(v)}${range(n)}`, n);
}
