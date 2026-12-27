//! Writes representative sheets: `cargo run --release -p reopenscad-render --example samples -- OUT_DIR [big]`.
#[path = "../tests/common/mod.rs"]
mod common;
use common::*;
use reopenscad_render::*;
use std::time::Instant;

fn save(dir: &str, name: &str, scene: &Scene, spec: &RenderSpec) {
    let t = Instant::now();
    let out = render(scene, spec).unwrap_or_else(|e| panic!("{name}: {e}"));
    let t_render = t.elapsed();
    let t = Instant::now();
    let png = out.image.to_png();
    let tris: usize = scene.items.iter().map(|i| i.mesh.tris.len()).sum();
    println!("{name:28} {tris:>9} tris  render {:>7.1} ms  png {:>6.1} ms  {:>7} bytes", t_render.as_secs_f64() * 1e3, t.elapsed().as_secs_f64() * 1e3, png.len());
    if let Some(d) = out.diff {
        println!("    diff: {d:?}");
    }
    std::fs::write(format!("{dir}/{name}.png"), png).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = args.get(1).expect("output directory");
    std::fs::create_dir_all(dir).unwrap();
    let case = open_box([80.0, 50.0, 30.0], 2.0);
    let lidm = lid(80.0, 50.0, 30.0, 2.0, 2.3, 4.0);
    let scene = Scene::new("case.reopenscad").with(Item::new("Case", &case)).with(Item::new("Lid", &lidm));
    save(dir, "01_sheet_case", &scene, &RenderSpec::default());
    save(dir, "02_cut_y25_case", &scene, &RenderSpec::default().what(What::Cut { axis: Axis::Y, values: vec![25.0], view: None, style: CutStyle::Auto }));
    let only_lid = Scene::new("case.reopenscad#Lid").with(Item::new("Lid", &lidm).color(PALETTE[1]));
    save(dir, "03_lid_top_cut_z28", &only_lid, &RenderSpec::sized(1000, 800).what(What::Cut { axis: Axis::Z, values: vec![28.0], view: Some(View::Top), style: CutStyle::Auto }));

    let plate = plate_with_hole([0.0, 0.0, 0.0], [60.0, 40.0, 8.0], [18.0, 22.0], 6.0, 24);
    let steps = stairs(3, 12.0, 7.0, 40.0);
    let boss = tube(4.0, 9.0, 8.0, 20.0, 64);
    let move_to = |x: f64, y: f64, z: f64| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z], [0.0, 0.0, 0.0, 1.0]];
    let bracket = Scene::new("bracket.reopenscad")
        .with(Item::new("Plate", &plate))
        .with(Item::new("Steps", &steps).transform(move_to(60.0, 0.0, 0.0)))
        .with(Item::new("Boss", &boss).transform(move_to(44.0, 20.0, 0.0)));
    save(dir, "04_sheet_bracket", &bracket, &RenderSpec::default());
    let marked = bracket.clone().mark(Marker::point("hole is 5.2 from edge, need 6", [18.0, 16.0, 8.0])).mark(Marker::segment("gap 0.1 < 0.2", [53.0, 20.0, 14.0], [60.0, 20.0, 14.0])).mark(Marker::boxed(
        "thin wall",
        [40.0, 16.0, 8.0],
        [48.0, 24.0, 20.0],
    ));
    save(dir, "05_markers_at", &marked, &RenderSpec::default().what(What::View(View::Iso)).frame(Frame::Box { lo: [10.0, 0.0, 0.0], hi: [66.0, 40.0, 22.0] }));

    save(dir, "14_sections_bracket_x", &marked, &RenderSpec::default().what(What::Cut { axis: Axis::X, values: parse_cut("x=2:3:95").unwrap().1, view: None, style: CutStyle::Auto }));
    save(dir, "15_bracket_cut_y20", &bracket, &RenderSpec::default().what(What::Cut { axis: Axis::Y, values: vec![20.0], view: None, style: CutStyle::Auto }));
    let big = args.get(2).is_some();
    let (na, ns) = if big { (2500, 250) } else { (720, 60) };
    let t = Instant::now();
    let scan = vat([60.0, 40.0], 12.0, 50.0, 3.0, 3.0, na, ns, true, 0.25);
    let model = vat([60.5, 40.0], 10.0, 50.0, 3.0, 2.0, 180, 8, false, 0.0);
    println!("scan: {} tris, built in {:.0} ms", scan.tris.len(), t.elapsed().as_secs_f64() * 1e3);
    let s = Scene::new("vat.stl").with(Item::scan("vat.stl", &scan));
    save(dir, "06_sheet_scan", &s, &RenderSpec::default());
    save(dir, "07_sections_scan_z0_5_50", &s, &RenderSpec::default().what(What::Cut { axis: Axis::Z, values: parse_cut("z=0:5:50").unwrap().1, view: None, style: CutStyle::Auto }));
    save(dir, "08_heightmap_scan", &s, &RenderSpec::default().what(What::HeightMap));
    let both = Scene::new("vat.reopenscad + vat.stl").with(Item::new("Vat", &model)).with(Item::scan("vat.stl", &scan));
    save(dir, "09_overlay_cut_y20", &both, &RenderSpec::default().what(What::Cut { axis: Axis::Y, values: vec![20.0], view: None, style: CutStyle::Auto }));
    save(dir, "10_overlay_sheet", &both, &RenderSpec::default());
    save(dir, "11_diff_model_vs_scan", &both, &RenderSpec::default().what(What::DiffMap { a: 0, b: 1, range: None, view: None }));
    save(dir, "12_small_single_view", &scene, &RenderSpec::sized(480, 360).what(What::View(View::Front)));
    let mut persp = RenderSpec::sized(1000, 800).what(What::View(View::AzEl { az: 30.0, el: 25.0 }));
    persp.projection = Projection::Perspective { fov: 35.0 };
    save(dir, "13_perspective", &bracket, &persp);
}
