//! Loud failures: every mistake is an error with a kind, a line and a message that helps fix it.

mod common;
use common::*;
use reopenscad_lang::*;

#[test]
fn syntax_errors_have_line_and_column() {
    let f = expect_err("a = 1;\nb = 2\nc = 3;", ErrorKind::Syntax, 2, &["expected `;`"]);
    assert_eq!(f.diagnostic.span.col, 6);
    expect_err("cube(1)", ErrorKind::Syntax, 1, &["expected `;`"]);
    expect_err("x = [1, 2;", ErrorKind::Syntax, 1, &["expected `,` or `]`"]);
    expect_err("module m() {\n cube(1);\n", ErrorKind::Syntax, 1, &["`{` is never closed"]);
    expect_err("x = 1;\n}", ErrorKind::Syntax, 2, &["no matching `{`"]);
    expect_err("x = \"abc;", ErrorKind::Syntax, 1, &["string is never closed"]);
    expect_err("/* x", ErrorKind::Syntax, 1, &["comment is never closed"]);
    expect_err("x = 3 @ 4;", ErrorKind::Syntax, 1, &["unexpected character `@`"]);
    expect_err("x = 1 +;", ErrorKind::Syntax, 1, &["expected a value"]);
    expect_err("if (x = 1) cube(1);", ErrorKind::Syntax, 1, &["to compare, write `==`"]);
    expect_err("else cube(1);", ErrorKind::Syntax, 1, &["`else` without an `if`"]);
    expect_err("for = 3;", ErrorKind::Syntax, 1, &["after `for`"]);
    expect_err("x = 2y;", ErrorKind::Syntax, 1, &["cannot start with a digit"]);
    expect_err("x = for (i = [0:1]) i;", ErrorKind::Syntax, 1, &[]);
    expect_err("!cube(1);", ErrorKind::Syntax, 1, &["`!` modifier is not supported"]);
    let f = fails("\n\n  x = \"héé\" $ 1;");
    assert_eq!((f.diagnostic.span.line, f.diagnostic.span.col), (3, 13));
}

#[test]
fn unknown_names_get_suggestions() {
    expect_err("size = 3;\ncube(sizee);", ErrorKind::UnknownName, 2, &["unknown name `sizee`; did you mean `size`?"]);
    expect_err("x = sine(3);", ErrorKind::UnknownName, 1, &["unknown function `sine`"]);
    expect_err("x = sqr(3);", ErrorKind::UnknownName, 1, &["unknown function `sqr`; did you mean `sqrt`?"]);
    expect_err("cubee(1);", ErrorKind::UnknownName, 1, &["unknown module `cubee`; did you mean `cube`?"]);
    expect_err("module lid() cube(1);\nlidd();", ErrorKind::UnknownName, 2, &["did you mean `lid`?"]);
    expect_err("x = $fa;", ErrorKind::UnknownName, 1, &["unknown special variable `$fa`", "`$fe`"]);
    expect_err("resize([1, 2, 3]) cube(1);", ErrorKind::UnknownName, 1, &["there is no resize()"]);
    expect_err("fillet(2) cube(1);", ErrorKind::UnknownName, 1, &["no general fillet()"]);
    expect_err("x = cube;", ErrorKind::UnknownName, 1, &["`cube` is a module, not a value"]);
    expect_err("x = cube(1);", ErrorKind::UnknownName, 1, &["`cube` is a module, not a function"]);
    expect_err("sin(3);", ErrorKind::Type, 1, &["`sin` is a function"]);
    expect_err("function f(x) = x;\nf(3);", ErrorKind::Type, 2, &["`f` is a function"]);
    expect_err("x = 5;\ny = x(1);", ErrorKind::Type, 2, &["`x` is number 5, not a function"]);
}

#[test]
fn a_name_is_assigned_once_per_scope() {
    let f = expect_err("wall = 2;\nfit = 0.3;\nwall = 3;", ErrorKind::Assignment, 3, &["`wall` is already assigned in this scope"]);
    assert_eq!(f.diagnostic.notes[0].span.line, 1);
    assert!(f.render().contains("first assigned here   t.reopenscad:1"), "{}", f.render());
    expect_err("module m(a) { a = 1; cube(a); }", ErrorKind::Assignment, 1, &["`a` is already a parameter"]);
    expect_err("function f(x) = 1;\nfunction f(y) = 2;", ErrorKind::Assignment, 2, &["already defined"]);
    expect_err("module m() cube(1);\nmodule m() cube(2);", ErrorKind::Assignment, 2, &["already defined"]);
    expect_err("function f(a, a) = a;", ErrorKind::Assignment, 1, &["listed twice"]);
    // a new scope may reuse the name
    ev("a = 1;\nif (true) { a = 2; echo(a); }\nmodule m() { a = 3; echo(a); }\nm();");
    expect_err("a = b + 1;\nb = 2;", ErrorKind::Assignment, 1, &["`b` is used before it is assigned"]);
}

