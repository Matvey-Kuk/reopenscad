//! `reopenscad check FILE`: build, validate, run checks. The main loop.

use super::*;
use crate::args::{flag, opt};
use crate::printer::{self, Fit, Profile, Sliced};
use crate::session::{Run, Session};
use reopenscad_lang::{expand_override, CheckStatus};
use std::time::Instant;

pub const SUMMARY: &str = "Build, validate, run the checks of the design. The main loop.";

const FLAGS: &[Flag] = &[DEFINE, opt("expr", "build these statements in place of the file's own: its variables, functions and modules stay, its part() and check() lines are not run (so a check given here cannot see the file's parts; use --also)"), opt("also", "add these statements after the file's last line: its parts and checks stay, and a check given here sees them"), flag("all", "list every check, passing ones too, with what it measured and its limit"), flag("verbose", "the same as --all"), PART, STATE, NO_SOLVE, ONLY, SOLVE_LIMIT, BIG, GPU, NO_GPU, opt("printer", "test that every part, or piece of a split part, fits this printer in print pose: a profile name of an installed slicer, or a bed size such as 256x256x256; `--printer list` (no file needed) shows the names with their sizes"), flag("slice", "with --printer: confirm by running the slicer on every part"), JSON, TIMEOUT, TIMINGS, NO_CACHE, JOBS, HELP];

pub fn run(argv: &[String]) -> u8 {
    let args = match parse("check", "FILE [-D name=value]... [--expr CODE] [--also CODE] [--all] [--part NAME] [--state NAME] [--printer NAME [--slice]] [--json]", argv, FLAGS) {
        Ok(a) => a,
        Err(code) => return code,
    };
    crate::interrupt::allow();
    match run_inner(&args) {
        Ok(code) => code,
        Err(e) => usage_error("check", &e),
    }
}

/// `--printer list`: every profile with the size an object may have on it. Needs no design.
fn list_printers() -> Result<u8, UsageError> {
    if !printer::slicer_installed() {
        return Err(UsageError("no slicer was found, so there are no printer profiles to list (looked for Bambu Studio, OrcaSlicer and PrusaSlicer; REOPENSCAD_SLICER_DIRS points at a profile folder). A bed can be given by its size instead: --printer 256x256x256".into()));
    }
    let rows = printer::list();
    println!("{} in the installed slicers (X × Y × height an object may have); a bed can also be given by its size: --printer 256x256x256", report::plural(rows.len(), "printer"));
    let width = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
    let size = rows.iter().map(|r| r.1.chars().count()).max().unwrap_or(0);
    for (name, bed, slicer) in rows {
        println!("  {name:<width$}  {bed:<size$}  {slicer}");
    }
    Ok(exit::PASS)
}

fn run_inner(args: &Args) -> Result<u8, UsageError> {
    if args.value("printer") == Some("list") && args.positional.len() <= 1 {
        return list_printers();
    }
    let file = design_file(args)?;
    if args.positional.len() > 1 {
        return Err(UsageError(format!("check takes one design file, got {}", args.positional.len())));
    }
    let json = args.has("json");
    let mut opts = run_options(args)?;
    let threads = jobs(args)?;
    // at most one -D may be a range
    let mut sweep: Option<(usize, Vec<String>)> = None;
    for (i, (name, value)) in opts.overrides.iter().enumerate() {
        let values = expand_override(value);
        if values.len() > 1 {
            if let Some((j, _)) = &sweep {
                return Err(UsageError(format!("both `-D {}` and `-D {name}` are ranges; try one range at a time", opts.overrides[*j].0)));
            }
            sweep = Some((i, values));
        }
    }
    if args.has("slice") && !args.has("printer") {
        return Err(UsageError("--slice needs --printer NAME: the slicer has to know which machine".into()));
    }
    if sweep.is_some() && args.has("printer") {
        return Err(UsageError("--printer takes one value of every parameter; drop the range".into()));
    }
    // the profile first: a wrong name should not cost a build
    let profile = match args.value("printer") {
        Some(name) => Some(choose_printer(name)?),
        None => None,
    };
    arm_timeout(args, json, "check")?;
    let mut session = Session::open(&file, !args.has("no-cache"), threads);
    if let Some(more) = args.value("also") {
        if args.value("expr").is_some() {
            return Err(UsageError("`--expr` replaces the file's statements and `--also` adds to them; give one of the two".into()));
        }
        session.append(more);
    }
    if !opts.solve.only.is_empty() {
        if sweep.is_some() || args.has("no-solve") {
            return Err(UsageError("--only solves one simulation of one design; drop --no-solve and the range".into()));
        }
        // a design that does not evaluate is reported by the run itself
        if let Ok(scene) = session.evaluate(&opts) {
            if let Some((name, have)) = opts.solve.unknown(&scene) {
                let hint = reopenscad_lang::diag::did_you_mean(name, have.iter().map(|s| s.as_str()));
                return Err(UsageError(format!("`--only {name}`: the design has no such simulation{hint}; it has {}", if have.is_empty() { "none".to_string() } else { have.join(", ") })));
            }
        }
    }
    let code = match sweep {
        Some((i, values)) => {
            let name = opts.overrides[i].0.clone();
            let range = opts.overrides[i].1.clone();
            run_sweep(&session, &mut opts, i, &name, &range, &values, json, args)
        }
        None => run_once(&session, &opts, json, args, profile.as_ref())?,
    };
    session.cache.trim();
    Ok(code)
}

