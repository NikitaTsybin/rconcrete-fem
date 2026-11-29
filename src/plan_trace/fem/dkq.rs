//! Four-node discrete Kirchhoff quadrilateral. DOFs per vertex: [w, slope_x, slope_y].
//! Bilinear geometry and serendipity interpolation of the two rotations.
//! Batoz & Tahar (1982), doi:10.1002/nme.1620181106.
use super::{element::Material, mitc4, Point};

type Matrix2 = [[f64; 2]; 2];
type PlateMatrix = [[f64; 12]; 12];
type SlopeOperator = [[f64; 12]; 2];
const CORNERS: [Point; 4] = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]];

#[derive(Clone)]
pub struct Quad4 {
    geometry: mitc4::Quad4,
    edges: [Edge; 4],
    geometry_mixed: Point,
}

#[derive(Clone, Copy)]
struct Edge {
    tangent: Point,
    inverse_length: f64,
}

impl Edge {
    fn weights(self) -> (Point, Matrix2) {
        let tangent = self.tangent;
        let normal = [-tangent[1], tangent[0]];
        // The tangential slope follows the cubic Hermite edge displacement.
        // The normal slope at its midpoint is the mean of the corner slopes.
        let deflection = tangent.map(|value| 1.5 * value * self.inverse_length);
        let slopes = std::array::from_fn(|axis| {
            std::array::from_fn(|component| {
                0.5 * normal[axis] * normal[component] - 0.25 * tangent[axis] * tangent[component]
            })
        });
        (deflection, slopes)
    }
}

struct Derivatives {
    gradient: Point,
    hessian: Matrix2,
}

fn shape_derivatives([r, s]: Point) -> [Derivatives; 8] {
    let [c0, c1, c2, c3] = CORNERS.map(|[a, b]| {
        let u = 1. + a * r;
        let v = 1. + b * s;
        let f = a * r + b * s - 1.;
        let mixed = 0.25 * a * b * (f + u + v);
        Derivatives {
            gradient: [0.25 * a * v * (f + u), 0.25 * b * u * (f + v)],
            hessian: [[0.5 * v, mixed], [mixed, 0.5 * u]],
        }
    });
    let horizontal = |b: f64| {
        let v = 1. + b * s;
        let mixed = -b * r;
        Derivatives {
            gradient: [-r * v, 0.5 * b * (1. - r * r)],
            hessian: [[-v, mixed], [mixed, 0.]],
        }
    };
    let vertical = |a: f64| {
        let u = 1. + a * r;
        let mixed = -a * s;
        Derivatives {
            gradient: [0.5 * a * (1. - s * s), -s * u],
            hessian: [[0., mixed], [mixed, -u]],
        }
    };
    [
        c0,
        c1,
        c2,
        c3,
        horizontal(-1.),
        vertical(1.),
        horizontal(1.),
        vertical(-1.),
    ]
}

fn inverse(sample: &mitc4::Sample) -> Matrix2 {
    let [[a, b], [c, d]] = sample.jac;
    [[d, -b], [-c, a]].map(|row| row.map(|value| value / sample.det))
}

fn dot([ax, ay]: Point, [bx, by]: Point) -> f64 {
    ax * bx + ay * by
}

fn mat_vec(matrix: Matrix2, vector: Point) -> Point {
    matrix.map(|row| dot(row, vector))
}

impl Quad4 {
    pub fn new(xy: [Point; 4]) -> Result<Self, String> {
        let geometry = mitc4::Quad4::new(xy).map_err(|error| error.replacen("MITC4", "DKQ", 1))?;
        let edges = std::array::from_fn(|start| {
            let end = (start + 1) % 4;
            let delta = [xy[end][0] - xy[start][0], xy[end][1] - xy[start][1]];
            let inverse_length = 1. / delta[0].hypot(delta[1]);
            Edge {
                tangent: delta.map(|value| value * inverse_length),
                inverse_length,
            }
        });
        let geometry_mixed = std::array::from_fn(|axis| {
            0.25 * ((xy[2][axis] - xy[1][axis]) - (xy[3][axis] - xy[0][axis]))
        });
        Ok(Self {
            geometry,
            edges,
            geometry_mixed,
        })
    }

