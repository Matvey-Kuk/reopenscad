mod common;
use common::*;

#[test]
fn test_meshes_are_closed_solids() {
    for (name, m) in [
        ("box", boxm([0.0; 3], [1.0, 2.0, 3.0])),
        ("open_box", open_box([80.0, 50.0, 30.0], 2.0)),
        ("lid", lid(80.0, 50.0, 30.0, 2.0, 2.3, 4.0)),
        ("plate", plate_with_hole([0.0; 3], [60.0, 40.0, 8.0], [20.0, 20.0], 6.0, 12)),
        ("tube", tube(10.0, 15.0, 0.0, 30.0, 64)),
        ("sphere", sphere([0.0; 3], 10.0, 16)),
        ("stairs", stairs(3, 10.0, 6.0, 20.0)),
        ("vat", vat([60.0, 40.0], 12.0, 50.0, 3.0, 3.0, 96, 12, false, 0.0)),
    ] {
        if let Err(e) = m.validate() {
            panic!("{name}: {e}");
        }
    }
}