/// `--printer NAME`: the profile, or an error that lists what there is.
pub(crate) fn choose_printer(name: &str) -> Result<Profile, UsageError> {
    let listed = |names: &[String], max: usize| {
        let mut l: Vec<String> = names.iter().take(max).map(|n| format!("  {n}")).collect();
        if names.len() > max {
            l.push(format!("  ... and {} more; `--printer list` shows all, or give more of the name", names.len() - max));
        }
        l.join("\n")
    };
    match printer::choose(name) {
        printer::Choice::One(p) => Ok(p),
        printer::Choice::NoSlicer => Err(UsageError("--printer reads the printer's real bed from an installed slicer, and none was found (looked for Bambu Studio, OrcaSlicer and PrusaSlicer profiles); install one, point REOPENSCAD_SLICER_DIRS at a profile folder, or give the bed by its size: --printer 256x256x256".into())),
        printer::Choice::Broken(why) => Err(UsageError(format!("the printer profile cannot be used: {why}"))),
        printer::Choice::Unclear(names, 0) => {
            // nothing has every word: show the ones that share a word, else the start of the list
            let words: Vec<String> = name.to_lowercase().split_whitespace().map(|w| w.to_string()).collect();
            let near: Vec<String> = names.iter().filter(|n| words.iter().any(|w| w.len() > 1 && n.to_lowercase().contains(w))).cloned().collect();
            let shown = if near.is_empty() { &names } else { &near };
            Err(UsageError(format!("no printer profile is called \"{name}\"; the installed slicers have {}:\n{}", report::plural(names.len(), "profile"), listed(shown, 30))))
        }
        printer::Choice::Unclear(names, _) => Err(UsageError(format!("\"{name}\" fits {}; say which:\n{}", report::plural(names.len(), "printer profile"), listed(&names, 30)))),
    }
}

/// The printer test of one run.
struct Printing {
    profile: Profile,
    fits: Vec<Fit>,
    /// What the slicer said, per unit, with `--slice`.
    sliced: Vec<(String, Sliced)>,
    /// Unsupported area per unit in print pose, where there is some.
    overhangs: Vec<(String, f64)>,
}

