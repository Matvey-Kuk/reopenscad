//! `lighten()`: the lighter shape takes the place of the part, and nothing about the part is
//! known before it is there. The engine's own results are tested in crates/lighten.

mod common;
#[path = "common/fake.rs"]
mod fake;
use common::*;

/// Not a test of its own: `fake::fake` starts this program again to run here.
#[test]
fn canned_engine() {
    fake::enter();
}

const ARM: &str = include_str!("../../../designs/solver-examples/lightened-arm.reopenscad");

/// The design with a coarse grid and thick members: seconds instead of minutes.
fn quick() -> String {
    let t = ARM.replace("thin = 4;", "thin = 5;").replace("cell = 1;", "cell = 1.6;\n$grid = 1.6;");
    assert!(t.contains("thin = 5;") && t.contains("cell = 1.6;"));
    t
}

#[test]
fn before_it_is_solved_nothing_about_the_part_is_known() {
    let d = Dir::new("lighten-pending");
    let f = d.write("a.reopenscad", &quick());
    let o = run(&["check", &f, "--no-solve", "--json"]);
    assert_eq!(o.code, 1, "{}", o.show());
    let i = o.stdout.find("\"lightened\":[").unwrap();
    assert_eq!(json_str(&o.stdout[i..], "status").as_deref(), Some("not_simulated"));
    assert_eq!(json_str(&o.stdout[i..], "missing").as_deref(), Some("never"));
    let o = run(&["check", &f, "--no-solve"]);
    assert!(o.stdout.contains("\"Arm\" is not lightened yet") && !o.stdout.contains("  fail"), "{}", o.show());
    assert!(o.stdout.matches("`reopenscad check` solves it").count() <= 2 && o.stdout.contains("for the same reason: \""), "told once: {}", o.show());
    let o = run(&["measure", &f, "volume(\"Arm\")", "--no-solve"]);
    assert!(o.show().contains("not lightened yet"), "{}", o.show());
    // the other part is what it is
    let o = run(&["measure", &f, "volume(\"Lamp\")", "--no-solve"]);
    assert_eq!(o.code, 0, "{}", o.show());
}

#[test]
fn the_lighter_shape_is_the_part_everywhere() {
    let d = Dir::new("lighten-run");
    let f = d.write("a.reopenscad", &quick());
    let o = run(&["check", &f, "--json"]);
    let i = o.stdout.find("\"lightened\":[").unwrap_or_else(|| panic!("{}", o.show()));
    let j = &o.stdout[i..];
    assert_eq!(json_str(j, "status").as_deref(), Some("solved"), "{}", o.show());
    let kept = json_num(j, "kept").unwrap();
    // walls against the outside are thickened to the minimum: up to 5 % of the envelope on top of the target
    assert!(kept > 0.48 && kept < 0.555, "kept {kept}");
    // stored: a second run solves nothing, and measures the lighter shape
    let o = run(&["measure", &f, "volume(\"Arm\")", "--no-solve"]);
    let v = o.answer().split_whitespace().find_map(|w| w.parse::<f64>().ok()).unwrap_or_else(|| panic!("{}", o.show())) / (60.0 * 12.0 * 24.0);
    assert!((v - kept).abs() < 0.005, "{v} {kept}");
    let o = run(&["measure", &f, "saved(\"Arm\")", "--no-solve"]);
    assert_eq!(o.code, 0, "{}", o.show());
    // the thinnest member has both ends, on the surface of the lighter shape
    let o = run(&["measure", &f, "thinnest(\"Arm\")", "--no-solve", "--json"]);
    let j = reopenscad::json::Json::parse(o.stdout.trim()).unwrap();
    let v = &j.get("values").unwrap().as_arr().unwrap()[0];
    let marks = v.get("marks").unwrap().as_arr().unwrap();
    let stick: Vec<_> = marks.iter().filter_map(|m| Some((m.get("at")?.as_vec3()?, m.get("to")?.as_vec3()?))).collect();
    assert_eq!((marks.len(), stick.len()), (3, 1), "{}", o.show());
    let long = (0..3).map(|k| (stick[0].0[k] - stick[0].1[k]).powi(2)).sum::<f64>().sqrt();
    let off = (long - v.get("value").unwrap().as_f64().unwrap()).abs();
    let said = marks[0].get("label").unwrap().as_str().unwrap();
    // the solver reads the wall off its cubes; where the surfaces say otherwise the label does too
    assert_eq!(said == "thinnest member", off <= 1.6, "{}", o.show());
    assert!(said == "thinnest member" || said.starts_with("thinnest by the solver's cubes; the plastic here measures "), "{said}");
    // a block that is kept is all there, and exports carry the shape
    let o = run(&["measure", &f, "density(\"Arm\", in=[[41, -5, 11], [43, 5, 13]])", "--no-solve"]);
    assert!(o.answer().contains('1'), "{}", o.show());
    let o = run(&["export", &f, "--part", "Arm", "--force", "--no-solve", "-o", &d.path("arm.stl")]);
    assert!(o.code == 0 && !o.stdout.contains(" 12 triangles"), "{}", o.show());
    // drawing over the same shape starts from the stored one
    let g = d.write("over.reopenscad", &drawn());
    let o = run(&["measure", &g, "volume(\"Arm, suggested\")", "--no-solve"]);
    assert!(o.code == 0 && !o.show().contains("unknown"), "{}", o.show());
    // another load is another shape: unknown again
    let g = d.write("a.reopenscad", &quick().replace("-30]", "-31]"));
    let o = run(&["check", &g, "--no-solve", "--json"]);
    let i = o.stdout.find("\"lightened\":[").unwrap();
    assert_eq!(json_str(&o.stdout[i..], "missing").as_deref(), Some("changed"), "{}", o.show());
}

