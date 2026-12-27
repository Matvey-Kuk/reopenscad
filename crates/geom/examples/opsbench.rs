//! Times every operand pair dumped into a directory
//! (`REOPENSCAD_GEOM_DUMP=<dir>` makes `boolean` write the larger pairs
//! there as `NNN_<op>_a.mesh` / `_b.mesh`): `opsbench <dir> [min ms to list] [runs per pair] [name part]`.
use reopenscad_geom::testkit::undump;
use reopenscad_geom::{boolean, Op};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let list_ms: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(50.0);
    // Best of this many runs per pair (the machine may be busy).
    let repeat: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(3);
    let mut names: Vec<String> = std::fs::read_dir(&args[1])
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with("_a.mesh") && args.get(4).map_or(true, |only| n.contains(only.as_str())))
        .collect();
    names.sort();
    let mut pairs = Vec::new();
    for n in &names {
        let base = n.trim_end_matches("_a.mesh");
        let op = match base.split('_').nth(1) {
            Some("union") => Op::Union,
            Some("difference") => Op::Difference,
            _ => Op::Intersection,
        };
        let a = undump(&std::fs::read_to_string(format!("{}/{base}_a.mesh", args[1])).unwrap());
        let b = undump(&std::fs::read_to_string(format!("{}/{base}_b.mesh", args[1])).unwrap());
        pairs.push((base.to_string(), op, a, b));
    }
    let mut total = 0.0;
    for (base, op, a, b) in &pairs {
        let mut ms = f64::INFINITY;
        let mut r = boolean(a, b, *op);
        for _ in 0..repeat {
            let t = std::time::Instant::now();
            r = boolean(a, b, *op);
            ms = ms.min(t.elapsed().as_secs_f64() * 1e3);
        }
        total += ms;
        match r {
            Ok(m) if ms >= list_ms => {
                println!("{base}: {} + {} -> {} triangles, {ms:.1} ms", a.tris.len(), b.tris.len(), m.tris.len())
            }
            Ok(_) => {}
            Err(e) => println!("{base}: {e}"),
        }
    }
    println!("{} pairs, {total:.0} ms", pairs.len());
}
