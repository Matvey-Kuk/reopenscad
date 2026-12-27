//! `reopenscad comments FILE`: list, answer and resolve the comments pinned in the viewer.

use super::*;
use crate::comments::{is_resolved, Store};
use crate::json::Json;
use std::path::Path;

pub const SUMMARY: &str = "List, answer and resolve pinned comments";

const FLAGS: &[Flag] = &[
    opt("add", "\"text\": pin a new comment, for the person to read in the viewer; with --at and/or --part, else at the middle of the design"),
    opt("at", "x,y,z: where a comment added with --add points, in assembly coordinates (mm)"),
    PART,
    STATE,
    opt("reply", "ID \"text\": answer a comment"),
    opt("resolve", "ID [\"text\"]: mark a comment resolved, with an optional closing answer"),
    opt("reopen", "ID: mark a resolved comment open again"),
    flag("all", "list resolved comments in full too"),
    flag("wait", "wait until the person adds, answers or changes a comment, then list; run it in the background"),
    JSON,
    HELP,
];

pub fn run(argv: &[String]) -> u8 {
    let args = match parse("comments", "FILE [--add \"text\" [--at x,y,z] [--part NAME] [--state NAME]] [--reply ID \"text\"] [--resolve ID [\"text\"]] [--reopen ID] [--all] [--json]", argv, FLAGS) {
        Ok(a) => a,
        Err(code) => return code,
    };
    match run_inner(&args) {
        Ok(code) => code,
        Err(e) => usage_error("comments", &e),
    }
}

fn id_arg(args: &Args, flag: &str) -> Result<Option<usize>, UsageError> {
    match args.value(flag) {
        None => Ok(None),
        Some(v) => v.trim().trim_start_matches('#').parse::<usize>().map(Some).map_err(|_| UsageError(format!("`--{flag}` needs a comment number such as 3, got `{v}`"))),
    }
}

fn s<'a>(c: &'a Json, key: &str) -> &'a str {
    c.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

/// `2026-12-25T10:00:00Z` as `2026-12-25 10:00`.
fn short_time(t: &str) -> String {
    t.get(..16).map_or(t.to_string(), |x| x.replace('T', " "))
}

/// The lines of one comment: where, when, who; the text; the replies.
pub fn comment_lines(c: &Json) -> Vec<String> {
    let id = c.get("id").and_then(|i| i.as_f64()).map_or(0, |i| i as usize);
    let part = match c.get("part").and_then(|p| p.as_str()) {
        Some(p) => format!("{p} at "),
        None => "at ".to_string(),
    };
    let point = c.get("point").and_then(|p| p.as_vec3()).map_or("?".to_string(), report::point);
    let state = match s(c, "state") {
        "" | "assembled" => String::new(),
        st => format!(", state {st}"),
    };
    let mut lines = vec![format!("  #{id}  {part}{point}{state}   {}   {}", short_time(s(c, "created")), s(c, "author"))];
    for l in s(c, "text").lines() {
        lines.push(format!("      {l}"));
    }
    for r in c.get("replies").and_then(|r| r.as_arr()).unwrap_or(&[]) {
        let mut text = s(r, "text").lines();
        lines.push(format!("      > {}: {}", s(r, "author"), text.next().unwrap_or("")));
        for l in text {
            lines.push(format!("        {l}"));
        }
    }
    lines
}

/// How many comments of a design are open. A missing or damaged file counts as none.
pub fn open_count(design: &Path) -> usize {
    Store::for_design(design).list().map_or(0, |l| l.iter().filter(|c| !is_resolved(c)).count())
}