#[test]
fn a_suggestion_changes_nothing() {
    let d = Dir::new("lighten-suggest");
    let f = d.write("a.reopenscad", &quick().replace("to=0.5,", "to=0.5, suggest=true,"));
    let o = run(&["measure", &f, "volume(\"Arm\")", "--no-solve"]);
    assert!(o.answer().contains("17280"), "{}", o.show());
}

#[test]
fn mistakes_are_named() {
    let d = Dir::new("lighten-wrong");
    for (from, to, say) in [
        ("lighten(\"Arm\", setup=\"lamp\"", "lighten(\"Arm\", setup=\"lam\"", "did you mean"),
        ("to=0.5,", "to=50,", "between 0 and 1"),
        ("lighten(\"Arm\"", "lighten(\"Lamp\"", "nothing to lighten"),
        ("    keep() ", "    ", "not under within(), keep() or clear()"),
        ("loads(\"lamp\"", "loads(\"lighten Arm\"", "lam"),
        ("show=\"growing\"", "show=\"stress\"", "of that it can show"),
    ] {
        let t = quick().replace(from, to);
        assert_ne!(t, quick(), "{from}");
        let f = d.write("a.reopenscad", &t);
        let o = run(&["check", &f, "--no-solve"]);
        assert!(o.code == 2 && o.show().contains(say), "{to}: {}", o.show());
    }
}

#[test]
fn only_the_named_simulation_is_solved() {
    let d = Dir::new("lighten-only");
    let more = "\npart(\"Peg\") translate([100, 0, 0]) cube([6, 6, 24]);\nloads(\"peg\", lasting=\"short\") { fix(\"Peg\", in=[[100, 0, 0], [106, 6, 0]]); force(\"Peg\", [2, 0, 0], in=[[100, 0, 22], [106, 6, 24]]); }\ncheck(safety(\"Peg\", setup=\"peg\") >= 0.01, \"peg holds\");\n";
    let f = d.write("a.reopenscad", &(quick() + more));
    let o = run(&["check", &f, "--only", "pegg"]);
    assert!(o.code == 3 && o.show().contains("did you mean") && o.show().contains("lighten Arm"), "{}", o.show());
    let o = run(&["check", &f, "--only", "peg"]);
    assert!(o.code == 1 && o.stdout.contains("safety") && o.stdout.contains("\"Arm\" is not lightened yet") && !o.show().contains("solve  lighten"), "{}", o.show());
    // the strength of the arm is that of the lighter shape: its lightening comes along
    let o = run(&["check", &f, "--only", "lamp"]);
    assert!(o.show().contains("solve  lighten \"Arm\"") && !o.stdout.contains("not lightened yet"), "{}", o.show());
}

