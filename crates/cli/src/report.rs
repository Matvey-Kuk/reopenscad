//! How results are written. The answer comes first; results go to stdout, diagnostics to stderr.

use crate::json::Json;
use crate::session::{Failure, Run};
use reopenscad_lang::{CheckStatus, Scene, Value};

/// A number of mm for people: at most two decimals, at least one.
pub fn mm(n: f64) -> String {
    if !n.is_finite() {
        return reopenscad_lang::fmt_num(n);
    }
    let r = (n * 100.0).round() / 100.0;
    let r = if r == 0.0 { 0.0 } else { r };
    if (r * 10.0).fract() == 0.0 {
        format!("{r:.1}")
    } else {
        format!("{r:.2}")
    }
}

/// `[0.6, 25.0, 15.0]`
pub fn point(p: [f64; 3]) -> String {
    format!("[{}, {}, {}]", mm(p[0]), mm(p[1]), mm(p[2]))
}

/// A measured amount with up to four significant decimals: `12.5`, `0.0031`.
pub fn amount(n: f64) -> String {
    if !n.is_finite() {
        return reopenscad_lang::fmt_num(n);
    }
    if n != 0.0 && n.abs() < 0.01 {
        return reopenscad_lang::fmt_num(format!("{n:.2e}").parse().unwrap_or(n));
    }
    reopenscad_lang::fmt_num((n * 1e3).round() / 1e3)
}

pub fn seconds(s: f64) -> String {
    format!("{s:.1} s")
}

/// The last part of a path, as a person would name the file.
pub fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path).to_string()
}

