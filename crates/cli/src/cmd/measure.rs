//! `reopenscad measure FILE [EXPR...]`: evaluate expressions against the finished parts, or
//! run the design's measurement file and print its table.

use super::*;
use crate::args::opt;
use crate::host::EngineHost;
use crate::session::{lang_failure, RunOptions, Session};
use crate::solving::Asking;
use reopenscad_lang::{measure_path_for, Value};
use std::time::Instant;

pub const SUMMARY: &str = "Run the design's measurement file, or evaluate the given expressions";

const FLAGS: &[Flag] = &[DEFINE, STATE, opt("with", "also measure another revision, such as @HEAD~1"), NO_SOLVE, SOLVE_LIMIT, BIG, GPU, NO_GPU, JSON, TIMEOUT, TIMINGS, NO_CACHE, JOBS, HELP];

pub fn run(argv: &[String]) -> u8 {
    let args = match parse("measure", "FILE [EXPR]... [-D name=value]... [--state NAME] [--with @REV] [--json]", argv, FLAGS) {
        Ok(a) => a,
        Err(code) => return code,
    };
    match run_inner(&args) {
        Ok(code) => code,
        Err(e) => usage_error("measure", &e),
    }
}

/// A value for people: numbers to four decimals, unknowns with their reason. A number under
/// 0.01 is written with three significant digits (`0.00123`, `5e-5`), so that only zero reads
/// as 0 and a small value is not rounded into another one.
///
/// Inside a point or a matrix, an entry a million million times smaller than the largest one
/// is the rounding of a turn (`cos(90)` of 30 mm), not a size, and is written as 0.
pub fn show(v: &Value) -> String {
    let within = |n: f64, largest: f64| show(&Value::Num(if n.abs() < 1e-12 * largest { 0.0 } else { n }));
    match v {
        Value::Num(n) if n.is_finite() && *n != 0.0 && n.abs() < 0.01 => {
            let t = format!("{n:.2e}");
            if n.abs() >= 1e-4 {
                return reopenscad_lang::fmt_num(t.parse().unwrap_or(*n));
            }
            let (mantissa, exponent) = t.split_once('e').unwrap_or((&t, "0"));
            format!("{}e{exponent}", mantissa.trim_end_matches('0').trim_end_matches('.'))
        }
        Value::Num(n) if n.is_finite() => reopenscad_lang::fmt_num((n * 1e4).round() / 1e4),
        Value::Unknown(why) => format!("unknown ({why})"),
        Value::Str(s) => s.to_string(),
        Value::Nums(l) => {
            let largest = l.iter().filter(|n| n.is_finite()).fold(0.0f64, |m, n| m.max(n.abs()));
            format!("[{}]", l.iter().map(|n| within(*n, largest)).collect::<Vec<_>>().join(", "))
        }
        Value::Mat(m) => {
            let largest = m.iter_rows().flat_map(|r| r.iter().copied()).filter(|n| n.is_finite()).fold(0.0f64, |m, n| m.max(n.abs()));
            format!("[{}]", m.iter_rows().map(|r| format!("[{}]", r.iter().map(|n| within(*n, largest)).collect::<Vec<_>>().join(", "))).collect::<Vec<_>>().join(", "))
        }
        other => other.repr(),
    }
}

