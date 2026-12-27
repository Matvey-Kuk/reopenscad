//! `/api/flow`: stored airflow on its way to the page, with a canned engine.

mod common;
#[path = "common/fake.rs"]
mod canned;
use common::*;
use reopenscad::airflow_host::{viz, Quantity};
use reopenscad::json::Json;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

const SPEC: &str = "wind=3,0,4";
const DESIGN: &str = r#"part("Box") cube([20, 20, 20]);
flow("storm", in=[[-20, -20, -20], [60, 40, 40]], grid=2.5) wind([5, 0, 0]);
check(drag("Box", setup="storm") <= 100, "light");
"#;

#[test]
fn canned_engine() {
    canned::enter();
}

struct Server(Child, u16);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn get(port: u16, path: &str) -> (u16, Vec<u8>) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").unwrap();
    let mut all = Vec::new();
    s.read_to_end(&mut all).unwrap();
    let split = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let status = String::from_utf8_lossy(&all[..split]).split(' ').nth(1).unwrap().parse().unwrap();
    (status, all[split + 4..].to_vec())
}

fn open(file: &str) -> Server {
    let mut child = canned::command(&["open", file, "--port", "0", "--no-browser"], SPEC).stdout(Stdio::piped()).stderr(Stdio::null()).stdin(Stdio::null()).spawn().unwrap();
    let port = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok)
        .find_map(|l| l.strip_prefix("VIEWER  http://127.0.0.1:")?.split('/').next()?.parse().ok())
        .expect("the server says where it is");
    let s = Server(child, port);
    let deadline = Instant::now() + Duration::from_secs(60);
    while get(port, "/api/flow?setup=storm&kind=speed").0 == 503 {
        assert!(Instant::now() < deadline, "the first build never finished");
        std::thread::sleep(Duration::from_millis(30));
    }
    s
}

fn json(b: &[u8]) -> Json {
    Json::parse(std::str::from_utf8(b).unwrap()).unwrap()
}
fn num(j: &Json, key: &str) -> f64 {
    j.get(key).and_then(|x| x.as_f64()).unwrap_or(f64::NAN)
}

/// The one simulation of the page's model.
fn row(port: u16) -> Json {
    json(&get(port, "/api/model").1).get("fields").unwrap().as_arr().unwrap()[0].clone()
}
fn text<'a>(j: &'a Json, key: &str) -> &'a str {
    j.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

#[test]
fn a_manual_flow_waits_to_be_asked_for() {
    let d = Dir::new("viewer-manual");
    let f = d.write("box.reopenscad", &DESIGN.replace("grid=2.5)", "grid=2.5, manual=true)"));
    // a plain check starts nothing, and the page says that it waits, not that something is wrong
    assert_eq!(canned::fake(&["check", &f], SPEC).code, 1);
    {
        let s = open(&f);
        let j = row(s.1);
        assert_eq!((text(&j, "status"), text(&j, "why"), j.get("manual").unwrap().as_bool()), ("not_simulated", "never", Some(true)));
        assert!(text(&j, "missing").contains("not run") && text(&j, "missing").contains("--only storm"), "{j}");
        let m = json(&get(s.1, "/api/model").1);
        assert_eq!(text(&m, "result"), "not_simulated", "{m}");
    }
    assert_eq!(canned::fake(&["check", &f, "--only", "storm"], SPEC).code, 0);
    let s = open(&f);
    assert_eq!(text(&row(s.1), "status"), "solved");
}

#[test]
fn stored_air_reaches_the_page_and_nothing_is_solved_for_it() {
    let d = Dir::new("viewer-flow");
    let f = d.write("box.reopenscad", DESIGN);
    {
        let s = open(&f);
        let (status, body) = get(s.1, "/api/flow?setup=storm&kind=streamlines");
        assert_eq!(status, 404);
        assert!(String::from_utf8_lossy(&body).contains("run check"));
        let row = row(s.1);
        assert_eq!((text(&row, "solver"), text(&row, "status"), text(&row, "why")), ("airflow", "not_simulated", "never"));
    }
    let o = canned::fake(&["check", &f], SPEC);
    assert_eq!(o.code, 0, "{}", o.show());
    let s = open(&f);
    let j = row(s.1);
    assert_eq!((text(&j, "setup"), text(&j, "status")), ("storm", "solved"));
    assert_eq!((text(&j, "ran_on"), j.get("fell_back").is_some()), ("processor", true));
    let kinds: Vec<_> = j.get("kinds").unwrap().as_arr().unwrap().iter().filter_map(|k| k.as_str()).collect();
    assert_eq!(kinds, ["streamlines", "speed", "pressure"], "no heat, no temperature");
    assert!(num(&j, "fastest") > 0.0 && j.get("wind").unwrap().as_arr().is_some());

    let (status, b) = get(s.1, "/api/flow?setup=storm&kind=streamlines");
    assert_eq!(status, 200);
    let count = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
    let end = 16 + 4 * count(8) + 20 * count(12);
    let lines = viz::streamlines_from_bytes(&b[..end]).expect("the engine's own reader takes it");
    assert_eq!(lines[0].points[1], [1.0, 2.0, 3.0]);
    let meta = json(&b[end..]);
    assert_eq!(meta.get("range").unwrap().as_arr().unwrap()[1].as_f64(), Some(2.0));
    assert!(meta.get("note").unwrap().as_str().unwrap().contains("estimated"));
    assert_eq!(meta.get("planes").unwrap().as_arr().unwrap().len(), 3);

    let slice = |query: &str| {
        let (status, b) = get(s.1, &format!("/api/flow?setup=storm&{query}"));
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&b));
        let n = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
        let end = 52 + 5 * n(12) * n(16);
        (viz::slice_from_bytes(&b[..end]).expect("the engine's own reader takes it"), json(&b[end..]))
    };
    let (speed, meta) = slice("kind=speed");
    let first = &meta.get("planes").unwrap().as_arr().unwrap()[0];
    assert_eq!((speed.axis as f64, speed.quantity), (num(first, "axis"), Quantity::MeanSpeed));
    assert!((speed.position - num(first, "at")).abs() <= 4.0);
    assert_eq!(speed.values[0], 5.0);
    // a position outside the box is taken to its edge
    let (pressure, meta) = slice("kind=pressure&axis=0&at=9999");
    assert_eq!((pressure.axis, pressure.values[0], meta.get("unit").unwrap().as_str()), (0, 1.5, Some("Pa")));
    let across = meta.get("planes").unwrap().as_arr().unwrap().iter().find(|p| num(p, "axis") == 0.0).unwrap();
    assert!(pressure.position <= num(across, "hi"));

    for (query, status) in [("kind=temperature", 404), ("kind=speed&axis=3", 400), ("kind=speed&at=nan", 400), ("kind=smell", 400), ("", 400)] {
        assert_eq!(get(s.1, &format!("/api/flow?setup=storm&{query}")).0, status, "{query}");
    }
    assert_eq!(get(s.1, "/api/flow?setup=calm&kind=speed").0, 404);
    assert_eq!(get(s.1, "/api/flow?kind=speed").0, 400);
}
