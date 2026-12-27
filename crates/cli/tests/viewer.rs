//! The viewer's server, over real sockets: `reopenscad open FILE --port 0 --no-browser`.

mod common;
#[path = "common/fake.rs"]
mod canned;
use common::*;
use reopenscad::json::Json;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const DESIGN: &str = r#"wall = 2;
part("Case") difference() {
    cube([40, 30, 20]);
    translate([wall, wall, wall]) cube([40 - 2*wall, 30 - 2*wall, 20]);
}
part("Lid") translate([0, 0, 21]) cube([40, 30, 2]);
state("open") move("Lid", [0, 0, 30]);
check(gap("Lid", "Case") >= 0.5, "lid clears the case");
check(thickness("Case") >= 1.6, "walls are printable");
"#;

struct Server {
    child: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(file: &str, extra: &[&str]) -> Server {
    let mut c = Command::new(bin());
    c.args(["open", file, "--port", "0", "--no-browser"]).args(extra).env("XDG_CACHE_HOME", no_viewer());
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::null()).stdin(Stdio::null()).spawn().expect("the server starts");
    let mut out = BufReader::new(child.stdout.take().unwrap()).lines();
    // a canned program says a few words before
    let first = out.by_ref().map(|l| l.unwrap()).find(|l| l.starts_with("VIEWER")).expect("an address");
    // VIEWER  http://127.0.0.1:PORT/  name  (Ctrl-C stops)
    assert!(first.starts_with("VIEWER  http://127.0.0.1:"), "{first}");
    let port: u16 = first["VIEWER  http://127.0.0.1:".len()..].split('/').next().unwrap().parse().unwrap();
    let s = Server { child, port };
    // wait for the first build
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let r = s.get("/api/status");
        if r.json().get("status").and_then(|x| x.as_str()) != Some("starting") {
            break;
        }
        assert!(Instant::now() < deadline, "the first build never finished");
        std::thread::sleep(Duration::from_millis(30));
    }
    s
}

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Json {
        Json::parse(std::str::from_utf8(&self.body).unwrap()).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()))
    }
}

impl Server {
    /// Send raw bytes, read until the server closes.
    fn raw(&self, request: &str) -> Reply {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut all = Vec::new();
        let _ = s.read_to_end(&mut all);
        let split = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or_else(|| panic!("no header in {:?}", String::from_utf8_lossy(&all)));
        let head = String::from_utf8_lossy(&all[..split]).to_string();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        Reply { status, head, body: all[split + 4..].to_vec() }
    }
    fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Reply {
        let mut r = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n", self.port);
        for (k, v) in headers {
            r.push_str(&format!("{k}: {v}\r\n"));
        }
        if !body.is_empty() || method == "POST" {
            r.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        r.push_str("\r\n");
        r.push_str(body);
        self.raw(&r)
    }
    fn get(&self, path: &str) -> Reply {
        self.send("GET", path, &[], "")
    }
    fn post(&self, path: &str, body: &str) -> Reply {
        self.send("POST", path, &[("Content-Type", "application/json")], body)
    }
    fn events(&self) -> Events {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        s.write_all(format!("GET /api/events HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept: text/event-stream\r\n\r\n", self.port).as_bytes()).unwrap();
        Events { stream: s, text: String::new(), seen: 0 }
    }
}

/// A Server-Sent Events connection.
struct Events {
    stream: TcpStream,
    text: String,
    seen: usize,
}

impl Events {
    /// The next event of the given name that satisfies `want`, within 60 s.
    fn wait(&mut self, name: &str, want: impl Fn(&Json) -> bool) -> Json {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            while let Some(end) = self.text[self.seen..].find("\n\n") {
                let block = self.text[self.seen..self.seen + end].to_string();
                self.seen += end + 2;
                let event = block.lines().find_map(|l| l.strip_prefix("event: "));
                let data = block.lines().find_map(|l| l.strip_prefix("data: "));
                if let (Some(e), Some(d)) = (event, data) {
                    let j = Json::parse(d).unwrap();
                    if e == name && want(&j) {
                        return j;
                    }
                }
            }
            assert!(Instant::now() < deadline, "no `{name}` event arrived; got:\n{}", self.text);
            let mut buf = [0u8; 4096];
            match self.stream.read(&mut buf) {
                Ok(0) => panic!("the event stream closed:\n{}", self.text),
                Ok(n) => self.text.push_str(&String::from_utf8_lossy(&buf[..n])),
                Err(_) => {}
            }
        }
    }
}

fn num(j: &Json, key: &str) -> f64 {
    j.get(key).and_then(|v| v.as_f64()).unwrap_or_else(|| panic!("no number `{key}` in {j}"))
}

fn part<'a>(design: &'a Json, name: &str) -> &'a Json {
    design.get("model").unwrap().get("parts").unwrap().as_arr().unwrap().iter().find(|p| p.get("name").unwrap().as_str() == Some(name)).unwrap()
}

#[test]
fn only_its_own_page_may_talk_to_it() {
    let d = Dir::new("viewer-guard");
    let f = d.write("box.reopenscad", DESIGN);
    let s = start(&f, &[]);
    let port = s.port;
    assert_eq!(s.get("/api/status").status, 200);
    let with = |headers: &[(&str, &str)]| s.send("GET", "/api/status", headers, "").status;
    // the page's own origin, by either name
    assert_eq!(with(&[("Origin", &format!("http://127.0.0.1:{port}"))]), 200);
    assert_eq!(with(&[("Origin", &format!("http://localhost:{port}")), ("Sec-Fetch-Site", "same-origin")]), 200);
    assert_eq!(s.raw(&format!("GET /api/status HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n")).status, 200);
    // another site's page, however it asks
    for origin in ["http://evil.example", "null", &format!("https://127.0.0.1:{port}"), &format!("http://127.0.0.1:{}", port.wrapping_add(1)), &format!("http://127.0.0.1.evil.example:{port}")] {
        let r = s.send("GET", "/api/status", &[("Origin", origin)], "");
        assert_eq!(r.status, 403, "Origin: {origin}");
        assert!(r.header("Access-Control-Allow-Origin").is_none());
    }
    assert_eq!(with(&[("Sec-Fetch-Site", "cross-site")]), 403);
    assert_eq!(with(&[("Sec-Fetch-Site", "same-site")]), 403);
    // a name that merely resolves to 127.0.0.1 (DNS rebinding), another port, no Host, two Hosts
    for host in ["evil.example", &format!("evil.example:{port}"), "127.0.0.1", &format!("127.0.0.1:{}", port.wrapping_add(1)), &format!("127.0.0.1:{port}.evil.example"), &format!("[::1]:{port}")] {
        let r = s.raw(&format!("GET /api/design HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"));
        assert_eq!(r.status, 403, "Host: {host}");
        assert!(!String::from_utf8_lossy(&r.body).contains("Case"), "nothing of the design leaks");
    }
    assert_eq!(s.raw("GET /api/status HTTP/1.0\r\n\r\n").status, 403);
    assert_eq!(s.raw(&format!("GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nHost: evil.example\r\nConnection: close\r\n\r\n")).status, 403);
    // the static page is guarded too
    assert_eq!(s.raw("GET / HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n").status, 403);

    // writes: JSON only (a cross-site form cannot send it), and from our origin only
    let body = r#"{"point":[1,2,3],"text":"hello"}"#;
    assert_eq!(s.send("POST", "/api/comments", &[("Content-Type", "text/plain")], body).status, 415);
    assert_eq!(s.send("POST", "/api/comments", &[("Content-Type", "application/x-www-form-urlencoded")], body).status, 415);
    assert_eq!(s.send("POST", "/api/comments", &[("Content-Type", "application/json"), ("Origin", "http://evil.example")], body).status, 403);
    assert!(!d.exists("box.comments.json"), "a refused request writes nothing");
    assert_eq!(s.send("PUT", "/api/comments", &[("Content-Type", "application/json")], body).status, 405);
    assert_eq!(s.send("OPTIONS", "/api/comments", &[("Origin", "http://evil.example"), ("Access-Control-Request-Method", "POST")], "").status, 403);
    // junk does not hang or crash it
    assert_eq!(s.raw("BLAH\r\n\r\n").status, 400);
    assert_eq!(s.raw(&format!("POST /api/comments HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: 99999999\r\n\r\n")).status, 413);
    assert_eq!(s.raw(&format!("POST /api/comments HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n")).status, 411);
    assert_eq!(s.get("/api/status").status, 200);
    // every answer forbids sniffing and framing
    let r = s.get("/");
    assert_eq!(r.status, 200);
    assert_eq!(r.header("X-Content-Type-Options").as_deref(), Some("nosniff"));
    assert!(r.header("Content-Security-Policy").unwrap().contains("frame-ancestors 'none'"));
    assert_eq!(r.header("Content-Type").as_deref(), Some("text/html; charset=utf-8"));
    assert!(String::from_utf8_lossy(&r.body).to_lowercase().contains("<!doctype html"));
}