impl Printing {
    fn misses(&self) -> usize {
        self.fits.iter().filter(|f| !f.fits()).count() + self.sliced.iter().filter(|(n, s)| matches!(s, Sliced::Refused(_)) && self.fits.iter().any(|f| &f.name == n && f.fits())).count()
    }
    fn unknown(&self) -> usize {
        self.sliced.iter().filter(|(_, s)| matches!(s, Sliced::Unknown(_))).count()
    }
    fn ok(&self) -> bool {
        self.misses() == 0 && self.unknown() == 0
    }
    fn area_words(&self) -> String {
        let p = &self.profile;
        if p.nozzles.len() > 1 {
            format!("{}, the area every nozzle reaches", p.size_text())
        } else {
            p.size_text()
        }
    }
    fn lines(&self) -> Vec<String> {
        const AXIS: [&str; 3] = ["X", "Y", "Z"];
        let p = &self.profile;
        let mut out = Vec::new();
        for f in self.fits.iter().filter(|f| !f.fits()) {
            let over: Vec<String> = (0..3).filter(|k| f.room[*k] < 0.0).map(|k| format!("{} mm in {} is {} over {}", report::mm(f.size[k]), AXIS[k], report::mm(-f.room[k]), report::mm(f.size[k] + f.room[k]))).collect();
            let turned = if f.turn.abs() > 1e-9 && (f.turn - 180.0).abs() > 1e-9 { format!(", turned {}° about Z", report::mm(f.turn)) } else { String::new() };
            let one = if f.fits_one_nozzle { "; it fits the area of one nozzle only" } else { "" };
            out.push(format!("  fail  \"{}\" does not fit {}: {}{turned} ({}){one}", f.name, p.name, over.join(", "), self.area_words()));
        }
        for (name, s) in &self.sliced {
            match s {
                Sliced::Ok => {}
                Sliced::Refused(words) => out.push(format!("  fail  {} refused \"{name}\": {words}", p.slicer)),
                Sliced::Unknown(why) => out.push(format!("  unknown  \"{name}\" was not confirmed by slicing: {why}")),
            }
        }
        if let Some(t) = self.fits.iter().filter(|f| f.fits()).min_by(|a, b| a.tightest().0.total_cmp(&b.tightest().0)) {
            let (room, axis) = t.tightest();
            let sliced = if !self.sliced.is_empty() && self.sliced.iter().all(|(_, s)| *s == Sliced::Ok) { format!(", confirmed by {}", p.slicer) } else { String::new() };
            let all = if self.misses() == 0 { format!("{} fit", report::plural(self.fits.len(), "part")).replace("1 part fit", "1 part fits") } else { format!("{} of {} fit", self.fits.iter().filter(|f| f.fits()).count(), self.fits.len()) };
            let turned = if t.turn.abs() > 1e-9 && (t.turn - 180.0).abs() > 1e-9 { format!(" when turned {}° about Z", report::mm(t.turn)) } else { String::new() };
            out.push(format!("  printer  {} ({}): {all}; tightest \"{}\", {} mm to spare in {}{turned}{sliced}", p.name, self.area_words(), t.name, report::mm(room), AXIS[axis]));
        }
        for (what, z) in &p.conditional {
            out.push(format!("  note  with {what} on, the slicer also keeps clear of x {} to {}, y {} to {}", report::mm(z[0]), report::mm(z[2]), report::mm(z[1]), report::mm(z[3])));
        }
        for (name, area) in &self.overhangs {
            out.push(format!("  note  \"{name}\" has {} mm² of overhang in print pose (needs support, or another `print=`)", report::mm(*area)));
        }
        out
    }
    fn json(&self) -> Json {
        let p = &self.profile;
        let rect = |r: &printer::Rect| Json::nums(r);
        Json::obj()
            .with("name", Json::str(&p.name))
            .with("slicer", Json::str(&p.slicer))
            .with("profile", Json::str(p.file.to_string_lossy()))
            .with("bed", rect(&p.bed))
            .with("area", rect(&p.area))
            .with("height", Json::num(p.height))
            .with("nozzle_areas", Json::Arr(p.nozzles.iter().map(rect).collect()))
            .with("excluded", Json::Arr(p.excluded.iter().map(rect).collect()))
            .with("result", Json::str(if self.misses() > 0 { "fail" } else if self.unknown() > 0 { "unknown" } else { "pass" }))
            .with(
                "parts",
                Json::Arr(
                    self.fits
                        .iter()
                        .map(|f| {
                            let sliced = self.sliced.iter().find(|(n, _)| n == &f.name).map(|(_, s)| s);
                            Json::obj()
                                .with("name", Json::str(&f.name))
                                .with("fits", Json::Bool(f.fits()))
                                .with("size", Json::nums(&f.size))
                                .with("turn", Json::num(f.turn))
                                .with("room", Json::nums(&f.room))
                                .with("fits_one_nozzle", Json::Bool(f.fits_one_nozzle))
                                .with("overhang", Json::opt(self.overhangs.iter().find(|(n, _)| n == &f.name).map(|(_, a)| *a), Json::num))
                                .with(
                                    "sliced",
                                    match sliced {
                                        None => Json::Null,
                                        Some(Sliced::Ok) => Json::obj().with("result", Json::str("pass")).with("detail", Json::Null),
                                        Some(Sliced::Refused(w)) => Json::obj().with("result", Json::str("fail")).with("detail", Json::str(w)),
                                        Some(Sliced::Unknown(w)) => Json::obj().with("result", Json::str("unknown")).with("detail", Json::str(w)),
                                    },
                                )
                        })
                        .collect(),
                ),
            )
    }
}

