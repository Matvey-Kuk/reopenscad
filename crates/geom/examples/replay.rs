//! Replays a dumped operand pair: `replay A.mesh B.mesh [union|difference|intersection]`.
use reopenscad_geom::testkit::{self_piercings, undump};
use reopenscad_geom::{boolean, Op};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let a = undump(&std::fs::read_to_string(&args[1]).unwrap());
    let b = undump(&std::fs::read_to_string(&args[2]).unwrap());
    for (name, m) in [("A", &a), ("B", &b)] {
        println!(
            "{name}: {} verts, {} tris, valid: {:?}, volume {:e}, area {:e}, bounds {:?}",
            m.verts.len(),
            m.tris.len(),
            m.validate().map_err(|e| e.to_string()),
            m.volume(),
            m.area(),
            m.bounds()
        );
        let p = self_piercings(m);
        println!("  self-piercing triangle pairs: {}", p.len());
        for &(i, j) in p.iter().take(3) {
            println!("    {i}: {:?}\n    {j}: {:?}", m.tri(i), m.tri(j));
        }
    }
    let ops: Vec<Op> = match args.get(3).map(|s| s.as_str()) {
        Some("union") => vec![Op::Union],
        Some("difference") => vec![Op::Difference],
        Some("intersection") => vec![Op::Intersection],
        _ => vec![Op::Union, Op::Intersection, Op::Difference],
    };
    for op in ops {
        let t = std::time::Instant::now();
        match boolean(&a, &b, op) {
            Ok(m) => println!(
                "{op:?}: ok, {} tris, volume {:e}, {:.3} ms, self-piercings {}",
                m.tris.len(),
                m.volume(),
                t.elapsed().as_secs_f64() * 1e3,
                self_piercings(&m).len()
            ),
            Err(e) => println!("{op:?}: {e}"),
        }
    }
}