    pub fn geometry(&self) -> &mitc4::Quad4 {
        &self.geometry
    }

    fn slope_operators(&self) -> [SlopeOperator; 8] {
        let mut slope = [[[0.; 12]; 2]; 8];
        for (start, edge) in self.edges.iter().enumerate() {
            let end = (start + 1) % 4;
            let (deflection, rotations) = edge.weights();
            for axis in 0..2 {
                slope[start][axis][3 * start + 1 + axis] = 1.;
                let midpoint = &mut slope[4 + start][axis];
                midpoint[3 * start] = -deflection[axis];
                midpoint[3 * end] = deflection[axis];
                midpoint[3 * start + 1..3 * start + 3].copy_from_slice(&rotations[axis]);
                midpoint[3 * end + 1..3 * end + 3].copy_from_slice(&rotations[axis]);
            }
        }
        slope
    }

    fn nodal_slopes(&self, u: [f64; 12]) -> [Point; 8] {
        let corner_slopes = |node: usize| [u[3 * node + 1], u[3 * node + 2]];
        let mut slopes = [[0.; 2]; 8];
        for (start, edge) in self.edges.iter().enumerate() {
            let end = (start + 1) % 4;
            let (deflection, rotations) = edge.weights();
            let start_slopes = corner_slopes(start);
            let end_slopes = corner_slopes(end);
            let sum_slopes = std::array::from_fn(|axis| start_slopes[axis] + end_slopes[axis]);
            let dw = u[3 * end] - u[3 * start];
            slopes[start] = start_slopes;
            slopes[4 + start] = std::array::from_fn(|axis| {
                deflection[axis] * dw + dot(rotations[axis], sum_slopes)
            });
        }
        slopes
    }

    pub fn stiffness(&self, material: Material) -> PlateMatrix {
        let mut k = [[0.; 12]; 12];
        let d = material.d();
        let slopes = self.slope_operators();
        for p in mitc4::GAUSS {
            let sample = self.geometry.sample(p).expect("validated DKQ Gauss point");
            let inverse = inverse(&sample);
            let mut b = [[0.; 12]; 3];
            for (rotation, derivative) in slopes.iter().zip(shape_derivatives(p)) {
                let [dx, dy] = mat_vec(inverse, derivative.gradient);
                for dof in 0..12 {
                    b[0][dof] += dx * rotation[0][dof];
                    b[1][dof] += dy * rotation[1][dof];
                    b[2][dof] += dy * rotation[0][dof] + dx * rotation[1][dof];
                }
            }
            let db: [[f64; 12]; 3] = std::array::from_fn(|row| {
                std::array::from_fn(|dof| (0..3).map(|a| d[row][a] * b[a][dof]).sum())
            });
            for i in 0..12 {
                for j in 0..=i {
                    let value = sample.det * (0..3).map(|a| b[a][i] * db[a][j]).sum::<f64>();
                    k[i][j] += value;
                    if i != j {
                        k[j][i] += value;
                    }
                }
            }
        }
        k
    }

