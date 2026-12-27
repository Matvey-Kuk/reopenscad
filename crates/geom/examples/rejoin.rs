//! Cuts a solid in two with a tilted half-space and unites the halves
//! again, over and over, each time with a slightly different plane:
//! `rejoin [steps] [angle step] [sphere|cube|torus|big]` (`big`: a sphere of 300,000 triangles). Prints triangle counts,
//! times and how many triangle pairs of the result pierce each other.
use reopenscad_geom::testkit::*;
use reopenscad_geom::{boolean, Op};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let steps: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(10);
    let dk: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1e-12);
    let mut m = match args.get(3).map(|s| s.as_str()) {
        Some("cube") => cuboid([-1.0; 3], [1.0; 3], 1),
        Some("big") => sphere(1.0, 550, 274, 1),
        Some("torus") => torus(1.0, 0.4, 48, 24, 1),
        _ => sphere(1.0, 8, 4, 1),
    };
    let axis = {
        let v = [0.3f64, 0.5, 0.8];
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / l, v[1] / l, v[2] / l]
    };
    println!("start: {} triangles", m.tris.len());
    for k in 0..steps {
        let h = transform(&cuboid([-8.0, -8.0, 0.0], [8.0, 8.0, 8.0], 2), &rotation(axis, 0.4 + k as f64 * dk), [0.1, 0.05, 0.02]);
        let t = std::time::Instant::now();
        let p = boolean(&m, &h, Op::Intersection).unwrap();
        let q = boolean(&m, &h, Op::Difference).unwrap();
        let v0 = m.volume();
        let t_join = std::time::Instant::now();
        let joined = boolean(&p, &q, Op::Union);
        println!("  cuts {:.0} ms, join {:.0} ms", (t_join - t).as_secs_f64() * 1e3, t_join.elapsed().as_secs_f64() * 1e3);
        m = match joined {
            Ok(m) => m,
            Err(e) => {
                println!("step {k}: {e}");
                return;
            }
        };
        let ms = t.elapsed().as_secs_f64() * 1e3;
        m.validate().unwrap();
        let pierce = if m.tris.len() < 20_000 { self_piercings(&m).len() as i64 } else { -1 };
        println!("step {k}: halves {} + {} -> {} triangles, {ms:.0} ms, volume drift {:.1e}, piercing pairs {pierce}", p.tris.len(), q.tris.len(), m.tris.len(), m.volume() - v0);
        if ms > 60_000.0 {
            return;
        }
    }
}
