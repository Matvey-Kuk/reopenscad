//! Where `check` says whether the person can see the design, with a viewer that runs.

mod common;
#[path = "common/fake.rs"]
mod canned;
use common::*;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

#[test]
fn canned_engine() {
    canned::enter();
}

struct Viewer(Child);

impl Drop for Viewer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_verdict_stays_the_last_line() {
    let (d, home) = (Dir::new("tail"), Dir::new("tail-home"));
    let shown = d.write("shown.reopenscad", "part(\"A\") cube(10);\n");
    let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    let mut v = Viewer(Command::new(bin()).args(["open", &shown, "--no-browser", "--port", &port.to_string()]).env("XDG_CACHE_HOME", &home.0).stdout(Stdio::piped()).stderr(Stdio::null()).stdin(Stdio::null()).spawn().unwrap());
    let mut out = BufReader::new(v.0.stdout.take().unwrap()).lines();
    assert!(out.next().unwrap().unwrap().starts_with("VIEWER"));
    let arm = |check: &str| {
        format!(
            "part(\"Wall\", ref=true) translate([-10, -20, -20]) cube([10, 60, 60]);\n\
             part(\"Arm\", material=material(\"PETG\", infill=40, walls=3)) cube([100, 20, 10]);\n\
             loads(\"shelf\", lasting=\"sustained\") {{ fix(\"Arm\", on=\"Wall\"); force(\"Arm\", [0, 0, -20], in=[[90, 0, 0], [100, 20, 10]]); }}\n\
             check(volume(\"Arm\") {check}, \"size\");\n"
        )
    };
    let lines = |file: &str, more: &[&str], spec: &str| -> (i32, Vec<String>) {
        let o = canned::command(&[&["check", file], more].concat(), spec).env("XDG_CACHE_HOME", &home.0).output().unwrap();
        (o.status.code().unwrap(), String::from_utf8_lossy(&o.stdout).lines().map(String::from).collect())
    };
    let good = d.write("good.reopenscad", &arm("> 1"));
    let bad = d.write("bad.reopenscad", &arm("< 1"));
    // a closing line is the last one, and the viewer line is just before it
    for (file, more) in [(&good, &[][..]), (&bad, &[][..]), (&good, &["--only", "shelf"][..])] {
        let (code, l) = lines(file, more, "unknown=out_of_ideas");
        let [.., viewer, last] = &l[..] else { panic!("{l:?}") };
        assert!(code == 2 && last.starts_with("ERROR  ") && last.ends_with("exit code 2") && viewer.starts_with("  viewer  "), "{more:?} {l:?}");
    }
    // FAIL is said in the first line and has no closing line: the viewer line ends it
    for more in [&[][..], &["--only", "shelf"][..]] {
        let (code, l) = lines(&bad, more, "safety=1.6:0.2");
        assert!(code == 1 && l.iter().any(|l| l.starts_with("FAIL  ")) && l.last().unwrap().starts_with("  viewer  "), "{more:?} {l:?}");
    }
}