fn test_printer(run: &Run, profile: &Profile, slice: bool, file: &str) -> Printing {
    let mut out = Printing { profile: profile.clone(), fits: Vec::new(), sliced: Vec::new(), overhangs: Vec::new() };
    let work = std::env::temp_dir().join(format!("reopenscad-slice-{}", std::process::id()));
    let _ = file;
    for unit in run.built.print_units() {
        let Some(mesh) = run.built.unit_print_mesh(&unit) else { continue };
        let fit = printer::fit(&unit.name, &mesh, profile);
        if slice {
            out.sliced.push((unit.name.clone(), printer::slice(profile, &unit.name, &mesh, &work)));
        }
        if let Ok(o) = reopenscad_analysis::overhang_with(&mesh, &crate::host::print_limits(run.scene.overhang, run.built.spans)) {
            if o.area > 0.05 {
                out.overhangs.push((unit.name.clone(), o.area));
            }
        }
        out.fits.push(fit);
    }
    let _ = std::fs::remove_dir_all(&work);
    out
}

fn run_once(session: &Session, opts: &crate::session::RunOptions, json: bool, args: &Args, profile: Option<&Profile>) -> Result<u8, UsageError> {
    let started = Instant::now();
    let file = &session.address.path;
    let run = match session.run(opts) {
        Ok(r) => r,
        Err(f) => return Ok(report_failure("check", file, &f, started.elapsed().as_secs_f64(), json)),
    };
    // names given on the command line must exist
    let mut parts: Vec<String> = args.values("part").iter().map(|s| s.to_string()).collect();
    parts.extend(session.address.part.clone());
    let parts = run.built.with_members(&parts);
    let seen = run.built.measured();
    for p in &parts {
        if seen.part_index(p).is_none() {
            let hint = reopenscad_lang::diag::did_you_mean(p, seen.parts.iter().map(|x| x.name.as_str()));
            return Err(UsageError(format!("the design has no part \"{p}\"{hint}")));
        }
    }
    let state = args.value("state");
    if let Some(s) = state {
        if run.built.state_index(s).is_none() {
            let hint = reopenscad_lang::diag::did_you_mean(s, run.built.states.iter().map(|x| x.name.as_str()));
            return Err(UsageError(format!("the design has no state \"{s}\"{hint}")));
        }
    }
    let printing = profile.map(|p| test_printer(&run, p, args.has("slice"), file));
    let printable = printing.as_ref().map_or(true, |p| p.ok());
    let code = if !run.timings.skipped.is_empty() || !run.errors.is_empty() {
        exit::BUILD
    } else if run.ok() && printable {
        exit::PASS
    } else {
        exit::CHECK
    };
    let open_comments = if session.address.rev.is_none() { super::comments::open_count(std::path::Path::new(file)) } else { 0 };
    // where the person sees it: an agent must not guess the address
    let shown = if session.address.rev.is_none() { crate::viewer::hub::shown(std::path::Path::new(file), None) } else { crate::viewer::hub::Shown::NoViewer };
    if json {
        use crate::viewer::hub::{open_command, Shown};
        let (running, link, command) = match &shown {
            Shown::At(url) => (true, Some(url.clone()), None),
            Shown::Not(port) => (true, None, Some(open_command(file, *port))),
            Shown::NoViewer => (false, None, Some(open_command(file, None))),
        };
        let viewer = Json::obj().with("running", Json::Bool(running)).with("open", Json::Bool(link.is_some())).with("link", Json::opt(link, Json::str)).with("command", Json::opt(command, Json::str));
        println!("{}", check_json(&run, file, code).with("viewer", viewer).with("open_comments", Json::int(open_comments)).with("printer", printing.as_ref().map_or(Json::Null, |p| p.json())));
    } else {
        let fit_words = match &printing {
            Some(p) if p.misses() > 0 => format!(", {} not fit {}", report::plural(p.misses(), "part").replace("1 part", "1 part does").replace("parts", "parts do"), p.profile.name),
            Some(p) if p.unknown() > 0 => format!(", {} not confirmed on {}", report::plural(p.unknown(), "part"), p.profile.name),
            Some(p) => format!(", fits {}", p.profile.name),
            None => String::new(),
        };
        println!("{}  {}{fit_words}, {}", if printable { report::verdict(&run) } else { "FAIL" }, report::summary(&run), report::seconds(started.elapsed().as_secs_f64().max(run.seconds)) + &report::solve_words(&run));
        report::note_activity(&run);
        let all = report::check_lines(&run, args.has("all") || args.has("verbose"));
        // a check and the lines under it stay together
        let mut groups: Vec<Vec<String>> = Vec::new();
        for l in all {
            match groups.last_mut() {
                Some(g) if l.starts_with("      ") => g.push(l),
                _ => groups.push(vec![l]),
            }
        }
        let total = groups.len();
        let here = |l: &String| match state {
            None => true,
            Some("assembled") => !l.contains(" in state \""),
            Some(s) => l.contains(&format!(" in state \"{s}\"")) || l.starts_with("  ..."),
        };
        let named = |l: &String| parts.is_empty() || parts.iter().any(|p| l.contains(&format!("\"{p}\"")));
        let groups: Vec<Vec<String>> = groups
            .into_iter()
            .filter_map(|g| {
                // the pairs of an overlaps() check: each has its parts and its state
                if g.iter().skip(1).any(|l| l.starts_with("        \"") && l.contains("\" overlaps \"")) {
                    let pairs: Vec<String> = g[1..].iter().filter(|l| here(l) && named(l)).cloned().collect();
                    return (!pairs.is_empty()).then(|| g[..1].iter().cloned().chain(pairs).collect());
                }
                here(&g[0]).then_some(g)
            })
            .collect();
        let hidden = total - groups.len();
        let shown: Vec<String> = groups.into_iter().flatten().collect();
        for l in &shown {
            println!("{l}");
        }
        if hidden > 0 {
            println!("  ... and {} not shown because of --part or --state", report::plural(hidden, "more problem"));
        }
        if let Some(p) = &printing {
            for l in p.lines() {
                println!("{l}");
            }
        }
        for p in &parts {
            let b = &seen.parts[seen.part_index(p).unwrap()];
            println!("{}", part_line(b));
        }
        // a piece's print pose was chosen for it, so say what that pose costs
        if printing.is_none() {
            for (name, area) in piece_overhangs(&run) {
                println!("  note  \"{name}\" has {} mm² of overhang in print pose (needs support, or `print=` in its split)", report::mm(area));
            }
        }
        // passing checks are not listed, but what the strength was asked for and rests on is
        // said every time: the setup nearest to its factor
        let strong = run.checks.iter().filter(|c| c.status == CheckStatus::Pass).filter_map(|c| c.solver.as_ref()).filter(|n| n.function == "safety" && n.factor.is_some());
        let share = |n: &crate::solving::SolverNote| n.value[0] / n.factor.unwrap_or(1.0);
        if let (false, Some(n)) = (args.has("all") || args.has("verbose"), strong.min_by(|a, b| share(a).total_cmp(&share(b)))) {
            let table = if n.calibrated { "" } else { "; table values, not calibrated to your prints (reopenscad guide materials)" };
            println!("  note  strength, an estimate: safety {} against factor {} in loads \"{}\" ({}){table}", n.shown, reopenscad_lang::fmt_num(n.factor.unwrap_or(0.0)), n.setup, n.lasting);
        }
        for (note, span) in run.built.body_notes() {
            println!("{}", report::located(format!("  note  {note}"), &run.scene.files.location(span)));
        }
        if open_comments > 0 {
            println!("  note  {}: reopenscad comments {}", report::plural(open_comments, "open comment"), report::file_name(file));
        }
    }
    print_diagnostics(&run.scene, &session.notices);
    for (note, span) in &run.built.split_notes {
        eprintln!("  note   {note}   {}", run.scene.files.location(*span));
    }
    if args.has("timings") {
        eprint!("{}", report::timings_text(&run));
    }
    if !json {
        use crate::viewer::hub::{open_command, Shown};
        match &shown {
            Shown::At(url) => println!("  viewer  {url}"),
            Shown::Not(port) => println!("  viewer  this file is not open in it, so no link shows it; run in the background: {}", open_command(file, *port)),
            Shown::NoViewer => {}
        }
    }
    // the verdict stays the last line: agents read the tail
    if let Some(l) = report::error_line(&run, code).filter(|_| !json) {
        println!("{l}");
    }
    Ok(code)
}

