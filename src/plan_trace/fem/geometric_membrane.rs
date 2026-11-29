//! Von Kármán membrane integration point for a flat shell.
//! Gradients are per metre and displacements in metres. The integration
//! weight is the area represented by the point. In-plane gradients enter
//! linearly, transverse slopes quadratically. Bending is separate.
use super::{dot, membrane_d, Material, Point, V3};

pub(super) struct Response {
    pub(super) stress: V3,
    pub(super) force: Vec<V3>,
    pub(super) tangent: Vec<Vec<f64>>,
}

fn gradients(grad: &[Point], displacement: &[V3]) -> [V3; 2] {
    let mut dx = [0.; 3];
    let mut dy = [0.; 3];
    for (&[gx, gy], u) in grad.iter().zip(displacement) {
        for axis in 0..3 {
            dx[axis] += gx * u[axis];
            dy[axis] += gy * u[axis];
        }
    }
    [dx, dy]
}

fn strain([dx, dy]: [V3; 2]) -> V3 {
    [
        dx[0] + 0.5 * dx[2].powi(2),
        dy[1] + 0.5 * dy[2].powi(2),
        dx[1] + dy[0] + dx[2] * dy[2],
    ]
}

pub(super) fn integrate(material: Material, grad: &[Point], q: &[V3], area: f64) -> Response {
    let displacement_grad = gradients(grad, q);
    let [dx, dy] = displacement_grad;
    let strain = strain(displacement_grad);
    let d = membrane_d(material);
    let stress = d.map(|row| dot(row, strain));
    let b = grad
        .iter()
        .flat_map(|&[gx, gy]| {
            [
                [gx, 0., gy],
                [0., gy, gx],
                [gx * dx[2], gy * dy[2], gx * dy[2] + gy * dx[2]],
            ]
        })
        .collect::<Vec<_>>();
    let force = b
        .chunks_exact(3)
        .map(|rows| std::array::from_fn(|axis| area * dot(rows[axis], stress)))
        .collect();
    let tangent = b
        .iter()
        .enumerate()
        .map(|(i, &bi)| {
            let [gx, gy] = grad[i / 3];
            b.iter()
                .enumerate()
                .map(|(j, &bj)| {
                    let [hx, hy] = grad[j / 3];
                    let material = dot(bi, d.map(|row| dot(row, bj)));
                    let geometric = if i % 3 == 2 && j % 3 == 2 {
                        stress[0] * gx * hx + stress[1] * gy * hy + stress[2] * (gx * hy + gy * hx)
                    } else {
                        0.
                    };
                    area * (material + geometric)
                })
                .collect()
        })
        .collect();
    Response {
        stress,
        force,
        tangent,
    }
}

#[cfg(test)]
const GRAD: [Point; 3] = [[-1., -1.], [1., 0.], [0., 1.]];

#[test]
fn tangent_matches_internal_force_derivative() {
    let material = Material::default();
    let q = [[0., 0., 0.], [-0.002, 0.001, 0.08], [0.004, -0.001, -0.03]];
    let base = integrate(material, &GRAD, &q, 0.5);
    for j in 0..9 {
        let mut plus = q;
        let mut minus = q;
        let h = 1e-6;
        plus[j / 3][j % 3] += h;
        minus[j / 3][j % 3] -= h;
        let plus = integrate(material, &GRAD, &plus, 0.5);
        let minus = integrate(material, &GRAD, &minus, 0.5);
        for i in 0..9 {
            let derivative = (plus.force[i / 3][i % 3] - minus.force[i / 3][i % 3]) / (2. * h);
            let analytical = base.tangent[i][j];
            assert!((derivative - analytical).abs() < 1e-3 + 1e-7 * analytical.abs());
        }
    }
}

#[test]
fn rigid_rotation_has_only_a_fourth_order_strain_error() {
    let (sin, cos) = 0.07_f64.sin_cos();
    let q = [[0., 0., 0.], [cos - 1., 0., sin], [0., 0., 0.]];
    let strain = strain(gradients(&GRAD, &q));
    assert!((strain[0] + 0.5 * (cos - 1.).powi(2)).abs() < 1e-15);
    assert_eq!(strain[1..], [0., 0.]);
}

pub(super) fn stress_linearized(
    material: Material,
    grad: &[Point],
    base: &[V3],
    delta: &[V3],
) -> V3 {
    let base_grad = gradients(grad, base);
    let [dx, dy] = base_grad;
    let [du, dv] = gradients(grad, delta);
    let increment = [
        du[0] + dx[2] * du[2],
        dv[1] + dy[2] * dv[2],
        du[1] + dv[0] + dx[2] * dv[2] + dy[2] * du[2],
    ];
    let initial = strain(base_grad);
    membrane_d(material).map(|row| dot(row, std::array::from_fn(|a| initial[a] + increment[a])))
}