/// Trying settings is fast because the strength of the new shape is left for later.
#[test]
fn a_lightening_named_alone_solves_no_strength() {
    let d = Dir::new("lighten-alone");
    let f = d.write("a.reopenscad", &quick());
    for _ in 0..2 {
        // the second time from the store
        let o = run(&["check", &f, "--only", "lighten Arm"]);
        assert!(o.stdout.contains("\"Arm\" lightened") && !o.show().contains("solve  \"lamp\"") && o.stdout.contains("not solved"), "{}", o.show());
        assert_eq!(o.stderr.lines().filter(|l| l.starts_with("solve") && !l.contains("lighten")).count(), 0, "{}", o.show());
    }
}

/// After an update of the solver the shape it made before is still shown, and proves nothing.
#[test]
fn a_shape_of_another_version_is_shown_out_of_date() {
    let d = Dir::new("lighten-version");
    let f = d.write("a.reopenscad", &quick());
    let o = run(&["check", &f, "--only", "lighten Arm"]);
    assert!(o.stdout.contains("\"Arm\" lightened"), "{}", o.show());
    let cache = std::path::PathBuf::from(d.path(".cache"));
    let note = std::fs::read_dir(cache.join("solved")).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "txt")).unwrap();
    let text = std::fs::read_to_string(&note).unwrap();
    let mut lines = text.lines();
    let (id, file, asked) = (lines.next().unwrap(), lines.next().unwrap(), lines.next().unwrap());
    let (dir, name) = file.split_once('/').unwrap();
    std::fs::rename(cache.join("lightened").join(dir), cache.join("lightened/older")).unwrap();
    std::fs::write(&note, format!("lighten-older\nolder/{name}\n{asked}\n")).unwrap();
    assert!(id.starts_with("lighten-"));

    let o = run(&["check", &f, "--no-solve"]);
    assert!(o.code == 1 && o.stdout.contains("\"Arm\" is out of date: the stored result is from another solver version (lighten-older)") && !o.stdout.contains("not lightened yet") && !o.stdout.contains("  fail"), "{}", o.show());
    let o = run(&["measure", &f, "volume(\"Arm\")", "--no-solve"]);
    assert!(o.show().contains("out of date"), "no number comes from it: {}", o.show());
    let o = run(&["check", &f, "--no-solve", "--json"]);
    let j = &o.stdout[o.stdout.find("\"lightened\":[").unwrap()..];
    assert!(json_str(j, "missing").as_deref() == Some("version") && j.contains("\"old_shape\":true") && json_str(j, "status").as_deref() == Some("not_simulated"), "{}", o.show());
    let o = run(&["render", &f, "--part", "Arm", "--no-solve", "-o", &d.path("a.png")]);
    assert!(o.code == 0 && o.show().contains("shows it as that version made it"), "{}", o.show());
    let o = run(&["export", &f, "--part", "Arm", "--no-solve", "--force", "-o", &d.path("a.stl")]);
    assert!(o.code == 0 && o.show().contains("holds it as that version made it") && !o.stdout.contains(" 12 triangles"), "{}", o.show());
    // another design is not shown with that shape
    let g = d.write("a.reopenscad", &quick().replace("-30]", "-31]"));
    let o = run(&["check", &g, "--no-solve"]);
    assert!(o.stdout.contains("not lightened yet") && !o.stdout.contains("out of date"), "{}", o.show());
}

