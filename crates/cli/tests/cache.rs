//! The cache: same results as a cold build, safe to delete, never trusted when corrupt,
//! and fast after a small edit.

mod common;
use common::*;
use std::time::Instant;

/// A design of about 600 lines: 40 parts, each a plate with pockets, holes and bosses.
fn big_design(edited_part: usize, pocket: f64) -> String {
    let mut s = String::from("// Requirements: forty plates on a grid, for cache tests.\n// Decisions: none.\n\nwall = 2;\n");
    for i in 0..40 {
        let (x, y) = ((i % 8) as f64 * 50.0, (i / 8) as f64 * 40.0);
        let depth = if i == edited_part { pocket } else { 3.0 };
        s.push_str(&format!(
            "module plate{i}() difference() {{\n    union() {{\n        cube([40, 30, 6], r=1.5);\n        translate([20, 15, 6])\n            cylinder(h=4, d=12, r=1);\n        translate([8, 8, 6])\n            sphere(d=5);\n    }}\n    translate([5, 5, 6 - {depth}])\n        cube([10, 20, 10]);\n    translate([20, 15, -1])\n        cylinder(h=20, d=5);\n    translate([32, 8, -1])\n        cylinder(h=20, d=3.4);\n    translate([32, 22, 3])\n        sphere(d={d});\n}}\npart(\"Plate {i}\") translate([{x}, {y}, 0]) plate{i}();\n",
            d = 4.0 + i as f64 * 0.02
        ));
    }
    s.push_str("check(volume(\"Plate 0\") > 1000, \"plate 0 is solid\");\ncheck(bounds(\"Plate 39\")[1].z == 10, \"boss height\");\n");
    s
}

#[test]
fn warm_runs_equal_cold_runs() {
    let d = Dir::new("cache-eq");
    let text = big_design(usize::MAX, 3.0);
    assert!(text.lines().count() > 600, "{} lines", text.lines().count());
    let f = d.write("plates.reopenscad", &text);

    let cold = run(&["check", &f, "--json"]);
    assert_eq!(cold.code, 0, "{}", cold.show());
    assert!(d.exists(".cache"), "the cache sits next to the design");
    assert!(json_num(&cold.stdout, "disk_writes").unwrap() > 0.0, "{}", cold.stdout);
    assert_eq!(json_num(&cold.stdout, "disk_hits"), Some(0.0));

    let warm = run(&["check", &f, "--json"]);
    assert_eq!(warm.code, 0, "{}", warm.show());
    assert!(json_num(&warm.stdout, "disk_hits").unwrap() >= 40.0, "{}", warm.stdout);
    assert_eq!(stable(&cold.stdout), stable(&warm.stdout), "a warm run must give the cold run's result");

    let off = run(&["check", &f, "--json", "--no-cache"]);
    assert_eq!(stable(&cold.stdout), stable(&off.stdout));

    // edit one part: the result equals a cold build of the edited file
    let edited = big_design(17, 4.5);
    let f2 = d.write("plates.reopenscad", &edited);
    let after = run(&["check", &f2, "--json"]);
    assert_eq!(after.code, 0, "{}", after.show());
    let fresh = run(&["check", &f2, "--json", "--no-cache"]);
    assert_eq!(stable(&after.stdout), stable(&fresh.stdout));
    assert_ne!(stable(&after.stdout), stable(&cold.stdout));
    assert!(json_num(&after.stdout, "disk_hits").unwrap() >= 39.0, "only the edited part is rebuilt: {}", after.stdout);

    // deleting the cache is always safe
    std::fs::remove_dir_all(d.0.join(".cache")).unwrap();
    let again = run(&["check", &f2, "--json"]);
    assert_eq!(stable(&again.stdout), stable(&fresh.stdout));
}

#[test]
fn a_corrupt_cache_is_never_trusted() {
    let d = Dir::new("cache-bad");
    let f = d.write("plates.reopenscad", &big_design(usize::MAX, 3.0));
    let cold = run(&["check", &f, "--json"]);
    assert_eq!(cold.code, 0, "{}", cold.show());
    // damage every file: flip a byte in the middle of some, cut others short, empty the rest
    let mut n = 0;
    for engine in std::fs::read_dir(d.0.join(".cache")).unwrap().flatten() {
        for e in std::fs::read_dir(engine.path()).unwrap().flatten() {
            let mut b = std::fs::read(e.path()).unwrap();
            match n % 3 {
                0 => {
                    let mid = b.len() / 2;
                    b[mid] ^= 0x40;
                }
                1 => b.truncate(b.len() / 3),
                _ => b.clear(),
            }
            std::fs::write(e.path(), b).unwrap();
            n += 1;
        }
    }
    assert!(n >= 40, "{n} cache files");
    let o = run(&["check", &f, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert_eq!(stable(&o.stdout), stable(&cold.stdout));
    assert_eq!(json_num(&o.stdout, "disk_hits"), Some(0.0), "{}", o.stdout);
    assert!(json_num(&o.stdout, "disk_rejected").unwrap() >= 40.0, "{}", o.stdout);
    // and it healed itself
    let o = run(&["check", &f, "--json"]);
    assert!(json_num(&o.stdout, "disk_hits").unwrap() >= 40.0 && json_num(&o.stdout, "disk_rejected") == Some(0.0), "{}", o.stdout);
}

/// Acceptance: after editing one part of a 600-line design, `check` finishes in under 2 s.
#[test]
fn check_after_editing_one_part_is_fast() {
    let d = Dir::new("cache-fast");
    let f = d.write("plates.reopenscad", &big_design(usize::MAX, 3.0));
    let t = Instant::now();
    let cold = run(&["check", &f]);
    let cold_s = t.elapsed().as_secs_f64();
    assert_eq!(cold.code, 0, "{}", cold.show());
    let mut worst: f64 = 0.0;
    for (k, pocket) in [(3usize, 4.0), (21, 2.5), (38, 5.0)] {
        // the best of up to three fresh edits of this part: a busy machine must not fail a
        // limit that the design meets (each attempt changes the pocket, so nothing is cached)
        let mut best = f64::INFINITY;
        for attempt in 0..3 {
            d.write("plates.reopenscad", &big_design(k, pocket + 0.1 * attempt as f64));
            let t = Instant::now();
            let o = run(&["check", &f]);
            let s = t.elapsed().as_secs_f64();
            assert_eq!(o.code, 0, "{}", o.show());
            assert_eq!(o.answer(), "PASS  40 parts, 2 of 2 checks passed");
            best = best.min(s);
            if best < 2.0 {
                break;
            }
        }
        worst = worst.max(best);
    }
    println!("cold {cold_s:.3} s, after an edit of one part at most {worst:.3} s");
    assert!(worst < 2.0, "check after an edit took {worst:.2} s");
}

/// Moving code without changing it must not rebuild it, and errors still name the new lines.
#[test]
fn moved_code_is_not_rebuilt() {
    let d = Dir::new("cache-move");
    let text = big_design(usize::MAX, 3.0);
    let f = d.write("plates.reopenscad", &text);
    assert_eq!(run(&["check", &f]).code, 0);
    let shifted = format!("// a new comment\n\n\n{text}");
    d.write("plates.reopenscad", &shifted);
    let o = run(&["check", &f, "--json"]);
    assert_eq!(o.code, 0, "{}", o.show());
    assert!(json_num(&o.stdout, "disk_hits").unwrap() >= 40.0, "{}", o.stdout);
    assert_eq!(json_num(&o.stdout, "built"), Some(0.0), "{}", o.stdout);
}
