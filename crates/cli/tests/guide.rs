//! The guide must agree with the tool. What works is read from the code (the command table,
//! the language's tables of built-ins and host functions, the mesher's list of operations it
//! does not build), never from prose, so a guide that calls a working thing unimplemented, or
//! leaves a command out, fails here.

mod common;
use common::*;
use reopenscad_lang::table::{Def, Ty};
use reopenscad_lang::{Class, BUILTINS, HOST_FUNCTIONS};

fn guide(topic: &str) -> String {
    let o = run(&["guide", topic]);
    assert_eq!(o.code, 0, "guide {topic}: {}", o.show());
    o.stdout
}

const TOPICS: &[&str] = &["start", "language", "parts", "checks", "measure", "reverse", "solvers", "airflow", "lighten", "materials", "loads", "cli", "status"];

/// Words that claim something is missing.
fn says_missing(line: &str) -> bool {
    let l = line.to_lowercase();
    ["not implemented", "unimplemented", "not built yet", "not supported yet", "is waiting for", "does not work yet", "not available yet", "answered as unknown"].iter().any(|w| l.contains(w))
}

fn words(line: &str) -> Vec<&str> {
    line.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect()
}

#[test]
fn every_command_is_listed_and_every_topic_is_reachable() {
    let (cli, status, topics) = (guide("cli"), guide("status"), guide("topics"));
    let working = status.lines().skip_while(|l| !l.starts_with("Commands that work:")).take_while(|l| !l.trim().is_empty()).collect::<Vec<_>>().join(" ");
    for c in reopenscad::cmd::COMMANDS {
        assert!(cli.lines().any(|l| l.starts_with(&format!("  {} ", c.name)) || l.starts_with(&format!("  {} [", c.name))), "`guide cli` does not list the command `{}`:\n{cli}", c.name);
        assert!(words(&working).contains(&c.name), "`guide status` does not name `{}` among the commands that work: {working}", c.name);
    }
    for t in TOPICS {
        assert!(topics.lines().any(|l| l.trim_start().starts_with(t)), "topic `{t}` is not listed:\n{topics}");
        assert!(!guide(t).trim().is_empty());
    }
    // every flag of every command is a real flag: a guide line `  --name` must be accepted
    for line in cli.lines().filter(|l| l.starts_with("  --")) {
        let flag = line.split_whitespace().next().unwrap();
        let known = reopenscad::cmd::COMMANDS.iter().any(|c| run(&[c.name, "--help"]).stdout.contains(&format!("{flag} ")) || run(&[c.name, "--help"]).stdout.contains(&format!("{flag}\n")));
        assert!(known, "`guide cli` documents `{flag}`, which no command's --help lists");
    }
}

#[test]
fn links_come_from_open_and_are_never_built_by_hand() {
    let start = guide("start");
    for say in ["Every link you give comes from `reopenscad`", "`reopenscad open FILE --link`", "the one good reason for a second file"] {
        assert!(start.contains(say), "{say}");
    }
    for t in ["start", "cli", "comments", "status"] {
        assert!(!guide(t).contains("/?file="), "guide {t} shows an address to copy the form of");
    }
}

#[test]
fn nothing_that_works_is_called_unimplemented() {
    let missing: Vec<&str> = reopenscad::build::mesher::UNIMPLEMENTED.iter().chain(reopenscad::host_scan::UNANSWERED).copied().collect();
    let mut names: Vec<&str> = reopenscad_lang::reference_names();
    names.extend(reopenscad::cmd::COMMANDS.iter().map(|c| c.name));
    for t in TOPICS {
        let text = guide(t);
        for line in text.lines().filter(|l| says_missing(l)) {
            let named: Vec<&str> = words(line).into_iter().filter(|w| names.contains(w)).collect();
            let wrong: Vec<&&str> = named.iter().filter(|w| !missing.contains(w)).collect();
            assert!(wrong.is_empty(), "`guide {t}` says this is missing, but the build has it: {wrong:?}\n  {line}");
            assert!(!named.is_empty() || !missing.is_empty(), "`guide {t}` says something is missing, but the build's list of missing operations is empty:\n  {line}");
        }
    }
}