/// The same arm drawn by hand over what the solver suggests for the block.
fn drawn() -> String {
    let t = quick()
        .replace("translate([0, -6, 0]) cube([60, 12, 24]);", "blend(r=3) {\n    translate([0, -6, 0]) cube([3, 12, 24]);\n    strut([[0, 0, 21], [30, 0, 21], [58, 0, 21]], d=6, wide=12, across=[0, 1, 0]);\n    strut([[0, 0, 3], [25, 0, 8], [54, 0, 20]], d=6, wide=12, across=[0, 1, 0]);\n}")
        .replace("    keep() ", "    within() translate([0, -6, 0]) cube([60, 12, 24]);\n    keep() ");
    assert!(t.contains("within()") && t.contains("blend"));
    let checks = t.find("check(saved").unwrap();
    let end = t.find("animation(").unwrap();
    format!("{}check(covers(\"Arm\") >= 0.5, \"follows\");\ncheck(mass(\"Arm\") <= 1.5 * mass(\"Arm, suggested\"), \"about as light\");\ncheck(excess(\"Arm\") <= 0.5, \"little beside\");\n", &t[..checks].replace(&t[end..], ""))
}

/// The copy of a setup on the suggested shape is only to compare with: where it cannot run that is
/// a note, and no error of the design.
#[test]
fn a_comparison_that_cannot_run_is_a_note() {
    let d = Dir::new("lighten-compare");
    let f = d.write("a.reopenscad", &format!("{}check(safety(\"Arm\", setup=\"lamp\") >= 2, \"holds\");\n", drawn()));
    let o = fake::fake(&["check", &f], "unknown=out_of_ideas");
    assert!(o.code == 1 && o.answer().starts_with("FAIL") && !o.stdout.contains("  error  ") && !o.stdout.contains("ERROR"), "{}", o.show());
    assert!(o.stdout.contains("  note  \"Arm, suggested\" has no strength to compare with, and no check asks for it: out of ideas"), "{}", o.show());
    // a check that reads it is unknown, and the note is not needed
    let f = d.write("b.reopenscad", &format!("{}check(safety(\"Arm\", setup=\"lamp\") >= 2, \"holds\");\ncheck(safety(\"Arm, suggested\", setup=\"lamp, suggested\") >= 2, \"theirs\");\n", drawn()));
    let o = fake::fake(&["check", &f], "unknown=out_of_ideas");
    assert!(o.code == 1 && !o.stdout.contains("no strength to compare with"), "{}", o.show());
}

#[test]
fn a_part_is_drawn_over_the_suggestion() {
    let d = Dir::new("lighten-over");
    let f = d.write("a.reopenscad", &drawn());
    // not there yet: the drawn part is itself, only what needs the suggestion waits
    let o = run(&["measure", &f, "volume(\"Arm\")", "--no-solve"]);
    assert_eq!(o.code, 0, "{}", o.show());
    let o = run(&["measure", &f, "thinnest(\"Arm\")", "--no-solve"]);
    let thin: f64 = o.answer().split('=').last().unwrap().trim().split(' ').next().unwrap().parse().unwrap_or_else(|_| panic!("{}", o.show()));
    assert!(thin > 2.0 && thin < 7.0, "the plate is 3 thick, the struts 6: {thin}");
    let o = run(&["measure", &f, "covers(\"Arm\")", "--no-solve"]);
    assert!(o.show().contains("unknown"), "{}", o.show());
    let o = run(&["check", &f, "--json"]);
    let i = o.stdout.find("\"lightened\":[").unwrap_or_else(|| panic!("{}", o.show()));
    assert_eq!(json_str(&o.stdout[i..], "mode").as_deref(), Some("over"), "{}", o.show());
    assert_eq!(json_str(&o.stdout[i..], "over").as_deref(), Some("Arm"));
    assert_eq!(json_str(&o.stdout[i..], "part").as_deref(), Some("Arm, suggested"));
    let o = run(&["check", &f, "--no-solve"]);
    assert_eq!(o.code, 0, "{}", o.show());
    // the suggestion in words, and the drawn part against it
    let o = run(&["members", &f, "--code", "--cut", "x=30", "--no-solve"]);
    for say in ["MEMBERS  \"Arm, suggested\"", "member 1 to", "removed", "cut x=30:", "strut([[", "\"Arm, suggested\", printed with its ", "needs supports in print pose:", "DRAWN  \"Arm\" against it", "% of the suggested plastic", "safety under \"lamp\"", "--over \"Arm\""] {
        assert!(o.stdout.contains(say), "{say}: {}", o.show());
    }
    let o = run(&["members", &f, "--json", "--no-solve"]);
    assert!(json_num(&o.stdout, "covers").is_some_and(|c| c > 0.5) && o.stdout.contains("\"code\":\"strut("), "{}", o.show());
    // pictures: the ghost under it, and the map
    let o = run(&["render", &f, "--over", "Arm", "-o", &d.path("a.png")]);
    assert!(o.code == 0 && o.stdout.contains("2 parts"), "{}", o.show());
    let o = run(&["render", &f, "--over", "Arm", "--diff", "-o", &d.path("b.png")]);
    assert_eq!(o.code, 0, "{}", o.show());
    // the suggestion is never exported, unless it is asked for
    let o = run(&["export", &f, "--force", "--no-solve", "-o", &d.path("out")]);
    assert!(!o.show().contains("suggested"), "{}", o.show());
}