/// One word of a command line, quoted if a shell would read it otherwise.
pub fn word(s: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "/-_.,+:@=".contains(c);
    if !s.is_empty() && !s.starts_with('=') && s.chars().all(plain) {
        s.to_string()
    } else if s.chars().all(|c| c == ' ' || plain(c)) {
        format!("\"{s}\"")
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

pub fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// Merge repeated lines: `message (×3)`. Keeps first-seen order.
pub fn merge_repeats(lines: &[String]) -> Vec<String> {
    let mut order: Vec<(String, usize)> = Vec::new();
    for l in lines {
        match order.iter_mut().find(|(t, _)| t == l) {
            Some(e) => e.1 += 1,
            None => order.push((l.clone(), 1)),
        }
    }
    order.into_iter().map(|(t, n)| if n > 1 { format!("{t} (×{n})") } else { t }).collect()
}

/// At most `max` lines, then one line that says how many were left out.
pub fn shorten(lines: Vec<String>, max: usize, what: &str) -> Vec<String> {
    if lines.len() <= max {
        return lines;
    }
    let left = lines.len() - max;
    let mut out: Vec<String> = lines.into_iter().take(max).collect();
    out.push(format!("  ... and {left} more {what}; --json lists all"));
    out
}

pub fn located(mut line: String, location: &str) -> String {
    if !location.is_empty() {
        line.push_str("   ");
        line.push_str(location);
    }
    line
}

/// `PASS`, `FAIL`, `ERROR`: the first word of a check result.
pub fn verdict(run: &Run) -> &'static str {
    if !run.errors.is_empty() {
        "ERROR"
    } else if run.ok() {
        "PASS"
    } else {
        "FAIL"
    }
}

/// `2 parts, 1 of 2 checks passed`
pub fn summary(run: &Run) -> String {
    let mut s = plural(run.built.parts.len(), "part");
    if run.checks.is_empty() {
        s.push_str(", no checks");
    } else {
        s.push_str(&format!(", {} of {} passed", run.passed(), plural(run.checks.len(), "check")));
    }
    if !run.errors.is_empty() {
        s.push_str(&format!(", {} could not run", plural(run.errors.len(), "simulation")));
    }
    match run.not_run().count() {
        0 => {}
        n => s.push_str(&format!(", {} not run", plural(n, "simulation"))),
    }
    s
}

/// Setups on a suggested shape that could not run and that no check reads.
fn uncompared(run: &Run) -> impl Iterator<Item = (&crate::solving::Solve, &crate::structure_host::Unsolved)> {
    let of_a_suggestion = |s: &crate::solving::Solve| run.built.lightened.iter().any(|l| l.over.is_some() && l.part == s.part);
    let read = |name: &String| run.checks.iter().any(|c| c.setups.contains(name));
    run.solves.iter().filter(move |s| of_a_suggestion(s) && !read(&s.name)).filter_map(|s| {
        let u = s.result.as_ref().as_ref().err()?;
        (!matches!(u.kind.as_str(), "not solved" | "not lightened")).then_some((&**s, u))
    })
}

/// The last line of a check that ends as an error although the design built.
pub fn error_line(run: &Run, code: u8) -> Option<String> {
    let names: Vec<String> = run.errors.iter().map(|e| format!("\"{}\"", e.0)).collect();
    let checks = if run.checks.is_empty() { String::new() } else if run.passed() == run.checks.len() { "every check passed, but ".to_string() } else { format!("{} of {} passed, and ", run.passed(), plural(run.checks.len(), "check")) };
    (!names.is_empty()).then(|| format!("ERROR  {checks}{} could not run; exit code {code}", names.join(", ")))
}

fn in_state(state: &str) -> String {
    if state.is_empty() || state == "assembled" {
        String::new()
    } else {
        format!(" in state \"{state}\"")
    }
}

/// ` at [..]`, or with two parts involved ` at [..] (Lid) / [..] (Case)`.
pub fn marks_text(at: Option<[f64; 3]>, marks: &[reopenscad_lang::Mark]) -> String {
    let named: Vec<(&[f64; 3], &str)> = marks.iter().filter_map(|m| m.part.as_deref().map(|p| (&m.at, p))).collect();
    let two_parts = named.len() >= 2 && named.iter().any(|(_, p)| *p != named[0].1);
    if two_parts {
        if named.iter().all(|(q, _)| *q == named[0].0) {
            // one place where two parts meet
            return format!(" at {} ({})", point(*named[0].0), named.iter().map(|(_, p)| *p).collect::<Vec<_>>().join(" against "));
        }
        return format!(" at {}", named.iter().map(|(q, p)| format!("{} ({p})", point(**q))).collect::<Vec<_>>().join(" / "));
    }
    at.map(|p| format!(" at {}", point(p))).unwrap_or_default()
}

/// The `difference` of a measurement row. With cells named `scan` and `model` that are both
/// numbers it is model minus scan, whatever other cells the row has. Otherwise a row of
/// exactly two cells, both numbers, gives the second minus the first. Any other row has none.
pub fn row_difference(cells: &[(String, reopenscad_lang::Value)]) -> Option<f64> {
    let named = |n: &str| cells.iter().find(|(k, _)| k == n).and_then(|(_, v)| v.as_num());
    let d = match (named("scan"), named("model")) {
        (Some(s), Some(m)) => m - s,
        _ if cells.len() == 2 => cells[1].1.as_num()? - cells[0].1.as_num()?,
        _ => return None,
    };
    d.is_finite().then_some(d)
}

pub fn marks_json(marks: &[reopenscad_lang::Mark]) -> Json {
    Json::Arr(marks.iter().map(|m| Json::obj().with("at", Json::nums(&m.at)).with("part", Json::opt(m.part.as_deref(), Json::str)).with("label", Json::opt(m.label.as_deref(), Json::str)).with("to", Json::opt(m.to, |p| Json::nums(&p)))).collect())
}

/// Tell the viewer where this run measured: failed and unknown checks first,
/// then passing checks, as far as the activity entry has room.
pub fn note_activity(run: &Run) {
    for want_pass in [false, true] {
        for c in run.checks.iter().filter(|c| (c.status == CheckStatus::Pass) == want_pass) {
            if c.at.is_none() {
                continue;
            }
            let kind = match c.status {
                CheckStatus::Pass => "pass",
                CheckStatus::Fail => "fail",
                CheckStatus::Unknown => "unknown",
            };
            let detail = if c.detail.is_empty() { c.message.clone() } else { format!("{}: {}", c.message, c.detail) };
            let points: Vec<reopenscad_lang::Mark> = if c.marks.is_empty() { c.at.map(|at| reopenscad_lang::Mark::new(at)).into_iter().collect() } else { c.marks.clone() };
            crate::activity::mark_in(if want_pass { &c.message } else { &detail }, kind, &c.state, &points);
        }
    }
}

/// The lines under the verdict: failed and unknown checks, then simulations that could not run.
pub fn problem_lines(run: &Run) -> Vec<String> {
    check_lines(run, false)
}

/// The same, and with `all` every passing check too, each with what it measured against its
/// limit: `pass  walls are printable: thickness 2 >= 1.6`.
pub fn check_lines(run: &Run, all: bool) -> Vec<String> {
    let mut lines = Vec::new();
    // one failed simulation leaves many checks unknown: its reason is told once
    let mut told: Vec<(&str, &str)> = Vec::new();
    let mut also: Vec<(usize, Vec<String>)> = Vec::new();
    for c in &run.checks {
        let word = match c.status {
            CheckStatus::Pass if all => "pass",
            CheckStatus::Pass => continue,
            CheckStatus::Fail => "fail",
            CheckStatus::Unknown => "unknown",
        };
        let mut l = format!("  {word}  {}", c.message);
        if !c.detail.is_empty() {
            let before = told.iter().position(|t| c.status == CheckStatus::Unknown && t.0 == c.detail && c.detail.len() > 60);
            match before {
                Some(i) if !all => {
                    also[i].1.push(format!("\"{}\"", c.message));
                    continue;
                }
                Some(i) => l.push_str(&format!(": for the same reason as \"{}\"", told[i].1)),
                None => l.push_str(&format!(": {}", c.detail)),
            }
            if before.is_none() && c.status == CheckStatus::Unknown {
                told.push((&c.detail, &c.message));
                also.push((lines.len(), Vec::new()));
            }
        }
        if let Some(n) = &c.solver {
            l.push_str(&n.text);
        }
        // overlaps: a line per pair, which has a mark on both parts
        let pairs: Vec<&reopenscad_lang::Mark> = c.marks.iter().filter(|m| m.label.as_deref().is_some_and(|t| t.starts_with("overlaps "))).step_by(2).collect();
        if pairs.is_empty() && c.hangs.is_empty() {
            l.push_str(&marks_text(c.at, &c.marks));
        }
        l.push_str(&in_state(&c.state));
        lines.push(located(l, &c.location));
        if let Some(h) = c.solver.as_ref().and_then(|n| n.helps).filter(|_| c.status != CheckStatus::Pass) {
            lines.push(format!("        what helps: {h}"));
        }
        let shown = if all { pairs.len() } else { 20 };
        for m in pairs.iter().take(shown) {
            lines.push(format!("        \"{}\" {} at {}", m.part.as_deref().unwrap_or(""), m.label.as_deref().unwrap_or(""), point(m.at)));
        }
        if pairs.len() > shown {
            lines.push(format!("        ... and {} more; --all lists them", pairs.len() - shown));
        }
        for h in &c.hangs {
            lines.extend(hang_lines(h, if all { 32 } else { 5 }));
        }
        for h in &c.managed {
            lines.push(format!("        \"{}\", printed {}, needs no supports; {}", h.part, h.pose(), h.counted()));
        }
        // told by a measurement alone: the worst patches, largest first
        for m in c.marks.iter().filter(|_| c.hangs.is_empty()).filter(|m| m.label.as_deref().map_or(false, |t| t.starts_with("overhang "))) {
            lines.push(format!("        {} at {}", m.label.as_deref().unwrap_or(""), point(m.at)));
        }
    }
    for (i, names) in also.into_iter().rev().filter(|(_, n)| !n.is_empty()) {
        lines.insert(i + 1, format!("        for the same reason: {}", names.join(", ")));
    }
    lines.extend(run.errors.iter().map(|(name, why, at)| located(format!("  error  \"{name}\" could not run: {why}"), at)));
    lines.extend(uncompared(run).map(|(s, u)| located(format!("  note  \"{}\" has no strength to compare with, and no check asks for it: {}", s.part, u.reason), &s.location)));
    // a check that reads one says so itself
    let read = |name: &String| run.checks.iter().any(|c| c.status == CheckStatus::Unknown && c.setups.contains(name));
    lines.extend(run.not_run().filter(|f| !read(&f.name)).filter_map(|f| Some(located(format!("  note  {}", f.result.as_ref().as_ref().err()?.reason), &f.location))));
    lines.extend(solve_lines(&run.solves, all));
    lines.extend(flow_lines(&run.flows, all));
    lines.extend(lighten_lines(run, all));
    let checks = if all { lines } else { shorten(lines, 50, "failed checks") };
    let mut out = checks;
    for (op, n, loc) in &run.timings.skipped {
        out.push(located(format!("  error  not implemented yet: {op} ({} skipped)", plural(*n, "use")), loc));
    }
    out
}

/// What of a part hangs in the air, the worst regions first and the rest counted.
pub fn hang_lines(h: &crate::host::Hangs, most: usize) -> Vec<String> {
    let of = |x: f64| amount((x * 10.0).round() / 10.0);
    let mut out = vec![format!("        \"{}\", printed {}, needs supports: {} mm² lean more than {}° from vertical ({}), in {}", h.part, h.pose(), amount((h.area * 100.0).round() / 100.0), amount(h.angle), h.from, plural(h.count, "region"))];
    let shown: Vec<_> = h.regions.iter().take(most).collect();
    out.extend(shown.iter().map(|r| format!("        {} at {}, {} x {} x {} mm", r.text(), point(r.position), of(r.size[0]), of(r.size[1]), of(r.size[2]))));
    if h.count > shown.len() {
        let rest = h.area - shown.iter().map(|r| r.area).sum::<f64>();
        out.push(format!("        and {} smaller, {} mm² together", h.count - shown.len(), amount((rest * 100.0).round() / 100.0)));
    }
    out.push(format!("        {}", h.counted()));
    out
}

pub fn hangs_json(hangs: &[crate::host::Hangs]) -> Json {
    Json::Arr(hangs.iter().map(|h| {
        let regions = h.regions.iter().map(|r| Json::obj().with("at", Json::nums(&r.position)).with("size", Json::nums(&r.size)).with("area", Json::num(r.area)).with("angle", Json::num(r.steepest)).with("height", Json::num(r.height))).collect();
        Json::obj().with("part", Json::str(&h.part)).with("pose", Json::str(h.pose())).with("down", Json::nums(&h.down)).with("angle", Json::num(h.angle)).with("area", Json::num(h.area)).with("count", Json::int(h.count)).with("regions", Json::Arr(regions))
            .with("limits", Json::obj().with("angle", Json::num(h.angle)).with("bridge", Json::num(h.limits.bridge)).with("hole", Json::num(h.limits.hole)).with("line", Json::num(h.limits.line)))
            .with("excused", {
                let x = &h.excused;
                Json::obj().with("bridges", Json::int(x.bridges)).with("bridge_area", Json::num(x.bridge_area)).with("longest_bridge", Json::num(x.longest_bridge)).with("holes", Json::int(x.holes)).with("hole_area", Json::num(x.hole_area)).with("widest_hole", Json::num(x.widest_hole)).with("specks", Json::int(x.specks)).with("speck_area", Json::num(x.speck_area))
            })
    }).collect())
}

/// What to know about the solved setups: warnings always, the rest with `--all`.
pub fn solve_lines(solves: &[std::sync::Arc<crate::solving::Solve>], all: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for s in solves {
        let Ok(r) = &*s.result else { continue };
        let from = if s.cached { "stored result".to_string() } else { format!("solved in {}", seconds(s.seconds)) };
        if all {
            let finer = if s.refined { ", solved again on this finer grid to settle a close call" } else { "" };
            lines.push(located(format!("  solve  loads \"{}\" on \"{}\": {}, grid {} mm, {} cells, {from}{finer}", s.name, s.part, s.lasting, reopenscad_lang::fmt_num(r.grid), r.cells), &s.location));
        }
        // the copy on a suggested shape is held the same way: said once
        let copy = solves.iter().any(|x| reopenscad_lang::suggested(&x.name) == s.name && !x.doubts().is_empty());
        lines.extend(r.warnings.iter().chain(s.doubts().iter().filter(|_| !copy)).map(|w| format!("  warning  loads \"{}\": {w}", s.name)));
        if all {
            lines.extend(r.notes.iter().map(|w| format!("  note  loads \"{}\": {w}", s.name)));
        }
    }
    lines
}

/// The same for the flows.
pub fn flow_lines(flows: &[std::sync::Arc<crate::flowing::FlowSolve>], all: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for s in flows {
        let from = if s.cached { "stored result".to_string() } else { format!("solved in {}", seconds(s.seconds)) };
        if let (true, Ok(r)) = (all, &*s.result) {
            let how = if r.turbulent { "turbulent" } else { "smooth flow" };
            lines.push(located(format!("  solve  flow \"{}\": {how}, grid {} mm, {} cells, {} steps, {}, {from}", s.name, reopenscad_lang::fmt_num(r.grid), r.cells, r.steps, if r.settled { "settled" } else { "not everything settled" }), &s.location));
        }
        lines.extend(s.warnings.iter().map(|w| format!("  warning  flow \"{}\": {w}", s.name)));
        if all {
            lines.extend(s.notes.iter().map(|w| format!("  note  flow \"{}\": {w}", s.name)));
        }
    }
    lines
}

/// What lightening did to each part: mass, and safety under each setup.
pub fn lighten_lines(run: &Run, all: bool) -> Vec<String> {
    let mut lines = Vec::new();
    let warnings = |lines: &mut Vec<String>, name: &str, r: &crate::lighten_host::Lightened| {
        let told: Vec<&String> = if all { r.warnings.iter().collect() } else { r.doubts().collect() };
        lines.extend(told.iter().map(|w| format!("  warning  lighten \"{name}\": {w}")));
        if r.early() {
            lines.push("        a run without that limit goes on from there: `reopenscad check --solve-limit SECONDS`".into());
        }
    };
    for l in &run.lightened {
        if let (Some(why), Some(_)) = (l.pending(), &l.old) {
            lines.push(located(format!("  note  {why}; until then that older shape is shown, and nothing is judged on it"), &l.location));
        }
        let Ok(r) = &*l.result else { continue };
        let grams = |x: Option<f64>| x.map_or("?".to_string(), |g| amount(g));
        let verb = if l.suggest { "could be lightened" } else { "lightened" };
        let from = if l.cached { "stored result".to_string() } else { format!("solved in {}", seconds(l.seconds)) };
        if let Some(over) = &l.over {
            lines.push(located(format!("  note  a shape for \"{over}\" is suggested: {} g, {:.0} % of the solid it may use, grid {} mm{}, {from}; `reopenscad members` describes it", grams(l.mass[1]), 100.0 * r.kept, reopenscad_lang::fmt_num(r.grid), r.members_text(l.asked.max)), &l.location));
            warnings(&mut lines, over, r);
            continue;
        }
        lines.push(located(format!("  note  \"{}\" {verb}: {} g to {} g, {:.0} % of the volume left, grid {} mm{}, {from}", l.part, grams(l.mass[0]), grams(l.mass[1]), 100.0 * r.kept, reopenscad_lang::fmt_num(r.grid), r.members_text(l.asked.max)), &l.location));
        let safe = |b: &Option<crate::structure_host::Banded>| b.map_or("not solved".to_string(), |b| reopenscad_lang::fmt_between(b.value, [b.value - b.low, b.high - b.value]));
        for s in l.safety.iter().filter(|_| !l.suggest) {
            let before = s.before.map_or(String::new(), |_| format!("{} before, ", safe(&s.before)));
            lines.push(format!("        safety under \"{}\": {before}{} after", s.load, safe(&s.after)));
        }
        warnings(&mut lines, &l.part, r);
    }
    lines
}

/// The `assembly()` groups in file order, a group before the ones in it. `built` gives the
/// boxes, `masses` (one per part, or empty) the weights.
pub fn assemblies_json(scene: &Scene, built: Option<&crate::build::Built>, masses: &[Option<f64>]) -> Json {
    let names = |l: &[String]| Json::Arr(l.iter().map(Json::str).collect());
    let one = |a: &reopenscad_lang::Assembly| {
        let all = reopenscad_lang::ir::members(&scene.assemblies, &a.name).unwrap_or_default();
        let mut path = vec![a.name.clone()];
        while let Some(p) = scene.assemblies.iter().find(|x| x.name == path[0]).and_then(|x| x.parent.clone()) {
            path.insert(0, p);
        }
        let there: Vec<usize> = (0..scene.parts.len()).filter(|i| all.contains(&scene.parts[*i].name) && !scene.parts[*i].hidden).collect();
        let bounds = built.and_then(|b| {
            there.iter().filter_map(|i| b.parts[*i].bounds).reduce(|(a, b), (c, d)| (std::array::from_fn(|k| a[k].min(c[k])), std::array::from_fn(|k| b[k].max(d[k]))))
        });
        let mass: Option<f64> = there.iter().map(|i| masses.get(*i).copied().flatten()).sum();
        Json::obj()
            .with("name", Json::str(&a.name))
            .with("parent", Json::opt(a.parent.as_deref(), Json::str))
            .with("path", names(&path))
            .with("children", Json::Arr(scene.assemblies.iter().filter(|x| x.parent.as_ref() == Some(&a.name)).map(|x| Json::str(&x.name)).collect()))
            .with("parts", names(&a.parts))
            .with("all_parts", names(&all))
            .with("bounds", Json::opt(bounds, |(lo, hi)| Json::Arr(vec![Json::nums(&lo), Json::nums(&hi)])))
            .with("mass", Json::opt(mass.filter(|_| !there.is_empty()), Json::num))
            .with("line", Json::int(a.span.line as usize))
    };
    Json::Arr(scene.assemblies.iter().map(one).collect())
}

/// A drawn part held against the suggested shape; the ten largest places each way.
pub fn held_json(h: &reopenscad_form::members::Held) -> Json {
    let places = |l: &[reopenscad_form::members::Place]| Json::Arr(l.iter().take(10).map(|p| Json::obj().with("at", Json::nums(&p.at)).with("volume", Json::num(p.volume))).collect());
    Json::obj().with("covers", Json::num(h.covers)).with("excess", Json::num(h.excess)).with("tolerance", Json::num(h.near)).with("lacking", places(&h.lacking)).with("extra", places(&h.extra))
}

/// The `lighten()` statements with their results, for scripts.
pub fn lightened_json(run: &Run) -> Json {
    let band = |b: &Option<crate::structure_host::Banded>| Json::opt(*b, |b| Json::obj().with("value", Json::num(b.value)).with("low", Json::num(b.low)).with("high", Json::num(b.high)));
    let one = |l: &std::sync::Arc<crate::lightening::LightenSolve>| {
        let ok = l.result.as_ref().as_ref().ok();
        let why = l.result.as_ref().as_ref().err();
        let asked = Json::obj()
            .with("loads", Json::Arr(l.asked.setups.iter().map(Json::str).collect()))
            .with("to", Json::num(l.asked.to))
            .with("min", Json::opt(l.asked.min, Json::num))
            .with("max", Json::opt(l.asked.max, Json::num))
            .with("grid", Json::opt(l.asked.grid, Json::num))
            .with("symmetry", Json::int(l.asked.symmetry))
            .with("overhang", Json::opt(l.asked.overhang, Json::num))
            .with("worst", Json::Bool(l.asked.worst));
        Json::obj()
            .with("solver", Json::str("lighten"))
            .with("setup", Json::str(&l.name))
            .with("part", Json::str(&l.part))
            .with("over", Json::opt(l.over.as_deref(), Json::str))
            // only when a check or `members` asked for it: it takes a second
            .with("drawn", Json::opt(l.held.get(), held_json))
            .with("mode", Json::str(if l.over.is_some() { "over" } else if l.suggest { "suggest" } else { "replace" }))
            .with("status", Json::str(if ok.is_some() { "solved" } else if l.not_simulated() { "not_simulated" } else { "unknown" }))
            .with("reason", Json::opt(why, |u| Json::str(&u.reason)))
            .with("missing", Json::opt(l.missing(), Json::str))
            // the part is shown as another version of the solver made it
            .with("old_shape", Json::Bool(l.old.is_some()))
            .with("asked", asked)
            .with("mass", Json::obj().with("before", Json::opt(l.mass[0], Json::num)).with("after", Json::opt(l.mass[1], Json::num)))
            .with("safety", Json::Arr(l.safety.iter().map(|s| Json::obj().with("load", Json::str(&s.load)).with("before", band(&s.before)).with("after", band(&s.after)).with("factor", Json::num(s.factor))).collect()))
            .with("kept", Json::opt(ok, |r| Json::num(r.kept)))
            .with("thinnest", Json::opt(ok, |r| Json::num(r.thinnest)))
            .with("thickest", Json::opt(ok.and_then(|r| r.thickest), Json::num))
            // the largest share that `max` lets stay, keep() not counted
            .with("most_kept", Json::opt(ok.and_then(|r| l.asked.max.map(|m| crate::lightening::most_kept(r.asked_min, m))), Json::num))
            .with("thinnest_at", Json::opt(ok, |r| Json::Arr(r.thinnest_at.iter().map(|x| Json::num(*x)).collect())))
            .with("grid", Json::opt(ok, |r| Json::num(r.grid)))
            .with("cells", Json::opt(ok, |r| Json::int(r.cells)))
            .with("iterations", Json::opt(ok, |r| Json::int(r.iterations)))
            .with("settled", Json::opt(ok, |r| Json::Bool(r.settled)))
            .with("early", Json::opt(ok, |r| Json::Bool(r.early())))
            .with("warnings", Json::Arr(ok.map_or(Vec::new(), |r| r.warnings.iter().map(Json::str).collect())))
            .with("cached", Json::Bool(l.cached))
            .with("location", Json::str(&l.location))
    };
    Json::Arr(run.lightened.iter().map(one).collect())
}

/// A material with every number in effect; `overridden` lists those the design gave.
pub fn material_json(m: &reopenscad_lang::Material) -> Json {
    let print = m.print.as_ref().map(|p| {
        let given = |k: &str, v: f64| if m.missing.contains(&k) { Json::Null } else { Json::num(v) };
        let layers = |n: Option<u32>| Json::opt(n, |n| Json::int(n as usize));
        Json::obj().with("infill", given("infill", p.infill)).with("walls", given("walls", p.walls as f64)).with("layer", Json::num(p.layer)).with("line", Json::num(p.line)).with("top", layers(p.top)).with("bottom", layers(p.bottom)).with("pattern", Json::str(&p.pattern))
    });
    let mut numbers = Json::obj();
    for (name, value, _) in m.numbers() {
        numbers.set(name, Json::num(value));
    }
    Json::obj()
        .with("name", Json::str(&m.name))
        .with("dry", Json::Bool(m.dry))
        .with("builtin", Json::Bool(m.builtin))
        .with("numbers", numbers)
        .with("print", print.unwrap_or(Json::Null))
        .with("overridden", Json::Arr(m.overridden.iter().map(Json::str).collect()))
        .with("missing", Json::Arr(m.missing.iter().map(|k| Json::str(*k)).collect()))
}

/// The `loads()` setups as written, whether or not anything solved them.
pub fn loads_json(scene: &Scene) -> Json {
    use reopenscad_lang::{LoadKind, SupportKind, Where};
    let place = |j: Json, w: &Where| match w {
        Where::Box { lo, hi } => j.with("in", Json::Arr(vec![Json::nums(lo), Json::nums(hi)])),
        Where::On(p) => j.with("on", Json::str(p)),
        Where::Near { points, d } => j.with("at", Json::Arr(points.iter().map(|p| Json::nums(p)).collect())).with("d", Json::num(*d)),
    };
    let line = |s: reopenscad_lang::Span| Json::int(s.line as usize);
    Json::Arr(
        scene
            .loads
            .iter()
            .map(|l| {
                let supports = l.supports.iter().map(|s| {
                    let j = Json::obj().with("kind", Json::str(s.verb())).with("line", line(s.span));
                    match &s.kind {
                        SupportKind::Fix(w) | SupportKind::Rest(w) => place(j, w),
                        SupportKind::Screw { at, head, d, into } => j
                            .with("at", Json::Arr(at.iter().map(|f| Json::obj().with("origin", Json::nums(&f.origin)).with("out", Json::nums(&f.z))).collect()))
                            .with("head", Json::num(*head))
                            .with("d", Json::num(*d))
                            .with("into", Json::opt(into.as_deref(), Json::str)),
                    }
                });
                let loads = l.loads.iter().map(|f| match &f.kind {
                    LoadKind::Gravity => Json::obj().with("kind", Json::str("gravity")).with("line", line(f.span)),
                    LoadKind::Force { force, at } => place(Json::obj().with("kind", Json::str("force")).with("line", line(f.span)).with("force", Json::nums(force)), at),
                    LoadKind::Pressure { mpa, at } => place(Json::obj().with("kind", Json::str("pressure")).with("line", line(f.span)).with("pressure", Json::num(*mpa)), at),
                    LoadKind::Torque { moment, at } => place(Json::obj().with("kind", Json::str("torque")).with("line", line(f.span)).with("torque", Json::nums(moment)), at),
                });
                Json::obj()
                    .with("name", Json::str(&l.name))
                    .with("part", Json::str(&l.part))
                    .with("lasting", Json::str(l.lasting.name()))
                    .with("state", Json::str(&l.state))
                    .with("supports", Json::Arr(supports.collect()))
                    .with("loads", Json::Arr(loads.collect()))
                    .with("file", Json::str(scene.files.path(l.span.file)))
                    .with("line", line(l.span))
            })
            .collect(),
    )
}

/// One line per setup: `sustained on "Arm": 2 screws into "Wall", force 19.6 N`.
pub fn loads_words(l: &reopenscad_lang::Loads) -> String {
    use reopenscad_lang::{LoadKind, SupportKind, Where};
    let mut w: Vec<String> = Vec::new();
    for s in &l.supports {
        w.push(match &s.kind {
            SupportKind::Screw { at, into, .. } => format!("{}{}", plural(at.len(), "screw"), into.as_ref().map_or(String::new(), |p| format!(" into \"{p}\""))),
            SupportKind::Fix(Where::On(p)) | SupportKind::Rest(Where::On(p)) => format!("{} on \"{p}\"", s.verb()),
            _ => s.verb().to_string(),
        });
    }
    for f in &l.loads {
        w.push(match &f.kind {
            LoadKind::Gravity => "own weight".to_string(),
            LoadKind::Force { force, .. } => format!("force {} N", amount(crate::surface::length(*force))),
            LoadKind::Pressure { mpa, .. } => format!("pressure {} MPa", amount(*mpa)),
            LoadKind::Torque { moment, .. } => format!("torque {} N mm", amount(crate::surface::length(*moment))),
        });
    }
    let state = if l.state == "assembled" { String::new() } else { format!(" in state \"{}\"", l.state) };
    format!("{} on \"{}\"{state}: {}", l.lasting.name(), l.part, w.join(", "))
}

/// The `flow()` setups as written.
pub fn flows_json(scene: &Scene) -> Json {
    use reopenscad_lang::{OpeningKind, Patch};
    let line = |s: reopenscad_lang::Span| Json::int(s.line as usize);
    let opening = |o: &reopenscad_lang::Opening| {
        let j = Json::obj().with("kind", Json::str(o.verb())).with("name", Json::str(&o.name)).with("at", Json::nums(&o.at.origin)).with("axis", Json::nums(&o.at.z)).with("line", line(o.span));
        let j = match o.patch {
            Patch::Disc { d, hub } => j.with("d", Json::num(d)).with("hub", Json::num(hub)),
            Patch::Rect { size } => j.with("size", Json::nums(&size)).with("across", Json::nums(&o.at.x)),
        };
        match &o.kind {
            OpeningKind::Fan { curve, typical } => j.with("curve", Json::Arr(curve.iter().map(|p| Json::nums(p)).collect())).with("typical", Json::opt(*typical, Json::str)),
            OpeningKind::FanRate(q) | OpeningKind::InletRate(q) => j.with("rate", Json::num(*q)),
            OpeningKind::InletSpeed(v) => j.with("speed", Json::num(*v)),
            OpeningKind::Outlet | OpeningKind::Gate => j,
        }
    };
    let flow = |f: &reopenscad_lang::Flow| {
        Json::obj()
            .with("name", Json::str(&f.name))
            .with("state", Json::str(&f.state))
            .with("in", Json::opt(f.area, |(lo, hi)| Json::Arr(vec![Json::nums(&lo), Json::nums(&hi)])))
            .with("ambient", Json::num(f.ambient))
            .with("grid", Json::opt(f.grid, Json::num))
            .with("wind", Json::opt(f.wind, |w| Json::nums(&w)))
            .with("gravity", Json::Bool(f.gravity))
            .with("manual", Json::Bool(f.manual))
            .with("openings", Json::Arr(f.openings.iter().map(opening).collect()))
            .with("probes", Json::Arr(f.probes.iter().map(|p| Json::obj().with("name", Json::str(&p.name)).with("at", Json::nums(&p.at)).with("line", line(p.span))).collect()))
            .with("heat", Json::Arr(f.heat.iter().map(|h| Json::obj().with("part", Json::str(&h.0)).with("watts", Json::num(h.1)).with("line", line(h.2))).collect()))
            .with("ignore", Json::Arr(f.ignore.iter().map(|i| Json::str(&i.0)).collect()))
            .with("file", Json::str(scene.files.path(f.span.file)))
            .with("line", line(f.span))
    };
    Json::Arr(scene.flows.iter().map(flow).collect())
}

/// One line per flow: `fan "intake", outlet "vent", 5 W in "Chip"`.
pub fn flow_words(f: &reopenscad_lang::Flow) -> String {
    let mut w: Vec<String> = f.wind.iter().map(|v| format!("wind {} m/s", amount(crate::surface::length(*v)))).collect();
    w.extend(f.openings.iter().map(|o| format!("{} \"{}\"", o.verb(), o.name)));
    w.extend(f.heat.iter().map(|h| format!("{} W in \"{}\"", amount(h.1), h.0)));
    if !f.probes.is_empty() {
        w.push(plural(f.probes.len(), "probe"));
    }
    if f.gravity {
        w.push("warm air rises".into());
    }
    if f.manual {
        w.push("manual, run by check --only".into());
    }
    let state = if f.state == "assembled" { String::new() } else { format!(" in state \"{}\"", f.state) };
    format!("air{state}: {}", w.join(", "))
}

fn flow_result_json(s: &crate::flowing::FlowSolve) -> Json {
    let r = s.result.as_ref().as_ref();
    let ok = r.ok();
    let n = |f: fn(&crate::airflow_host::Solution) -> f64| Json::opt(ok, |r| Json::num(f(r)));
    Json::obj()
        .with("name", Json::str(&s.name))
        .with("kind", Json::str("flow"))
        .with("state", Json::str(&s.state))
        .with("status", Json::str(if ok.is_some() { "solved" } else { "unknown" }))
        .with("reason", Json::opt(r.err(), |u| Json::str(&u.reason)))
        .with("reason_kind", Json::opt(r.err(), |u| Json::str(&u.kind)))
        .with("missing", Json::opt(s.missing(), Json::str))
        .with("grid", n(|r| r.grid))
        .with("cells", n(|r| r.cells as f64))
        .with("steps", n(|r| r.steps as f64))
        .with("settled", Json::opt(ok, |r| Json::Bool(r.settled)))
        .with("turbulent", Json::opt(ok, |r| Json::Bool(r.turbulent)))
        .with("fastest", n(|r| r.peak))
        .with("ran_on", Json::opt(ok.and_then(|r| r.ran_on), |p| Json::str(p.label())))
        .with("fell_back", Json::opt(ok.and_then(|r| r.fell_back.as_deref()), Json::str))
        .with("solve_seconds", Json::num(s.seconds))
        .with("cached", Json::Bool(s.cached))
        .with("typical_fan", Json::Bool(s.typical))
        .with("manual", Json::Bool(s.manual))
        .with("command", Json::str(&s.command))
        .with("box", Json::opt(s.job.as_ref(), |j| Json::Arr(vec![Json::nums(&j.setup.lo), Json::nums(&j.setup.hi)])))
        .with("warnings", Json::Arr(s.warnings.iter().map(Json::str).collect()))
        .with("notes", Json::Arr(s.notes.iter().map(Json::str).collect()))
        .with("location", Json::str(&s.location))
}

/// Every setup with its result; `kind` is `structure` or `flow`.
pub fn solves_json(solves: &[std::sync::Arc<crate::solving::Solve>], flows: &[std::sync::Arc<crate::flowing::FlowSolve>]) -> Json {
    Json::Arr(
        solves
            .iter()
            .map(|s| {
                let r = s.result.as_ref().as_ref();
                let ok = r.ok();
                let n = |f: fn(&crate::structure_host::Solution) -> f64| Json::opt(ok, |r| Json::num(f(r)));
                let band = |b: Option<crate::structure_host::Banded>| Json::opt(b, |b| Json::obj().with("value", Json::num(b.value)).with("low", Json::num(b.low)).with("high", Json::num(b.high)));
                Json::obj()
                    .with("name", Json::str(&s.name))
                    .with("kind", Json::str("structure"))
                    .with("part", Json::str(&s.part))
                    .with("state", Json::str(&s.state))
                    .with("lasting", Json::str(s.lasting))
                    .with("status", Json::str(if ok.is_some() { "solved" } else { "unknown" }))
                    .with("reason", Json::opt(r.err(), |u| Json::str(&u.reason)))
                    .with("reason_kind", Json::opt(r.err(), |u| Json::str(&u.kind)))
                    .with("grid", n(|r| r.grid))
                    .with("cells", n(|r| r.cells as f64))
                    .with("iterations", n(|r| r.iterations as f64))
                    .with("memory", n(|r| r.memory as f64))
                    .with("solve_seconds", Json::num(s.seconds))
                    .with("cached", Json::Bool(s.cached))
                    .with("refined", Json::Bool(s.refined))
                    .with("calibrated", Json::Bool(s.calibrated("safety") && s.calibrated("deflection")))
                    .with("safety", band(ok.map(|r| r.safety)))
                    .with("mode", Json::opt(ok, |r| Json::str(&r.mode)))
                    .with("safety_at", Json::opt(ok, |r| Json::nums(&r.safety_at)))
                    .with("sharp_corner", Json::Bool(s.sharp))
                    .with("deflection", band(ok.map(|r| r.deflection)))
                    .with("deflection_at", Json::opt(ok, |r| Json::nums(&r.deflection_at)))
                    .with("reactions", Json::Arr(ok.map_or(Vec::new(), |r| r.reactions.iter().map(|x| Json::obj().with("name", Json::str(&x.name)).with("force", Json::nums(&x.force))).collect())))
                    .with("warnings", Json::Arr(ok.map_or(Vec::new(), |r| r.warnings.iter().chain(&s.doubts()).map(Json::str).collect())))
                    .with("notes", Json::Arr(ok.map_or(Vec::new(), |r| r.notes.iter().map(Json::str).collect())))
                    .with("location", Json::str(&s.location))
            })
            .chain(flows.iter().map(|s| flow_result_json(s)))
            .collect(),
    )
}

/// `, 24.3 s solving` and `, solves stored` for the first line; nothing without setups.
pub fn solve_words(run: &Run) -> String {
    if run.timings.solve > 0.05 {
        let stopped = run.solves.iter().any(|s| s.result.as_ref().as_ref().is_err_and(|u| u.kind == "stopped")) || run.flows.iter().any(|s| s.result.as_ref().as_ref().is_err_and(|u| u.kind == "stopped"));
        format!(" ({} solving, {})", seconds(run.timings.solve), if stopped { "a stopped solve is not kept" } else { "kept for the next run" })
    } else {
        String::new()
    }
}

/// A build failure as text: the lines for stdout, and the source excerpt for stderr.
pub fn failure_lines(f: &Failure) -> Vec<String> {
    let mut msg = format!("  error  {}", f.message);
    if let Some(p) = f.at {
        msg.push_str(&format!(" at {}", point(p)));
    }
    let mut lines = vec![located(msg, &f.location)];
    for (m, loc) in &f.notes {
        lines.push(located(format!("         {m}"), loc));
    }
    lines
}

pub fn failure_json(f: &Failure) -> Json {
    Json::obj()
        .with("message", Json::str(&f.message))
        .with("kind", Json::str(&f.kind))
        .with("file", Json::str(&f.file))
        .with("line", Json::int(f.line as usize))
        .with("column", Json::int(f.col as usize))
        .with("at", Json::opt(f.at, |p| Json::nums(&p)))
        .with("part", Json::opt(f.part.as_deref(), Json::str))
        .with("joint", Json::opt(f.joint.as_deref(), Json::str))
        .with("not_implemented", Json::Bool(f.unimplemented))
        .with("notes", Json::Arr(f.notes.iter().map(|(m, l)| Json::obj().with("message", Json::str(m)).with("location", Json::str(l))).collect()))
}

/// A language value as JSON. Values without a JSON form become their text.
/// How many `display(...)` values the viewer shows.
pub const DISPLAY_LIMIT: usize = 8;

/// A displayed value as the person reads it: `130 x 130 x 100 mm`, `5:1`.
pub fn display_text(v: &Value, unit: &str) -> String {
    let n = |x: f64| crate::cmd::measure::show(&Value::Num((x * 1000.0).round() / 1000.0));
    let body = match v {
        Value::Unknown(_) => return "unknown".to_string(),
        Value::Num(x) => n(*x),
        Value::Nums(xs) => xs.iter().map(|x| n(*x)).collect::<Vec<_>>().join(" x "),
        Value::Str(s) => s.to_string(),
        other => crate::cmd::measure::show(other),
    };
    // a unit that starts with a letter stands apart: `12 mm`, but `5:1` and `30%`
    let apart = unit.chars().next().is_some_and(|c| c.is_alphabetic());
    format!("{body}{}{unit}", if apart { " " } else { "" })
}

pub fn displays_json(displays: &[reopenscad_lang::Display]) -> Json {
    Json::Arr(
        displays
            .iter()
            .take(DISPLAY_LIMIT)
            .map(|d| Json::obj().with("label", Json::str(&d.label)).with("value", value_json(&d.value)).with("unit", Json::str(&d.unit)).with("text", Json::str(display_text(&d.value, &d.unit))).with("line", Json::int(d.span.line as usize)))
            .collect(),
    )
}

pub fn value_json(v: &Value) -> Json {
    match v {
        Value::Undef => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Num(n) => Json::num(*n),
        Value::Str(s) => Json::str(&**s),
        Value::List(l) => Json::Arr(l.iter().map(value_json).collect()),
        Value::Nums(n) => Json::nums(n),
        Value::Mat(m) => Json::Arr(m.iter_rows().map(Json::nums).collect()),
        Value::Record(r) => Json::Obj(r.fields.iter().map(|(k, v)| (k.as_str().to_string(), value_json(v))).collect()),
        Value::Frame(f) => Json::obj().with("origin", Json::nums(&f.origin)).with("x", Json::nums(&f.x)).with("y", Json::nums(&f.y)).with("z", Json::nums(&f.z)),
        Value::Unknown(why) => Json::obj().with("unknown", Json::str(&**why)),
        other => Json::str(other.repr()),
    }
}

fn bounds_json(b: Option<([f64; 3], [f64; 3])>) -> Json {
    Json::opt(b, |(lo, hi)| Json::Arr(vec![Json::nums(&lo), Json::nums(&hi)]))
}

pub fn parts_json(run: &Run) -> Json {
    let separate = run.built.separate_bodies();
    Json::Arr(
        run.built
            .parts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                Json::obj()
                    .with("name", Json::str(&p.name))
                    .with("ref", Json::Bool(p.reference))
                    .with("dimension", Json::int(if p.mesh().is_some() { 3 } else { 2 }))
                    .with("triangles", Json::int(p.triangles))
                    .with("volume", Json::num(p.volume))
                    .with("area", Json::num(p.area))
                    .with("bounds", bounds_json(p.bounds))
                    .with("print", Json::opt(p.print, |r| Json::nums(&r)))
                    .with("color", Json::opt(p.color, |c| Json::nums(&c)))
                    .with("file", Json::str(run.scene.files.path(p.span.file)))
                    .with("line", Json::int(p.span.line as usize))
                    .with("bodies", separate.iter().find(|s| s.0 == i).map_or(Json::int(if p.mesh().is_some() && !p.scan { 1 } else { 0 }), |s| Json::int(s.1.len())))
                    .with("body_volumes", separate.iter().find(|s| s.0 == i).map_or(Json::Arr(vec![]), |s| Json::nums(&s.1)))
            })
            .collect(),
    )
}