#[test]
fn it_serves_only_the_page_and_the_files_the_design_uses() {
    let d = Dir::new("viewer-files");
    d.write("lib.reopenscad", "module lid() cube([40, 30, 2]);\n");
    let f = d.write("box.reopenscad", &format!("include <lib.reopenscad>\n{}", DESIGN.replace("cube([40, 30, 2]);", "lid();")));
    d.write("secret.txt", "not part of the design");
    d.write("other.reopenscad", "cube(1);\n");
    let s = start(&f, &[]);
    let root = d.0.canonicalize().unwrap();
    let abs = |name: &str| root.join(name).to_string_lossy().to_string();
    let enc = |p: &str| p.replace('%', "%25").replace(' ', "%20").replace('&', "%26").replace('+', "%2B");

    // the contract the page is written against is served with it
    let api = s.get("/API.md");
    assert!(api.status == 200 && String::from_utf8_lossy(&api.body).contains("### `GET /API.md`"), "{}", api.head);
    let design = s.get("/api/design").json();
    let files: Vec<String> = design.get("model").unwrap().get("files").unwrap().as_arr().unwrap().iter().map(|f| f.get("path").unwrap().as_str().unwrap().to_string()).collect();
    assert_eq!(files, vec![abs("box.reopenscad"), abs("lib.reopenscad")]);
    let r = s.get(&format!("/api/file?path={}", enc(&abs("lib.reopenscad"))));
    assert_eq!((r.status, String::from_utf8_lossy(&r.body).to_string()), (200, "module lid() cube([40, 30, 2]);\n".to_string()));

    // files that exist but that the design does not use, by every spelling
    for p in [abs("secret.txt"), abs("other.reopenscad"), "/etc/passwd".to_string(), "/etc/hosts".to_string(), format!("{}/../{}/secret.txt", abs(""), root.file_name().unwrap().to_string_lossy()), "secret.txt".to_string(), "../secret.txt".to_string(), format!("{}/./lib.reopenscad", root.display()), String::new()] {
        let r = s.get(&format!("/api/file?path={}", enc(&p)));
        assert!(r.status == 404 || r.status == 400, "{p}: {}", r.status);
        assert!(!String::from_utf8_lossy(&r.body).contains("not part of the design") && !String::from_utf8_lossy(&r.body).contains("root:"), "{p}");
    }
    // the page's files: plain names only
    assert_eq!(s.get("/index.html").status, 200);
    // every script the page names is served as a script (the page's files belong to the front end)
    let page = String::from_utf8_lossy(&s.get("/index.html").body).to_string();
    for src in page.split("src=\"").skip(1).map(|x| x.split('"').next().unwrap()).filter(|x| x.ends_with(".js") && !x.contains("://")) {
        let name = src.trim_start_matches("./").trim_start_matches('/');
        // the page is being written by someone else: only files that are there count
        if !std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("viewer/static").join(name).is_file() {
            continue;
        }
        let r = s.get(&format!("/{name}"));
        assert_eq!((r.status, r.header("Content-Type").as_deref()), (200, Some("text/javascript; charset=utf-8")), "{src}");
    }
    for p in ["/../../../../etc/passwd", "/%2e%2e/%2e%2e/%2e%2e/etc/passwd", "/..%2f..%2f..%2fetc%2fpasswd", "/static/../../etc/passwd", "/.%2e/secret.txt", "//etc/passwd", "/index.html/", "/%00", "/..\\..\\etc\\passwd", "/secret.txt", "/box.reopenscad", "/.git/config", "/api/../secret.txt", "/api/nothing"] {
        let r = s.raw(&format!("GET {p} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", s.port));
        assert_eq!(r.status, 404, "{p}");
        assert!(!String::from_utf8_lossy(&r.body).contains("root:"), "{p}");
    }
    assert_eq!(s.raw(&format!("GET /%zz HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", s.port)).status, 400);
    drop(s);

    // --assets DIR: files from disk, and a link out of the folder is not followed
    let assets = Dir::new("viewer-assets");
    assets.write("index.html", "<p>dev page</p>");
    std::fs::create_dir_all(assets.0.join("js")).unwrap();
    std::fs::write(assets.0.join("js/app.js"), "let a = 1;").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(d.0.join("secret.txt"), assets.0.join("leak.txt")).unwrap();
    let s = start(&f, &["--assets", &assets.0.to_string_lossy()]);
    assert_eq!(String::from_utf8_lossy(&s.get("/").body), "<p>dev page</p>");
    assert_eq!(String::from_utf8_lossy(&s.get("/js/app.js").body), "let a = 1;");
    assert_ne!(String::from_utf8_lossy(&s.get("/index.html").body), page, "the built-in page is not mixed in");
    assert_eq!(s.get("/leak.txt").status, 404);
    assert_eq!(s.get("/js/../../secret.txt").status, 404);
    // the page on disk is read on every request
    assets.write("index.html", "<p>edited</p>");
    assert_eq!(String::from_utf8_lossy(&s.get("/").body), "<p>edited</p>");
}

/// Decode the mesh format of API.md.
struct Mesh {
    verts: Vec<[f32; 3]>,
    tris: Vec<[u32; 3]>,
    src: Vec<u32>,
    flags: u32,
    bounds: [f32; 6],
}

fn decode(b: &[u8]) -> Mesh {
    let u = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    assert_eq!(&b[..4], b"RMSH");
    assert_eq!(u(4), 1, "version");
    let (v, t) = (u(8) as usize, u(12) as usize);
    assert_eq!(b.len(), 44 + 12 * v + 16 * t, "the size follows from the counts");
    let mut bounds = [0f32; 6];
    for (k, x) in bounds.iter_mut().enumerate() {
        *x = f(20 + 4 * k);
    }
    let verts = (0..v).map(|i| [f(44 + 12 * i), f(48 + 12 * i), f(52 + 12 * i)]).collect();
    let at = 44 + 12 * v;
    let tris = (0..t).map(|i| [u(at + 12 * i), u(at + 12 * i + 4), u(at + 12 * i + 8)]).collect();
    let at = at + 12 * t;
    let src = (0..t).map(|i| u(at + 4 * i)).collect();
    Mesh { verts, tris, src, flags: u(16), bounds }
}

fn volume(m: &Mesh) -> f64 {
    let mut v = 0.0;
    for t in &m.tris {
        let p: Vec<[f64; 3]> = t.iter().map(|i| m.verts[*i as usize].map(|c| c as f64)).collect();
        v += p[0][0] * (p[1][1] * p[2][2] - p[1][2] * p[2][1]) - p[0][1] * (p[1][0] * p[2][2] - p[1][2] * p[2][0]) + p[0][2] * (p[1][0] * p[2][1] - p[1][1] * p[2][0]);
    }
    v / 6.0
}