#[test]
fn wrong_arguments() {
    expect_err("function f(a, b) = a + b;\nx = f(1);", ErrorKind::Arguments, 2, &["`f` needs argument `b`", "a, b"]);
    expect_err("function f(a, b) = a + b;\nx = f(1, 2, 3);", ErrorKind::Arguments, 2, &["at most 2 arguments, but 3 were given"]);
    expect_err("function f(a, b) = a + b;\nx = f(1, c = 3);", ErrorKind::UnknownName, 2, &["`f` has no parameter `c`"]);
    expect_err("function f(a, bee) = a;\nx = f(1, be = 3);", ErrorKind::UnknownName, 2, &["did you mean `bee`?"]);
    expect_err("function f(a, b) = a + b;\nx = f(1, a = 3);", ErrorKind::Arguments, 2, &["`a` is given twice"]);
    expect_err("function f(a, b) = a + b;\nx = f(a = 1, 2);", ErrorKind::Arguments, 2, &["positional argument cannot follow a named one"]);
    expect_err("module m(a) cube(a);\nm();", ErrorKind::Arguments, 2, &["`m` needs argument `a`"]);
    expect_err("x = sqrt();", ErrorKind::Arguments, 1, &["sqrt() needs `x`"]);
    expect_err("x = sqrt(1, 2);", ErrorKind::Arguments, 1, &["sqrt() takes at most 1 argument"]);
    expect_err("x = pow(2, z = 3);", ErrorKind::UnknownName, 1, &["pow() has no parameter `z`"]);
    expect_err("cube(1, true, 0, 0, 5);", ErrorKind::Arguments, 1, &["cube() takes at most 4 arguments (size, center, r, chamfer), but 5 were given"]);
    expect_err("cube(sise = 3);", ErrorKind::UnknownName, 1, &["cube() has no parameter `sise`; did you mean `size`?"]);
    expect_err("linear_extrude(height = 3) square(1);", ErrorKind::UnknownName, 1, &["it is called `h` here"]);
    expect_err("linear_extrude(3, convexity = 4) square(1);", ErrorKind::UnknownName, 1, &["leave it out"]);
    expect_err("translate() cube(1);", ErrorKind::Arguments, 1, &["translate() needs `v`"]);
    expect_err("cube(1, size = 2);", ErrorKind::Arguments, 1, &["`size` is given twice"]);
    expect_err("cube(1) sphere(1);", ErrorKind::Arguments, 1, &["takes no children"]);
    expect_err("translate([1, 0, 0]);", ErrorKind::Arguments, 1, &["nothing to work on"]);
    expect_err("union();", ErrorKind::Arguments, 1, &["nothing to work on"]);
}