pub fn status_word(s: CheckStatus) -> &'static str {
    match s {
        CheckStatus::Pass => "pass",
        CheckStatus::Fail => "fail",
        CheckStatus::Unknown => "unknown",
    }
}

pub fn checks_json(run: &Run) -> Json {
    Json::Arr(
        run.checks
            .iter()
            .map(|c| {
                Json::obj()
                    .with("message", Json::str(&c.message))
                    .with("status", Json::str(status_word(c.status)))
                    .with("detail", Json::str(&c.detail))
                    .with("margin", Json::opt(margin(c.status, &c.detail), Json::num))
                    .with("at", Json::opt(c.at, |p| Json::nums(&p)))
                    .with("marks", marks_json(&c.marks))
                    .with("state", Json::str(&c.state))
                    .with("condition", Json::str(&c.text))
                    .with("file", Json::str(&c.file))
                    .with("line", Json::int(c.line as usize))
                    .with("parts", Json::Arr(c.parts.iter().map(Json::str).collect()))
                    .with("seconds", Json::num(c.seconds))
                    .with("needs", needs_json(c.status, &c.detail))
                    .with("setup", Json::opt(c.solver.as_ref(), |n| Json::str(&n.setup)))
                    .with("function", Json::opt(c.solver.as_ref(), |n| Json::str(n.function)))
                    .with("value", Json::opt(c.solver.as_ref(), |n| ends_json(&n.value)))
                    .with("band", Json::opt(c.solver.as_ref(), |n| ends_json(&(0..n.value.len()).map(|k| if n.function == "safety" { n.value[k] - n.low[k] } else { (n.high[k] - n.low[k]) / 2.0 }).collect::<Vec<f64>>())))
                    .with("low", Json::opt(c.solver.as_ref(), |n| ends_json(&n.low)))
                    .with("high", Json::opt(c.solver.as_ref(), |n| ends_json(&n.high)))
                    .with("factor", Json::opt(c.solver.as_ref().and_then(|n| n.factor), Json::num))
                    .with("lasting", Json::opt(c.solver.as_ref().filter(|n| !n.lasting.is_empty()), |n| Json::str(n.lasting)))
                    .with("mode", Json::opt(c.solver.as_ref().and_then(|n| n.mode.as_deref()), Json::str))
                    .with("helps", Json::opt(c.solver.as_ref().and_then(|n| n.helps), Json::str))
                    .with("grid", Json::opt(c.solver.as_ref(), |n| Json::num(n.grid)))
                    .with("calibrated", Json::opt(c.solver.as_ref(), |n| Json::Bool(n.calibrated)))
                    // what would need supports, part by part: only for a check of that which fails
                    .with("hangs", hangs_json(&c.hangs))
                    .with("managed", hangs_json(&c.managed))
            })
            .collect(),
    )
}

