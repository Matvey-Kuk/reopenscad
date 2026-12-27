//! Linear elastic stiffness as a 6 x 6 matrix. Order: xx yy zz yz xz xy,
//! shear strains are engineering strains (gamma).

pub type C6 = [[f64; 6]; 6];
pub type Rot = [[f64; 3]; 3];

/// Voigt index of a tensor index pair.
pub const VOIGT: [[usize; 3]; 3] = [[0, 5, 4], [5, 1, 3], [4, 3, 2]];

pub fn isotropic(e: f64, nu: f64) -> C6 {
    let lam = e * nu / ((1.0 + nu) * (1.0 - 2.0 * nu));
    let g = e / (2.0 * (1.0 + nu));
    let mut c = [[0.0; 6]; 6];
    for i in 0..3 {
        for j in 0..3 {
            c[i][j] = lam;
        }
        c[i][i] = lam + 2.0 * g;
        c[i + 3][i + 3] = g;
    }
    c
}

/// Transversely isotropic about local z (the build axis of a print).
/// `nu_pz`: contraction along z per unit stretch in the plane, so
/// `nu_zp = nu_pz * e_z / e_p` and the matrix stays symmetric.
pub fn transverse(e_p: f64, e_z: f64, nu_p: f64, nu_pz: f64, g_z: f64) -> C6 {
    let mut s = [[0.0; 6]; 6];
    s[0][0] = 1.0 / e_p;
    s[1][1] = 1.0 / e_p;
    s[2][2] = 1.0 / e_z;
    s[0][1] = -nu_p / e_p;
    s[1][0] = s[0][1];
    for i in 0..2 {
        s[i][2] = -nu_pz / e_p;
        s[2][i] = s[i][2];
    }
    s[3][3] = 1.0 / g_z;
    s[4][4] = 1.0 / g_z;
    s[5][5] = 2.0 * (1.0 + nu_p) / e_p;
    invert6(&s)
}

/// Stiffness seen in grid axes when the material's axes are the columns of `r`.
pub fn rotate(c: &C6, r: &Rot) -> C6 {
    let mut out = [[0.0; 6]; 6];
    for i in 0..3 {
        for j in i..3 {
            for k in 0..3 {
                for l in k..3 {
                    let mut s = 0.0;
                    for a in 0..3 {
                        for b in 0..3 {
                            let rab = r[i][a] * r[j][b];
                            if rab == 0.0 {
                                continue;
                            }
                            for p in 0..3 {
                                for q in 0..3 {
                                    s += rab * r[k][p] * r[l][q] * c[VOIGT[a][b]][VOIGT[p][q]];
                                }
                            }
                        }
                    }
                    out[VOIGT[i][j]][VOIGT[k][l]] = s;
                }
            }
        }
    }
    out
}

pub fn invert6(m: &C6) -> C6 {
    let mut a = [[0.0f64; 12]; 6];
    for i in 0..6 {
        a[i][..6].copy_from_slice(&m[i]);
        a[i][6 + i] = 1.0;
    }
    for col in 0..6 {
        let mut p = col;
        for r in col + 1..6 {
            if a[r][col].abs() > a[p][col].abs() {
                p = r;
            }
        }
        a.swap(col, p);
        let d = a[col][col];
        assert!(d != 0.0, "singular 6x6");
        for x in a[col].iter_mut() {
            *x /= d;
        }
        for r in 0..6 {
            if r != col {
                let f = a[r][col];
                if f != 0.0 {
                    for x in 0..12 {
                        a[r][x] -= f * a[col][x];
                    }
                }
            }
        }
    }
    let mut out = [[0.0; 6]; 6];
    for i in 0..6 {
        out[i].copy_from_slice(&a[i][6..]);
    }
    out
}

pub fn stress(c: &C6, e: &[f64; 6]) -> [f64; 6] {
    let mut s = [0.0; 6];
    for i in 0..6 {
        for j in 0..6 {
            s[i] += c[i][j] * e[j];
        }
    }
    s
}

pub fn von_mises(s: &[f64; 6]) -> f64 {
    let d = (s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2);
    (0.5 * d + 3.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5])).sqrt()
}

pub const IDENTITY: Rot = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Rotation about y by `deg`; columns are the turned axes.
pub fn rot_y(deg: f64) -> Rot {
    let (s, c) = deg.to_radians().sin_cos();
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

pub fn rot_z(deg: f64) -> Rot {
    let (s, c) = deg.to_radians().sin_cos();
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

pub fn mul(a: &Rot, b: &Rot) -> Rot {
    let mut o = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            for k in 0..3 {
                o[i][j] += a[i][k] * b[k][j];
            }
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isotropic_is_unchanged_by_rotation() {
        let c = isotropic(2000.0, 0.35);
        let r = mul(&rot_y(33.0), &rot_z(71.0));
        let d = rotate(&c, &r);
        for i in 0..6 {
            for j in 0..6 {
                assert!((c[i][j] - d[i][j]).abs() < 1e-9, "{i} {j}");
            }
        }
    }

    #[test]
    fn transverse_reduces_to_isotropic() {
        let (e, nu) = (2000.0, 0.3);
        let a = isotropic(e, nu);
        let b = transverse(e, e, nu, nu, e / (2.0 * (1.0 + nu)));
        for i in 0..6 {
            for j in 0..6 {
                assert!((a[i][j] - b[i][j]).abs() < 1e-8);
            }
        }
    }

    #[test]
    fn turned_axis_swaps_moduli() {
        // Material z along grid x: pulling along x must see e_z.
        let c = transverse(2000.0, 1000.0, 0.35, 0.3, 600.0);
        let r = rot_y(90.0);
        let s = invert6(&rotate(&c, &r));
        assert!((1.0 / s[0][0] - 1000.0).abs() < 1e-6);
        assert!((1.0 / s[2][2] - 2000.0).abs() < 1e-6);
    }
}