#[test]
fn mismatched_types() {
    expect_err("x = 1 + \"a\";", ErrorKind::Type, 1, &["cannot apply `+` to number 1 and string \"a\"", "str("]);
    expect_err("x = [1, 2] + [1, 2, 3];", ErrorKind::Type, 1, &["different length"]);
    expect_err("x = undef + 1;", ErrorKind::Type, 1, &["undef"]);
    expect_err("x = 1 < \"a\";", ErrorKind::Type, 1, &["cannot compare"]);
    expect_err("x = 1 / 0;", ErrorKind::Type, 1, &["division by zero"]);
    expect_err("x = -\"a\";", ErrorKind::Type, 1, &["cannot negate"]);
    expect_err("x = !3;", ErrorKind::Type, 1, &["`!` needs true or false"]);
    expect_err("x = 3 ? 1 : 2;", ErrorKind::Type, 1, &["must be true or false, got number 3", "x != 0"]);
    expect_err("x = [] ? 1 : 2;", ErrorKind::Type, 1, &["len(x) > 0"]);
    expect_err("if (undef) cube(1);", ErrorKind::Type, 1, &["is_undef"]);
    expect_err("x = 1 && true;", ErrorKind::Type, 1, &["`&&` needs true or false"]);
    expect_err("x = sqrt(-1);", ErrorKind::Type, 1, &["sqrt", "not a real number"]);
    expect_err("x = sqrt(\"4\");", ErrorKind::Type, 1, &["sqrt: `x` must be a number, got string \"4\""]);
    expect_err("x = asin(2);", ErrorKind::Type, 1, &["between -1 and 1"]);
    expect_err("x = ln(0);", ErrorKind::Type, 1, &["logarithm"]);
    expect_err("x = len(5);", ErrorKind::Type, 1, &["len: takes a list or a string"]);
    expect_err("x = [0:0:5];", ErrorKind::Type, 1, &["step of a range cannot be 0"]);
    expect_err("x = [for (i = 5) i];", ErrorKind::Type, 1, &["cannot loop over number 5", "[0:4]"]);
    expect_err("x = [each 5];", ErrorKind::Type, 1, &["`each` unpacks a list"]);
    expect_err("x = (5).y;", ErrorKind::Type, 1, &["cannot read `.y` of number 5"]);
    expect_err("x = sort([1, \"a\"]);", ErrorKind::Type, 1, &["cannot be compared"]);
    expect_err("cube(\"big\");", ErrorKind::Type, 1, &["cube: `size` must be a number or [x, y, z], got string \"big\""]);
    expect_err("cube([1, 2]);", ErrorKind::Type, 1, &["cube: `size` must be a number or [x, y, z], got list [1, 2]"]);
    expect_err("cube([1, 0, 2]);", ErrorKind::Type, 1, &["every size must be greater than 0"]);
    expect_err("cube(1, center = 1);", ErrorKind::Type, 1, &["`center` must be true or false"]);
    expect_err("sphere(r = -1);", ErrorKind::Type, 1, &["`r` must be a number greater than 0, got number -1"]);
    expect_err("color(\"blu\") cube(1);", ErrorKind::Type, 1, &["\"blu\" is not a colour name; did you mean `blue`?"]);
    expect_err("color([2, 0, 0]) cube(1);", ErrorKind::Type, 1, &["from 0 to 1"]);
    expect_err("polygon([[0, 0, 0], [1, 0, 0], [0, 1, 0]]);", ErrorKind::Type, 1, &["these points are 3D"]);
    expect_err("text(5);", ErrorKind::Type, 1, &["text: `text` must be a string, got number 5"]);
    expect_err("text(\"a\", halign = \"middle\");", ErrorKind::Type, 1, &["`halign` must be one of \"left\", \"center\", \"right\""]);
    expect_err("cube(1, $fn = 2);", ErrorKind::Type, 1, &["`$fn`"]);
    expect_err("$fe = 0;\ncube(1);", ErrorKind::Type, 2, &["`$fe` must be a number greater than 0"]);
}

#[test]
fn out_of_range_indexes() {
    expect_err("a = [1, 2, 3];\nx = a[3];", ErrorKind::Index, 2, &["index 3 is outside the list, which has 3 elements (0..2)"]);
    expect_err("a = [1, 2, 3];\nx = a[-1];", ErrorKind::Index, 2, &["len(x)-1"]);
    expect_err("x = [1, 2][0.5];", ErrorKind::Index, 1, &["whole number"]);
    expect_err("x = [][0];", ErrorKind::Index, 1, &["which is empty"]);
    expect_err("x = \"ab\"[2];", ErrorKind::Index, 1, &["outside the string"]);
    expect_err("x = [[1, 2], [3, 4]][1][2];", ErrorKind::Index, 1, &["index 2 is outside"]);
    expect_err("x = [1, 2][\"a\"];", ErrorKind::Type, 1, &["index must be a whole number"]);
    expect_err("x = 5[0];", ErrorKind::Type, 1, &["cannot index number 5"]);
    expect_err("x = [1, 2].z;", ErrorKind::Index, 1, &["`.z` is outside this list"]);
    expect_err("module m() children(1);\nm() cube(1);", ErrorKind::Index, 1, &["children(1) is outside the 1 child"]);
    expect_err("polyhedron([[0,0,0],[1,0,0],[0,1,0],[0,0,1]], [[0,1,2],[0,1,3],[1,2,3],[0,2,4]]);", ErrorKind::Index, 1, &["face 3 uses point 4", "only 4 points (0..3)"]);
    expect_err("polygon([[0,0],[1,0],[0,1]], paths = [[0, 1, 3]]);", ErrorKind::Index, 1, &["path 0 uses point 3"]);
}