/// A number, or a list with one per component.
pub fn ends_json(v: &[f64]) -> Json {
    match v {
        [x] => Json::num(*x),
        v => Json::Arr(v.iter().map(|x| Json::num(*x)).collect()),
    }
}

/// The simulations that could not run and that no check reads.
pub fn errors_json(run: &Run) -> Json {
    Json::Arr(run.errors.iter().map(|(name, why, at)| Json::obj().with("simulation", Json::str(name)).with("message", Json::str(why)).with("location", Json::str(at))).collect())
}

pub fn warnings_of(scene: &Scene) -> Vec<String> {
    scene.warnings.iter().map(|w| w.render(&scene.files)).collect()
}

pub fn echoes_json(scene: &Scene) -> Json {
    Json::Arr(scene.echoes.iter().map(|e| Json::obj().with("text", Json::str(&e.text)).with("line", Json::int(e.span.line as usize))).collect())
}

pub fn timings_json(run: &Run) -> Json {
    let t = &run.timings;
    Json::obj()
        .with("evaluate", Json::num(t.evaluate))
        .with("build", Json::num(t.build))
        .with("solve", Json::num(t.solve))
        .with("checks", Json::num(t.checks))
        .with(
            "cache",
            Json::obj()
                .with("memory_hits", Json::int(t.memory_hits))
                .with("disk_hits", Json::int(t.disk_hits))
                .with("built", Json::int(t.built))
                .with("disk_writes", Json::int(t.disk_writes))
                .with("disk_rejected", Json::int(t.disk_rejected)),
        )
        .with(
            "operations",
            Json::Arr(t.ops.iter().map(|(op, s)| Json::obj().with("op", Json::str(op.trim())).with("count", Json::int(s.count)).with("seconds", Json::num(s.time.as_secs_f64())).with("slowest", Json::num(s.slowest.as_secs_f64())).with("size", Json::int(s.size))).collect()),
        )
}