#[test]
fn meshes_round_trip_and_measurements_answer() {
    let d = Dir::new("viewer-mesh");
    let f = d.write("box.reopenscad", &format!("{DESIGN}part(\"Label\") translate([50, 0, 0]) square([10, 5]);\n"));
    d.write("box.measure.reopenscad", "row(\"case height\", nominal=20, model=bounds(\"Case\")[1].z);\n");
    let s = start(&f, &[]);
    let design = s.get("/api/design").json();
    assert_eq!(design.get("status").unwrap().as_str(), Some("ok"));
    let model = design.get("model").unwrap();
    assert_eq!(model.get("result").unwrap().as_str(), Some("pass"));

    let case = part(&design, "Case");
    let r = s.get(case.get("mesh").unwrap().get("url").unwrap().as_str().unwrap());
    assert_eq!((r.status, r.header("Content-Type").as_deref()), (200, Some("application/octet-stream")));
    let etag = r.header("ETag").unwrap();
    assert_eq!(Some(etag.as_str()), case.get("mesh").unwrap().get("etag").unwrap().as_str());
    assert_eq!(r.body.len() as f64, num(case.get("mesh").unwrap(), "bytes"));
    let m = decode(&r.body);
    assert_eq!((m.verts.len() as f64, m.tris.len() as f64, m.flags), (num(case, "vertices"), num(case, "triangles"), 0));
    assert_eq!(m.bounds, [0.0, 0.0, 0.0, 40.0, 30.0, 20.0]);
    assert!((volume(&m) - num(case, "volume")).abs() < 1e-3, "{} against {}", volume(&m), num(case, "volume"));
    assert!((num(case, "volume") - (40.0 * 30.0 * 20.0 - 36.0 * 26.0 * 18.0)).abs() < 1e-6);
    // every triangle knows the source line that made it
    let sources = s.get("/api/sources").json();
    let list = sources.get("sources").unwrap().as_arr().unwrap();
    for id in &m.src {
        assert!(*id >= 1, "a triangle without a source");
        let src = &list[*id as usize - 1];
        assert_eq!(num(src, "id"), *id as f64);
        let line = num(src, "line");
        assert!((2.0..=5.0).contains(&line), "the case is written on lines 2 to 5, not {line}");
        assert!(src.get("file").unwrap().as_str().unwrap().ends_with("box.reopenscad"));
    }
    // the same tag again: nothing is sent
    let again = s.send("GET", "/api/parts/0/mesh", &[("If-None-Match", &etag)], "");
    assert_eq!((again.status, again.body.len()), (304, 0));
    assert_eq!(s.send("GET", "/api/parts/0/mesh", &[("If-None-Match", "\"something-else\"")], "").status, 200);
    assert_eq!(s.get("/api/parts/9/mesh").status, 404);
    assert_eq!(s.get("/api/parts/-1/mesh").status, 404);
    // a 2D part comes as flat triangles
    let label = part(&design, "Label");
    assert_eq!(num(label, "dimension"), 2.0);
    let m2 = decode(&s.get("/api/parts/2/mesh").body);
    assert_eq!((m2.flags, m2.verts.len(), m2.tris.len()), (1, 4, 2));
    assert!(m2.verts.iter().all(|v| v[2] == 0.0));

    // states carry one matrix per part, row by row
    let states = model.get("states").unwrap().as_arr().unwrap();
    assert_eq!(states.iter().map(|s| s.get("name").unwrap().as_str().unwrap()).collect::<Vec<_>>(), vec!["assembled", "open"]);
    let lid_open = &states[1].get("parts").unwrap().as_arr().unwrap()[1];
    let mat: Vec<f64> = lid_open.get("matrix").unwrap().as_arr().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
    assert_eq!(mat, vec![1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 30.0, 0.0, 0.0, 0.0, 1.0]);
    assert_eq!(lid_open.get("hidden").unwrap().as_bool(), Some(false));
    // checks with their source lines
    let checks = model.get("checks").unwrap().as_arr().unwrap();
    assert_eq!(checks.len(), 2);
    assert_eq!((checks[0].get("status").unwrap().as_str(), num(&checks[0], "line"), checks[0].get("message").unwrap().as_str()), (Some("pass"), 8.0, Some("lid clears the case")));
    assert_eq!(model.get("parameters").unwrap().as_arr().unwrap()[0].get("name").unwrap().as_str(), Some("wall"));
    // added later: the header, what a parameter means, and both sides of a measurement
    assert_eq!(model.get("header").unwrap().as_str(), Some(""));
    assert_eq!(model.get("parameters").unwrap().as_arr().unwrap()[0].get("description"), Some(&Json::Null));
    let marks = checks[0].get("marks").unwrap().as_arr().unwrap();
    assert_eq!(marks.iter().map(|m| m.get("part").unwrap().as_str().unwrap()).collect::<Vec<_>>(), ["Lid", "Case"]);
    assert_eq!((marks[0].get("at").unwrap().as_vec3(), marks[0].get("label").unwrap().as_str()), (checks[0].get("at").unwrap().as_vec3(), Some("closest point")));
    // the page draws the stick from `to` and says `needs`
    assert_eq!((marks[0].get("to").unwrap().as_vec3(), marks[1].get("to").unwrap().as_vec3()), (marks[1].get("at").unwrap().as_vec3(), None));
    assert!(checks[0].get("needs").unwrap().as_arr().unwrap()[0].get("words").unwrap().as_str().is_some());

    // gap between two parts, in a state
    let g = s.get("/api/gap?a=Lid&b=Case").json();
    assert_eq!((num(&g, "distance"), g.get("relation").unwrap().as_str()), (1.0, Some("apart")));
    assert_eq!(num(&s.get("/api/gap?a=Lid&b=Case&state=open").json(), "distance"), 31.0);
    assert_eq!(s.get("/api/gap?a=Lid&b=Nope").status, 404);
    assert_eq!(s.get("/api/gap?a=Lid").status, 400);
    assert_eq!(s.get("/api/gap?a=Lid&b=Case&state=shut").status, 404);
    // a section through the case wall: an outer and an inner outline
    let sec = s.get("/api/section?origin=0,0,10&normal=0,0,2").json();
    let parts = sec.get("parts").unwrap().as_arr().unwrap();
    assert_eq!(parts.len(), 1, "the plane at z = 10 meets only the case: {sec}");
    assert_eq!(parts[0].get("part").unwrap().as_str(), Some("Case"));
    assert_eq!(parts[0].get("loops").unwrap().as_arr().unwrap().len(), 2);
    assert!((num(&parts[0], "area") - (1200.0 - 36.0 * 26.0)).abs() < 1e-9);
    assert_eq!(sec.get("normal").unwrap().as_vec3(), Some([0.0, 0.0, 1.0]));
    let open = s.get("/api/section?origin=0,0,52&normal=0,0,1&state=open").json();
    assert_eq!(open.get("parts").unwrap().as_arr().unwrap()[0].get("part").unwrap().as_str(), Some("Lid"));
    assert_eq!(s.get("/api/section?origin=0,0&normal=0,0,1").status, 400);
    assert_eq!(s.get("/api/section?origin=0,0,0&normal=0,0,0").status, 400);
    // the measurement file's rows
    let ms = s.get("/api/measurements").json();
    let row = &ms.get("rows").unwrap().as_arr().unwrap()[0];
    assert_eq!((row.get("label").unwrap().as_str(), num(row, "difference")), (Some("case height"), 0.0));
    assert_eq!(model.get("pieces").unwrap().as_arr().unwrap().len(), 0, "nothing is split here");
    // deviation needs a shown scan, and says so
    let dev = s.get("/api/deviation");
    assert_eq!(dev.status, 400);
    assert!(dev.json().get("error").unwrap().get("message").unwrap().as_str().unwrap().contains("shows no scan"));
}

