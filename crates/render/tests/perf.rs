//! Timing checks. Run with
//! `cargo test --release -p reopenscad-render --test perf -- --ignored --nocapture`.
mod common;
use common::*;
use reopenscad_render::*;
use std::time::Instant;

fn best_of(n: usize, mut f: impl FnMut()) -> f64 {
    (0..n)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1e3
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
#[ignore]
fn default_sheet_of_100k_triangles_under_300_ms() {
    let ball = sphere([0.0; 3], 40.0, 160);
    assert!(ball.tris.len() > 100_000);
    let scene = Scene::new("ball").with(Item::new("Ball", &ball));
    let spec = RenderSpec::sized(1600, 1200);
    let mut out = None;
    let render_ms = best_of(5, || out = Some(render(&scene, &spec).unwrap()));
    let img = out.unwrap().image;
    let mut png = Vec::new();
    let png_ms = best_of(5, || png = img.to_png());
    println!("100k sheet: {} tris, render {render_ms:.0} ms + png {png_ms:.0} ms ({} bytes)", ball.tris.len(), png.len());
    assert!(render_ms + png_ms < 300.0);
}

#[test]
#[ignore]
fn five_million_triangle_scan() {
    let t = Instant::now();
    let scan = vat([60.0, 40.0], 12.0, 50.0, 3.0, 3.0, 2500, 330, true, 0.25);
    println!("scan: {} tris (built in {:.1} s)", scan.tris.len(), t.elapsed().as_secs_f64());
    assert!(scan.tris.len() >= 5_000_000);
    let scene = Scene::new("scan").with(Item::scan("scan", &scan));
    let run = |name: &str, what: What, limit: f64| {
        let mut out = None;
        let ms = best_of(2, || out = Some(render(&scene, &RenderSpec::sized(1600, 1200).what(what.clone())).unwrap()));
        let t = Instant::now();
        let png = out.unwrap().image.to_png();
        println!("5M {name}: render {ms:.0} ms + png {:.0} ms ({} bytes)", t.elapsed().as_secs_f64() * 1e3, png.len());
        assert!(ms < limit, "{name} took {ms} ms");
    };
    run("sheet", What::Sheet, 5000.0);
    run("17 sections", What::Cut { axis: Axis::Z, values: parse_cut("z=0:3:48").unwrap().1, view: None, style: CutStyle::Auto }, 5000.0);
    run("height map", What::HeightMap, 5000.0);
    let model = vat([60.5, 40.0], 10.0, 50.0, 3.0, 2.0, 180, 8, false, 0.0);
    let both = Scene::new("both").with(Item::new("Vat", &model)).with(Item::scan("scan", &scan));
    let t = Instant::now();
    let idx = SurfaceIndex::build(&scan.verts, &scan.tris);
    println!("5M index build: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    drop(idx);
    for (name, a, b) in [("diff model->scan", 0, 1), ("diff scan->model", 1, 0)] {
        let t = Instant::now();
        let out = render(&both, &RenderSpec::sized(1600, 1200).what(What::DiffMap { a, b, range: None, view: None })).unwrap();
        println!("5M {name}: {:.0} ms, {:?}", t.elapsed().as_secs_f64() * 1e3, out.diff.unwrap());
    }
    let t = Instant::now();
    render(&both, &RenderSpec::sized(1600, 1200)).unwrap();
    println!("5M overlay sheet: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
}
