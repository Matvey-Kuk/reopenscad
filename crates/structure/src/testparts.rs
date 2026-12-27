//! Geometry for the validation tests and the bench, built through the
//! geometry kernel's booleans.
use reopenscad_geom::testkit::{cuboid, prism, rotation, transform, translate};
use reopenscad_geom::{boolean, Mesh, Op};

/// A cylinder of radius `r` along y from `y0` to `y1`, centred at (x, z).
pub fn cylinder_y(r: f64, x: f64, z: f64, y0: f64, y1: f64, n: usize) -> Mesh {
    // Turning about x by a quarter sends z to -y.
    let c = transform(&prism(n, r, y1 - y0, 0), &rotation([1.0, 0.0, 0.0], std::f64::consts::FRAC_PI_2), [x, y1, z]);
    c
}

/// A cylinder of radius `r` along x from `x0` to `x1`, centred at (y, z).
pub fn cylinder_x(r: f64, y: f64, z: f64, x0: f64, x1: f64, n: usize) -> Mesh {
    transform(&prism(n, r, x1 - x0, 0), &rotation([0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_2), [x0, y, z])
}

/// A wall bracket: plate x 0..6, y -8..8, z -30..30 against the wall at
/// x = 0; arm x 6..66, z -10..10; fillets of radius `fillet` where the arm
/// meets the plate (0 = sharp); two 4.5 mm screw holes at z = +-22.
pub fn bracket(fillet: f64) -> Mesh {
    let plate = cuboid([0.0, -8.0, -30.0], [6.0, 8.0, 30.0], 0);
    let arm = cuboid([6.0, -8.0, -10.0], [66.0, 8.0, 10.0], 0);
    let mut m = boolean(&plate, &arm, Op::Union).unwrap();
    if fillet > 0.0 {
        for s in [1.0, -1.0] {
            let (z0, z1) = if s > 0.0 { (10.0, 10.0 + fillet) } else { (-10.0 - fillet, -10.0) };
            let block = cuboid([6.0, -8.0, z0], [6.0 + fillet, 8.0, z1], 0);
            let cut = cylinder_y(fillet, 6.0 + fillet, s * (10.0 + fillet), -10.0, 10.0, 32);
            let piece = boolean(&block, &cut, Op::Difference).unwrap();
            m = boolean(&m, &piece, Op::Union).unwrap();
        }
    }
    for z in [22.0, -22.0] {
        m = boolean(&m, &cylinder_x(2.25, 0.0, z, -2.0, 8.0, 24), Op::Difference).unwrap();
    }
    m.validate().expect("bracket is a valid solid");
    m
}

/// The wall the bracket sits on.
pub fn wall() -> Mesh {
    cuboid([-10.0, -40.0, -40.0], [0.0, 40.0, 40.0], 0)
}

/// A flat plate x 0..l, y 0..w, z 0..t with a round hole of diameter `d` through its middle.
pub fn plate_with_hole(l: f64, w: f64, t: f64, d: f64, n: usize) -> Mesh {
    let p = cuboid([0.0, 0.0, 0.0], [l, w, t], 0);
    let h = translate(&prism(n, 0.5 * d, t + 2.0, 0), [0.5 * l, 0.5 * w, -1.0]);
    let m = boolean(&p, &h, Op::Difference).unwrap();
    m.validate().expect("plate is a valid solid");
    m
}

/// A round bar along z from 0 to `l`.
pub fn bar(r: f64, l: f64, n: usize) -> Mesh {
    prism(n, r, l, 0)
}

/// A tube along z from 0 to `l`.
pub fn tube(r_in: f64, r_out: f64, l: f64, n: usize) -> Mesh {
    let o = prism(n, r_out, l, 0);
    let i = translate(&prism(n, r_in, l + 2.0, 0), [0.0, 0.0, -1.0]);
    let m = boolean(&o, &i, Op::Difference).unwrap();
    m.validate().expect("tube is a valid solid");
    m
}