#[test]
fn errors_inside_modules_say_where_they_were_called() {
    let f = fails("module lid(w) {\n    cube([w, widht, 1]);\n}\nwidth = 3;\nlid(2);");
    assert_eq!(f.diagnostic.span.line, 2);
    assert_eq!(f.diagnostic.notes.len(), 1);
    assert_eq!(f.diagnostic.notes[0].span.line, 5);
    let shown = f.render();
    assert_eq!(shown, "  error  unknown name `widht`; did you mean `width`?   t.reopenscad:2\n         in `lid`, called here   t.reopenscad:5");
    assert!(f.render_with_source().contains("cube([w, widht, 1]);\n    |              ^"), "{}", f.render_with_source());
}

#[test]
fn includes_and_uses() {
    let loader = MemLoader::new()
        .with("main.reopenscad", "include <lib/dims.reopenscad>\nuse <lib/shapes.reopenscad>\npart(\"A\") peg(wall);\necho(hidden_fn(2));")
        .with("lib/dims.reopenscad", "wall = 2;\nfunction hidden_fn(x) = x * wall;")
        .with("lib/shapes.reopenscad", "use <helper.reopenscad>\nk = 3;\nmodule peg(w) cylinder(h = help(w) * k, d = w);\ncube(100); // not built: `use` takes only definitions");
    let loader = loader.with("lib/helper.reopenscad", "function help(x) = x + 1;");
    let s = evaluate("main.reopenscad", &loader, &NoHost, &EvalOptions::default()).unwrap();
    assert_eq!(s.parts.len(), 1);
    assert_eq!(s.parts[0].node.args.num("h"), Some(9.0));
    assert_eq!(s.echoes[0].text, "4");
    // the source of a node from a used file is that file
    assert_eq!(s.source_location(s.parts[0].node.src), "shapes.reopenscad:3");
    assert_eq!(s.global("wall"), Some(Value::Num(2.0)));
    assert_eq!(s.global("k"), None, "`use` does not bring in variables");

    // `use` is not transitive, and brings no variables
    let l2 = loader.clone().with("m2.reopenscad", "use <lib/shapes.reopenscad>\nx = help(1);");
    let f = evaluate("m2.reopenscad", &l2, &NoHost, &EvalOptions::default()).unwrap_err();
    assert_eq!(f.diagnostic.kind, ErrorKind::UnknownName);
    let l3 = loader.clone().with("m3.reopenscad", "use <lib/shapes.reopenscad>\nx = k;");
    assert_eq!(evaluate("m3.reopenscad", &l3, &NoHost, &EvalOptions::default()).unwrap_err().diagnostic.kind, ErrorKind::UnknownName);

    // an error in an included file names that file
    let l4 = MemLoader::new().with("a.reopenscad", "include <b.reopenscad>\n").with("b.reopenscad", "x = 1;\ny = nope;");
    let f = evaluate("a.reopenscad", &l4, &NoHost, &EvalOptions::default()).unwrap_err();
    assert!(f.render().ends_with("b.reopenscad:2"), "{}", f.render());
    // a duplicate across an include is still a duplicate
    let l5 = MemLoader::new().with("a.reopenscad", "include <b.reopenscad>\nx = 2;").with("b.reopenscad", "x = 1;");
    let f = evaluate("a.reopenscad", &l5, &NoHost, &EvalOptions::default()).unwrap_err();
    assert_eq!(f.diagnostic.kind, ErrorKind::Assignment);
    assert!(f.render().contains("first assigned here   b.reopenscad:1"), "{}", f.render());

    let f = evaluate("a.reopenscad", &MemLoader::new().with("a.reopenscad", "include <missing.reopenscad>"), &NoHost, &EvalOptions::default()).unwrap_err();
    assert_eq!(f.diagnostic.kind, ErrorKind::Io);
    assert!(f.render().contains("cannot read `missing.reopenscad`"));
    let f = evaluate("a.reopenscad", &MemLoader::new().with("a.reopenscad", "include <a.reopenscad>"), &NoHost, &EvalOptions::default()).unwrap_err();
    assert!(f.render().contains("includes itself"));
    let f = evaluate("nope.reopenscad", &MemLoader::new(), &NoHost, &EvalOptions::default()).unwrap_err();
    assert_eq!(f.diagnostic.kind, ErrorKind::Io);
}