    /// The shear forces are the divergence of the bending moment field, in kN/m.
    pub fn recover(&self, material: Material, u: [f64; 12], p: Point) -> ([f64; 3], Point) {
        let Ok(sample) = self.geometry.sample(p) else {
            return ([f64::NAN; 3], [f64::NAN; 2]);
        };
        let inverse = inverse(&sample);
        let mut slopes_gradient = [[0.; 2]; 2];
        let mut slopes_hessian = [[[0.; 2]; 2]; 2];
        for (slope, natural) in self.nodal_slopes(u).into_iter().zip(shape_derivatives(p)) {
            let gradient = mat_vec(inverse, natural.gradient);
            // Subtract the Hessian of the bilinear geometry before changing coordinates.
            let mut corrected = natural.hessian;
            let correction = dot(gradient, self.geometry_mixed);
            corrected[0][1] -= correction;
            corrected[1][0] -= correction;
            let hessian =
                inverse.map(|left| inverse.map(|right| dot(left, mat_vec(corrected, right))));
            for axis in 0..2 {
                let value = slope[axis];
                for i in 0..2 {
                    slopes_gradient[axis][i] += value * gradient[i];
                    for j in 0..2 {
                        slopes_hessian[axis][i][j] += value * hessian[i][j];
                    }
                }
            }
        }
        let [[xx, xy], [yx, yy]] = slopes_gradient;
        let d = material.d();
        let moment =
            |curvature: [f64; 3]| d.map(|row| -(0..3).map(|a| row[a] * curvature[a]).sum::<f64>());
        let [hx, hy] = slopes_hessian;
        let moment_x = moment([hx[0][0], hy[1][0], hx[1][0] + hy[0][0]]);
        let moment_y = moment([hx[0][1], hy[1][1], hx[1][1] + hy[0][1]]);
        (
            moment([xx, yy, xy + yx]),
            [moment_x[0] + moment_y[2], moment_y[1] + moment_x[2]],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distorted_quad() -> Quad4 {
        Quad4::new([[0.1, 0.2], [2.2, 0.3], [2.4, 1.8], [-0.2, 1.4]]).unwrap()
    }

    #[test]
    fn four_point_integration_has_no_extra_zero_energy_modes() {
        let square = Quad4::new([[0., 0.], [1., 0.], [1., 1.], [0., 1.]]).unwrap();
        let skew = Quad4::new([[0., 0.], [3., 0.], [3.7, 0.8], [0.9, 1.1]]).unwrap();
        for element in [square, skew, distorted_quad()] {
            let stiffness = element.stiffness(Material::default());
            let scale = stiffness
                .iter()
                .flatten()
                .map(|v| v.abs())
                .fold(0., f64::max);
            let mut lower = [[0.; 9]; 9];
            // Fix one corner's three DOFs to remove the three rigid modes.
            // The remaining block must admit Cholesky factorization.
            for i in 0..9 {
                for j in 0..=i {
                    let value = stiffness[i + 3][j + 3]
                        - (0..j).map(|k| lower[i][k] * lower[j][k]).sum::<f64>();
                    lower[i][j] = if i == j {
                        assert!(value > 1e-10 * scale, "unexpected zero energy mode");
                        value.sqrt()
                    } else {
                        value / lower[j][j]
                    };
                }
            }
        }
    }

    #[test]
    fn edge_curvature_follows_cubic_hermite_displacement() {
        let element = distorted_quad();
        let material = Material::default();
        let d = material.d();
        let nu = d[0][1] / d[0][0];
        let u = [1., 0.5, 0.4, -0.7, 0.2, -0.1, 0.3, 0.8, 1.1, 0.1, -0.6, 0.9];
        for start in 0..4 {
            let end = (start + 1) % 4;
            let p0 = element.geometry().xy[start];
            let p1 = element.geometry().xy[end];
            let length = (p1[0] - p0[0]).hypot(p1[1] - p0[1]);
            let t = [(p1[0] - p0[0]) / length, (p1[1] - p0[1]) / length];
            let slope = |node: usize| dot(t, [u[3 * node + 1], u[3 * node + 2]]);
            for edge_fraction in [0., 0.13, 0.5, 0.72, 1.] {
                let p = std::array::from_fn(|axis| {
                    CORNERS[start][axis] * (1. - edge_fraction) + CORNERS[end][axis] * edge_fraction
                });
                let (m, _) = element.recover(material, u, p);
                let denom = d[0][0] * (1. - nu * nu);
                let kx = (-m[0] + nu * m[1]) / denom;
                let ky = (-m[1] + nu * m[0]) / denom;
                let kxy = -m[2] / d[2][2];
                let actual = t[0] * t[0] * kx + t[1] * t[1] * ky + t[0] * t[1] * kxy;
                let expected = 6. * (1. - 2. * edge_fraction) * (u[3 * end] - u[3 * start])
                    / length.powi(2)
                    + ((6. * edge_fraction - 4.) * slope(start)
                        + (6. * edge_fraction - 2.) * slope(end))
                        / length;
                assert!((actual - expected).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn rigid_motion_and_constant_curvature_patch() {
        let element = distorted_quad();
        let material = Material::default();
        let stiffness = element.stiffness(material);
        let rigid = std::array::from_fn::<_, 12, _>(|i| {
            let [x, y] = element.geometry().xy[i / 3];
            match i % 3 {
                0 => 0.7 + 0.3 * x - 0.2 * y,
                1 => 0.3,
                _ => -0.2,
            }
        });
        let scale = stiffness
            .iter()
            .flatten()
            .map(|v| v.abs())
            .fold(1., f64::max);
        assert!(stiffness.iter().all(|row| {
            row.iter().zip(rigid).map(|(k, u)| k * u).sum::<f64>().abs() < scale * 1e-12
        }));

        let bending = std::array::from_fn(|i| {
            let [x, y] = element.geometry().xy[i / 3];
            match i % 3 {
                0 => 0.5 * x * x + 0.25 * y * y + 0.2 * x * y,
                1 => x + 0.2 * y,
                _ => 0.5 * y + 0.2 * x,
            }
        });
        let curvature = [1., 0.5, 0.4];
        let expected = material
            .d()
            .map(|row| -(0..3).map(|a| row[a] * curvature[a]).sum::<f64>());
        let energy = (0..12)
            .map(|i| bending[i] * (0..12).map(|j| stiffness[i][j] * bending[j]).sum::<f64>())
            .sum::<f64>();
        let patch_energy =
            -element.geometry().area * (0..3).map(|a| curvature[a] * expected[a]).sum::<f64>();
        assert!((energy - patch_energy).abs() < patch_energy.abs() * 1e-12);
        for p in mitc4::GAUSS.into_iter().chain(CORNERS).chain([[0., 0.]]) {
            let (moments, shears) = element.recover(material, bending, p);
            for (m, exact) in moments.into_iter().zip(expected) {
                assert!((m - exact).abs() < scale * 1e-12);
            }
            assert!(shears.into_iter().all(|force| force.abs() < scale * 1e-12));
        }
    }

    #[test]
    fn recovered_shears_match_moment_divergence() {
        let element = distorted_quad();
        let material = Material::default();
        let dofs = [1., 0.5, 0.4, -0.7, 0.2, -0.1, 0.3, 0.8, 1.1, 0.1, -0.6, 0.9];
        let p = [0.2, -0.4];
        let point = element.geometry().position(p);
        let moment_derivative = |axis| {
            let h = 1e-5;
            let mut minus = point;
            let mut plus = point;
            minus[axis] -= h;
            plus[axis] += h;
            let eval = |xy| {
                element
                    .recover(material, dofs, element.geometry().natural(xy).unwrap())
                    .0
            };
            let low = eval(minus);
            let high = eval(plus);
            std::array::from_fn::<_, 3, _>(|i| (high[i] - low[i]) / (2. * h))
        };
        let dx = moment_derivative(0);
        let dy = moment_derivative(1);
        let (_, shears) = element.recover(material, dofs, p);
        for (actual, expected) in shears.into_iter().zip([dx[0] + dy[2], dy[1] + dx[2]]) {
            assert!(expected.abs() > 1e-6);
            assert!((actual - expected).abs() < expected.abs() * 1e-6);
        }
    }
}