fn run_inner(args: &Args) -> Result<u8, UsageError> {
    let file = design_file(args)?;
    let json = args.has("json");
    // `--with @HEAD~1`: the same measurements on another revision of the design
    let with_rev = match args.value("with") {
        Some(r) if r.trim_start_matches('@').is_empty() => return Err(UsageError("--with takes a git revision, such as @HEAD~1".into())),
        Some(r) => Some(r.trim_start_matches('@').to_string()),
        None => None,
    };
    let exprs: Vec<&String> = args.positional.iter().skip(1).collect();
    let overrides = defines(args)?;
    if let Some((n, v)) = overrides.iter().find(|(_, v)| reopenscad_lang::expand_override(v).len() > 1) {
        return Err(UsageError(format!("`-D {n}={v}` is a range; measure takes one value at a time")));
    }
    let threads = jobs(args)?;
    arm_timeout(args, json, "measure")?;
    let session = Session::open(&file, !args.has("no-cache"), threads);
    let path = session.address.path.clone();
    let measure_file = measure_path_for(&path);
    if exprs.is_empty() && !std::path::Path::new(&measure_file).is_file() {
        return Err(UsageError(format!("there is no measurement file `{measure_file}`; write one, or give expressions such as 'volume(\"Lid\")'")));
    }
    let started = Instant::now();
    let opts = RunOptions { overrides, expr: None, skip_checks: true, solve: solve_options(args)? };
    let run = match session.run(&opts) {
        Ok(r) => r,
        Err(f) => return Ok(report_failure("measure", &path, &f, started.elapsed().as_secs_f64(), json)),
    };
    let state = args.value("state").unwrap_or("assembled");
    if run.built.state_index(state).is_none() {
        let hint = reopenscad_lang::diag::did_you_mean(state, run.built.states.iter().map(|x| x.name.as_str()));
        return Err(UsageError(format!("the design has no state \"{state}\"{hint}")));
    }
    let host = EngineHost::new(&run.built);
    let solver = session.solver(&run.scene, &run.built, &opts);
    // a measurement file is read in one state, the one asked for or assembled
    let one_state = args.has("state") || exprs.is_empty();
    let asking = Asking::new(&host, Some(&solver), one_state);
    // the other revision is built the same way; its files come from git, the measurement
    // file and the expressions are the ones of now
    let before_session = with_rev.as_ref().map(|rev| Session::open(&format!("{path}@{rev}"), !args.has("no-cache"), threads));
    let before_run = match &before_session {
        Some(s) => match s.run(&opts) {
            Ok(r) => Some(r),
            Err(mut f) => {
                f.notes.insert(0, (format!("at revision {}", with_rev.as_deref().unwrap_or("")), String::new()));
                return Ok(report_failure("measure", &path, &f, started.elapsed().as_secs_f64(), json));
            }
        },
        None => None,
    };
    if let Some(b) = &before_run {
        if b.built.state_index(state).is_none() {
            return Err(UsageError(format!("revision {} of the design has no state \"{state}\"", with_rev.as_deref().unwrap_or(""))));
        }
    }
    let before_engine = before_run.as_ref().map(|r| EngineHost::new(&r.built));
    let before_solver = match (&before_session, &before_run) {
        (Some(s), Some(r)) => Some(s.solver(&r.scene, &r.built, &opts)),
        _ => None,
    };
    let before_host = before_engine.as_ref().map(|h| Asking::new(h, before_solver.as_ref(), one_state));
    let rev_name = format!("@{}", with_rev.as_deref().unwrap_or(""));
    // now minus then, for two numbers
    let change = |now: &Value, then: &Value| -> Option<f64> { Some(now.as_num()? - then.as_num()?).filter(|d| d.is_finite()) };
    let signed = |d: f64| format!("{}{}", if d >= 0.0 { "+" } else { "" }, show(&Value::Num(d)));
    let mut unknown = 0;
    let mut out = Json::obj().with("command", Json::str("measure")).with("file", Json::str(&path)).with("state", Json::str(state));
    let mut text: Vec<String> = Vec::new();
    let mut failed = false;

    if !exprs.is_empty() {
        let mut values = Vec::new();
        let mut broken: Vec<Failure> = Vec::new();
        // a wrong name in the last expression is found before the first one is solved for minutes
        if exprs.len() > 1 && opts.solve.run && !(run.scene.loads.is_empty() && run.scene.flows.is_empty()) {
            let dry = session.solver(&run.scene, &run.built, &RunOptions { solve: crate::solving::SolveOptions { run: false, ..opts.solve.clone() }, ..opts.clone() });
            let asking = Asking::new(&host, Some(&dry), one_state);
            for e in &exprs {
                asking.clear();
                let failed = match dry.bind_state(&asking, state, &|st| run.scene.touch_expr(e, &asking, st)) {
                    Err(why) => Some(crate::session::Failure { message: why, ..lang_failure(&reopenscad_lang::Diagnostic::new(reopenscad_lang::ErrorKind::Scene, reopenscad_lang::Span::NONE, ""), &run.scene.files) }),
                    Ok(st) => run.scene.eval_expr(e, &asking, &st).err().map(|f| lang_failure(&f.diagnostic, &f.files)),
                };
                if let Some(mut fail) = failed {
                    fail.unimplemented = fail.message.contains("not implemented yet");
                    fail.notes.insert(0, (format!("in the expression `{e}`; nothing was solved"), String::new()));
                    return Ok(report_failure("measure", &path, &fail, started.elapsed().as_secs_f64(), json));
                }
            }
            host.take_hanging();
        }
        let recording = crate::host::Recording::with(&host, &asking);
        for e in &exprs {
            asking.clear();
            // a setup brings its state: parts measured in the same expression stand there too
            let bound = |solver: &crate::solving::Solver<'_>, scene: &reopenscad_lang::Scene, asking: &Asking<'_, '_>| solver.bind_state(asking, state, &|st| scene.touch_expr(e, asking, st));
            let state = match bound(&solver, &run.scene, &asking) {
                Ok(s) => s,
                Err(why) => {
                    let fail = crate::session::Failure { message: why, ..lang_failure(&reopenscad_lang::Diagnostic::new(reopenscad_lang::ErrorKind::Scene, reopenscad_lang::Span::NONE, ""), &run.scene.files) };
                    return Ok(report_failure("measure", &path, &fail, started.elapsed().as_secs_f64(), json));
                }
            };
            let state = state.as_str();
            recording.take_marks();
            host.take_hanging();
            match run.scene.eval_expr(e, &recording, state) {
                Ok(v) => {
                    unknown += v.is_unknown() as usize;
                    // where the measurement was taken, as a check would say it: a number that
                    // one measurement gave has a place (the thinnest wall, both sides of a gap)
                    let marks = if v.as_num().is_some() { recording.take_marks() } else { Vec::new() };
                    // an estimate is shown with its band
                    asking.ranges(true);
                    let band = asking.banded(&v, &run.scene.eval_expr_ranges(e, &asking, state));
                    asking.ranges(false);
                    let shown = band.as_ref().map_or_else(|| show(&v), |b| b.text.clone());
                    let mut j = Json::obj().with("expression", Json::str(e.as_str())).with("value", report::value_json(&v)).with("text", Json::str(&shown)).with("at", Json::opt(marks.first(), |m| Json::nums(&m.at))).with("marks", report::marks_json(&marks));
                    if let Some(b) = band.as_ref().filter(|b| !b.low.is_empty()) {
                        j.set("low", report::ends_json(&b.low));
                        j.set("high", report::ends_json(&b.high));
                    }
                    crate::activity::mark_in(&format!("{e} = {shown}"), "measure", state, &marks);
                    let mut line = format!("{e} = {shown}{}", if marks.iter().any(|m| m.label.as_deref().is_some_and(|t| t.starts_with("overhang "))) { String::new() } else { report::marks_text(marks.first().map(|m| m.at), &marks) });
                    if let (Some(br), Some(bh)) = (&before_run, &before_host) {
                        // an expression the old revision cannot answer is shown as unknown there
                        let there = before_solver.as_ref().and_then(|s| bound(s, &br.scene, bh).ok()).unwrap_or_else(|| state.to_string());
                        let then = br.scene.eval_expr(e, bh, &there).unwrap_or_else(|f| Value::unknown(&f.diagnostic.message));
                        let d = change(&v, &then);
                        line.push_str(&match d {
                            Some(d) if d == 0.0 => format!("   {rev_name}: the same"),
                            Some(d) => format!("   {rev_name}: {}, change {}", show(&then), signed(d)),
                            None if show(&then) == show(&v) => format!("   {rev_name}: the same"),
                            None => format!("   {rev_name}: {}", show(&then)),
                        });
                        j.set("before", report::value_json(&then));
                        j.set("change", Json::opt(d, Json::num));
                    }
                    text.push(line);
                    // how the part lies, and what of it hangs
                    let hangs = host.take_hanging();
                    if !hangs.is_empty() {
                        text.extend(hangs.iter().flat_map(|h| report::hang_lines(h, 5)));
                        j.set("hangs", report::hangs_json(&hangs));
                    }
                    values.push(j);
                }
                Err(f) => {
                    let mut fail = lang_failure(&f.diagnostic, &f.files);
                    fail.unimplemented = fail.message.contains("not implemented yet");
                    fail.notes.insert(0, (format!("in the expression `{e}`"), String::new()));
                    // the others were answered: their values are shown all the same
                    values.push(Json::obj().with("expression", Json::str(e.as_str())).with("error", Json::str(&fail.message)));
                    broken.push(fail);
                }
            }
        }
        if broken.len() == exprs.len() {
            return Ok(report_failure("measure", &path, &broken[0], started.elapsed().as_secs_f64(), json));
        }
        for f in &broken {
            text.extend(report::failure_lines(f));
        }
        failed = !broken.is_empty();
        out.set("values", Json::Arr(values));
    } else {
        let m = match run.scene.measure_in(&measure_file, session.loader(), &asking, state) {
            Ok(m) => m,
            Err(f) => {
                let mut fail = lang_failure(&f.diagnostic, &f.files);
                fail.unimplemented = fail.message.contains("not implemented yet");
                return Ok(report_failure("measure", &path, &fail, started.elapsed().as_secs_f64(), json));
            }
        };
        // the same file with every estimate as its whole band: a cell that rests on one says so
        let whole = if solver.solves().is_empty() && solver.flow_solves().is_empty() {
            None
        } else {
            asking.ranges(true);
            let r = run.scene.measure_ranges(&measure_file, session.loader(), &asking, state);
            asking.ranges(false);
            Some(r.filter(|r| r.rows.len() == m.rows.len()))
        };
        // headline numbers for the person: the viewer shows these and nothing else of the file
        if !m.displays.is_empty() {
            text.push("Shown in the viewer".to_string());
            let w = m.displays.iter().map(|d| d.label.chars().count()).max().unwrap_or(0);
            for d in &m.displays {
                unknown += d.value.is_unknown() as usize;
                text.push(format!("  {:<w$}  {}", d.label, report::display_text(&d.value, &d.unit)));
            }
            if m.displays.len() > report::DISPLAY_LIMIT {
                text.push(format!("  warning  {} values are shown; the viewer shows the first {}. Keep only what the person cares about and move the rest to row()", m.displays.len(), report::DISPLAY_LIMIT));
            }
        }
        out.set("displayed", report::displays_json(&m.displays));
        // the same file on the other revision; rows are matched by label
        let before = match (&before_run, &before_host) {
            (Some(br), Some(bh)) => match br.scene.measure_in(&measure_file, session.loader(), bh, state) {
                Ok(b) => Some(b),
                Err(f) => {
                    let mut fail = lang_failure(&f.diagnostic, &f.files);
                    fail.notes.insert(0, (format!("at revision {}", with_rev.as_deref().unwrap_or("")), String::new()));
                    return Ok(report_failure("measure", &path, &fail, started.elapsed().as_secs_f64(), json));
                }
            },
            _ => None,
        };
        let then_cell = |r: &reopenscad_lang::Row, column: &str| -> Option<Value> { before.as_ref()?.rows.iter().find(|b| b.label == r.label)?.cells.iter().find(|(n, _)| n == column).map(|(_, v)| v.clone()) };
        // columns in the order they first appear
        let mut columns: Vec<String> = Vec::new();
        for r in &m.rows {
            for (name, _) in &r.cells {
                if !columns.contains(name) {
                    columns.push(name.clone());
                }
            }
        }
        // model minus scan; for a row of two numbers under other names, second minus first
        let difference = |r: &reopenscad_lang::Row| -> Option<f64> { report::row_difference(&r.cells) };
        let with_diff = m.rows.iter().any(|r| difference(r).is_some());
        let mut table: Vec<Vec<String>> = Vec::new();
        let mut header = vec![String::new()];
        header.extend(columns.iter().cloned());
        if with_diff {
            header.push("difference".to_string());
        }
        // one more pair of columns per column whose values differ between the revisions
        let moved: Vec<String> = if before.is_some() {
            columns.iter().filter(|c| m.rows.iter().any(|r| r.cells.iter().find(|(n, _)| n == *c).map(|(_, v)| show(v)) != then_cell(r, c).map(|v| show(&v)))).cloned().collect()
        } else {
            Vec::new()
        };
        for c in &moved {
            header.push(format!("{c} {rev_name}"));
            header.push("change".to_string());
        }
        table.push(header);
        let mut jrows = Vec::new();
        let band_of = |i: usize, column: &str, v: &Value| -> Option<crate::solving::Shown> {
            let row = whole.as_ref()?.as_ref()?.rows.get(i)?;
            asking.banded(v, &row.cells.iter().find(|(n, _)| n == column)?.1)
        };
        for (i, r) in m.rows.iter().enumerate() {
            let mut line = vec![r.label.clone()];
            let mut cells = Json::obj();
            for c in &columns {
                match r.cells.iter().find(|(n, _)| n == c) {
                    Some((_, v)) => {
                        unknown += v.is_unknown() as usize;
                        line.push(if v.is_unknown() { "unknown".to_string() } else { band_of(i, c, v).map_or_else(|| show(v), |b| b.text) });
                        cells.set(c, report::value_json(v));
                    }
                    None => line.push("-".to_string()),
                }
            }
            let d = difference(r);
            if with_diff {
                line.push(d.map_or("-".to_string(), |d| format!("{}{}", if d >= 0.0 { "+" } else { "" }, show(&Value::Num(d)))));
            }
            let mut jrow = Json::obj().with("label", Json::str(&r.label)).with("cells", cells).with("difference", Json::opt(d, Json::num)).with("line", Json::int(r.span.line as usize));
            if before.is_some() {
                let mut then_cells = Json::obj();
                let mut changes = Json::obj();
                for c in &columns {
                    let now = r.cells.iter().find(|(n, _)| n == c).map(|(_, v)| v);
                    let then = then_cell(r, c);
                    if let Some(t) = &then {
                        then_cells.set(c, report::value_json(t));
                    }
                    let delta = match (now, &then) {
                        (Some(n), Some(t)) => change(n, t),
                        _ => None,
                    };
                    changes.set(c, Json::opt(delta, Json::num));
                    if moved.contains(c) {
                        line.push(then.as_ref().map_or("-".to_string(), |t| if t.is_unknown() { "unknown".to_string() } else { show(t) }));
                        line.push(delta.map_or("-".to_string(), signed));
                    }
                }
                jrow.set("before", then_cells);
                jrow.set("change", changes);
            }
            table.push(line);
            jrows.push(jrow);
        }
        let widths: Vec<usize> = (0..table[0].len()).map(|c| table.iter().map(|r| r[c].chars().count()).max().unwrap_or(0)).collect();
        for row in table.iter().filter(|_| !m.rows.is_empty()) {
            let cells: Vec<String> = row.iter().enumerate().map(|(i, c)| if i == 0 { format!("{c:<w$}", w = widths[i]) } else { format!("{c:>w$}", w = widths[i]) }).collect();
            text.push(cells.join("  ").trim_end().to_string());
        }
        if matches!(whole, Some(None)) {
            text.push("  note  this file decides something by a solved value, so the bands of its numbers could not be followed; they are estimates".to_string());
        }
        // each distinct reason once, with the cells it explains
        let mut reasons: Vec<(String, Vec<(String, Vec<String>)>)> = Vec::new();
        for r in &m.rows {
            for (name, v) in &r.cells {
                if let Value::Unknown(why) = v {
                    let k = match reasons.iter().position(|x| x.0 == why.as_ref() as &str) {
                        Some(k) => k,
                        None => {
                            reasons.push((why.to_string(), Vec::new()));
                            reasons.len() - 1
                        }
                    };
                    match reasons[k].1.iter_mut().find(|x| x.0 == r.label) {
                        Some(row) => row.1.push(name.clone()),
                        None => reasons[k].1.push((r.label.clone(), vec![name.clone()])),
                    }
                }
            }
        }
        for (why, rows) in &reasons {
            text.push(format!("  unknown  {why}"));
            let places: Vec<String> = rows.iter().map(|(label, cols)| format!("{label} ({})", cols.join(", "))).collect();
            text.extend(report::shorten(places.iter().map(|p| format!("           in {p}")).collect(), 12, "cells"));
        }
        super::print_echoes(m.echoes.iter().map(|e| e.text.as_str()));
        if before.is_some() && moved.is_empty() {
            text.push(format!("  same  every value equals {rev_name}"));
        }
        out.set("measurement_file", Json::str(&measure_file));
        out.set("columns", Json::Arr(columns.iter().map(Json::str).collect()));
        out.set("rows", Json::Arr(jrows));
    }
    let (solves, flows) = (solver.solves(), solver.flow_solves());
    if !solves.is_empty() || !flows.is_empty() {
        text.extend(report::solve_lines(&solves, true));
        text.extend(report::flow_lines(&flows, true));
        out.set("solves", report::solves_json(&solves, &flows));
    }
    if with_rev.is_some() {
        out.set("with", Json::str(&rev_name));
    }
    let code = if failed { exit::BUILD } else if unknown > 0 { exit::CHECK } else { exit::PASS };
    if json {
        out.set("unknown", Json::int(unknown));
        out.set("result", Json::str(if failed { "error" } else if unknown > 0 { "unknown" } else { "pass" }));
        out.set("exit_code", Json::int(code as usize));
        out.set("seconds", Json::num(started.elapsed().as_secs_f64()));
        println!("{out}");
    } else {
        for l in &text {
            println!("{l}");
        }
    }
    print_diagnostics(&run.scene, &session.notices);
    if args.has("timings") {
        eprint!("{}", report::timings_text(&run));
    }
    session.cache.trim();
    Ok(code)
}
