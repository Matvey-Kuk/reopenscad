//! Every command line the README shows is run here exactly as written: the lines of the
//! `sh` block under the CLI table, the two `$ reopenscad ...` examples, and each row of the
//! commands table. The design and the measurement file are taken from the README itself; the
//! scan is a small tray written as an STL, and the git history lives in the test's own
//! temporary directory.

mod common;
use common::*;
use std::process::Command;

fn readme() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md")).expect("README.md")
}

/// The text of the first fenced block that opens with `fence` and contains `must`.
fn block(text: &str, fence: &str, must: &str) -> String {
    let mut rest = text;
    while let Some(i) = rest.find(fence) {
        let body = &rest[i + fence.len()..];
        let body = &body[body.find('\n').map_or(0, |n| n + 1)..];
        let end = body.find("\n```").expect("a closed block");
        if body[..end].contains(must) {
            return format!("{}\n", &body[..end]);
        }
        rest = &body[end..];
    }
    panic!("the README has no {fence} block with {must:?}");
}

/// What the README prints under a `$ ...` line, up to the end of its block.
fn after(text: &str, line: &str) -> String {
    let rest = &text[text.find(line).unwrap_or_else(|| panic!("the README has no line {line:?}")) + line.len()..];
    rest[..rest.find("```").expect("a closed block")].to_string()
}

/// Splits a shell line into words: quotes group, and `#` after a space starts a comment.
fn words(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut quote, mut open) = (Vec::new(), String::new(), None::<char>, false);
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                open = true;
            }
            None if c == '#' && cur.is_empty() && !open => break,
            None if c.is_whitespace() => {
                if !cur.is_empty() || open {
                    out.push(std::mem::take(&mut cur));
                    open = false;
                }
            }
            None => cur.push(c),
        }
    }
    if !cur.is_empty() || open {
        out.push(cur);
    }
    out
}

/// An open tray 60 x 40 x 40 with 2 mm walls, as a binary STL.
fn tray() -> Vec<u8> {
    let mut tris: Vec<[[f64; 3]; 3]> = Vec::new();
    let mut faces = |lo: [f64; 3], hi: [f64; 3], flip: bool| {
        for axis in 0..3 {
            for side in 0..2 {
                if axis == 2 && side == 1 {
                    continue;
                }
                let (u, v, n) = ((axis + 1) % 3, (axis + 2) % 3, 8);
                for i in 0..n {
                    for j in 0..n {
                        let at = |a: usize, b: usize| {
                            let mut p = [0.0; 3];
                            p[axis] = if side == 1 { hi[axis] } else { lo[axis] };
                            p[u] = lo[u] + (hi[u] - lo[u]) * a as f64 / n as f64;
                            p[v] = lo[v] + (hi[v] - lo[v]) * b as f64 / n as f64;
                            p
                        };
                        let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                        tris.extend(if (side == 1) != flip { [[a, b, c], [a, c, d]] } else { [[a, c, b], [a, d, c]] });
                    }
                }
            }
        }
    };
    faces([-30.0, -20.0, 0.0], [30.0, 20.0, 40.0], false);
    faces([-28.0, -18.0, 2.0], [28.0, 18.0, 40.0], true);
    let mut b = vec![0u8; 80];
    b.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for t in &tris {
        b.extend_from_slice(&[0u8; 12]);
        for v in t {
            for x in v {
                b.extend_from_slice(&(*x as f32).to_le_bytes());
            }
        }
        b.extend_from_slice(&[0u8; 2]);
    }
    b
}

fn git(dir: &Dir, args: &[&str]) {
    let o = Command::new("git").current_dir(&dir.0).args(["-c", "user.name=test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false"]).args(args).output().expect("git");
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
}

/// The files the README's commands name, in a directory with two commits.
fn workspace(tag: &str) -> Dir {
    let d = Dir::new(tag);
    let text = readme();
    d.write("case.reopenscad", &block(&text, "```reopenscad", "part(\"Case\")"));
    d.write("vat.measure.reopenscad", &block(&text, "```scad", "vat.measure.reopenscad"));
    std::fs::write(d.0.join("vat.stl"), tray()).unwrap();
    let vat = |width: f64| format!("raw = scan(\"vat.stl\");\npart(\"Vat\") difference() {{ translate([-30, -20, 0]) cube([{width}, 40, 40]); translate([-28, -18, 2]) cube([56, 36, 40]); }}\n");
    d.write("vat.reopenscad", &vat(59.0));
    git(&d, &["init", "-q", "."]);
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-q", "-m", "one"]);
    d.write("vat.reopenscad", &vat(60.0));
    git(&d, &["commit", "-q", "-a", "-m", "two"]);
    d
}

