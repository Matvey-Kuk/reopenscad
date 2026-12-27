mod common;
use common::*;
use reopenscad_lang::*;

#[test]
fn numbers_and_arithmetic() {
    assert_eq!(num("1 + 2 * 3"), 7.0);
    assert_eq!(num("(1 + 2) * 3"), 9.0);
    assert_eq!(num("7 % 4"), 3.0);
    assert_eq!(num("2 ^ 3 ^ 2"), 512.0);
    assert_eq!(num("-2 ^ 2"), -4.0);
    assert_eq!(num("2 ^ -1"), 0.5);
    assert_eq!(num("1e3 + .5 + 0x10"), 1016.5);
    assert_eq!(num("10 / 4"), 2.5);
    assert_eq!(val("1 < 2 && 2 <= 2 && 3 > 2 && 3 >= 3 && 1 != 2 && 1 == 1"), Value::Bool(true));
    assert_eq!(val("!true || false"), Value::Bool(false));
    assert_eq!(num("true ? 1 : 2"), 1.0);
    assert_eq!(num("false ? 1 : true ? 2 : 3"), 2.0);
}

#[test]
fn strings() {
    assert_eq!(val(r#""a\tb\"c\\ \u00e9""#), Value::str("a\tb\"c\\ é"));
    assert_eq!(val(r#"str("Clip ", 3, " ", [1, 2.5], " ", true, " ", "x")"#), Value::str("Clip 3 [1, 2.5] true x"));
    assert_eq!(num(r#"len("héllo")"#), 5.0);
    assert_eq!(val(r#""héllo"[1]"#), Value::str("é"));
    assert_eq!(val(r#""abc" < "abd""#), Value::Bool(true));
    assert_eq!(val("chr(65, 66)"), Value::str("AB"));
    assert_eq!(num(r#"ord("A")"#), 65.0);
    assert_eq!(text(r#"search("b", "abcb")"#), "[1, 3]");
}

#[test]
fn lists_are_compact() {
    assert!(matches!(val("[1, 2, 3]"), Value::Nums(_)));
    assert!(matches!(val("[]"), Value::Nums(_)));
    match val("[[1, 2], [3, 4], [5, 6]]") {
        Value::Mat(m) => {
            assert_eq!(m.cols, 2);
            assert_eq!(m.data, vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        }
        v => panic!("{v:?}"),
    }
    assert!(matches!(val("[for (i = [0:999]) [i, i * 2, 0]]"), Value::Mat(m) if m.rows() == 1000 && m.cols == 3));
    assert!(matches!(val("[for (i = [0:9]) each [[i, 1], [i, 2]]]"), Value::Mat(m) if m.rows() == 20 && m.cols == 2));
    // rows of points: a list of matrices
    assert!(matches!(val("[[[0, 0, 0], [5, 0, 1]], [[0, 5, 1], [5, 5, 0]]]"), Value::List(l) if l.iter().all(|r| matches!(r, Value::Mat(m) if m.cols == 3 && m.rows() == 2))));
    assert_eq!(val("[[[1, 2], [3, 4]]] == [for (i = [0:0]) [[1, 2], [3, 4]]]"), Value::Bool(true));
    assert_eq!(val("[1, [2, 3], [4, 5]] == concat([1], [[2, 3]], [[4, 5]])"), Value::Bool(true));
    assert!(matches!(val("[1, \"a\"]"), Value::List(_)));
    assert!(matches!(val("[[1, 2], [3]]"), Value::List(_)));
    // one representation per list, so equality is structural
    assert_eq!(val("[[1, 2], [3, 4]] == concat([[1, 2]], [[3, 4]])"), Value::Bool(true));
    assert_eq!(val("[1, 2] == [for (i = [1:2]) i]"), Value::Bool(true));
    assert_eq!(val("[[1, 2], [3, 4]][1]"), val("[3, 4]"));
    assert_eq!(val("[1, [2, 3]] == [1, [2, 3]]"), Value::Bool(true));
    assert_eq!(val("[[], [1, 2]][1]"), val("[1, 2]"));
    assert_eq!(text("[[1, 2], [3, \"x\"], 4]"), "[[1, 2], [3, \"x\"], 4]");
    assert_eq!(text("[[1, x__], [3, 4]]".replace("x__", "\"s\"").as_str()), "[[1, \"s\"], [3, 4]]");
}

#[test]
fn vectors_and_matrices() {
    assert_eq!(text("[1, 2, 3] + [10, 20, 30]"), "[11, 22, 33]");
    assert_eq!(text("[1, 2] - [3, 5]"), "[-2, -3]");
    assert_eq!(text("2 * [1, 2] + [1, 2] * 3 + [8, 8] / 4"), "[7, 12]");
    assert_eq!(text("-[1, -2]"), "[-1, 2]");
    assert_eq!(num("[1, 2, 3] * [4, 5, 6]"), 32.0);
    assert_eq!(text("[[1, 2], [3, 4]] * [1, 1]"), "[3, 7]");
    assert_eq!(text("[1, 1] * [[1, 2], [3, 4]]"), "[4, 6]");
    assert_eq!(text("[[1, 2], [3, 4]] * [[0, 1], [1, 0]]"), "[[2, 1], [4, 3]]");
    assert_eq!(text("[[1, 2], [3, 4]] + [[1, 1], [1, 1]]"), "[[2, 3], [4, 5]]");
    assert_eq!(text("2 * [[1, 2], [3, 4]]"), "[[2, 4], [6, 8]]");
    assert_eq!(text("transpose([[1, 2, 3], [4, 5, 6]])"), "[[1, 4], [2, 5], [3, 6]]");
    assert_eq!(text("cross([1, 0, 0], [0, 1, 0])"), "[0, 0, 1]");
    assert_eq!(num("norm([3, 4])"), 5.0);
    assert_eq!(num("dot([1, 2], [3, 4])"), 11.0);
    assert_eq!(num("[4, 5, 6].y"), 5.0);
    assert_eq!(num("[4, 5, 6].z + [4, 5].x"), 10.0);
}

#[test]
fn ranges_and_comprehensions() {
    assert_eq!(text("[for (i = [0:3]) i]"), "[0, 1, 2, 3]");
    assert_eq!(text("[for (i = [0:2:6]) i]"), "[0, 2, 4, 6]");
    assert_eq!(text("[for (i = [3:-1:1]) i]"), "[3, 2, 1]");
    assert_eq!(text("[for (i = [3:1]) i]"), "[]");
    assert_eq!(text("[for (i = [0:0.1:0.3]) i]"), "[0, 0.1, 0.2, 0.3]");
    assert_eq!(text("[for (i = [1:3], j = [1:i]) [i, j]]"), "[[1, 1], [2, 1], [2, 2], [3, 1], [3, 2], [3, 3]]");
    assert_eq!(text("[for (i = [1:6]) if (i % 2 == 0) i]"), "[2, 4, 6]");
    assert_eq!(text("[for (i = [1:4]) if (i % 2 == 0) i else -i]"), "[-1, 2, -3, 4]");
    assert_eq!(text("[for (i = [1:3]) let (s = i * i, t = s + 1) [s, t]]"), "[[1, 2], [4, 5], [9, 10]]");
    assert_eq!(text("[0, each [1, 2], for (i = [3:4]) i, 5]"), "[0, 1, 2, 3, 4, 5]");
    assert_eq!(text("[each [[1, 2], [3, 4]], [5, 6]]"), "[[1, 2], [3, 4], [5, 6]]");
    assert_eq!(text("[for (p = [[1, 2], [3, 4]]) each p]"), "[1, 2, 3, 4]");
    assert_eq!(text("[each [0:2]]"), "[0, 1, 2]");
    assert_eq!(text("[for (c = \"ab\") c]"), "[\"a\", \"b\"]");
    assert_eq!(text("[0:2:8]"), "[0 : 2 : 8]");
    assert_eq!(num("len([0:2:8])"), 5.0);
    assert_eq!(text("let (x = 2, y = x * 3) [x, y]"), "[2, 6]");
    // the shadowing idiom keeps working
    assert_eq!(text("let (x = 1) let (x = x + 1, y = x) [x, y]"), "[2, 2]");
}

#[test]
fn functions_recursion_and_function_values() {
    let s = ev("function fact(n) = n <= 1 ? 1 : n * fact(n - 1);
        function add(a, b = 10) = a + b;
        a = fact(10);
        b = add(1);
        c = add(b = 2, a = 1);
        sq = function(x) x * x;
        d = sq(7);
        function twice(f, x) = f(f(x));
        e = twice(sq, 3);
        g = twice(function(v) v + 1, 0);
        fs = [sq, function(x) -x];
        h = fs[1](5);
        k = fact;           // a named function is a value too
        m = k(4);
        n = [for (f = [sin, cos]) f(90)];");
    let g = |n: &str| s.global(n).unwrap();
    assert_eq!(g("a"), Value::Num(3628800.0));
    assert_eq!(g("b"), Value::Num(11.0));
    assert_eq!(g("c"), Value::Num(3.0));
    assert_eq!(g("d"), Value::Num(49.0));
    assert_eq!(g("e"), Value::Num(81.0));
    assert_eq!(g("g"), Value::Num(2.0));
    assert_eq!(g("h"), Value::Num(-5.0));
    assert_eq!(g("m"), Value::Num(24.0));
    assert_eq!(g("n").repr(), "[1, 0]");
}

#[test]
fn deep_recursion_works_and_runaway_recursion_is_an_error() {
    assert_eq!(num("let (f = function(n) n == 0 ? 0 : 1 + f(n - 1)) 0") + 0.0, 0.0);
    let s = ev("function count(n) = n == 0 ? 0 : 1 + count(n - 1);\nx = count(5000);");
    assert_eq!(s.global("x"), Some(Value::Num(5000.0)));
    expect_err("function loop(n) = loop(n + 1);\nx = loop(0);", ErrorKind::Recursion, 1, &["recursion", "never stops"]);
    expect_err("module m() m();\nm();", ErrorKind::Recursion, 1, &["recursion"]);
}

#[test]
fn maths_functions() {
    assert_eq!(num("abs(-3) + sign(-2) + round(2.5) + floor(-1.5) + ceil(1.2)"), 3.0 - 1.0 + 3.0 - 2.0 + 2.0);
    assert_eq!(num("sqrt(16) + pow(2, 10)"), 1028.0);
    assert!(approx(num("exp(1)"), std::f64::consts::E));
    assert!(approx(num("ln(exp(2))"), 2.0));
    assert!(approx(num("log(1000)"), 3.0));
    assert!(approx(num("log(8, 2)"), 3.0));
    // degrees, exact at the right angles
    assert_eq!(num("sin(90)"), 1.0);
    assert_eq!(num("sin(180)"), 0.0);
    assert_eq!(num("cos(90)"), 0.0);
    assert_eq!(num("cos(60)"), 0.5);
    assert_eq!(num("sin(30)"), 0.5);
    assert_eq!(num("sin(-90)"), -1.0);
    assert_eq!(num("tan(45)"), (45f64).to_radians().tan());
    assert!(approx(num("asin(1) + acos(1) + atan(1)"), 135.0));
    assert!(approx(num("atan2(1, -1)"), 135.0));
    assert_eq!(num("min(3, 1, 2) + max([4, 9, 2])"), 10.0);
    assert!(approx(num("PI"), std::f64::consts::PI));
}

#[test]
fn list_functions() {
    assert_eq!(num("len([1, 2, 3]) + len([[1, 2], [3, 4]]) + len([])"), 5.0);
    assert_eq!(text("concat([1, 2], [3], [])"), "[1, 2, 3]");
    assert_eq!(text("concat([[1, 2]], [[3, 4], [5, 6]])"), "[[1, 2], [3, 4], [5, 6]]");
    assert_eq!(text("concat([1], \"a\", [[2]])"), "[1, \"a\", [2]]");
    assert_eq!(text("sort([3, 1, 2])"), "[1, 2, 3]");
    assert_eq!(text("sort([\"b\", \"a\"])"), "[\"a\", \"b\"]");
    assert_eq!(text("sort([[2, 1], [1, 5], [1, 2]])"), "[[1, 2], [1, 5], [2, 1]]");
    assert_eq!(text("reverse([1, 2, 3])"), "[3, 2, 1]");
    assert_eq!(num("sum([1, 2, 3.5])"), 6.5);
    assert_eq!(text("sum([[1, 2], [3, 4]])"), "[4, 6]");
    assert_eq!(num("sum([])"), 0.0);
    assert_eq!(num("lookup(1.5, [[0, 0], [1, 10], [2, 30]])"), 20.0);
    assert_eq!(num("lookup(-5, [[0, 7], [1, 10]])"), 7.0);
    assert_eq!(num("lookup(9, [[0, 7], [1, 10]])"), 10.0);
    assert_eq!(text("search(3, [1, 3, 5, 3])"), "[1, 3]");
    assert_eq!(text("search(\"b\", [[\"a\", 1], [\"b\", 2]], col = 0)"), "[1]");
    assert_eq!(text("search(9, [1, 2])"), "[]");
    assert_eq!(val("is_undef(undef) && is_num(1) && is_list([]) && is_string(\"\") && is_bool(false) && is_function(sin) && !is_num(\"1\")"), Value::Bool(true));
}

#[test]
fn statistics() {
    assert_eq!(num("median([5, 1, 3])"), 3.0);
    assert_eq!(num("median([4, 1, 3, 2])"), 2.5);
    assert_eq!(num("mean([1, 2, 3, 6])"), 3.0);
    assert_eq!(text("mean([[0, 0], [2, 4]])"), "[1, 2]");
    assert_eq!(num("percentile([1, 2, 3, 4, 5], 0)"), 1.0);
    assert_eq!(num("percentile([1, 2, 3, 4, 5], 100)"), 5.0);
    assert_eq!(num("percentile([1, 2, 3, 4, 5], 95)"), 4.8);
    assert!(approx(num("stddev([2, 4, 4, 4, 5, 5, 7, 9])"), (32.0f64 / 7.0).sqrt()));
    assert_eq!(text("histogram([0, 1, 2, 3, 4, 10], bins = 2)"), "[[0, 5, 5], [5, 10, 1]]");
    expect_err("x = median([]);", ErrorKind::Type, 1, &["median", "empty"]);
    expect_err("x = percentile([1, 2], 120);", ErrorKind::Type, 1, &["0 to 100"]);
}

#[test]
fn statistics_handle_a_million_numbers_compactly() {
    let s = ev("big = [for (i = [0:999999]) (i * 7919) % 1000003];\nm = median(big);\np = percentile(big, 95);\nn = len(big);");
    assert!(matches!(s.global("big"), Some(Value::Nums(v)) if v.len() == 1_000_000));
    assert_eq!(s.global("n"), Some(Value::Num(1e6)));
    assert!(s.global("m").unwrap().as_num().unwrap() > 0.0);
    // a million points stay in one flat buffer
    let s = ev("pts = [for (i = [0:999999]) [i, i / 2, 0]];\nc = mean(pts);");
    assert!(matches!(s.global("pts"), Some(Value::Mat(m)) if m.rows() == 1_000_000 && m.cols == 3));
    assert_eq!(s.global("c").unwrap().repr(), "[499999.5, 249999.75, 0]");
}

#[test]
fn solve_and_minimize() {
    assert_eq!(text("solve([[2, 0], [0, 4]], [2, 8])"), "[1, 2]");
    let x = val("solve([[1, 1], [1, -1]], [3, 1])");
    assert!(approx(x.get(0).unwrap().as_num().unwrap(), 2.0) && approx(x.get(1).unwrap().as_num().unwrap(), 1.0));
    // least squares: the line through (0,1) (1,3) (2,5) (3,7) is y = 2x + 1
    let fit = val("solve([for (x = [0:3]) [x, 1]], [1, 3, 5, 7])");
    let c = fit.as_nums().unwrap();
    assert!((c[0] - 2.0).abs() < 1e-9 && (c[1] - 1.0).abs() < 1e-9);
    // several right-hand sides at once
    assert_eq!(text("solve([[2, 0], [0, 2]], [[2, 4], [6, 8]])"), "[[1, 2], [3, 4]]");
    expect_err("x = solve([[1, 2], [2, 4]], [1, 2]);", ErrorKind::Type, 1, &["do not determine one solution"]);
    expect_err("x = solve([[1, 2]], [1]);", ErrorKind::Type, 1, &["1 equation cannot determine 2 unknowns"]);

    let s = ev("r = minimize(function(x) (x - 2) ^ 2 + 1, 0);\nq = minimize(function(p) (p[0] - 1) ^ 2 + (p[1] + 3) ^ 2, [0, 0]);");
    let r = s.global("r").unwrap();
    let r = r.as_record().unwrap();
    assert!((r.get_str("x").unwrap().as_num().unwrap() - 2.0).abs() < 1e-4);
    assert!((r.get_str("value").unwrap().as_num().unwrap() - 1.0).abs() < 1e-8);
    assert_eq!(r.get_str("converged"), Some(&Value::Bool(true)));
    let q = s.global("q").unwrap();
    let x = q.as_record().unwrap().get_str("x").unwrap().as_nums().unwrap().to_vec();
    assert!((x[0] - 1.0).abs() < 1e-4 && (x[1] + 3.0).abs() < 1e-4, "{x:?}");
    expect_err("x = minimize(function(x) \"a\", 0);", ErrorKind::Type, 1, &["must return a number"]);
}

#[test]
fn echo_and_assert() {
    assert_eq!(echoes("echo(\"hi\"); echo(1, \"a\", [1, 2]); echo(a = 1, b = \"x\");"), vec!["hi", "1, \"a\", [1, 2]", "a = 1, b = \"x\""]);
    assert_eq!(echoes("x = echo(\"in expr\") 5; echo(x);"), vec!["in expr", "5"]);
    ev("assert(1 < 2, \"fine\"); x = assert(true) 3;");
    let f = expect_err("w = 3;\nassert(w <= 2, \"too wide\");", ErrorKind::Assert, 2, &["too wide", "w = 3"]);
    assert!(f.render().contains("t.reopenscad:2"));
    expect_err("assert(1 > 2);", ErrorKind::Assert, 1, &["assertion failed"]);
    expect_err("x = assert(false, \"no\") 1;", ErrorKind::Assert, 1, &["no"]);
}

#[test]
fn scoping_rules() {
    // definitions are visible before they are written; assignments run in order, before shapes
    let s = ev("a = f(2);\nfunction f(x) = x * k;\nk = 10;\nb = a + 1;".replace("a = f(2);\nfunction f(x) = x * k;\nk = 10;", "k = 10;\na = f(2);\nfunction f(x) = x * k;").as_str());
    assert_eq!(s.global("b"), Some(Value::Num(21.0)));
    // a shape may use a variable assigned further down
    let n = node("cube(w);\nw = 4;");
    assert_eq!(n.args.vec3("size"), Some([4.0, 4.0, 4.0]));
    // inner scopes see outer names and may shadow them
    assert_eq!(echoes("x = 1;\nmodule m() { x = 2; echo(x); }\nm();\necho(x);\nif (true) { y = x + 5; echo(y); }"), vec!["2", "1", "6"]);
    // lexical, not dynamic: a module sees where it was defined
    assert_eq!(echoes("v = 1;\nmodule show() echo(v);\nmodule wrap() { v = 2; show(); }\nwrap();"), vec!["1"]);
    // `$` variables are dynamic
    assert_eq!(echoes("module show() echo($fn);\nmodule wrap() { $fn = 12; show(); }\nwrap();\nshow();\nshow($fn = 5);"), vec!["12", "0", "5"]);
}

#[test]
fn unknown_values_propagate_through_expressions() {
    // NoHost answers "unknown" to every scan query; arithmetic and comparisons keep it unknown
    let s = ev("raw = scan(\"vat.stl\");\npost = fit_circle(raw, z = 40);\nd = post.d * 2 + 1;\nok = abs(d - 23) <= 0.1;\nt = is_unknown(d);");
    assert!(s.global("d").unwrap().is_unknown());
    assert!(s.global("ok").unwrap().is_unknown());
    assert_eq!(s.global("t"), Some(Value::Bool(true)));
}

#[test]
fn a_component_prints_compactly() {
    let src = "component box(w, d = 2, label = \"x\") {\n  area = w * d;\n  half = w / 2;\n  _hidden = 1;\n  corner = [w, d];\n  function vol(h) = area * h;\n  module solid() cube([w, d, 1]);\n  module lid() cube([w, d, 0.5]);\n}\nb = box(4);\n";
    let one = |tail: &str| echoes(&format!("{src}{tail}")).remove(0);
    // parameters are in the label; the first three fields are shown, the rest counted
    assert_eq!(one("echo(b);"), "box(w=4, d=2, label=x) {area: 8, half: 2, corner: [4, 2], 1 function, 2 modules}");
    assert_eq!(one("echo(\"b\", b);"), "\"b\", box(w=4, d=2, label=x) {area: 8, half: 2, corner: [4, 2], 1 function, 2 modules}");
    assert_eq!(one("echo(b = b);"), "b = box(w=4, d=2, label=x) {area: 8, half: 2, corner: [4, 2], 1 function, 2 modules}");
    // the full form names every field, hidden ones included
    let full = one("echo(b, full = true);");
    assert!(full.starts_with("box(w=4, d=2, label=x) {w = 4, d = 2, label = \"x\", area = 8, half = 2, _hidden = 1, corner = [4, 2], vol = function(h)"), "{full}");
    assert!(!full.contains("full"), "{full}");
    assert_eq!(one("echo(b, full = false);"), one("echo(b);"));
    // field access is unchanged, and `full=` is an ordinary name next to anything else
    assert_eq!(one("echo(b.corner, b.area);"), "[4, 2], 8");
    assert_eq!(one("echo(1, full = true);"), "1, full = true");
    assert_eq!(one("echo(str(b));"), one("echo(b);"));
    // one parameter prints bare; a small component has nothing to count
    assert_eq!(echoes("component c(size) { r = len(size) / 2; }\necho(c(\"M3\"));")[0], "c(M3) {r: 1}");
    assert_eq!(echoes("component c(pts) { n = len(pts); module m() cube(1); }\necho(c([[0, 0], [1, 1]]));")[0], "c() {pts: [[0, 0], [1, 1]], n: 2, 1 module}");
    // records that are not components print as before
    assert!(text("minimize(function(x) (x - 2) ^ 2, 0)").starts_with("{x = "));
}