#[test]
fn mistakes_with_a_drawn_part_are_named() {
    let d = Dir::new("lighten-over-wrong");
    for (from, to, say) in [
        ("to=0.5,", "to=0.5, suggest=true,", "suggest=true says nothing more"),
        ("    within() ", "    within() cube(1);\n    within() ", "two within()"),
        ("part(\"Lamp\"", "part(\"Arm, suggested\") cube(1);\npart(\"Lamp\"", "rename this part"),
        ("covers(\"Arm\")", "covers(\"Lamp\")", "has a within()"),
        ("covers(\"Arm\")", "saved(\"Arm\")", "drawn by hand"),
    ] {
        let t = drawn().replacen(from, to, 1);
        assert_ne!(t, drawn(), "{from}");
        let f = d.write("a.reopenscad", &t);
        let o = run(&["check", &f, "--no-solve"]);
        assert!(o.code == 2 && o.show().contains(say), "{to}: {}", o.show());
    }
    let f = d.write("a.reopenscad", &quick());
    let o = run(&["render", &f, "--over", "Arm", "-o", &d.path("a.png")]);
    assert!(o.code == 3 && o.show().contains("within()"), "{}", o.show());
}

#[test]
fn any_part_can_be_described() {
    let d = Dir::new("members");
    let f = d.write("a.reopenscad", "part(\"Y\") union() {\n  strut([[0, 0, 0], [30, 0, 10]], d=5);\n  strut([[30, 0, 10], [60, 0, 0]], d=7);\n  strut([[30, 0, 10], [30, 0, 50]], d=4, wide=12, across=[0, 1, 0]);\n}\n");
    let o = run(&["members", &f, "--part", "Y"]);
    assert!(o.stdout.contains("4 nodes, 3 members") && o.stdout.contains("bar 5 mm thick") && o.stdout.contains("rib 4 mm thick, 12 ") && o.stdout.contains("[30, 0, 50]"), "{}", o.show());
    assert_eq!(run(&["members", &f]).stdout, o.stdout, "the only part needs no name");
    let f = d.write("b.reopenscad", "part(\"A\") cube(5);\npart(\"B\") translate([9, 0, 0]) cube(5);\n");
    let o = run(&["members", &f]);
    assert!(o.code == 3 && o.show().contains("--part"), "{}", o.show());
}

