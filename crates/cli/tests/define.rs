//! `-D` and designs of several files.

mod common;
use common::*;

#[test]
fn a_value_reaches_used_files_that_include_the_same_parameters() {
    let d = Dir::new("define-used");
    d.write("params.reopenscad", "size = 10;\ntwice = 2 * size;\n");
    d.write("body.reopenscad", "include <params.reopenscad>\nmodule body() cube([size, size, twice]);\n");
    // its own variable that only has the same name
    d.write("other.reopenscad", "size = 3;\nfunction other() = size;\n");
    let f = d.write(
        "a.reopenscad",
        "include <params.reopenscad>\nuse <body.reopenscad>\nuse <other.reopenscad>\npart(\"Body\") body();\ncheck(volume(\"Body\") == 2 * size * size * size, \"one size everywhere\");\ncheck(other() == 3, \"another file's own size stays\");\n",
    );
    for v in ["10", "14"] {
        let o = run(&["check", &f, "-D", &format!("size={v}")]);
        assert!(o.code == 0, "{}", o.show());
    }
    let o = run(&["measure", &f, "-D", "size=14", "volume(\"Body\")"]);
    assert!(o.stdout.contains("5488"), "{}", o.show());
}