/// The table printed by `--timings`, for stderr.
pub fn timings_text(run: &Run) -> String {
    let t = &run.timings;
    let mut s = format!(
        "timings: evaluate {:.3} s, build {:.3} s, solve {:.3} s, checks {:.3} s\n",
        t.evaluate,
        t.build,
        t.solve,
        t.checks
    );
    s.push_str(&format!(
        "cache: {} built, {} from memory, {} from disk, {} written, {} rejected, disk {:.3} s\n",
        t.built, t.memory_hits, t.disk_hits, t.disk_writes, t.disk_rejected, t.disk_seconds
    ));
    // the checks that took the time, slowest first
    let mut slow: Vec<&crate::session::CheckResult> = run.checks.iter().filter(|c| c.seconds >= 0.0005).collect();
    slow.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    if !slow.is_empty() {
        let shown = slow.len().min(8);
        s.push_str(&format!("slowest checks ({} of {}; they run in parallel, so the times add up to more than the total):\n", shown, run.checks.len()));
        for c in &slow[..shown] {
            s.push_str(&format!("  {:>8.3} s  {}   {}\n", c.seconds, c.message, c.location));
        }
    }
    if !t.ops.is_empty() {
        s.push_str(&format!("  {:<24} {:>7} {:>10} {:>10} {:>10}\n", "operation", "count", "ms", "slowest", "size"));
        let mut ops = t.ops.clone();
        ops.sort_by(|a, b| b.1.time.cmp(&a.1.time));
        for (op, st) in &ops {
            s.push_str(&format!("  {:<24} {:>7} {:>10.2} {:>10.2} {:>10}\n", op.trim(), st.count, st.time.as_secs_f64() * 1e3, st.slowest.as_secs_f64() * 1e3, st.size));
        }
    }
    for p in &run.built.parts {
        s.push_str(&format!("  part \"{}\": {} triangles, {:.1} ms\n", p.name, p.triangles, p.build_time.as_secs_f64() * 1e3));
    }
    s
}