#[test]
fn every_operation_of_the_language_has_a_builder() {
    // each shape, transform and operation the language declares is handled by name in the
    // mesher or the assembly, or is on the mesher's own list of what it does not build
    let code = [include_str!("../src/build/mesher.rs"), include_str!("../src/build/assembly.rs"), include_str!("../src/host_scan.rs")].join("\n");
    let mut absent = Vec::new();
    for b in BUILTINS.iter().filter(|b| !matches!(b.class, Class::Scene)) {
        if !code.contains(&format!("\"{}\"", b.name)) && !reopenscad::build::mesher::UNIMPLEMENTED.contains(&b.name) {
            absent.push(b.name);
        }
    }
    assert!(absent.is_empty(), "declared by the language, built by nothing, and not listed as unimplemented: {absent:?}");
    // and a design that uses one of each kind builds
    let d = Dir::new("guide-ops");
    let f = d.write("o.reopenscad", "part(\"A\") hull() { cube(5); translate([8, 0, 0]) sphere(d=4); }\npart(\"B\") translate([20, 0, 0]) linear_extrude(4) offset(1) square(6);\n");
    assert_eq!(run(&["check", &f]).code, 0);
}

#[test]
fn every_measurement_function_is_answered_by_the_host() {
    // call each host function with placeholder arguments: a wrong argument is fine, "this
    // build does not know it" is not
    let d = Dir::new("guide-host");
    let f = d.write("h.reopenscad", "part(\"A\") cube(10);\npart(\"B\") translate([20, 0, 0]) cube(10);\n");
    for h in HOST_FUNCTIONS {
        let mut args: Vec<String> = Vec::new();
        let mut parts = ["\"A\"", "\"B\""].into_iter();
        for p in h.params.iter().filter(|p| matches!(p.def, Def::Req)) {
            args.push(match p.ty {
                Ty::Str | Ty::Any => parts.next().unwrap_or("\"A\"").to_string(),
                Ty::Vec3 => "[0, 0, 1]".to_string(),
                Ty::Vec2 => "[0, 1]".to_string(),
                Ty::Bool => "true".to_string(),
                _ => "1".to_string(),
            });
        }
        let expr = format!("{}({})", h.name, args.join(", "));
        let o = run(&["measure", &f, &expr]);
        let all = format!("{}{}", o.stdout, o.stderr).to_lowercase();
        if reopenscad::host_scan::UNANSWERED.contains(&h.name) {
            // known, said in `guide status`, and unknown rather than a pass
            assert!(all.contains("unknown") && guide("status").contains(h.name), "{expr}: {}", o.show());
            continue;
        }
        for refusal in ["this build knows", "not implemented", "is not available here", "waiting for", "cannot fit a single corner yet"] {
            assert!(!all.contains(refusal), "`{expr}` is declared by the language but the host does not answer it:\n{}", o.show());
        }
        assert!(o.code == 0 || o.code == 1 || o.code == 2, "{expr}: {}", o.show());
    }
}

#[test]
fn the_guide_says_what_scans_can_do() {
    let status = guide("status");
    for name in ["deviation", "fit_rrect", "fit_plane", "section", "ray", "heights", "show"] {
        assert!(status.contains(name), "`guide status` does not mention `{name}`");
    }
    let reverse = guide("reverse");
    for step in ["reopenscad scan ", "--level", "part(\"Scan\", ref=true) show(", "--cut z=", "--height", "reopenscad measure ", "reopenscad compare ", "--in '[[", "--diff", "worst"] {
        assert!(reverse.contains(step), "`guide reverse` lacks `{step}`");
    }
    let measure = guide("measure");
    for word in ["row(label, name=value", "model minus scan", "unknown", ".rms", ".coverage", "--with @HEAD~1"] {
        assert!(measure.contains(word), "`guide measure` lacks `{word}`");
    }
}