#[test]
fn std_is_built_in() {
    let s = ev("use <std>\npart(\"P\") difference() { cube(10); hole(3, 10, fit = \"loose\"); }");
    let hole = &s.parts[0].node.children[1];
    assert_eq!((hole.op, hole.children[0].op), ("translate", "cylinder"));
    assert!(approx(hole.children[0].args.num("r1").unwrap(), 1.85));
    assert!(s.source_location(hole.src).starts_with("<std>:"));
    let f = fails("use <std>\nx = fit_gap(\"tight\");");
    assert_eq!(f.diagnostic.kind, ErrorKind::Assert);
    assert!(f.render().contains("unknown fit tight") && f.render().contains("t.reopenscad:2"), "{}", f.render());
}

#[test]
fn user_definitions_override_builtins() {
    let s = ev("module cube(n) sphere(d = n);\nfunction sin(x) = 42;\ncube(3);\necho(sin(0));\nmodule thread(gap) cylinder(h = 1, d = gap);\nthread(2);");
    assert_eq!(s.parts[0].node.children[0].op, "sphere");
    assert_eq!(s.parts[0].node.children[1].op, "cylinder");
    assert_eq!(s.echoes[0].text, "42");
}

#[test]
fn overrides_from_the_command_line() {
    let src = "wall = 2;\nsize = [80, 50, 30];\ninner = size.x - 2 * wall;\ncube(inner);";
    let run = |ov: &[(&str, &str)]| evaluate_source("t.reopenscad", src, &NoHost, &EvalOptions { overrides: ov.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), ..Default::default() });
    let s = run(&[("wall", "2.4")]).unwrap();
    assert_eq!(s.global("inner"), Some(Value::Num(75.2)));
    assert!(s.parameters.iter().any(|p| p.name == "wall" && p.overridden));
    assert!(s.parameters.iter().any(|p| p.name == "inner" && !p.overridden && p.span.line == 3));
    let s = run(&[("size", "[10, 20, 30]"), ("wall", "sqrt(4) / 2")]).unwrap();
    assert_eq!(s.global("inner"), Some(Value::Num(8.0)));
    let f = run(&[("walll", "3")]).unwrap_err();
    assert!(f.render().contains("no top-level variable `walll`; did you mean `wall`?"), "{}", f.render());
    let f = run(&[("wall", "3 +")]).unwrap_err();
    assert_eq!(f.diagnostic.kind, ErrorKind::Syntax);
    assert!(f.render().contains("-D wall:1"), "{}", f.render());
    // `$fn` can be set even if the file does not assign it
    let s = evaluate_source("t.reopenscad", "sphere(1);", &NoHost, &EvalOptions { overrides: vec![("$fn".into(), "24".into())], ..Default::default() }).unwrap();
    assert_eq!(s.parts[0].node.fn_, 24);
    assert_eq!(expand_override("0.1:0.05:0.3"), vec!["0.1", "0.15", "0.2", "0.25", "0.3"]);
    assert_eq!(expand_override("2.4"), vec!["2.4"]);
    assert_eq!(expand_override("[1:2]"), vec!["[1:2]"]);
}

#[test]
fn expr_builds_only_the_given_statements() {
    let src = "wall = 2;\nmodule lid() cube([10, 10, wall]);\nmodule body() cube(10);\npart(\"Body\") body();\npart(\"Lid\") lid();\ncheck(volume(\"Lid\") > 1, \"has volume\");\nassert(wall > 5, \"not reached with --expr\");";
    let s = evaluate_source("t.reopenscad", src, &NoHost, &EvalOptions { expr: Some("lid();".into()), ..Default::default() }).unwrap();
    assert_eq!(s.parts.len(), 1);
    assert!(s.parts[0].implicit);
    assert_eq!(s.parts[0].node.args.vec3("size"), Some([10.0, 10.0, 2.0]));
    assert!(s.checks.is_empty(), "the file's checks are skipped");
    let f = evaluate_source("t.reopenscad", src, &NoHost, &EvalOptions { expr: Some("lidd();".into()), ..Default::default() }).unwrap_err();
    assert!(f.render().contains("did you mean `lid`?") && f.render().contains("--expr:1"), "{}", f.render());
}

#[test]
fn cancellation() {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    let flag = Arc::new(AtomicBool::new(true));
    let f = evaluate_source("t.reopenscad", "for (i = [0:100000000]) cube(1);", &NoHost, &EvalOptions { cancel: Some(flag), ..Default::default() }).unwrap_err();
    assert_eq!(f.diagnostic.kind, ErrorKind::Cancelled);
}