/// An open tray 60 x 40 x 20 with 2 mm walls, as a binary STL.
fn tray_stl() -> Vec<u8> {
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
    faces([-30.0, -20.0, 0.0], [30.0, 20.0, 20.0], false);
    faces([-28.0, -18.0, 2.0], [28.0, 18.0, 20.0], true);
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

/// `RDEV`: magic, version, count, JSON length, `count` f32, then the JSON.
fn decode_deviation(b: &[u8]) -> (Vec<f32>, Json) {
    assert_eq!(&b[..4], b"RDEV");
    let u = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(u(4), 1);
    let (count, text) = (u(8), u(12));
    assert_eq!(b.len(), 16 + count * 4 + text);
    let values = (0..count).map(|i| f32::from_le_bytes(b[16 + i * 4..20 + i * 4].try_into().unwrap())).collect();
    (values, Json::parse(std::str::from_utf8(&b[16 + count * 4..]).unwrap()).unwrap())
}

#[test]
fn deviation_colours_a_scan_against_the_parts() {
    let d = Dir::new("viewer-deviation");
    std::fs::write(d.0.join("tray.stl"), tray_stl()).unwrap();
    // the model is 1 mm narrower than the scan on the +x side and the same elsewhere
    let f = d.write("tray.reopenscad", "raw = scan(\"tray.stl\");\npart(\"Scan\", ref=true) show(raw);\npart(\"Model\") difference() { translate([-30, -20, 0]) cube([59, 40, 20]); translate([-28, -18, 2]) cube([56, 36, 20]); }\n");
    let s = start(&f, &[]);
    let design = s.get("/api/design").json();
    let scan = part(&design, "Scan");
    assert_eq!((scan.get("scan"), part(&design, "Model").get("scan")), (Some(&Json::Bool(true)), Some(&Json::Bool(false))));
    let r = s.get("/api/deviation?scan=Scan&part=Model");
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    let (values, j) = decode_deviation(&r.body);
    // one value per vertex of the scan's mesh, in that mesh's order
    let mesh = decode(&s.get(scan.get("mesh").unwrap().get("url").unwrap().as_str().unwrap()).body);
    assert_eq!(values.len(), mesh.verts.len());
    assert_eq!((j.get("on").unwrap().as_str(), j.get("scan").unwrap().as_str(), num(&j, "index"), num(&j, "count")), (Some("scan"), Some("Scan"), num(scan, "index"), values.len() as f64));
    for (v, d) in mesh.verts.iter().zip(&values) {
        // the outer +x wall of the scan stands 1 mm outside the model; the rest lies on it
        let want = if v[0] > 29.9 { 1.0 } else { 0.0 };
        if v[0] > 29.9 || v[0] < 27.0 {
            assert!((d - want).abs() < 1e-3, "at {v:?}: {d}, expected {want}");
        }
    }
    assert_eq!(j.get("status").unwrap().as_str(), Some("ok"));
    assert!((num(j.get("max").unwrap(), "value") - 1.0).abs() < 1e-6 && num(&j, "samples") > 1000.0, "{j}");
    let worst = &j.get("regions").unwrap().as_arr().unwrap()[0];
    assert!((num(worst, "signed_max") - 1.0).abs() < 1e-6 && worst.get("at").unwrap().as_arr().unwrap()[0].as_f64().unwrap() > 29.0, "{worst}");
    // the other way round: the part coloured by how far the scan is from it
    let (on_part, j2) = decode_deviation(&s.get("/api/deviation?part=Model&on=part").body);
    assert_eq!((j2.get("on").unwrap().as_str(), num(&j2, "index")), (Some("part"), num(part(&design, "Model"), "index")));
    assert_eq!(on_part.len() as f64, num(part(&design, "Model"), "vertices"));
    // every corner of the model lies on the scan (its +x wall ends on the scan's floor and sides)
    assert!(on_part.iter().all(|v| v.abs() < 1e-4), "{on_part:?}");
    // mistakes are named
    assert_eq!(s.get("/api/deviation?scan=Model").status, 400);
    assert_eq!(s.get("/api/deviation?scan=Nope").status, 404);
    assert_eq!(s.get("/api/deviation?part=Scan").status, 400);
    assert_eq!(s.get("/api/deviation?on=part").status, 200, "one model part, so it is the one");
    assert_eq!(s.get("/api/deviation?p=200").status, 400);
}

/// A closed box as a binary STL, two triangles a side.
fn box_stl(lo: [f64; 3], hi: [f64; 3]) -> Vec<u8> {
    let mut tris: Vec<[[f64; 3]; 3]> = Vec::new();
    for axis in 0..3 {
        for side in 0..2 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let at = |a: usize, b: usize| {
                let mut p = [0.0; 3];
                p[axis] = if side == 1 { hi[axis] } else { lo[axis] };
                p[u] = if a == 1 { hi[u] } else { lo[u] };
                p[v] = if b == 1 { hi[v] } else { lo[v] };
                p
            };
            let (a, b, c, d) = (at(0, 0), at(1, 0), at(1, 1), at(0, 1));
            tris.extend(if side == 1 { [[a, b, c], [a, c, d]] } else { [[a, c, b], [a, d, c]] });
        }
    }
    let mut b = vec![0u8; 80];
    b.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for t in &tris {
        b.extend_from_slice(&[0u8; 12]);
        for x in t.iter().flatten() {
            b.extend_from_slice(&(*x as f32).to_le_bytes());
        }
        b.extend_from_slice(&[0u8; 2]);
    }
    b
}

/// The values of `/api/deviation?on=part` for part `Model`, with the vertex each belongs to.
fn on_part(s: &Server) -> Vec<([f32; 3], f32)> {
    let design = s.get("/api/design").json();
    let r = s.get("/api/deviation?part=Model&on=part");
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    let (values, j) = decode_deviation(&r.body);
    assert_eq!(j.get("status").unwrap().as_str(), Some("ok"), "{j}");
    let mesh = decode(&s.get(part(&design, "Model").get("mesh").unwrap().get("url").unwrap().as_str().unwrap()).body);
    assert_eq!(values.len(), mesh.verts.len());
    mesh.verts.into_iter().zip(values).collect()
}

#[test]
fn deviation_on_a_part_is_signed_by_the_model_and_blank_where_no_scan_is() {
    let d = Dir::new("viewer-deviation-part");
    // the scan is a plain 40 x 40 x 10 block
    std::fs::write(d.0.join("block.stl"), box_stl([0.0; 3], [40.0, 40.0, 10.0])).unwrap();
    // the model has a rib 9 high on top that the scan lacks, and an arm reaching 30 past it
    let f = d.write(
        "rib.reopenscad",
        "part(\"Scan\", ref=true) show(scan(\"block.stl\"));\npart(\"Model\") union() { cube([40, 40, 10]); translate([18, 5, 10]) cube([4, 30, 9]); translate([40, 15, 0]) cube([30, 10, 10]); }\n",
    );
    let s = start(&f, &[]);
    let (mut rib, mut arm, mut block) = (0, 0, 0);
    for (v, value) in on_part(&s) {
        if v[2] > 18.9 {
            // the top of the rib: the scan is 9 below, inside the model's outline, so minus
            assert!((value + 9.0).abs() < 1e-3, "top of the missing rib at {v:?}: {value}, expected -9");
            rib += 1;
        } else if v[0] > 69.9 {
            // the end of the arm: no scan within reach, so no value
            assert!(value.is_nan(), "end of the arm at {v:?}: {value}, expected NaN");
            arm += 1;
        } else if v[0] < 40.1 && v[2] < 10.1 {
            assert!(value.abs() < 1e-4, "on the block at {v:?}: {value}, expected 0");
            block += 1;
        }
    }
    assert!(rib >= 4 && arm >= 4 && block >= 8, "{rib} rib, {arm} arm, {block} block vertices");
    drop(s);
    // a model 1 mm smaller all round: the scan lies outside it everywhere, so plus
    let f = d.write("small.reopenscad", "part(\"Scan\", ref=true) show(scan(\"block.stl\"));\npart(\"Model\") translate([1, 1, 1]) cube([38, 38, 8]);\n");
    let s = start(&f, &[]);
    let values = on_part(&s);
    assert!(values.len() >= 8 && values.iter().all(|(_, x)| (x - 1.0).abs() < 1e-4), "{values:?}");
}

