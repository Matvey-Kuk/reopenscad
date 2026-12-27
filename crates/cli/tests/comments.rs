//! `reopenscad comments FILE`.

mod common;
use common::*;
use reopenscad::comments::{NewComment, Store};
use std::path::Path;

fn pinned(f: &str) -> Store {
    let store = Store::for_design(Path::new(f));
    store.add(&NewComment { part: Some("Lid".into()), point: [10.0, 5.0, 32.0], normal: Some([0.0, 0.0, 1.0]), state: "open".into(), text: "The corner is too sharp here.\nRound it?".into(), author: "user".into(), revision: Some(3) }).unwrap();
    store.add(&NewComment { part: Some("Case".into()), point: [0.0, 25.0, 15.0], normal: None, state: "assembled".into(), text: "Wall feels thin".into(), author: "user".into(), revision: Some(3) }).unwrap();
    store
}

#[test]
fn lists_answers_and_resolves() {
    let d = Dir::new("comments");
    let f = d.write("case.reopenscad", EXAMPLE);
    let o = run(&["comments", &f]);
    assert_eq!((o.code, o.stdout.as_str()), (0, "NONE  no comments on case.reopenscad\n"));
    assert!(!d.exists("case.comments.json"), "listing writes nothing");

    let store = pinned(&f);
    let o = run(&["comments", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert_eq!(lines[0], "OPEN  2 open comments, 0 resolved");
    assert!(lines[1].starts_with("  #1  Lid at [10.0, 5.0, 32.0], state open   20") && lines[1].ends_with("   user"), "{}", o.show());
    assert_eq!((lines[2], lines[3]), ("      The corner is too sharp here.", "      Round it?"));
    assert!(lines[4].starts_with("  #2  Case at [0.0, 25.0, 15.0]   20"), "{}", o.show());
    assert_eq!(lines.len(), 6);

    // check mentions them in one line, and still passes
    let o = run(&["check", &f]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(o.stdout.lines().nth(1), Some("  note  2 open comments: reopenscad comments case.reopenscad"));
    assert!(run(&["check", &f, "--json"]).stdout.contains("\"open_comments\":2"));

    let o = run(&["comments", &f, "--reply", "1", "Rounded to r=2 on line 14."]);
    assert_eq!((o.code, o.stdout.as_str()), (0, "OK  replied to comment #1\n"), "{}", o.show());
    let o = run(&["comments", &f, "--resolve", "#2", "Wall is 2 mm; thickness check passes."]);
    assert_eq!((o.code, o.stdout.as_str()), (0, "OK  resolved comment #2\n"), "{}", o.show());
    let o = run(&["comments", &f]);
    let lines: Vec<&str> = o.stdout.lines().collect();
    assert_eq!(lines[0], "OPEN  1 open comment, 1 resolved");
    assert_eq!(lines[4], "      > agent: Rounded to r=2 on line 14.");
    assert_eq!(lines[5], "  resolved, not shown: #2 (--all shows them)");
    let o = run(&["comments", &f, "--all"]);
    assert!(o.stdout.contains("  resolved:\n  #2  Case at") && o.stdout.contains("      > agent: Wall is 2 mm; thickness check passes."), "{}", o.show());
    assert_eq!(run(&["check", &f]).stdout.lines().nth(1), Some("  note  1 open comment: reopenscad comments case.reopenscad"));

    // --json: everything, open first
    let o = run(&["comments", &f, "--json"]);
    assert_eq!(o.stdout.lines().count(), 1);
    assert!(o.stdout.starts_with("{\"command\":\"comments\"") && o.stdout.contains("\"result\":\"listed\",\"exit_code\":0,\"open\":1,\"resolved\":1"), "{}", o.stdout);
    assert!(o.stdout.contains("\"point\":[10,5,32],\"normal\":[0,0,1],\"state\":\"open\",\"text\":\"The corner is too sharp here.\\nRound it?\",\"author\":\"user\""), "{}", o.stdout);
    assert!(o.stdout.contains("\"design\":{\"revision\":3,\"mtime\":\"20"), "{}", o.stdout);
    let o = run(&["comments", &f, "--reply", "1", "second", "--json"]);
    assert!(o.stdout.contains("\"result\":\"replied\"") && o.stdout.contains("\"text\":\"second\""), "{}", o.stdout);

    // everything resolved
    assert_eq!(run(&["comments", &f, "--resolve", "1"]).code, 0);
    assert_eq!(run(&["comments", &f]).first(), "DONE  0 open comments, 2 resolved");
    assert_eq!(run(&["check", &f]).stdout.lines().count(), 1, "nothing to mention");
    assert_eq!(run(&["comments", &f, "--reopen", "1"]).stdout, "OK  reopened comment #1\n");
    assert_eq!(store.list().unwrap().len(), 2);
}

#[test]
fn mistakes_and_a_damaged_file() {
    let d = Dir::new("comments-bad");
    let f = d.write("case.reopenscad", EXAMPLE);
    pinned(&f);
    for args in [vec!["comments"], vec!["comments", "/nonexistent.reopenscad"], vec!["comments", &f, "--reply", "9", "x"], vec!["comments", &f, "--reply", "1"], vec!["comments", &f, "--reply", "one", "x"], vec!["comments", &f, "--reply", "1", "  "], vec!["comments", &f, "stray text"], vec!["comments", &f, "--reply", "1", "a", "b"], vec!["comments", &f, "--reply", "1", "x", "--resolve", "2"]] {
        let o = run(&args);
        assert_eq!(o.code, 3, "{args:?}: {}", o.show());
        assert!(o.stdout.is_empty() && !o.stderr.is_empty(), "{args:?}: {}", o.show());
    }
    assert!(run(&["comments", &f, "--reply", "9", "x"]).stderr.contains("there is no comment 9; the design has 1, 2"));

    std::fs::write(d.0.join("case.comments.json"), "{\"comments\": [").unwrap();
    let o = run(&["comments", &f]);
    assert_eq!(o.code, 2, "{}", o.show());
    assert!(o.first().starts_with("ERROR  ") && o.first().contains("case.comments.json is damaged") && o.first().contains("not overwritten"), "{}", o.show());
    assert_eq!(run(&["comments", &f, "--reply", "1", "x"]).code, 2);
    assert_eq!(std::fs::read_to_string(d.0.join("case.comments.json")).unwrap(), "{\"comments\": [");
    // check still runs; it just has nothing to say about comments
    assert_eq!(run(&["check", &f]).code, 0);
}