/// Unsupported area of each piece of a split part in print pose, where there is some.
fn piece_overhangs(run: &Run) -> Vec<(String, f64)> {
    run.built
        .print_units()
        .into_iter()
        .filter(|u| u.piece.is_some())
        .filter_map(|u| {
            let area = reopenscad_analysis::overhang_with(&run.built.unit_print_mesh(&u)?, &crate::host::print_limits(run.scene.overhang, run.built.spans)).ok()?.area;
            (area > 50.0).then_some((u.name, area))
        })
        .collect()
}

/// `  part  Lid: 80.0 × 50.0 × 6.0 mm, 9.3 cm³, 24 triangles`
pub fn part_line(p: &crate::build::BuiltPart) -> String {
    let size = match p.bounds {
        Some((lo, hi)) => format!("{} × {} × {} mm", report::mm(hi[0] - lo[0]), report::mm(hi[1] - lo[1]), report::mm(hi[2] - lo[2])),
        None => "empty".to_string(),
    };
    let amount = if p.mesh().is_some() { format!("{} cm³, {}", report::amount(p.volume / 1000.0), report::plural(p.triangles, "triangle")) } else { format!("{} mm², 2D", report::amount(p.area)) };
    format!("  part  {}: {size}, {amount}{}", p.name, if p.reference { ", ref" } else { "" })
}