#[test]
fn states_checks_and_print_sections_say_what_the_page_needs() {
    let d = Dir::new("viewer-added");
    let f = d.write(
        "h.reopenscad",
        "part(\"Base\") cube([40, 30, 10]);\npart(\"Lid\", print=[180, 0, 0]) translate([0, 0, 9]) cube([40, 30, 3]);\npart(\"Pin\") translate([50, 0, 0]) cube(4);\nstate(\"open\") { move(\"Lid\", around=frame([0, 30, 10], [0, 90, 0]), angle=110); move(\"Pin\", [0, 0, 5]); hide(\"Base\"); }\ncheck(gap(\"Pin\", \"Base\") >= 5, \"pin clear\");\ncheck(volume(\"Lid\") > 0 && bounds(\"Pin\")[0].x > 0, \"two parts\");\ncheck(1 < 2, \"no parts\");\nsplit(\"Base\", at=frame([20, 0, 0], [0, 90, 0]), pins=0);\n",
    );
    let s = start(&f, &[]);
    let design = s.get("/api/design").json();
    let model = design.get("model").unwrap_or_else(|| panic!("{design}"));
    // the moves of a state, as written: a turn about an axis, a shift, a hide
    let states = model.get("states").unwrap().as_arr().unwrap();
    assert_eq!(states[0].get("moves").unwrap().as_arr().unwrap().len(), 0, "the assembled state moves nothing");
    let moves = states[1].get("moves").unwrap().as_arr().unwrap();
    assert_eq!(moves.len(), 3);
    let nums = |j: &Json| -> Vec<f64> { j.as_arr().unwrap().iter().map(|x| x.as_f64().unwrap()).collect() };
    assert_eq!((moves[0].get("part").unwrap().as_str(), moves[0].get("kind").unwrap().as_str(), num(&moves[0], "angle"), num(&moves[0], "index")), (Some("Lid"), Some("move"), 110.0, 1.0));
    let axis = moves[0].get("axis").unwrap();
    assert_eq!(nums(axis.get("origin").unwrap()), [0.0, 30.0, 10.0]);
    let dir = nums(axis.get("direction").unwrap());
    assert!((dir[0] - 1.0).abs() < 1e-9 && dir[1].abs() < 1e-9 && dir[2].abs() < 1e-9, "the frame's Z after [0, 90, 0] is +X: {dir:?}");
    assert_eq!(nums(moves[0].get("translate").unwrap()), [0.0, 0.0, 0.0]);
    assert_eq!((nums(moves[1].get("translate").unwrap()), matches!(moves[1].get("axis").unwrap(), Json::Null), num(&moves[1], "angle")), (vec![0.0, 0.0, 5.0], true, 0.0));
    assert_eq!((moves[2].get("kind").unwrap().as_str(), moves[2].get("part").unwrap().as_str()), (Some("hide"), Some("Base")));
    // each check lists the parts its measurements named
    let checks = model.get("checks").unwrap().as_arr().unwrap();
    let parts_of = |c: &Json| -> Vec<String> { c.get("parts").unwrap().as_arr().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect() };
    assert_eq!(parts_of(&checks[0]), ["Pin", "Base"]);
    assert_eq!(parts_of(&checks[1]), ["Lid", "Pin"]);
    assert!(parts_of(&checks[2]).is_empty());
    assert!(num(&checks[0], "seconds") >= 0.0);
    // a section in print pose: each printed unit in its own bed coordinates
    let cut = s.get("/api/section?origin=0,0,1&normal=0,0,1&pose=print").json();
    assert_eq!(cut.get("pose").unwrap().as_str(), Some("print"));
    let units = cut.get("parts").unwrap().as_arr().unwrap();
    let names: Vec<&str> = units.iter().map(|u| u.get("name").unwrap().as_str().unwrap()).collect();
    assert_eq!(names, ["Base 1", "Base 2", "Lid", "Pin"]);
    // the lid is 3 thick and lies on the bed upside down: 1 mm up cuts its full 40 x 30
    let lid = &units[2];
    assert!((num(lid, "area") - 1200.0).abs() < 1e-6 && matches!(lid.get("piece").unwrap(), Json::Null) && lid.get("print_matrix").is_some(), "{lid}");
    // each half of the base lies flat (no pose has overhang, so the lowest wins): the plane cuts its 20 x 30
    assert!((num(&units[0], "area") - 600.0).abs() < 1e-6 && (num(&units[1], "area") - 600.0).abs() < 1e-6 && num(&units[0], "piece") == 0.0, "the two halves of the base: {cut}");
    // in the assembly the lid is at z = 9..12, so the same plane misses it
    let cut = s.get("/api/section?origin=0,0,1&normal=0,0,1").json();
    assert_eq!(cut.get("parts").unwrap().as_arr().unwrap().iter().map(|u| u.get("part").unwrap().as_str().unwrap()).collect::<Vec<_>>(), ["Base", "Pin"]);
    assert_eq!(s.get("/api/section?origin=0,0,1&normal=0,0,1&pose=sideways").status, 400);
    // on the bed `part=` may name a piece, a part, or both; in the assembly only a part
    let names = |query: &str| {
        let r = s.get(&format!("/api/section?origin=0,0,1&normal=0,0,1&{query}"));
        assert_eq!(r.status, 200, "{query}: {}", String::from_utf8_lossy(&r.body));
        r.json().get("parts").unwrap().as_arr().unwrap().iter().map(|u| u.get("name").unwrap().as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(names("pose=print&part=Base%202"), ["Base 2"]);
    assert_eq!(names("pose=print&part=Base%201&part=Lid"), ["Base 1", "Lid"]);
    assert_eq!(names("pose=print&part=Base"), ["Base 1", "Base 2"]);
    assert_eq!(s.get("/api/section?origin=0,0,1&normal=0,0,1&pose=print&part=Base%203").status, 404);
    assert_eq!(s.get("/api/section?origin=0,0,1&normal=0,0,1&part=Base%201").status, 404, "a piece has no place of its own in the assembly");
}

#[test]
fn a_save_reaches_the_page_and_a_broken_save_keeps_the_last_good_model() {
    let d = Dir::new("viewer-watch");
    let f = d.write("box.reopenscad", DESIGN);
    let s = start(&f, &[]);
    let mut ev = s.events();
    let first = ev.wait("state", |_| true);
    assert_eq!((num(&first, "revision"), first.get("status").unwrap().as_str(), first.get("out_of_date").unwrap().as_bool()), (1.0, Some("ok"), Some(false)));
    ev.wait("comments", |_| true);
    let before = s.get("/api/design").json();
    let (case_tag, lid_tag) = (part(&before, "Case").get("mesh").unwrap().get("etag").unwrap().as_str().unwrap().to_string(), part(&before, "Lid").get("mesh").unwrap().get("etag").unwrap().as_str().unwrap().to_string());

    // a save that changes the lid only
    std::thread::sleep(Duration::from_millis(30));
    d.write("box.reopenscad", &DESIGN.replace("cube([40, 30, 2]);", "cube([40, 30, 3]);"));
    let e = ev.wait("state", |j| num(j, "revision") == 2.0 && j.get("building").unwrap().as_bool() == Some(false));
    assert_eq!((e.get("status").unwrap().as_str(), num(&e, "model_revision")), (Some("ok"), 2.0));
    let after = s.get("/api/design").json();
    assert_eq!(num(part(&after, "Lid"), "volume"), 3600.0);
    assert_eq!(part(&after, "Case").get("mesh").unwrap().get("etag").unwrap().as_str(), Some(case_tag.as_str()), "an unchanged part keeps its tag");
    assert_ne!(part(&after, "Lid").get("mesh").unwrap().get("etag").unwrap().as_str(), Some(lid_tag.as_str()));
    assert_eq!(s.send("GET", "/api/parts/0/mesh", &[("If-None-Match", &case_tag)], "").status, 304);
    assert_eq!(s.send("GET", "/api/parts/1/mesh", &[("If-None-Match", &lid_tag)], "").status, 200);

    // a save that does not build: the model stays and is marked out of date
    d.write("box.reopenscad", &DESIGN.replace("cube([40, 30, 2]);", "cube([40, 30, 3]);").replace("wall = 2;", "wall = 2;\npart(\"Broken\") cube(oops);"));
    let e = ev.wait("state", |j| num(j, "revision") == 3.0 && j.get("building").unwrap().as_bool() == Some(false));
    assert_eq!((e.get("status").unwrap().as_str(), e.get("out_of_date").unwrap().as_bool(), num(&e, "model_revision")), (Some("error"), Some(true), 2.0));
    let err = e.get("error").unwrap();
    assert_eq!(num(err, "line"), 2.0);
    assert!(err.get("file").unwrap().as_str().unwrap().ends_with("box.reopenscad"));
    assert!(err.get("message").unwrap().as_str().unwrap().contains("oops"), "{err}");
    let stale = s.get("/api/design").json();
    assert_eq!((num(&stale, "revision"), num(stale.get("model").unwrap(), "revision"), stale.get("out_of_date").unwrap().as_bool()), (3.0, 2.0, Some(true)));
    assert_eq!(stale.get("model").unwrap().get("parts").unwrap().as_arr().unwrap().len(), 2, "the last good parts are still listed");
    assert_eq!(num(part(&stale, "Lid"), "volume"), 3600.0);
    assert_eq!(s.get("/api/parts/1/mesh").status, 200, "and their meshes are still served");
    assert_eq!(num(&s.get("/api/gap?a=Lid&b=Case").json(), "revision"), 2.0);

    // the fix
    d.write("box.reopenscad", DESIGN);
    let e = ev.wait("state", |j| num(j, "revision") == 4.0 && j.get("building").unwrap().as_bool() == Some(false));
    assert_eq!((e.get("status").unwrap().as_str(), e.get("out_of_date").unwrap().as_bool(), e.get("error").unwrap()), (Some("ok"), Some(false), &Json::Null));
    assert_eq!(part(&s.get("/api/design").json(), "Lid").get("mesh").unwrap().get("etag").unwrap().as_str(), Some(lid_tag.as_str()), "the same solid, the same tag");

    // a file pulled in by a later save is watched from then on
    d.write("extra.reopenscad", "module knob() cube(4);\n");
    d.write("box.reopenscad", &format!("include <extra.reopenscad>\n{DESIGN}part(\"Knob\") translate([60, 0, 0]) knob();\n"));
    ev.wait("state", |j| num(j, "revision") == 5.0 && j.get("status").unwrap().as_str() == Some("ok") && j.get("building").unwrap().as_bool() == Some(false));
    d.write("extra.reopenscad", "module knob() cube(6);\n");
    ev.wait("state", |j| num(j, "revision") == 6.0 && j.get("building").unwrap().as_bool() == Some(false));
    assert_eq!(num(part(&s.get("/api/design").json(), "Knob"), "volume"), 216.0);
}

#[test]
fn comments_survive_the_page_and_the_command_line_writing_at_once() {
    let d = Dir::new("viewer-comments");
    let f = d.write("box.reopenscad", DESIGN);
    let s = start(&f, &[]);
    let mut ev = s.events();
    ev.wait("comments", |j| num(j, "open") == 0.0);

    let r = s.post("/api/comments", r#"{"part":"Lid","point":[10,5,23],"normal":[0,0,1],"state":"open","text":"this corner is too sharp"}"#);
    assert_eq!(r.status, 201, "{}", String::from_utf8_lossy(&r.body));
    let c = r.json();
    let c = c.get("comment").unwrap();
    assert_eq!((num(c, "id"), c.get("author").unwrap().as_str(), c.get("state").unwrap().as_str(), c.get("resolved").unwrap().as_bool()), (1.0, Some("user"), Some("open"), Some(false)));
    assert_eq!(num(c.get("design").unwrap(), "revision"), 1.0);
    assert_eq!(c.get("created").unwrap().as_str().unwrap().len(), 20);
    ev.wait("comments", |j| num(j, "open") == 1.0);

    // what the server refuses
    for (body, status) in [
        (r#"{"point":[1,2,3],"text":""}"#, 400),
        (r#"{"point":[1,2],"text":"x"}"#, 400),
        (r#"{"point":[1,2,3],"text":"x","part":"Nope"}"#, 400),
        (r#"{"point":[1,2,3],"text":"x","state":"shut"}"#, 400),
        (r#"{"point":[1,2,3],"text":"x","author":"mallory"}"#, 400),
        (r#"{"point":[1,2,3],"text":"x""#, 400),
        (r#"[1]"#, 400),
    ] {
        assert_eq!(s.post("/api/comments", body).status, status, "{body}");
    }
    assert_eq!(s.post("/api/comments/99/replies", r#"{"text":"x"}"#).status, 404);
    assert_eq!(s.post("/api/comments/abc/replies", r#"{"text":"x"}"#).status, 404);
    assert_eq!(s.send("DELETE", "/api/comments/99", &[], "").status, 404);

    // the page adds comments while the command line answers one
    let port = s.port;
    let mut workers = Vec::new();
    for t in 0..6 {
        workers.push(std::thread::spawn(move || {
            for k in 0..5 {
                let body = format!(r#"{{"part":"Case","point":[{t},{k},0],"text":"from the page {t}.{k}"}}"#);
                let req = format!("POST /api/comments HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
                c.write_all(req.as_bytes()).unwrap();
                let mut reply = String::new();
                c.read_to_string(&mut reply).unwrap();
                assert!(reply.starts_with("HTTP/1.1 201"), "{reply}");
            }
        }));
    }
    for t in 0..4 {
        let f = f.clone();
        workers.push(std::thread::spawn(move || {
            for k in 0..5 {
                let o = run(&["comments", &f, "--reply", "1", &format!("answer {t}.{k}")]);
                assert_eq!(o.code, 0, "{}", o.show());
            }
        }));
    }
    for w in workers {
        w.join().unwrap();
    }
    let all = s.get("/api/comments").json();
    let list = all.get("comments").unwrap().as_arr().unwrap();
    assert_eq!(list.len(), 31, "no comment was lost");
    let mut ids: Vec<usize> = list.iter().map(|c| num(c, "id") as usize).collect();
    ids.sort();
    assert_eq!(ids, (1..=31).collect::<Vec<_>>(), "every comment has its own number");
    let replies = list[0].get("replies").unwrap().as_arr().unwrap();
    assert_eq!(replies.len(), 20, "no reply was lost");
    assert!(replies.iter().all(|r| r.get("author").unwrap().as_str() == Some("agent")));
    let mut texts: Vec<&str> = list.iter().skip(1).map(|c| c.get("text").unwrap().as_str().unwrap()).collect();
    texts.sort();
    texts.dedup();
    assert_eq!(texts.len(), 30);
    // the file on disk is whole JSON, and no temporary or lock file is left
    let on_disk = Json::parse(&std::fs::read_to_string(d.0.join("box.comments.json")).unwrap()).unwrap();
    assert_eq!(on_disk.get("comments").unwrap().as_arr().unwrap().len(), 31);
    assert_eq!(num(&on_disk, "next_id"), 32.0);
    let left: Vec<String> = std::fs::read_dir(&d.0).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.contains(".tmp") || n.ends_with(".lock")).collect();
    assert!(left.is_empty(), "{left:?}");
    ev.wait("comments", |j| num(j, "open") == 31.0);

    // reply, resolve with a closing word, reopen, delete
    let r = s.post("/api/comments/2/replies", r#"{"text":"agreed"}"#);
    assert_eq!(r.status, 201);
    assert_eq!(r.json().get("comment").unwrap().get("replies").unwrap().as_arr().unwrap()[0].get("author").unwrap().as_str(), Some("user"));
    let r = s.post("/api/comments/2/resolve", r#"{"text":"done in the last save"}"#).json();
    let c = r.get("comment").unwrap();
    assert_eq!((c.get("resolved").unwrap().as_bool(), c.get("replies").unwrap().as_arr().unwrap().len()), (Some(true), 2));
    assert!(c.get("resolved_at").unwrap().as_str().is_some());
    assert_eq!(num(&s.get("/api/comments").json(), "open"), 30.0);
    let r = s.post("/api/comments/2/resolve", r#"{"resolved":false}"#).json();
    assert_eq!(r.get("comment").unwrap().get("resolved").unwrap().as_bool(), Some(false));
    assert_eq!(s.send("DELETE", "/api/comments/2", &[], "").status, 200);
    let list = s.get("/api/comments").json();
    assert_eq!(list.get("comments").unwrap().as_arr().unwrap().len(), 30);
    // a number is never used twice
    assert_eq!(num(s.post("/api/comments", r#"{"point":[0,0,0],"text":"after a delete"}"#).json().get("comment").unwrap(), "id"), 32.0);
    // the command line's changes reach the page
    assert_eq!(run(&["comments", &f, "--resolve", "1"]).code, 0);
    ev.wait("comments", |j| num(j, "open") == 30.0);

    // a damaged file is reported and never overwritten
    std::fs::write(d.0.join("box.comments.json"), "{ this is not json").unwrap();
    assert_eq!(s.get("/api/comments").status, 500);
    assert_eq!(s.post("/api/comments", r#"{"point":[0,0,0],"text":"x"}"#).status, 500);
    assert_eq!(std::fs::read_to_string(d.0.join("box.comments.json")).unwrap(), "{ this is not json");
}

#[test]
fn pieces_of_a_split_part_are_listed_with_their_meshes() {
    let d = Dir::new("viewer-pieces");
    let f = d.write("b.reopenscad", "part(\"Body\") difference() { cube([60, 40, 30]); translate([8, 8, 8]) cube([44, 24, 30]); }\nsplit(\"Body\", at=frame([30, 0, 0], [0, 90, 0]), pins=2);\n");
    let s = start(&f, &[]);
    let design = s.get("/api/design").json();
    let model = design.get("model").unwrap();
    assert_eq!(model.get("parts").unwrap().as_arr().unwrap().len(), 1, "the whole body stays one part");
    let pieces = model.get("pieces").unwrap().as_arr().unwrap();
    assert_eq!(pieces.iter().map(|p| p.get("name").unwrap().as_str().unwrap()).collect::<Vec<_>>(), ["Body 1", "Body 2"]);
    assert_eq!((pieces[0].get("part").unwrap().as_str(), num(&pieces[0], "part_index"), num(&pieces[0], "pegs"), num(&pieces[1], "holes")), (Some("Body"), 0.0, 2.0, 2.0));
    let mut total = 0.0;
    for p in pieces {
        let mesh = p.get("mesh").unwrap();
        let r = s.get(mesh.get("url").unwrap().as_str().unwrap());
        assert_eq!(r.status, 200);
        let etag = r.header("ETag").unwrap();
        assert_eq!(Some(etag.as_str()), mesh.get("etag").unwrap().as_str());
        let m = decode(&r.body);
        assert_eq!((m.tris.len() as f64, m.verts.len() as f64), (num(p, "triangles"), num(p, "vertices")));
        assert!((volume(&m) - num(p, "volume")).abs() < 0.05, "{} against {}", volume(&m), num(p, "volume"));
        total += volume(&m);
        assert_eq!(s.send("GET", mesh.get("url").unwrap().as_str().unwrap(), &[("If-None-Match", &etag)], "").status, 304);
    }
    let whole = num(&model.get("parts").unwrap().as_arr().unwrap()[0], "volume");
    assert!(total < whole && whole - total < 30.0, "the pieces are the body less the play around the pins: {total} of {whole}");
    assert_eq!(s.get("/api/pieces/2/mesh").status, 404);
}

#[test]
fn a_shot_carries_its_simulation_and_solves_nothing() {
    let d = Dir::new("viewer-shots");
    let f = d.write("arm.reopenscad", include_str!("../../../designs/solver-examples/sensor-arm.reopenscad"));
    let s = start(&f, &[]);
    let design = s.get("/api/design").json();
    let shots = design.get("model").unwrap().get("animations").unwrap().as_arr().unwrap()[0].get("shots").unwrap().as_arr().unwrap();
    let x: Vec<f64> = shots.iter().map(|s| num(s, "exaggerate")).collect();
    assert_eq!(x, [0.0, 10.0, 10.0, 0.0, 0.0]);
    assert!(shots.iter().all(|s| s.get("sim").unwrap().as_str() == Some("camera") && s.get("show").unwrap().as_str() == Some("strength")));
    assert!(!d.0.join(".cache/solves").exists(), "opening a design starts no solve");
}

// ---------- simulations: how far one is, and what is not simulated ----------

const LOADED: &str = r#"push = 20;
petg = material("PETG", infill=40, walls=3);
part("Wall", ref=true) translate([-10, -20, -20]) cube([10, 60, 60]);
part("Arm", print=[90, 0, 0], material=petg) cube([100, 20, 10]);
loads("shelf", lasting="sustained") {
  fix("Arm", on="Wall");
  force("Arm", [0, 0, -push], in=[[90, 0, 10], [100, 20, 10]]);
}
check(deflection("Arm", setup="shelf") <= 5, "sags little");
"#;

#[test]
fn canned_engine() {
    canned::enter();
}

fn text<'a>(j: &'a Json, key: &str) -> &'a str {
    j.get(key).and_then(|x| x.as_str()).unwrap_or("")
}
/// The newest run of a `progress` event, if it solves anything.
fn last_run(j: &Json) -> Option<&Json> {
    j.get("runs")?.as_arr()?.last()
}
fn solve_of(run: &Json) -> &Json {
    &run.get("solves").unwrap().as_arr().unwrap()[0]
}

#[test]
fn the_page_hears_how_far_a_solve_is_and_when_it_ends() {
    let d = Dir::new("viewer-progress");
    let f = d.write("arm.reopenscad", LOADED);
    let s = start(&f, &[]);
    let mut events = s.events();
    events.wait("progress", |j| j.get("runs").unwrap().as_arr().unwrap().is_empty());
    let path = f.clone();
    let check = std::thread::spawn(move || canned::fake(&["check", &path], "sleep=2"));
    let j = events.wait("progress", |j| last_run(j).is_some_and(|r| text(r, "status") == "running" && text(solve_of(r), "status") == "running"));
    let (run, x) = (last_run(&j).unwrap(), solve_of(last_run(&j).unwrap()));
    assert_eq!((text(run, "command"), run.get("variant").unwrap().as_bool()), ("check", Some(false)));
    assert_eq!((text(x, "solver"), text(x, "setup"), text(x, "part")), ("structure", "shelf", "Arm"));
    assert_eq!(num(x, "estimate"), 1.0);
    // the clock goes on without a word from the engine
    events.wait("progress", |j| last_run(j).is_some_and(|r| num(solve_of(r), "elapsed") > 1.0));
    let j = events.wait("progress", |j| last_run(j).is_some_and(|r| text(r, "status") == "done"));
    let x = solve_of(last_run(&j).unwrap());
    assert_eq!((text(x, "status"), num(x, "cells")), ("solved", 1000.0));
    assert_eq!(check.join().unwrap().code, 0);
    assert_eq!(text(last_run(&s.get("/api/progress").json()).unwrap(), "status"), "done");
}

#[test]
fn a_killed_solve_does_not_run_for_ever_and_a_variant_says_so() {
    let d = Dir::new("viewer-killed");
    let f = d.write("arm.reopenscad", LOADED);
    let s = start(&f, &[]);
    let mut events = s.events();
    let mut child = canned::command(&["check", &f, "-D", "push=21"], "sleep=50").stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let j = events.wait("progress", |j| last_run(j).is_some_and(|r| text(r, "status") == "running"));
    assert_eq!(last_run(&j).unwrap().get("variant").unwrap().as_bool(), Some(true));
    let before = Instant::now();
    child.kill().unwrap();
    child.wait().unwrap();
    events.wait("progress", |j| last_run(j).is_some_and(|r| text(r, "status") == "lost"));
    assert!(before.elapsed() < Duration::from_secs(20), "seen by its lock, not by a time limit");
}

#[test]
fn a_solve_without_an_answer_gives_its_reason_and_nobody_listening_costs_nothing() {
    let d = Dir::new("viewer-no-answer");
    let f = d.write("arm.reopenscad", LOADED);
    // no viewer has ever opened it: no record
    canned::fake(&["check", &f], "safety=3");
    assert!(!d.0.join(".cache/progress").exists());
    let s = start(&f, &[]);
    let mut events = s.events();
    canned::fake(&["check", &f], "unknown=the_part_is_not_held");
    let j = events.wait("progress", |j| last_run(j).is_some_and(|r| text(r, "status") == "done"));
    let x = solve_of(last_run(&j).unwrap());
    assert_eq!(text(x, "status"), "no_answer");
    assert!(text(x, "reason").contains("the part is not held"), "{x:?}");
}

#[test]
fn not_simulated_is_neither_a_failure_nor_a_doubt() {
    let d = Dir::new("viewer-waiting");
    let f = d.write("arm.reopenscad", LOADED);
    let s = start(&f, &[]);
    let model = s.get("/api/design").json().get("model").unwrap().clone();
    assert_eq!(text(&model, "result"), "not_simulated");
    assert_eq!(num(model.get("summary").unwrap(), "not_simulated"), 1.0);
    assert_eq!(num(model.get("summary").unwrap(), "out_of_date"), 0.0, "there never was a result");
    let field = model.get("fields").unwrap().as_arr().unwrap()[0].clone();
    assert_eq!((text(&field, "solver"), text(&field, "status"), text(&field, "why")), ("structure", "not_simulated", "never"));
    // the material is told when it is set, and only then
    let design = s.get("/api/design").json();
    let m = part(&design, "Arm").get("material").unwrap().clone();
    assert_eq!((text(&m, "name"), num(&m, "walls"), num(&m, "infill"), num(&m, "layer")), ("PETG", 3.0, 40.0, 0.2));
    assert!(num(&m, "e") > num(&m, "e_z") && m.get("given").unwrap().as_arr().unwrap().is_empty());
    assert!(matches!(part(&design, "Wall").get("material"), Some(Json::Null)));
    for c in model.get("checks").unwrap().as_arr().unwrap() {
        assert_eq!((text(c, "status"), c.get("not_simulated").unwrap().as_bool()), ("unknown", Some(true)));
        assert_eq!(c.get("setups").unwrap().as_arr().unwrap()[0].as_str(), Some("shelf"));
    }
    // each check says what sort it is
    let kinds: Vec<_> = model.get("checks").unwrap().as_arr().unwrap().iter().map(|c| (text(c, "kind"), text(c, "study"))).collect();
    assert_eq!(kinds, [("strength", "shelf")]);
    // on the command line it still is no pass
    assert_eq!(run(&["check", &f, "--no-solve"]).code, 1);

    // a result of another engine was there once: the page can say that it is out of date
    canned::fake(&["check", &f], "safety=3");
    let mut events = s.events();
    d.write("arm.reopenscad", &format!("{LOADED}check(false, \"really wrong\");\n"));
    events.wait("state", |j| num(j, "model_revision") >= 2.0 && j.get("building").and_then(|x| x.as_bool()) == Some(false));
    let model = s.get("/api/design").json().get("model").unwrap().clone();
    assert_eq!(text(&model, "result"), "fail", "a real failure stays one");
    assert_eq!(num(model.get("summary").unwrap(), "out_of_date"), 1.0);
    let field = model.get("fields").unwrap().as_arr().unwrap()[0].clone();
    assert_eq!((text(&field, "why"), num(&field, "last_safety")), ("version", 3.0));
}

#[test]
fn a_check_says_its_kind_also_through_a_function_of_the_design() {
    let d = Dir::new("viewer-kinds");
    let f = d.write(
        "arm.reopenscad",
        &LOADED.replace("check(", "function wall(p) = thickness(p);\ncheck(volume(\"Arm\") > 1, \"size\");\ncheck(wall(\"Arm\") > 1, \"wall\");\ncheck(volume(\"Arm\") < 1 && safety(\"Arm\", setup=\"shelf\") > 2, \"mixed\");\ncheck("),
    );
    let design = start(&f, &[]).get("/api/design").json();
    let kinds: Vec<(String, String)> = design.get("model").unwrap().get("checks").unwrap().as_arr().unwrap().iter().map(|c| (text(c, "message").to_string(), text(c, "kind").to_string())).collect();
    for (m, k) in [("size", "geometry"), ("wall", "printing"), ("mixed", "strength"), ("sags little", "strength")] {
        assert!(kinds.contains(&(m.to_string(), k.to_string())), "{m} should be {k}: {kinds:?}");
    }
}

#[test]
fn a_lightening_is_a_simulation_with_a_shape_before_and_after() {
    let d = Dir::new("viewer-lighten");
    let f = d.write("arm.reopenscad", include_str!("../../../designs/solver-examples/lightened-arm.reopenscad"));
    let s = start(&f, &[]);
    let model = s.get("/api/design").json().get("model").unwrap().clone();
    let entry = model.get("fields").unwrap().as_arr().unwrap().iter().find(|e| text(e, "solver") == "lighten").expect("an entry").clone();
    assert_eq!((text(&entry, "setup"), text(&entry, "part"), text(&entry, "status"), text(&entry, "why")), ("lighten Arm", "Arm", "not_simulated", "never"));
    assert!(entry.get("kinds").unwrap().as_arr().unwrap().is_empty());
    assert_eq!(num(entry.get("asked").unwrap(), "to"), 0.5);
    // its load is solved on the lighter shape: it waits too, and did not fail
    let load = model.get("fields").unwrap().as_arr().unwrap().iter().find(|e| text(e, "setup") == "lamp").unwrap();
    assert_eq!((text(load, "status"), text(load, "why")), ("not_simulated", "shape"));
    // what reads the lightening is of its kind; the rest of the checks stay what they are and wait
    let kind = |m: &str| {
        let c = model.get("checks").unwrap().as_arr().unwrap().iter().find(|c| text(c, "message") == m).unwrap();
        (text(c, "kind").to_string(), text(c, "study").to_string(), c.get("not_simulated").unwrap().as_bool())
    };
    assert_eq!(kind("at least a fifth lighter"), ("lightening".into(), "lighten Arm".into(), Some(true)));
    assert_eq!(kind("bends less than 1.5 mm"), ("strength".into(), "lamp".into(), Some(true)));
    // the original is there before anything ran, the other shapes are not
    let before = s.get("/api/lighten?setup=lighten%20Arm&kind=before");
    assert_eq!((before.status, &before.body[..4]), (200, &b"RMSH"[..]));
    for (query, code) in [("setup=lighten%20Arm&kind=after", 404), ("setup=lighten%20Arm&kind=step&at=1", 404), ("setup=other&kind=before", 404), ("setup=lighten%20Arm&kind=x", 400)] {
        assert_eq!(s.get(&format!("/api/lighten?{query}")).status, code, "{query}");
    }
}

#[test]
fn a_failed_overhang_check_tells_the_page_what_hangs() {
    let d = Dir::new("hangs");
    let f = d.write(
        "a.reopenscad",
        "part(\"Tee\", print=[90, 0, 0]) union() { cube([4, 20, 4]); translate([-8, 15, 0]) cube([20, 5, 4]); }\npart(\"Block\") translate([40, 0, 0]) cube(5);\ncheck(overhang(\"Tee\") == 0, \"tee\");\ncheck(overhang(\"Block\") == 0, \"block\");\n",
    );
    let design = start(&f, &[]).get("/api/design").json();
    let checks = design.get("model").unwrap().get("checks").unwrap().as_arr().unwrap();
    let hangs = |k: usize| checks[k].get("hangs").unwrap().as_arr().unwrap();
    assert!(hangs(1).is_empty(), "nothing to say when it prints");
    let tee = &hangs(0)[0];
    let num = |j: &Json, k: &str| j.get(k).unwrap().as_f64().unwrap();
    assert_eq!((hangs(0).len(), tee.get("part").unwrap().as_str(), tee.get("down").unwrap().as_vec3()), (1, Some("Tee"), Some([0.0, -1.0, 0.0])));
    assert_eq!(num(tee, "count") as usize, tee.get("regions").unwrap().as_arr().unwrap().len());
    // both arms, 8 x 4 mm each, 15 mm above the bed
    assert!((num(tee, "area") - 64.0).abs() < 1e-6, "{}", num(tee, "area"));
    assert!((num(&tee.get("regions").unwrap().as_arr().unwrap()[0], "height") - 15.0).abs() < 1e-6);
}