fn run_inner(args: &Args) -> Result<u8, UsageError> {
    let file = design_file(args)?;
    let address = crate::session::Address::parse(&file);
    if address.rev.is_some() {
        return Err(UsageError("comments belong to the design on disk, not to a revision; leave `@REV` out".into()));
    }
    let json = args.has("json");
    let store = Store::for_design(Path::new(&address.path));
    if args.has("wait") {
        if args.value("add").is_some() || ["reply", "resolve", "reopen"].iter().any(|f| args.value(f).is_some()) {
            return Err(UsageError("--wait only waits and lists; leave out --add, --reply, --resolve and --reopen".into()));
        }
        // the file as it is now; any change to it ends the wait
        let path = crate::comments::path_for(Path::new(&address.path));
        let before = std::fs::read(&path).ok();
        while std::fs::read(&path).ok() == before {
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
    let (reply, resolve, reopen) = (id_arg(args, "reply")?, id_arg(args, "resolve")?, id_arg(args, "reopen")?);
    if [reply, resolve, reopen].iter().filter(|x| x.is_some()).count() > 1 {
        return Err(UsageError("one of --reply, --resolve and --reopen at a time".into()));
    }
    if let Some(text) = args.value("add") {
        if reply.is_some() || resolve.is_some() || reopen.is_some() || args.positional.len() > 1 {
            return Err(UsageError("`--add \"text\"` makes a new comment; it does not go with --reply, --resolve, --reopen or more text".into()));
        }
        return add(args, &address.path, &store, text, json);
    }
    if args.value("at").is_some() || args.value("part").is_some() || args.value("state").is_some() {
        return Err(UsageError("--at, --part and --state say where a new comment goes: give `--add \"text\"` with them".into()));
    }
    let text = args.positional.get(1).map(|t| t.as_str());
    if args.positional.len() > 2 {
        return Err(UsageError("put the text in quotes: it must be one argument".into()));
    }
    if reply.is_none() && resolve.is_none() && text.is_some() {
        return Err(UsageError(format!("`{}`: text needs `--reply ID` or `--resolve ID` before it", text.unwrap())));
    }
    let changed = if let Some(id) = reply {
        let Some(text) = text else { return Err(UsageError("`--reply ID` needs the answer after it, in quotes".into())) };
        Some(("replied to", store.reply(id, "agent", text)))
    } else if let Some(id) = resolve {
        Some(("resolved", store.resolve(id, true, "agent", text)))
    } else {
        reopen.map(|id| ("reopened", store.resolve(id, false, "agent", None)))
    };
    if let Some((what, result)) = changed {
        return match result {
            Ok(c) => {
                if json {
                    println!("{}", Json::obj().with("command", Json::str("comments")).with("file", Json::str(&address.path)).with("result", Json::str(what.split(' ').next().unwrap_or(what))).with("exit_code", Json::int(0)).with("comment", c));
                } else {
                    let id = c.get("id").and_then(|i| i.as_f64()).map_or(0, |i| i as usize);
                    println!("OK  {what} comment #{id}");
                }
                Ok(exit::PASS)
            }
            // a number that does not exist, an empty text: the caller's mistake
            Err(e) if e.starts_with("there is no comment") || e.starts_with("the text") => Err(UsageError(e)),
            Err(e) => {
                println!("ERROR  {e}");
                Ok(exit::BUILD)
            }
        };
    }

    let list = match store.list() {
        Ok(l) => l,
        Err(e) => {
            if json {
                println!("{}", Json::obj().with("command", Json::str("comments")).with("file", Json::str(&address.path)).with("result", Json::str("error")).with("exit_code", Json::int(exit::BUILD as usize)).with("error", Json::str(e)));
            } else {
                println!("ERROR  {e}");
            }
            return Ok(exit::BUILD);
        }
    };
    let open: Vec<&Json> = list.iter().filter(|c| !is_resolved(c)).collect();
    let resolved: Vec<&Json> = list.iter().filter(|c| is_resolved(c)).collect();
    if json {
        println!(
            "{}",
            Json::obj()
                .with("command", Json::str("comments"))
                .with("file", Json::str(&address.path))
                .with("comments_file", Json::str(store.path.to_string_lossy()))
                .with("result", Json::str("listed"))
                .with("exit_code", Json::int(0))
                .with("open", Json::int(open.len()))
                .with("resolved", Json::int(resolved.len()))
                .with("comments", Json::Arr(open.iter().chain(resolved.iter()).map(|c| (*c).clone()).collect()))
        );
        return Ok(exit::PASS);
    }
    if list.is_empty() {
        println!("NONE  no comments on {}", report::file_name(&address.path));
        return Ok(exit::PASS);
    }
    println!("{}  {}, {} resolved", if open.is_empty() { "DONE" } else { "OPEN" }, report::plural(open.len(), "open comment"), resolved.len());
    for c in &open {
        for l in comment_lines(c) {
            println!("{l}");
        }
    }
    if !resolved.is_empty() {
        if args.has("all") {
            println!("  resolved:");
            for c in &resolved {
                for l in comment_lines(c) {
                    println!("{l}");
                }
            }
        } else {
            let ids: Vec<String> = resolved.iter().map(|c| format!("#{}", c.get("id").and_then(|i| i.as_f64()).map_or(0, |i| i as usize))).collect();
            println!("  resolved, not shown: {} (--all shows them)", report::shorten(ids, 12, "comments").join(" "));
        }
    }
    Ok(exit::PASS)
}

/// `--add "text"`: a new comment by `agent`, pinned to a point of the design.
fn add(args: &Args, path: &str, store: &Store, text: &str, json: bool) -> Result<u8, UsageError> {
    let at = match args.value("at") {
        None => None,
        Some(t) => {
            let n: Vec<f64> = t.trim().trim_start_matches('[').trim_end_matches(']').split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if n.len() != 3 || t.split(',').count() != 3 {
                return Err(UsageError(format!("`--at {t}`: write a point in mm as x,y,z")));
            }
            Some([n[0], n[1], n[2]])
        }
    };
    let (part, state) = (args.value("part").map(|p| p.to_string()), args.value("state").unwrap_or("assembled").to_string());
    // the design says whether the names exist and where its middle is; a design that does
    // not build can still be commented on, at a point that is given
    let session = crate::session::Session::open(path, true, None);
    let run = session.run(&crate::session::RunOptions { overrides: Vec::new(), expr: None, skip_checks: true, ..Default::default() });
    session.cache.trim();
    let mut point = at;
    match &run {
        Ok(run) => {
            let built = run.built.measured();
            let Some(si) = built.state_index(&state) else {
                let hint = reopenscad_lang::diag::did_you_mean(&state, built.states.iter().map(|x| x.name.as_str()));
                return Err(UsageError(format!("the design has no state \"{state}\"{hint}")));
            };
            let middle = |b: ([f64; 3], [f64; 3])| [(b.0[0] + b.1[0]) / 2.0, (b.0[1] + b.1[1]) / 2.0, (b.0[2] + b.1[2]) / 2.0];
            let bounds_of = |i: usize| built.mesh_in_state(i, si).and_then(|m| m.bounds()).or(built.parts[i].bounds);
            match &part {
                Some(p) => {
                    let Some(i) = built.part_index(p) else {
                        let hint = reopenscad_lang::diag::did_you_mean(p, built.parts.iter().map(|x| x.name.as_str()));
                        return Err(UsageError(format!("the design has no part \"{p}\"{hint}")));
                    };
                    point = point.or_else(|| bounds_of(i).map(middle));
                }
                None => {
                    // the middle of everything that is shown
                    let mut all: Option<([f64; 3], [f64; 3])> = None;
                    for i in (0..built.parts.len()).filter(|i| built.parts[*i].piece_of.is_none() && !built.pose(*i, si).hidden) {
                        if let Some((lo, hi)) = bounds_of(i) {
                            all = Some(match all {
                                None => (lo, hi),
                                Some((a, b)) => ([a[0].min(lo[0]), a[1].min(lo[1]), a[2].min(lo[2])], [b[0].max(hi[0]), b[1].max(hi[1]), b[2].max(hi[2])]),
                            });
                        }
                    }
                    point = point.or_else(|| all.map(middle));
                }
            }
        }
        Err(f) if point.is_none() => return Err(UsageError(format!("the design does not build ({}), so there is no middle to pin the comment to; give `--at x,y,z`", f.message.lines().next().unwrap_or("")))),
        Err(_) => {}
    }
    let new = crate::comments::NewComment { part, point: point.unwrap_or([0.0; 3]), normal: None, state, text: text.to_string(), author: "agent".into(), revision: None };
    match store.add(&new) {
        Ok(c) => {
            let id = c.get("id").and_then(|i| i.as_f64()).map_or(0, |i| i as usize);
            if json {
                println!("{}", Json::obj().with("command", Json::str("comments")).with("file", Json::str(path)).with("result", Json::str("added")).with("exit_code", Json::int(0)).with("comment", c));
            } else {
                println!("OK  added comment #{id} at {}{}", report::point(new.point), new.part.as_ref().map_or(String::new(), |p| format!(" on {p}")));
            }
            Ok(exit::PASS)
        }
        Err(e) if e.starts_with("the text") || e.starts_with("the point") => Err(UsageError(e)),
        Err(e) => {
            println!("ERROR  {e}");
            Ok(exit::BUILD)
        }
    }
}
