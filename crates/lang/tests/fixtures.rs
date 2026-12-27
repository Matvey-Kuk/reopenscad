//! The five real designs in tests/fixtures/engraving must parse and evaluate to a scene.

use reopenscad_lang::*;
use std::time::Instant;

fn fixture_dir() -> String {
    format!("{}/../../tests/fixtures/engraving", env!("CARGO_MANIFEST_DIR"))
}

const FILES: [&str; 5] = ["cham", "final", "good3", "good4", "v3l"];

fn summary(scene: &Scene) -> String {
    let mut s = String::new();
    for p in &scene.parts {
        s.push_str(&format!("  part \"{}\"{}: {} nodes, {} top-level\n", p.name, if p.implicit { " (implicit)" } else { "" }, p.node.count(), p.node.children.len()));
    }
    s.push_str("  nodes:");
    for (op, n) in scene.node_counts() {
        s.push_str(&format!(" {op}={n}"));
    }
    s.push('\n');
    s
}

/// `v3l.reopenscad` is a template: lines 377-378 read `wall_off = @W;` and `lid_off = @L;`,
/// placeholders that a script filled in. `@` is not part of the language, so the file as it is
/// on disk does not parse (see `v3l_template_is_rejected_as_written`). The tests fill the
/// placeholders with zero offsets, which is also what the acceptance criterion asks for.
fn load(name: &str) -> (String, MemLoader) {
    let path = format!("{}/{name}.reopenscad", fixture_dir());
    let mut text = std::fs::read_to_string(&path).unwrap();
    if name == "v3l" {
        let zero = "[[0, 0], [0, 0], [0, 0], [0, 0]]";
        text = text.replace("@W", zero).replace("@L", zero);
    }
    let loader = MemLoader::new().with(&path, &text);
    (path, loader)
}

#[test]
fn v3l_template_is_rejected_as_written() {
    let path = format!("{}/v3l.reopenscad", fixture_dir());
    let err = evaluate(&path, &FsLoader, &NoHost, &EvalOptions::default()).unwrap_err();
    assert_eq!(err.diagnostic.kind, ErrorKind::Syntax);
    assert_eq!(err.diagnostic.span.line, 377);
    assert!(err.render().contains("unexpected character `@`"), "{}", err.render());
}

#[test]
fn engraving_fixtures_evaluate() {
    for name in FILES {
        let (path, loader) = load(name);
        let t = Instant::now();
        let scene = match evaluate(&path, &loader, &NoHost, &EvalOptions::default()) {
            Ok(s) => s,
            Err(f) => panic!("{name}: {}", f.render_with_source()),
        };
        let ms = t.elapsed().as_secs_f64() * 1e3;
        println!("{name}: {:.1} ms, {} echo(es)\n{}", ms, scene.echoes.len(), summary(&scene));
        assert_eq!(scene.parts.len(), 1, "a file with no parts is one part");
        assert!(scene.parts[0].implicit);
        assert_eq!(scene.parts[0].name, name);
        assert!(scene.parts[0].node.count() > 1000);
        assert_eq!(scene.parts[0].node.children.len(), 17, "17 top-level objects");
        assert!(scene.echoes[0].text.starts_with("outer = ["), "{}", scene.echoes[0].text);
        assert!(scene.checks.is_empty() && scene.joints.is_empty() && scene.states.is_empty());
        // every node has a source line, and the 2D/3D bookkeeping holds
        scene.parts[0].node.walk(&mut |n| {
            if n.op != "group" {
                assert!(scene.source(n.src).line > 0, "{} has no source", n.op);
            }
            match n.op {
                "polygon" | "square" | "circle" | "text" | "offset" => assert_eq!(n.dim, Dim::D2),
                "cube" | "cylinder" | "sphere" | "polyhedron" | "linear_extrude" | "rotate_extrude" => assert_eq!(n.dim, Dim::D3),
                _ => {}
            }
            if n.op == "cylinder" {
                assert!(n.args.num("r1").is_some() && n.args.num("r2").is_some() && n.args.num("h").is_some());
            }
        });
        assert_eq!(scene.parts[0].node.dim, Dim::D3);
    }
}

/// The acceptance setup: smooth lettering (no `label_fn`) and every text offset zero.
#[test]
fn engraving_fixtures_with_acceptance_overrides() {
    for name in FILES {
        let (path, loader) = load(name);
        let plain = evaluate(&path, &loader, &NoHost, &EvalOptions::default()).unwrap();
        let mut overrides = vec![("label_fn".to_string(), "0".to_string())];
        for p in &plain.parameters {
            match p.name.as_str() {
                "label_dx" | "label_dy" | "lid_dx" | "lid_dy" => overrides.push((p.name.clone(), "0".into())),
                "wall_off" | "lid_off" => overrides.push((p.name.clone(), "[[0, 0], [0, 0], [0, 0], [0, 0]]".into())),
                _ => {}
            }
        }
        assert!(overrides.len() >= 3, "{name}: offsets found: {overrides:?}");
        let opts = EvalOptions { overrides, ..Default::default() };
        let scene = match evaluate(&path, &loader, &NoHost, &opts) {
            Ok(s) => s,
            Err(f) => panic!("{name}: {}", f.render_with_source()),
        };
        let mut texts = 0;
        scene.parts[0].node.walk(&mut |n| {
            if n.op == "text" {
                texts += 1;
                assert_eq!(n.fn_, 0, "text follows $fe");
                assert_eq!(n.fe, 0.02);
            }
        });
        assert_eq!(texts, 20, "{name}");
        assert!(scene.parameters.iter().any(|p| p.name == "label_fn" && p.overridden && p.value == Value::Num(0.0)));
        assert_ne!(scene.parts[0].node.fingerprint(false), plain.parts[0].node.fingerprint(false));
    }
}