fn check_json(run: &Run, file: &str, code: u8) -> Json {
    Json::obj()
        .with("command", Json::str("check"))
        .with("file", Json::str(file))
        .with("result", Json::str(if code == exit::PASS { "pass" } else if code == exit::CHECK { "fail" } else { "error" }))
        .with("exit_code", Json::int(code as usize))
        .with("seconds", Json::num(run.seconds))
        .with(
            "summary",
            Json::obj()
                .with("parts", Json::int(run.built.parts.len()))
                .with("checks", Json::int(run.checks.len()))
                .with("passed", Json::int(run.passed()))
                .with("failed", Json::int(run.failed()))
                .with("unknown", Json::int(run.unknown()))
                .with("not_run", Json::int(run.not_run().count())),
        )
        .with("parts", report::parts_json(run))
        .with("loads", report::loads_json(&run.scene))
        .with("flows", report::flows_json(&run.scene))
        .with("solves", report::solves_json(&run.solves, &run.flows))
        .with("assemblies", report::assemblies_json(&run.scene, Some(&run.built), &run.masses))
        .with("lightened", report::lightened_json(run))
        .with("safety", Json::num(run.scene.safety))
        .with("grid", Json::opt(run.scene.grid, Json::num))
        .with("states", Json::Arr(run.built.states.iter().map(|s| Json::str(&s.name)).collect()))
        .with("checks", report::checks_json(run))
        .with("errors", report::errors_json(run))
        .with("warnings", Json::Arr(report::warnings_of(&run.scene).iter().map(|w| Json::str(w.trim())).collect()))
        .with("echoes", report::echoes_json(&run.scene))
        .with("not_implemented", Json::Arr(run.timings.skipped.iter().map(|(op, n, loc)| Json::obj().with("op", Json::str(op)).with("uses", Json::int(*n)).with("location", Json::str(loc))).collect()))
        .with("timings", report::timings_json(run))
        .with("error", Json::Null)
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max - 1).collect();
        t.push('…');
        t
    }
}

