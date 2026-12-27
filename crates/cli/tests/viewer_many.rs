//! One viewer for many designs: `open` finds the one that runs, and an address names its design.

mod common;
use common::*;
use reopenscad::json::Json;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Open {
    child: Child,
    lines: std::io::Lines<BufReader<std::process::ChildStdout>>,
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Open {
    fn next(&mut self) -> String {
        self.lines.next().expect("a line").unwrap()
    }
}

/// `open` with a cache folder of its own, so that it never meets a viewer of the person.
fn open(home: &Dir, port: u16, file: &str) -> (Open, String) {
    let mut child = Command::new(bin())
        .args(["open", file, "--no-browser", "--port", &port.to_string()])
        .env("XDG_CACHE_HOME", &home.0)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut o = Open { child, lines };
    let first = o.next();
    (o, first)
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn send(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let extra: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
    write!(s, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut all = String::new();
    s.read_to_string(&mut all).unwrap();
    let (head, body) = all.split_once("\r\n\r\n").unwrap();
    (head.split(' ').nth(1).unwrap().parse().unwrap(), body.to_string())
}

fn get(port: u16, path: &str) -> (u16, Json) {
    let (status, body) = send(port, "GET", path, &[], "");
    (status, Json::parse(&body).unwrap_or(Json::Null))
}

fn real(file: &str) -> String {
    std::fs::canonicalize(file).unwrap().to_string_lossy().to_string()
}

fn revision(port: u16, file: &str) -> f64 {
    get(port, &format!("/api/status?file={}", real(file))).1.get("model_revision").and_then(|r| r.as_f64()).unwrap_or(0.0)
}

fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(40);
    while !f() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn many_designs_share_one_viewer_and_stay_apart() {
    let (d, home) = (Dir::new("many"), Dir::new("many-home"));
    let a = d.write("a.reopenscad", "part(\"A\") cube(10);\ncheck(1 < 2, \"fine\");\n");
    let b = d.write("two words.reopenscad", "part(\"B\") cube(5);\npart(\"C\") translate([9, 0, 0]) cube(5);\n");
    let port = free_port();
    let (_one, first) = open(&home, port, &a);
    assert_eq!(first, format!("VIEWER  http://127.0.0.1:{port}/?file={}  a.reopenscad  (Ctrl-C stops)", real(&a)));
    let (_two, second) = open(&home, port, &b);
    assert_eq!(second, format!("VIEWER  http://127.0.0.1:{port}/?file={}  two words.reopenscad  (in the viewer that runs already)", real(&b).replace(' ', "%20")));
    let b_url = real(&b).replace(' ', "%20");
    let b_revision = || get(port, &format!("/api/status?file={b_url}")).1.get("model_revision").and_then(|r| r.as_f64());
    until("both are built", || revision(port, &a) == 1.0 && b_revision() == Some(1.0));

    // each address answers for its own design
    let parts = |file: &str| get(port, &format!("/api/design?file={file}")).1.get("model").unwrap().get("parts").unwrap().as_arr().unwrap().len();
    assert_eq!((parts(&real(&a)), parts(&b_url)), (1, 2));
    // a save of one is a revision of that one only
    std::fs::write(&a, "part(\"A\") cube(11);\ncheck(1 < 2, \"fine\");\n").unwrap();
    until("the save is seen", || revision(port, &a) == 2.0);
    assert_eq!(b_revision(), Some(1.0));
    // and so is a comment
    let said = send(port, "POST", &format!("/api/comments?file={}", real(&a)), &[], r#"{"text":"rounder","point":[0,0,0]}"#);
    assert!(said.0 < 300, "{said:?}");
    assert!(d.exists("a.comments.json") && !d.exists("two words.comments.json"));

    // the list, the last opened first
    let (status, list) = get(port, "/api/designs");
    let rows = list.get("designs").unwrap().as_arr().unwrap();
    let names: Vec<_> = rows.iter().map(|r| r.get("name").unwrap().as_str().unwrap()).collect();
    assert_eq!((status, names), (200, vec!["two words.reopenscad", "a.reopenscad"]));
    assert_eq!(rows[1].get("last").unwrap().get("result").unwrap().as_str(), Some("pass"));
    // with several designs a request must say which
    assert_eq!(get(port, "/api/design").0, 400);
}

/// An agent asks where a design is shown and need not guess an address.
#[test]
fn a_file_that_was_not_opened_is_told_with_the_command_that_opens_it() {
    let (d, home) = (Dir::new("link"), Dir::new("link-home"));
    let a = d.write("a.reopenscad", "part(\"A\") cube(10);\n");
    let b = d.write("a wide.reopenscad", "part(\"A\") cube([20, 10, 10]);\n");
    let env = [("XDG_CACHE_HOME", home.0.to_str().unwrap())];
    let last = |o: &Out| o.stdout.lines().last().unwrap().to_string();
    // no viewer: check says nothing, and nobody starts one
    let o = run_env(&["check", &a], &env);
    assert!(o.code == 0 && !o.stdout.contains("viewer"), "{}", o.show());
    let o = run_env(&["open", &a, "--link"], &env);
    assert!(o.code == 1 && o.first() == format!("NOT SHOWN  no viewer runs; start it (in the background): reopenscad open {a} --no-browser"), "{}", o.show());
    let port = free_port();
    let (_one, first) = open(&home, port, &a);
    let link = first.split("  ").nth(1).unwrap().to_string();
    assert_eq!(last(&run_env(&["check", &a], &env)), format!("  viewer  {link}"));
    let o = run_env(&["open", &a, "--link"], &env);
    assert!(o.code == 0 && o.first() == format!("SHOWN  {link}  a.reopenscad"), "{}", o.show());
    // the variant beside it: its address would lead nowhere
    let command = format!("reopenscad open '{b}' --no-browser --port {port}");
    let o = run_env(&["check", &b], &env);
    assert!(o.code == 0 && last(&o).starts_with("  viewer  this file is not open in it") && last(&o).ends_with(&command), "{}", o.show());
    let o = run_env(&["open", &b, "--link"], &env);
    assert!(o.code == 1 && o.first().starts_with("NOT SHOWN  a wide.reopenscad was not opened") && o.first().ends_with(&command), "{}", o.show());
    let json = |f: &str| Json::parse(&run_env(&["check", f, "--json"], &env).stdout).unwrap().get("viewer").unwrap().clone();
    let (ja, jb) = (json(&a), json(&b));
    assert!(ja.get("open").unwrap().as_bool() == Some(true) && ja.get("link").unwrap().as_str() == Some(&link) && ja.get("command").unwrap().as_str().is_none());
    assert!(jb.get("running").unwrap().as_bool() == Some(true) && jb.get("open").unwrap().as_bool() == Some(false) && jb.get("command").unwrap().as_str() == Some(&command));
    // asking opened nothing
    assert_eq!(get(port, "/api/designs").1.get("designs").unwrap().as_arr().unwrap().len(), 1);
    // it is opened: now it has a link
    let (_two, second) = open(&home, port, &b);
    assert_eq!(last(&run_env(&["check", &b], &env)), format!("  viewer  {}", second.split("  ").nth(1).unwrap()));
}

#[test]
fn only_opened_designs_are_served_and_no_page_can_add_one() {
    let (d, home) = (Dir::new("refuse"), Dir::new("refuse-home"));
    let a = d.write("a.reopenscad", "part(\"A\") cube(10);\n");
    let other = d.write("other.reopenscad", "part(\"Secret\") cube(10);\n");
    let port = free_port();
    let (_one, _) = open(&home, port, &a);
    for file in ["/etc/hosts", &real(&other), &format!("{}/../{}", d.0.display(), "a.reopenscad"), "", "/no/such/file"] {
        for path in ["design", "status", "events", "comments", "file"] {
            let (status, body) = send(port, "GET", &format!("/api/{path}?file={file}"), &[], "");
            assert!(status == 403 && body.contains("not_opened") && !body.contains("Secret"), "{path} {file}: {status} {body}");
        }
    }
    let body = Json::obj().with("path", Json::str(real(&other))).to_string();
    let card = std::fs::read_to_string(home.0.join(format!("reopenscad/viewer-{port}.json"))).unwrap();
    let token = Json::parse(&card).unwrap().get("token").unwrap().as_str().unwrap().to_string();
    let own = format!("http://127.0.0.1:{port}");
    let tries: [&[(&str, &str)]; 5] = [
        &[],
        &[("X-Viewer-Token", "0")],
        &[("X-Viewer-Token", &token), ("Origin", "http://evil.example")],
        &[("X-Viewer-Token", &token), ("Origin", &own)],
        &[("X-Viewer-Token", &token), ("Sec-Fetch-Site", "same-origin")],
    ];
    for headers in tries {
        for path in ["/api/open", "/api/quit"] {
            assert_eq!(send(port, "POST", path, headers, &body).0, 403, "{path} {headers:?}");
        }
    }
    assert_eq!(get(port, &format!("/api/status?file={}", real(&other))).0, 403);
    // another site cannot read the list either
    assert_eq!(send(port, "GET", "/api/designs", &[("Origin", "http://evil.example")], "").0, 403);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(home.0.join(format!("reopenscad/viewer-{port}.json"))).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn addresses_outlive_the_viewer() {
    let (d, home) = (Dir::new("again"), Dir::new("again-home"));
    let a = d.write("a.reopenscad", "part(\"A\") cube(10);\n");
    let b = d.write("b.reopenscad", "part(\"B\") cube(10);\n");
    let port = free_port();
    let (one, _) = open(&home, port, &a);
    let (mut two, _) = open(&home, port, &b);
    // the viewer stops: the other `open` goes on at the same address, with both designs
    drop(one);
    let line = two.next();
    assert!(line.starts_with(&format!("VIEWER  http://127.0.0.1:{port}/?file=")) && line.ends_with("(Ctrl-C stops)"), "{line}");
    until("both are there", || revision(port, &a) == 1.0 && revision(port, &b) == 1.0);
    // all stop, one starts again
    drop(two);
    let (_three, _) = open(&home, port, &b);
    until("the other address works too", || revision(port, &a) == 1.0);
    // a design that was opened and is gone says so
    drop(_three);
    std::fs::remove_file(&a).unwrap();
    let gone = format!("{}/a.reopenscad", std::fs::canonicalize(&d.0).unwrap().display());
    let (_four, _) = open(&home, port, &b);
    let (status, said) = get(port, &format!("/api/status?file={gone}"));
    assert_eq!((status, said.get("error").unwrap().get("code").unwrap().as_str()), (404, Some("file_gone")));
}

#[test]
fn a_study_of_an_open_design_comes_in_by_itself() {
    let (d, home) = (Dir::new("study"), Dir::new("study-home"));
    d.write("lib.reopenscad", "size = 10;\n");
    let a = d.write("arm.reopenscad", "include <lib.reopenscad>\npart(\"Arm\") cube(size);\n");
    let air = d.write("arm-air.reopenscad", "include <arm.reopenscad>\npart(\"Table\", ref = true) translate([0, 0, -5]) cube(5);\n");
    let idle = d.write("arm-idle.reopenscad", "include <arm.reopenscad>\n");
    let other = d.write("other.reopenscad", "include <lib.reopenscad>\npart(\"Secret\") cube(size);\n");
    let port = free_port();
    let (_one, _) = open(&home, port, &a);
    until("the design is built", || revision(port, &a) == 1.0);
    let status = |f: &str| get(port, &format!("/api/status?file={}", real(f))).0;
    assert_eq!((status(&air), status(&other)), (403, 403));
    // the agent works on the study and on a file that only shares a library
    for f in [&air, &other] {
        assert!(Command::new(bin()).args(["check", f]).env("XDG_CACHE_HOME", &home.0).output().unwrap().status.success());
    }
    until("the study is taken in", || status(&air) == 200 && revision(port, &air) == 1.0);
    std::thread::sleep(Duration::from_millis(1500));
    // neither the file that is no study nor the one that nobody ran
    assert_eq!((status(&other), status(&idle)), (403, 403));
    let list = get(port, "/api/designs").1;
    let of = |f: &str| list.get("designs").unwrap().as_arr().unwrap().iter().find(|r| r.get("path").unwrap().as_str() == Some(&real(f))).unwrap().get("of").and_then(|o| o.as_str()).map(String::from);
    assert_eq!((of(&air), of(&a)), (Some(real(&a)), None));
    // the page of the design is told
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(s, "GET /api/events?file={} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n", real(&a)).unwrap();
    let said = BufReader::new(s).lines().map(|l| l.unwrap()).skip_while(|l| l != "event: related").nth(1).unwrap();
    assert!(said.contains("\"name\":\"arm-air.reopenscad\"") && said.contains("\"study\":true") && !said.contains("other.reopenscad") && !said.contains("idle"), "{said}");
}

#[test]
fn what_runs_is_told_without_waking_a_design() {
    let (d, home) = (Dir::new("running"), Dir::new("running-home"));
    let a = d.write("arm.reopenscad", "part(\"Arm\") cube(10);\n");
    let air = d.write("arm-air.reopenscad", "include <arm.reopenscad>\n");
    let port = free_port();
    let (_one, _) = open(&home, port, &a);
    let (_two, _) = open(&home, port, &air);
    let list = || get(port, "/api/running").1.get("running").unwrap().as_arr().unwrap().to_vec();
    assert!(list().is_empty());
    let record = |status: &str| {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        let text = format!(r#"{{"id":"1-1","file":{},"status":"{status}","started":{now},"updated":{now},"solves":[]}}"#, Json::str(real(&air)));
        std::fs::create_dir_all(d.0.join(".cache/progress")).unwrap();
        std::fs::write(d.0.join(".cache/progress/1-1.json"), text).unwrap();
    };
    record("running");
    until("the study runs", || list().len() == 1);
    let l = list();
    assert_eq!(l[0].get("path").unwrap().as_str(), Some(&*real(&air)));
    assert_eq!(l[0].get("about").unwrap().as_arr().unwrap()[0].as_str(), Some(&*real(&a)));
    record("done");
    until("nothing runs", || list().is_empty());
}

/// The one status that the title of a tab may have. Needs node; without it there is nothing to run the page's code.
#[test]
fn the_title_of_the_tab_has_the_percent_only_while_a_simulation_runs() {
    let js = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("viewer/static/js");
    let d = Dir::new("title");
    for f in ["share.js", "math.js"] {
        d.write(f, &std::fs::read_to_string(js.join(f)).unwrap());
    }
    d.write("package.json", r#"{"type":"module"}"#);
    let test = d.write("test.js", r#"
import { titled } from "./share.js";
import { deepStrictEqual } from "node:assert";
const flow = (step) => ({ status: "running", stage: "solve", solver: "airflow", curve: [], flow: { step, min_steps: 1000, max_steps: 4000 } });
const run = (...solves) => [{ status: "running", solves }];
const queued = { status: "queued" }, t = (...f) => titled("arm.reopenscad", ...f);
deepStrictEqual([
  t([]), t(run(flow(500))), t(run({ ...flow(0), flow: null, stage: "grid" }), []), t(run({ status: "solved" }, flow(500), queued, { status: "stored" })),
  t([], run(flow(1000))), t(run(flow(4000))), t([{ status: "done", solves: [flow(500)] }]), t([{ status: "lost", solves: [flow(500)] }]), t(run({ status: "running", stage: "envelope", solver: "lighten" })),
], ["arm.reopenscad", "43\u00a0% · arm.reopenscad", "… · arm.reopenscad", "48\u00a0% · arm.reopenscad", "85\u00a0% · arm.reopenscad", "99\u00a0% · arm.reopenscad", "arm.reopenscad", "arm.reopenscad", "… · arm.reopenscad"]);
"#);
    match Command::new("node").arg(test).output() {
        Err(_) => eprintln!("no node here: the title was not tested"),
        Ok(o) => assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr)),
    }
}

/// What the dock says of the machine that calculated a flow. Needs node, like the title.
#[test]
fn a_flow_says_what_it_ran_on_and_an_old_result_says_nothing() {
    let js = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("viewer/static/js");
    let d = Dir::new("ran-on");
    for f in ["share.js", "math.js"] {
        d.write(f, &std::fs::read_to_string(js.join(f)).unwrap());
    }
    d.write("package.json", r#"{"type":"module"}"#);
    let test = d.write("test.js", r#"
import { ranOn } from "./share.js";
import { deepStrictEqual } from "node:assert";
deepStrictEqual([{}, { ran_on: null, fell_back: null }, { ran_on: "abacus" }, { ran_on: "gpu", fell_back: null }, { ran_on: "processor" }, { ran_on: "processor", fell_back: "no graphics processor on this computer" }].map(ranOn),
  ["", "", "", "on the graphics processor", "on the processor", "on the processor: no graphics processor on this computer"]);
"#);
    match Command::new("node").arg(test).output() {
        Err(_) => eprintln!("no node here: the words were not tested"),
        Ok(o) => assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr)),
    }
}

/// The card of a viewer, as if another build had written it.
fn as_if_built(home: &Dir, port: u16, built: f64) {
    let p = home.0.join(format!("reopenscad/viewer-{port}.json"));
    let mut j = Json::parse(&std::fs::read_to_string(&p).unwrap()).unwrap();
    assert!(j.get("built").unwrap().as_f64().unwrap() > 1.7e9 && j.get("pid").is_some());
    j.set("built", Json::num(built));
    std::fs::write(&p, j.to_string()).unwrap();
}

/// `open` and what it says on stderr, up to the line that has `until`.
fn open_told(home: &Dir, port: u16, file: &str, more: &[&str], until: &str) -> (Open, String, String) {
    let mut child = Command::new(bin())
        .args(["open", file, "--no-browser", "--port", &port.to_string()])
        .args(more)
        .env("XDG_CACHE_HOME", &home.0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let said = BufReader::new(child.stderr.take().unwrap()).lines().map(|l| l.unwrap()).find(|l| l.contains(until)).unwrap_or_default();
    let mut o = Open { lines: BufReader::new(child.stdout.take().unwrap()).lines(), child };
    let first = o.next();
    (o, first, said)
}

#[test]
fn a_newer_build_takes_over_with_the_designs_and_an_older_one_never() {
    let (d, home) = (Dir::new("newer"), Dir::new("newer-home"));
    let a = d.write("a.reopenscad", "part(\"A\") cube(10);\n");
    let b = d.write("b.reopenscad", "part(\"B\") cube(10);\n");
    let port = free_port();
    let (mut old, _) = open(&home, port, &a);
    as_if_built(&home, port, 1.0);
    let (mut new, first, said) = open_told(&home, port, &b, &[], "takes its place");
    assert!(first.ends_with("(Ctrl-C stops)") && said.contains("older viewer"), "{first} {said}");
    assert!(old.child.wait().unwrap().success());
    until("both designs are there", || revision(port, &a) == 1.0 && revision(port, &b) == 1.0);
    let built = get(port, "/api/designs").1.get("program").unwrap().get("built").unwrap().as_f64();
    assert_eq!(built, get(port, &format!("/api/status?file={}", real(&a))).1.get("program").unwrap().get("built").unwrap().as_f64());

    // now the one that runs is the newer one: it stays, and nobody older goes on after it
    as_if_built(&home, port, 9e9);
    let (mut late, first, said) = open_told(&home, port, &a, &[], "newer build");
    assert!(first.ends_with("(in the viewer that runs already)") && said.contains("goes on"), "{first} {said}");
    assert!(new.child.try_wait().unwrap().is_none());
    drop(new);
    assert!(late.next().contains("does not take its place"));
    assert!(!late.child.wait().unwrap().success());
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
}

#[test]
fn a_viewer_with_a_page_of_its_own_stays_unless_the_same_page_is_asked_for() {
    let (d, home) = (Dir::new("page"), Dir::new("page-home"));
    let a = d.write("a.reopenscad", "part(\"A\") cube(10);\n");
    std::fs::create_dir(d.0.join("page")).unwrap();
    d.write("page/index.html", "<title>x</title>");
    let page = d.0.join("page").to_string_lossy().to_string();
    let port = free_port();
    let (mut old, _, _) = open_told(&home, port, &a, &["--assets", &page], "built");
    as_if_built(&home, port, 1.0);
    let (_in, first, said) = open_told(&home, port, &a, &[], "older build");
    assert!(first.ends_with("(in the viewer that runs already)") && said.contains(&format!("`kill {}`", old.child.id())), "{first} {said}");
    assert!(old.child.try_wait().unwrap().is_none());
    let (_new, first, _) = open_told(&home, port, &a, &["--assets", &page], "takes its place");
    assert!(first.ends_with("(Ctrl-C stops)"), "{first}");
    assert!(old.child.wait().unwrap().success());
}

#[test]
fn the_page_of_a_file_that_is_not_open_is_a_404_that_says_what_to_run() {
    let (d, home) = (Dir::new("refused-page"), Dir::new("refused-page-home"));
    let a = d.write("a.reopenscad", "part(\"A\") cube(10);\n");
    let other = d.write("a $b.reopenscad", "part(\"Secret\") cube(10);\n");
    let port = free_port();
    let (_one, _) = open(&home, port, &a);
    let page = |file: &str, accept: &str| send(port, "GET", &format!("/?file={}", file.replace(' ', "%20")), &[("Accept", accept)], "");
    let (html, any) = ("text/html,application/xhtml+xml,*/*;q=0.8", "*/*");
    for accept in [html, any] {
        assert_eq!(page(&real(&a), accept).0, 200);
        assert_eq!(send(port, "GET", "/", &[("Accept", accept)], "").0, 200);
    }
    let command = format!("reopenscad open '{}' --no-browser --port {port}", real(&other));
    let (status, text) = page(&real(&other), any);
    assert!(status == 404 && text.starts_with("NOT OPENED  ") && text.lines().nth(1) == Some(&format!("Run:  {command}")) && !text.contains("Secret"), "{status} {text}");
    let (status, text) = page(&real(&other), html);
    assert!(status == 404 && text.starts_with("<!doctype html>") && text.contains("js/main.js") && text.contains(&command), "{status} {text}");
    let error = get(port, &format!("/api/status?file={}", real(&other).replace(' ', "%20"))).1;
    assert_eq!(error.get("error").unwrap().get("command").unwrap().as_str(), Some(&*command));

    // no such file; and of what is no design nothing is told
    let missing = format!("{}/nothing.reopenscad", real(&d.0.to_string_lossy()));
    let (status, text) = page(&missing, any);
    assert!(status == 404 && text.starts_with("NO SUCH FILE  ") && !text.contains("Run:"), "{status} {text}");
    let (status, said) = get(port, &format!("/api/status?file={missing}"));
    assert_eq!((status, said.get("error").unwrap().get("code").unwrap().as_str()), (404, Some("no_such_file")));
    for file in ["/etc/hosts", "/etc/no-such-file"] {
        let (status, text) = page(file, any);
        assert!(status == 404 && text.starts_with("NOT OPENED  ") && !text.contains("Run:"), "{status} {text}");
    }
    let (status, text) = page("/%3Cscript%3Ex%3C/script%3E.reopenscad", html);
    assert!(status == 404 && !text.contains("<script>x"), "{status} {text}");

    // once it is open the same address is the design
    let (_two, _) = open(&home, port, &other);
    assert_eq!(page(&real(&other), any).0, 200);
}