/// Runs a README line (`reopenscad ...` or `$ reopenscad ...`) in the workspace.
fn sh(d: &Dir, line: &str) -> Out {
    let w = words(line.trim_start_matches("$ "));
    assert_eq!(w[0], "reopenscad", "{line}");
    let o = Command::new(bin()).current_dir(&d.0).args(&w[1..]).env("XDG_CACHE_HOME", no_viewer()).env("REOPENSCAD_NO_UPDATE_CHECK", "1").env_remove("REOPENSCAD_NO_CACHE").output().expect("cannot run the reopenscad binary");
    Out { code: o.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&o.stdout).to_string(), stderr: String::from_utf8_lossy(&o.stderr).to_string() }
}

#[test]
fn the_shell_splitter_reads_the_readme_lines() {
    assert_eq!(words("reopenscad check   case.reopenscad --expr 'lid();'           # build only this"), ["reopenscad", "check", "case.reopenscad", "--expr", "lid();"]);
    assert_eq!(words("reopenscad compare vat.reopenscad#Vat vat.stl --in '[[0,0,0],[40,40,90]]'"), ["reopenscad", "compare", "vat.reopenscad#Vat", "vat.stl", "--in", "[[0,0,0],[40,40,90]]"]);
    assert_eq!(words("reopenscad render  case.reopenscad --at \"lid lifts off\"      # frame a check")[4], "lid lifts off");
}

#[test]
fn every_line_of_the_cli_block_runs_as_written() {
    let d = workspace("readme-cli");
    let text = readme();
    let cli = &text[text.find("\n## CLI").expect("the CLI section")..];
    let lines: Vec<String> = block(cli, "```sh", "reopenscad check").lines().filter(|l| l.starts_with("reopenscad ")).map(|l| l.to_string()).collect();
    assert!(lines.len() >= 10, "the README's CLI block has {} lines", lines.len());
    // what each line must answer, found by a word of the line; a line nothing here knows fails
    // the test, so a new README example cannot go untested
    let mut seen = 0;
    for line in &lines {
        let o = sh(&d, line);
        let has = |t: &str| line.contains(t);
        let (code, proof): (i32, &str) = if has("-D wall=2.4") {
            (0, "PASS  2 parts, 2 of 2 checks passed")
        } else if has("-D fit=0.1:0.05:0.5") {
            (0, "PASS  fit = 0.1:0.05:0.5: 9 of 9 values pass")
        } else if has("--expr 'lid();'") {
            (0, "PASS  1 part, no checks")
        } else if has("measure case.reopenscad") {
            (0, "thickness(\"Lid\") = 2")
        } else if has("--with @HEAD~1") {
            (0, "@HEAD~1")
        } else if has("-o lid.png") {
            (0, "WROTE  lid.png")
        } else if has("--at \"lid lifts off\"") {
            (0, "check \"lid lifts off\": PASS")
        } else if has("render  vat.stl --cut z=0:5:80") {
            (0, "17 section drawings, z=0 to 80 of 1 scan")
        } else if has("render  vat.reopenscad vat.stl --cut y=20") {
            (0, "y=20 of 1 part and 1 scan")
        } else if has("compare vat.reopenscad#Vat vat.stl") {
            (0, "vat.reopenscad#Vat vs vat.stl: p95 deviation")
        } else {
            panic!("the README has a CLI line this test does not know: {line}");
        };
        assert_eq!(o.code, code, "{line}\n{}", o.show());
        assert!(o.stdout.contains(proof), "{line}\nexpected {proof:?}\n{}", o.show());
        seen += 1;
    }
    assert_eq!(seen, lines.len());
    assert!(d.exists("lid.png") && d.exists("case.png") && d.exists("vat.png"));

    // the lines whose output says more than one phrase
    let o = sh(&d, "reopenscad measure case.reopenscad 'gap(\"Case\", \"Lid\")' 'thickness(\"Lid\")'");
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert!(lines.len() == 2 && lines[0].starts_with("gap(\"Case\", \"Lid\") = 0 at [") && lines[0].ends_with("(Case against Lid)") && lines[1].starts_with("thickness(\"Lid\") = 2 at ["), "{}", o.show());
    // the model was 59 wide one commit ago and is 60 now; the scan is 60
    let o = sh(&d, "reopenscad measure vat.reopenscad --with @HEAD~1");
    let row = o.stdout.lines().find(|l| l.starts_with("body width at z=15")).unwrap_or_else(|| panic!("{}", o.show()));
    let cells: Vec<&str> = row.split_whitespace().collect();
    assert_eq!(&cells[4..], ["60", "60", "+0", "59", "+1"], "{}", o.show());
    assert!(o.stdout.lines().next().unwrap().contains("model @HEAD~1"), "{}", o.show());
    // the sweep: the answer, then one row per value
    let o = sh(&d, "reopenscad check   case.reopenscad -D fit=0.1:0.05:0.5");
    assert!(o.stdout.lines().nth(1).unwrap().trim_start().starts_with("fit "), "{}", o.show());
    assert_eq!(o.stdout.lines().filter(|l| l.contains("  pass  ")).count(), 9, "{}", o.show());
    assert!(!o.stdout.contains(" ..."), "progress belongs on stderr\n{}", o.show());
}