#[allow(clippy::too_many_arguments)]
fn run_sweep(session: &Session, opts: &mut crate::session::RunOptions, index: usize, name: &str, range: &str, values: &[String], json: bool, args: &Args) -> u8 {
    let started = Instant::now();
    // one row per value: the run, or why it did not build
    let mut rows: Vec<(String, Result<Run, crate::session::Failure>)> = Vec::with_capacity(values.len());
    // The values share one cache, so what a value does not change is built once. A few run at
    // a time: each holds its own copy of the parts, so memory bounds how many.
    let lanes = values.len().min(std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: std::sync::Mutex<Vec<Option<Result<Run, crate::session::Failure>>>> = std::sync::Mutex::new(values.iter().map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..lanes {
            let (next, done, base) = (&next, &done, &*opts);
            s.spawn(move || loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(v) = values.get(k) else { break };
                let mut mine = base.clone();
                mine.overrides[index].1 = v.clone();
                let t = Instant::now();
                let r = session.run(&mine);
                if !json {
                    eprintln!("  {name} = {v}: {}", report::seconds(t.elapsed().as_secs_f64()));
                }
                done.lock().unwrap()[k] = Some(r);
            });
        }
    });
    for (v, r) in values.iter().zip(done.into_inner().unwrap()) {
        rows.push((v.clone(), r.expect("every value was run")));
    }
    let seconds = started.elapsed().as_secs_f64();
    let pass = rows.iter().filter(|r| r.1.as_ref().map_or(false, |r| r.ok())).count();
    let errors = rows.iter().filter(|r| r.1.as_ref().map_or(true, |r| !r.errors.is_empty())).count();
    let code = if errors > 0 {
        exit::BUILD
    } else if pass == rows.len() {
        exit::PASS
    } else {
        exit::CHECK
    };
    // the columns: every check message seen, in order
    let mut columns: Vec<String> = Vec::new();
    for (_, r) in &rows {
        if let Ok(r) = r {
            for c in &r.checks {
                if !columns.contains(&c.message) {
                    columns.push(c.message.clone());
                }
            }
        }
    }
    if json {
        let jrows: Vec<Json> = rows
            .iter()
            .map(|(v, r)| {
                let base = Json::obj().with("value", v.parse::<f64>().map(Json::num).unwrap_or(Json::str(v)));
                match r {
                    Ok(r) => base
                        .with("result", Json::str(if r.ok() { "pass" } else if r.errors.is_empty() { "fail" } else { "error" }))
                        .with("checks", report::checks_json(r))
                        .with("solves", report::solves_json(&r.solves, &r.flows))
                        .with("errors", report::errors_json(r))
                        .with("seconds", Json::num(r.seconds))
                        .with("error", Json::Null),
                    Err(f) => base.with("result", Json::str("error")).with("checks", Json::Arr(vec![])).with("errors", Json::Arr(vec![])).with("seconds", Json::Null).with("error", report::failure_json(f)),
                }
            })
            .collect();
        let j = Json::obj()
            .with("command", Json::str("check"))
            .with("file", Json::str(&session.address.path))
            .with("result", Json::str(if code == exit::PASS { "pass" } else if code == exit::CHECK { "fail" } else { "error" }))
            .with("exit_code", Json::int(code as usize))
            .with("seconds", Json::num(seconds))
            .with("sweep", Json::obj().with("name", Json::str(name)).with("range", Json::str(range)).with("values", Json::int(rows.len())).with("passed", Json::int(pass)))
            .with("rows", Json::Arr(jrows));
        println!("{j}");
        return code;
    }
    let verdict = if code == exit::PASS { "PASS" } else if code == exit::CHECK { "FAIL" } else { "ERROR" };
    let mut head = format!("{verdict}  {name} = {range}: {pass} of {} pass", report::plural(rows.len(), "value"));
    if errors > 0 {
        head.push_str(&format!(", {errors} did not build or solve"));
    }
    println!("{head}, {}", report::seconds(seconds));
    // signed margin text: + passes, - fails
    let signed = |c: &crate::session::CheckResult| -> String {
        match report::margin(c.status, &c.detail) {
            // a margin too small to print is not "-0"
            Some(m) if m == 0.0 || report::amount(m.abs()) == "0" => if c.status == CheckStatus::Pass { "+0".to_string() } else { "fail".to_string() },
            Some(m) => {
                let t = report::amount(m.abs());
                if c.status == CheckStatus::Pass { format!("+{t}") } else { format!("-{t}") }
            }
            None => report::status_word(c.status).to_string(),
        }
    };
    let print_table = |table: &[Vec<String>]| {
        let widths: Vec<usize> = (0..table[0].len()).map(|c| table.iter().map(|r| r[c].chars().count()).max().unwrap_or(0)).collect();
        for row in table {
            let cells: Vec<String> = row.iter().enumerate().map(|(i, c)| format!("{c:<w$}", w = widths[i])).collect();
            println!("  {}", cells.join("  ").trim_end());
        }
    };
    // one row per value: the result, what fails, and the check nearest to flipping
    let solved = rows.iter().any(|(_, r)| r.as_ref().map_or(false, |r| !r.solves.is_empty() || !r.flows.is_empty()));
    let mut table: Vec<Vec<String>> = vec![vec![name.to_string(), "result".into(), "failing".into(), "unknown".into(), "tightest".into(), "check".into()]];
    if solved {
        table[0].insert(4, "solve s".into());
    }
    let mut notes: Vec<String> = Vec::new();
    for (v, r) in &rows {
        match r {
            Ok(r) => {
                let tight = r.checks.iter().filter_map(|c| report::margin(c.status, &c.detail).map(|m| (m, c))).min_by(|a, b| a.0.total_cmp(&b.0));
                table.push(vec![
                    v.clone(),
                    if r.ok() { "pass" } else if r.errors.is_empty() { "FAIL" } else { "ERROR" }.to_string(),
                    r.failed().to_string(),
                    r.unknown().to_string(),
                    tight.map_or("-".to_string(), |(_, c)| signed(c)),
                    tight.map_or(String::new(), |(_, c)| clip(&c.message, 60)),
                ]);
                if solved {
                    let t = if r.solves.iter().all(|s| s.cached) && r.flows.iter().all(|s| s.cached) { "stored".to_string() } else { format!("{:.1}", r.timings.solve) };
                    table.last_mut().unwrap().insert(4, t);
                }
            }
            Err(f) => {
                table.push(vec![v.clone(), "ERROR".into(), "-".into(), "-".into(), "-".into(), String::new()]);
                if solved {
                    table.last_mut().unwrap().insert(4, "-".into());
                }
                notes.push(format!("  {name} = {v}:{}", report::failure_lines(f)[0].trim_start_matches("  error").trim_end()));
            }
        }
    }
    print_table(&table);
    // only the checks worth reading: those that fail somewhere or change across the values
    let status_of = |r: &Run, col: &str| r.checks.iter().find(|c| c.message == col).map(|c| c.status);
    let good: Vec<&Run> = rows.iter().filter_map(|r| r.1.as_ref().ok()).collect();
    let telling: Vec<&String> = columns
        .iter()
        .filter(|col| {
            let seen: Vec<Option<CheckStatus>> = good.iter().map(|r| status_of(r, col)).collect();
            seen.iter().any(|s| *s != Some(CheckStatus::Pass)) || seen.windows(2).any(|w| w[0] != w[1])
        })
        .collect();
    if !telling.is_empty() {
        println!("  checks that fail or change ({} of {}); columns are {name}; + passes by, - fails by:", telling.len(), columns.len());
        let mut table: Vec<Vec<String>> = vec![std::iter::once(String::new()).chain(rows.iter().map(|r| r.0.clone())).collect()];
        for col in &telling {
            let mut line = vec![clip(col, 60)];
            for (_, r) in &rows {
                line.push(match r {
                    Ok(r) => r.checks.iter().find(|c| c.message == **col).map_or("-".to_string(), &signed),
                    Err(_) => "ERROR".to_string(),
                });
            }
            table.push(line);
        }
        print_table(&table);
    } else if !columns.is_empty() {
        println!("  every one of the {} passes at every value; --json has each margin", report::plural(columns.len(), "check"));
    }
    // what the solver read at each value: this is where a grid shows whether it is fine enough
    let read: Vec<&String> = columns.iter().filter(|col| good.iter().any(|r| r.checks.iter().any(|c| c.message == **col && c.solver.is_some()))).collect();
    if !read.is_empty() {
        println!("  solved values; columns are {name}:");
        let mut table: Vec<Vec<String>> = vec![std::iter::once(String::new()).chain(rows.iter().map(|r| r.0.clone())).collect()];
        for col in read {
            let cell = |r: &Result<Run, crate::session::Failure>| -> String {
                let note = r.as_ref().ok().and_then(|r| r.checks.iter().find(|c| c.message == *col)).and_then(|c| c.solver.as_ref());
                note.map_or("-".to_string(), |n| n.shown.clone())
            };
            table.push(std::iter::once(clip(col, 60)).chain(rows.iter().map(|(_, r)| cell(r))).collect());
        }
        print_table(&table);
    }
    // a range starts none of these: each value is a run of its own
    for f in good.first().map_or(&[][..], |r| &r.flows) {
        let left: Vec<_> = good.iter().flat_map(|r| r.not_run()).filter(|x| x.name == f.name).collect();
        if let Some(first) = left.first() {
            println!("  note  flow \"{}\" is manual=true and was not run at {} of {}; one at a time: {}", f.name, left.len(), report::plural(rows.len(), "value"), first.command);
        }
    }
    for n in report::shorten(notes, 10, "errors") {
        println!("{n}");
    }
    if let Some((_, Ok(last))) = rows.last() {
        print_diagnostics(&last.scene, &session.notices);
        if args.has("timings") {
            eprint!("{}", report::timings_text(last));
        }
    }
    code
}