/// One comparison of a decided check, as the design asks for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    /// What was measured: "thinnest", or empty for an expression.
    pub what: String,
    /// The measured side, with its band if it has one.
    pub value: String,
    /// The sign as it is written in the design, whether it holds or not.
    pub op: &'static str,
    pub limit: String,
    pub met: bool,
}

impl Need {
    /// "at least 4": reads after "needs" or "must be".
    pub fn words(&self) -> String {
        let how = match self.op {
            ">=" => "at least",
            ">" => "more than",
            "<=" => "at most",
            "<" => "less than",
            "==" => "exactly",
            _ => "anything but",
        };
        format!("{how} {}", self.limit)
    }
}

/// What a decided check asks for. Its `detail` says what was found: a failed `thinnest >= 4`
/// reads `thinnest 0.19 < 4`, so the sign there is the opposite of the one asked for.
pub fn needs(status: CheckStatus, detail: &str) -> Vec<Need> {
    const SIGNS: [(&str, &str); 6] = [(">=", "<"), ("<=", ">"), ("==", "!="), ("!=", "=="), (">", "<="), ("<", ">=")];
    if status == CheckStatus::Unknown {
        return Vec::new();
    }
    let met = status == CheckStatus::Pass;
    let one = |text: &str| {
        let (i, (sign, opposite)) = SIGNS.iter().filter_map(|s| Some((text.find(&format!(" {} ", s.0))?, *s))).min_by_key(|x| x.0)?;
        let (left, limit) = (text[..i].trim(), text[i + sign.len() + 2..].trim());
        // a name comes first when a measurement or a variable is compared
        let named = left.split_once(' ').filter(|(w, _)| w.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '$'));
        let (what, value) = named.unwrap_or(("", left));
        Some(Need { what: what.into(), value: value.into(), op: if met { sign } else { opposite }, limit: limit.into(), met })
    };
    detail.split("; ").filter_map(one).collect()
}