/// `--solve-limit` is the time of the whole lightening, however many setups it has, also when it
/// is what one solve gets anyway. Left out, every setup adds half an hour.
#[test]
fn a_limit_is_for_all_setups_together() {
    let d = Dir::new("lighten-whole");
    let two = quick().replace("lighten(\"Arm\", setup=\"lamp\"", "loads(\"tilt\", lasting=\"short\") {\n    fix(\"Arm\", in=[[0, -6, 0], [1, 6, 24]]);\n    force(\"Arm\", [0, 5, -10], in=[[55, -6, 20], [60, 6, 24]]);\n}\nlighten(\"Arm\", setup=[\"lamp\", \"tilt\"]").replace("cell = 1.6;", "cell = 0.8;");
    let f = d.write("a.reopenscad", &two);
    let o = run(&["check", &f, "--only", "lighten Arm", "--solve-limit", "2"]);
    assert!(o.stderr.contains(" 2 setups,") && o.stderr.contains("and after 2 s at the latest"), "{}", o.show());
    assert!(o.stdout.contains("lightening stopped after 2 s"), "{}", o.show());
    let latest = |args: &[&str]| {
        let mut p = std::process::Command::new(bin()).args(args).env("XDG_CACHE_HOME", no_viewer()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        let line = std::io::BufRead::lines(std::io::BufReader::new(p.stderr.take().unwrap())).map_while(Result::ok).find(|l| l.contains("at the latest"));
        let _ = p.kill();
        let _ = p.wait();
        line.unwrap_or_default()
    };
    let t = latest(&["check", &f, "--only", "lighten Arm", "--solve-limit", "600"]);
    assert!(t.contains("and after 9 min at the latest"), "{t}");
    let t = latest(&["check", &f, "--only", "lighten Arm"]);
    assert!(t.contains("and after 54 min at the latest"), "{t}");
}

/// `max=`: another search, another result, and a `to` that cannot stay under it is told with the
/// largest one that can.
#[test]
fn a_thickest_member_is_asked_measured_and_told() {
    let d = Dir::new("lighten-max");
    let text = quick().replace("min=thin,", "min=thin, max=10,");
    assert_ne!(text, quick());
    let f = d.write("a.reopenscad", &text);
    // a shape without the rule does not answer for one with it
    let g = d.write("b.reopenscad", &quick());
    assert_eq!(run(&["check", &g, "--only", "lighten Arm"]).stdout.matches("struts of").count(), 0);
    assert!(run(&["check", &f, "--no-solve"]).stdout.contains("not lightened yet"));
    let o = run(&["check", &f, "--only", "lighten Arm"]);
    assert!(o.stderr.contains("with max= the search takes smaller steps") && o.stderr.contains("the largest `to` that works with it is about 0.15 (min=5)"), "{}", o.show());
    assert!(o.stdout.contains(", struts of 5 to 10 mm asked, the thickest measures "), "{}", o.show());
    assert!(o.stdout.contains("warning  lighten \"Arm\": max=10 is struts only") && o.stdout.contains("to=0.5 asks for more"), "{}", o.show());
    let o = run(&["check", &f, "--no-solve", "--json"]);
    let j = &o.stdout[o.stdout.find("\"lightened\":[").unwrap()..];
    assert_eq!(json_num(j, "max"), Some(10.0));
    assert!(json_num(j, "thickest").is_some_and(|t| t > 3.0 && t < 24.0) && json_num(j, "most_kept").is_some_and(|m| (m - 0.152).abs() < 0.001), "{}", o.show());
}

/// Near the limit the design so far becomes the shape, and a longer run goes on from there.
#[test]
fn a_limit_still_gives_a_shape() {
    let d = Dir::new("lighten-early");
    let text = quick().replace("cell = 1.6;", "cell = 0.8;");
    assert_ne!(text, quick());
    let f = d.write("a.reopenscad", &text);
    // slow machines need a few tries to get through the first rounds
    let o = (0..6).map(|_| run(&["check", &f, "--only", "lighten Arm", "--solve-limit", "20"])).find(|o| !o.show().contains("lightening stopped after")).expect("a shape");
    assert!(o.show().contains("the time limit is near") && o.stdout.contains("stopped early at round") && o.stdout.contains("goes on from there"), "{}", o.show());
    // one number of rounds, whoever tells it
    let word = |t: &str, after: &str| t.split(after).nth(1).and_then(|t| t.split_whitespace().next()).map(|w| w.trim_matches(',').to_string());
    let done = o.stderr.lines().find(|l| l.contains(": done in")).and_then(|l| l.split(" rounds").next()).and_then(|l| l.split_whitespace().last()).map(|w| w.to_string());
    assert_eq!(word(&o.stdout, "stopped early at round "), done, "{}", o.show());
    let rounds = done.clone();
    let o = run(&["check", &f, "--no-solve", "--json"]);
    let i = o.stdout.find("\"lightened\":[").unwrap();
    assert_eq!(json_num(&o.stdout[i..], "iterations").map(|n| n.to_string()), rounds);
    assert!(json_str(&o.stdout[i..], "status").as_deref() == Some("solved") && o.stdout[i..].contains("\"early\":true") && o.stdout[i..].contains("stopped early"), "{}", o.show());
    // the next run goes on, and counts the rounds of both
    let o = run(&["check", &f, "--only", "lighten Arm", "--solve-limit", "20"]);
    let done = |o: &Out| o.stderr.lines().find(|l| l.contains(": done in")).and_then(|l| l.split(" rounds").next()).and_then(|l| l.split_whitespace().last()).and_then(|w| w.parse::<f64>().ok());
    if let Some(all) = done(&o) {
        assert!(all > rounds.unwrap().parse::<f64>().unwrap(), "{}", o.show());
        let j = run(&["check", &f, "--no-solve", "--json"]);
        assert_eq!(json_num(&j.stdout[j.stdout.find("\"lightened\":[").unwrap()..], "iterations"), Some(all));
        assert!(!o.stdout.contains("stopped early at round") || o.stdout.contains(&format!("stopped early at round {all} ")), "{}", o.show());
    }
    // the shape is an ordinary one for everything else
    let o = run(&["measure", &f, "saved(\"Arm\")", "--no-solve"]);
    assert!(o.code == 0 && !o.show().contains("unknown"), "{}", o.show());
}

/// The bracket drawn over the solver's shape, on coarse grids: everything but the strength.
#[test]
fn the_drawn_example_is_whole() {
    let d = Dir::new("lighten-bracket");
    let f = d.write("a.reopenscad", include_str!("../../../designs/solver-examples/drawn-bracket.reopenscad"));
    let o = run(&["check", &f, "--no-solve", "--all"]);
    assert!(o.code == 1 && !o.stdout.contains("  fail"), "only the solves are missing: {}", o.show());
    for say in ["one piece", "nothing overlaps", "no wall thinner", "without supports"] {
        let l = o.stdout.lines().find(|l| l.contains(say)).unwrap_or_else(|| panic!("{say}: {}", o.show()));
        assert!(l.trim_start().starts_with("pass"), "{say}: {}", o.show());
    }
}

/// Ribs with soft edges and a waist, a boss on its side and the roundings between them hang in the
/// air. Nothing changes the part: the check says which part, how it lies, and where, and whoever
/// draws it draws it again.
#[test]
fn a_part_that_needs_supports_says_where() {
    let d = Dir::new("lighten-bed");
    let design = |body: &str, limit: &str| format!("{limit}part(\"Y\", print=[90, 0, 0]) {body}\ncheck(overhang(\"Y\") == 0, \"prints without supports\");\n");
    let round = "blend(r=5) {\n  rotate([0, 90, 0]) cylinder(h=11, d=16, r=1);\n  strut([[5, 0, 0], [30, 0, 8], [60, 0, 10]], d=7, wide=[16, 11, 14], across=[0, 1, 0], edge=2);\n  strut([[28, 0, 7], [45, 0, -10], [60, 0, -20]], d=6, wide=10, across=[0, 1, 0]);\n}";
    let f = d.write("a.reopenscad", &design(round, ""));
    let o = run(&["check", &f]);
    assert_eq!(o.code, 1, "{}", o.show());
    let i = o.stdout.lines().position(|l| l.contains("fail  prints without supports")).unwrap_or_else(|| panic!("{}", o.show()));
    let lines: Vec<&str> = o.stdout.lines().skip(i + 1).collect();
    assert!(lines[0].contains("\"Y\", printed with its -Y side on the bed, needs supports: ") && lines[0].contains(" mm² lean more than 45° from vertical (the default; $overhang sets another), in "), "{}", o.show());
    let areas: Vec<f64> = lines.iter().map_while(|l| Some(l.trim_start())).skip(1).take_while(|l| l.starts_with("overhang ")).map(|l| l["overhang ".len()..].split(' ').next().unwrap().parse().unwrap()).collect();
    assert!(!areas.is_empty() && areas.len() <= 5 && areas.windows(2).all(|w| w[0] >= w[1]), "worst first, each once: {}", o.show());
    // the page gets the same as data
    let o = run(&["check", &f, "--json"]);
    let j = &o.stdout[o.stdout.find("\"hangs\":[{").unwrap_or_else(|| panic!("{}", o.show()))..];
    assert!(json_str(j, "pose").as_deref() == Some("with its -Y side on the bed") && json_num(j, "angle") == Some(45.0), "{}", o.show());
    for key in ["\"down\":[0,-1,0]", "\"count\":", "\"regions\":[{\"at\":[", "\"size\":[", "\"height\":"] {
        assert!(j.contains(key), "{key}: {}", o.show());
    }
    // `measure` says it too; the design states another limit, and it is named
    let f = d.write("b.reopenscad", &design(round, "$overhang = 60;\n"));
    let o = run(&["measure", &f, "overhang(\"Y\")"]);
    assert!(o.stdout.contains("needs supports: ") && o.stdout.contains("more than 60° from vertical ($overhang)"), "{}", o.show());
    let o = run(&["measure", &f, "overhang(\"Y\", angle=30)"]);
    assert!(o.stdout.contains("more than 30° from vertical (angle=)"), "{}", o.show());
    let o = run(&["check", &d.write("c.reopenscad", &design(round, "$overhang = 95;\n"))]);
    assert!(o.code == 2 && o.show().contains("between 0 and 90"), "{}", o.show());
    // drawn again by hand: straight sides, the rims on the bed cut at 45 degrees
    let f = d.write("d.reopenscad", &design("translate([0, 8, 0]) rotate([90, 0, 0]) linear_extrude(16, chamfer=[0, 1.5]) polygon(outline([[0, -10], corner([60, 4], r=4), corner([60, 14], r=4), [0, 8]]));", ""));
    let o = run(&["check", &f]);
    assert!(o.code == 0 && !o.stdout.contains("needs supports"), "{}", o.show());
}

/// A file holds the shape: `export` makes it when it has to, and leaves the strength to `check`.
#[test]
fn an_export_solves_the_shape_and_not_its_strength() {
    let d = Dir::new("lighten-export");
    let f = d.write("a.reopenscad", &quick());
    let o = run(&["export", &f, "--part", "Arm", "--force", "-o", &d.path("arm.stl")]);
    assert!(o.code == 0 && d.exists("arm.stl"), "{}", o.show());
    assert!(o.stderr.contains("solve  lighten \"Arm\"") && !o.stderr.contains("solve  loads"), "{}", o.show());
    // without --force an open strength check refuses at once, and says what to do
    let o = run(&["export", &f, "-o", &d.path("b.stl")]);
    assert!(o.code == 1 && !d.exists("b.stl") && !o.stderr.contains("solve  loads") && o.stdout.contains("`reopenscad check` solves it"), "{}", o.show());
    // a part drawn by hand needs no suggestion to be written
    let g = d.write("over.reopenscad", &drawn().replace("-30]", "-31]"));
    let o = run(&["export", &g, "--part", "Arm", "--force", "-o", &d.path("over.stl")]);
    assert!(o.code == 0 && d.exists("over.stl") && !o.stderr.contains("solve  "), "{}", o.show());
}