#[test]
fn the_two_output_examples_answer_as_printed() {
    let d = workspace("readme-output");
    let text = readme();
    // `$ reopenscad check case.reopenscad` under the example
    let shown = after(&text, "$ reopenscad check case.reopenscad\n");
    let o = sh(&d, "$ reopenscad check case.reopenscad");
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(o.answer(), shown.lines().next().unwrap().rsplit_once(", ").unwrap().0, "{}", o.show());
    // `$ reopenscad check case.reopenscad -D wall=1.2` under Output: the same answer and the
    // same failing check, measurement and source line. The point is some place where the wall
    // is 1.2 mm thick; every such place is as right as the README's.
    let shown = after(&text, "$ reopenscad check case.reopenscad -D wall=1.2\n");
    let o = sh(&d, "$ reopenscad check case.reopenscad -D wall=1.2");
    assert_eq!(o.code, 1, "{}", o.show());
    let mut want = shown.lines();
    assert_eq!(o.answer(), want.next().unwrap().rsplit_once(", ").unwrap().0, "{}", o.show());
    let (want, got) = (want.next().unwrap(), o.stdout.lines().nth(1).unwrap());
    let before_point = |l: &str| l[..l.find(" at [").unwrap()].to_string();
    let after_point = |l: &str| l[l.find(']').unwrap()..].to_string();
    assert_eq!(before_point(got), before_point(want), "{}", o.show());
    assert_eq!(after_point(got), after_point(want), "{}", o.show());
}

#[test]
fn every_command_of_the_table_runs() {
    let d = workspace("readme-table");
    let text = readme();
    let cli = &text[text.find("\n## CLI").unwrap()..];
    let table: Vec<String> = cli.lines().filter(|l| l.starts_with("| `")).map(|l| l.split('`').nth(1).unwrap().to_string()).collect();
    assert_eq!(table, ["check FILE", "info FILE", "measure FILE [EXPR...]", "render FILE...", "scan FILE.stl", "compare A B", "export FILE -o OUT", "open [FILE]", "comments FILE", "guide [TOPIC]"], "the commands table changed; this test must follow it");
    for (line, code, proof) in [
        ("reopenscad check case.reopenscad", 0, "PASS  2 parts, 2 of 2 checks passed"),
        ("reopenscad info case.reopenscad", 0, "case.reopenscad  2 parts, 0 joints, 1 state, 2 checks, 3 parameters"),
        ("reopenscad measure vat.reopenscad", 0, "body width at z=28"),
        ("reopenscad measure case.reopenscad 'volume(\"Lid\")'", 0, "volume(\"Lid\") = "),
        ("reopenscad render case.reopenscad", 0, "WROTE  case.png, 1600x1200, sheet of top, isometric, front and right views of 2 parts"),
        ("reopenscad render case.reopenscad vat.stl", 0, "WROTE  case.png"),
        ("reopenscad scan vat.stl", 0, "vat.stl: 60.0 x 40.0 x 40.0 mm"),
        ("reopenscad compare vat.reopenscad vat.stl", 0, "vat.reopenscad vs vat.stl: p95 deviation"),
        ("reopenscad compare case.reopenscad#Lid case.reopenscad#Case", 0, "p95 deviation"),
        ("reopenscad export case.reopenscad -o out.stl", 0, "WROTE"),
        ("reopenscad export case.reopenscad -o out.3mf", 0, "WROTE  out.3mf: 3MF, Case + Lid"),
        ("reopenscad export case.reopenscad -o out.glb", 0, "WROTE  out.glb: GLB"),
        ("reopenscad export case.reopenscad -o out.step", 0, "WROTE  out.step: STEP"),
        ("reopenscad comments case.reopenscad", 0, "NONE  no comments on case.reopenscad"),
        ("reopenscad guide", 0, "ReOpenSCAD"),
        ("reopenscad guide cli", 0, "compare A B"),
        ("reopenscad guide status", 0, "Commands that work: check, info, measure, members, render, scan"),
        // the viewer itself is driven in tests/viewer.rs; here only that the command exists
        ("reopenscad open --help", 0, "usage: reopenscad open"),
    ] {
        let o = sh(&d, line);
        assert_eq!(o.code, code, "{line}\n{}", o.show());
        assert!(o.stdout.contains(proof) || o.stderr.contains(proof), "{line}\nexpected {proof:?}\n{}", o.show());
    }
    for f in ["out-Case.stl", "out-Lid.stl", "out.3mf", "out.glb", "out.step"] {
        assert!(d.exists(f), "{f} was not written");
    }
    // the guide no longer calls anything unimplemented
    for topic in ["status", "cli"] {
        let o = sh(&d, &format!("reopenscad guide {topic}"));
        assert!(!o.stdout.to_lowercase().contains("not implemented"), "guide {topic}:\n{}", o.stdout);
    }
}