fn needs_json(status: CheckStatus, detail: &str) -> Json {
    let side = |t: &str| t.split_whitespace().next().filter(|w| *w == t || t.contains('±') || t.contains("/+")).and_then(|w| w.parse::<f64>().ok()).map_or_else(|| Json::str(t), Json::num);
    Json::Arr(needs(status, detail).iter().map(|n| Json::obj().with("what", Json::str(&n.what)).with("value", side(&n.value)).with("op", Json::str(n.op)).with("limit", side(&n.limit)).with("words", Json::str(n.words())).with("met", Json::Bool(n.met))).collect())
}

/// The margin of a comparison: how far it is from flipping. Positive when it passes.
/// Read from the detail the language reports, such as `thickness 1.2 < 1.6`.
///
/// A condition of several comparisons (`a; b`) has the margin of the one nearest to flipping.
/// `travel` that reached the whole path it was given (`travel 100 >= 100`) has none: the
/// measurement stops at the end of the path, so it says "free", not "free by 0".
pub fn margin(status: CheckStatus, detail: &str) -> Option<f64> {
    if status == CheckStatus::Unknown {
        return None;
    }
    let one = |text: &str| -> Option<f64> {
        // the band of an estimate (`± 0.3`) is not part of the comparison
        let mut parts: Vec<&str> = text.split_whitespace().collect();
        while let Some(i) = parts.iter().position(|w| *w == "±") {
            parts.drain(i..(i + 2).min(parts.len()));
        }
        parts.retain(|w| !w.contains("/+"));
        if parts.len() < 3 {
            return None;
        }
        let (a, op, b) = (parts[parts.len() - 3], parts[parts.len() - 2], parts[parts.len() - 1]);
        if !matches!(op, "<" | "<=" | ">" | ">=") {
            return None;
        }
        let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
        if parts.len() == 4 && parts[0] == "travel" && a == b && op == ">=" {
            return None;
        }
        Some((a - b).abs())
    };
    let d = detail.split("; ").filter_map(one).min_by(f64::total_cmp)?;
    Some(if status == CheckStatus::Pass { d } else { -d })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_for_people() {
        assert_eq!(point([0.6, 25.0, 15.0]), "[0.6, 25.0, 15.0]");
        assert_eq!(point([0.125, -0.0, 3.14159]), "[0.13, 0.0, 3.14]");
        assert_eq!(amount(12.5004), "12.5");
        assert_eq!(amount(0.001234), "0.00123");
        assert_eq!(plural(1, "part"), "1 part");
        assert_eq!(plural(3, "check"), "3 checks");
    }

    #[test]
    fn repeats_merge_and_lists_shorten() {
        let l = vec!["a".to_string(), "b".to_string(), "a".to_string(), "a".to_string()];
        assert_eq!(merge_repeats(&l), vec!["a (×3)", "b"]);
        let many: Vec<String> = (0..25).map(|i| format!("line {i}")).collect();
        let s = shorten(many, 20, "overlaps");
        assert_eq!(s.len(), 21);
        assert_eq!(s[20], "  ... and 5 more overlaps; --json lists all");
    }

    /// The direction is the one the design asks for, in every sign, held or not.
    #[test]
    fn a_need_has_the_direction_of_the_design() {
        for (asked, found_when_failed, words) in [(">=", "<", "at least 4"), (">", "<=", "more than 4"), ("<=", ">", "at most 4"), ("<", ">=", "less than 4"), ("==", "!=", "exactly 4"), ("!=", "==", "anything but 4")] {
            for (status, shown) in [(CheckStatus::Pass, asked), (CheckStatus::Fail, found_when_failed)] {
                let n = needs(status, &format!("thinnest 0.188 {shown} 4"));
                assert_eq!(n, [Need { what: "thinnest".into(), value: "0.188".into(), op: asked, limit: "4".into(), met: status == CheckStatus::Pass }]);
                assert_eq!(n[0].words(), words);
            }
        }
        let two = needs(CheckStatus::Fail, "gap 1 < 2; deflection 3 ± 0.2 > 2.5");
        assert_eq!(two.iter().map(|n| format!("{} {} must be {}", n.what, n.value, n.words())).collect::<Vec<_>>(), ["gap 1 must be at least 2", "deflection 3 ± 0.2 must be at most 2.5"]);
        assert!(needs(CheckStatus::Unknown, "too close to call: safety 2.1 ± 0.3 against 2").is_empty() && needs(CheckStatus::Fail, "").is_empty());
        let text = |s: &str| needs_json(CheckStatus::Fail, s).to_string();
        assert_eq!(text("deflection 3 ± 0.2 > 2.5"), r#"[{"what":"deflection","value":3,"op":"<=","limit":2.5,"words":"at most 2.5","met":false}]"#);
        assert_eq!(text("size [1, 2] != [1, 3]"), r#"[{"what":"size","value":"[1, 2]","op":"==","limit":"[1, 3]","words":"exactly [1, 3]","met":false}]"#);
    }

    #[test]
    fn margins() {
        assert!((margin(CheckStatus::Fail, "thickness 1.2 < 1.6").unwrap() + 0.4).abs() < 1e-12);
        assert_eq!(margin(CheckStatus::Pass, "travel 20 >= 20"), None, "the whole path: no margin");
        assert_eq!(margin(CheckStatus::Pass, "travel 25 >= 20"), Some(5.0));
        assert!((margin(CheckStatus::Fail, "gap 1 < 2; thickness 0.5 < 0.8").unwrap() + 0.3).abs() < 1e-12);
        assert_eq!(margin(CheckStatus::Pass, "gap 0.5 <= 2"), Some(1.5));
        assert_eq!(margin(CheckStatus::Pass, "deflection 1.5 ± 0.1 <= 2.5"), Some(1.0));
        assert_eq!(margin(CheckStatus::Pass, "a 9 >= 2 ± 0.5"), Some(7.0));
        assert_eq!(margin(CheckStatus::Pass, "pressure_drop 39 -35/+16 <= 60"), Some(21.0));
        assert_eq!(margin(CheckStatus::Pass, ""), None);
    }
}
