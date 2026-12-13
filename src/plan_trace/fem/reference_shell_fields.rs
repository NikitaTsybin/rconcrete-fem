//! Global bending/twisting fields, equilibrium shear and thin/distorted plates.
//! All expected fields below are continuum formulas, not values from a FE kernel.
use super::*;

fn distort(mesh: &mut Mesh, n: usize) {
    let hx = mesh.nodes[n].xy[0] / n as f64;
    let hy = mesh.nodes[n * (n + 1)].xy[1] / n as f64;
    for j in 1..n {
        for i in 1..n {
            if i == n / 2 && j == n / 2 {
                continue;
            }
            let p = &mut mesh.nodes[j * (n + 1) + i].xy;
            p[0] += 0.22 * hx * (1.7 * i as f64 + 2.3 * j as f64).sin();
            p[1] += 0.22 * hy * (2.1 * i as f64 - 1.4 * j as f64).cos();
        }
    }
}

fn global_forces(cell: &shell::SurfaceForces) -> [f64; 5] {
    let [x, y, _] = cell.axes;
    let [a, b, c] = cell.moments;
    [
        x[0] * x[0] * a + y[0] * y[0] * b + 2. * x[0] * y[0] * c,
        x[1] * x[1] * a + y[1] * y[1] * b + 2. * x[1] * y[1] * c,
        x[0] * x[1] * a + y[0] * y[1] * b + (x[0] * y[1] + x[1] * y[0]) * c,
        x[0] * cell.shears[0] + y[0] * cell.shears[1],
        x[1] * cell.shears[0] + y[1] * cell.shears[1],
    ]
}

fn patch_loads(
    mesh: &Mesh,
    n: usize,
    kind: ElementType,
    case: u64,
    m: [f64; 3],
    all: &mut Vec<Contour>,
) {
    let mut ring = Vec::new();
    ring.extend(0..n);
    ring.extend((0..n).map(|j| j * (n + 1) + n));
    ring.extend((1..=n).rev().map(|i| n * (n + 1) + i));
    ring.extend((1..=n).rev().map(|j| j * (n + 1)));
    let mut actions = BTreeMap::<usize, [f64; 3]>::new(); // physical Fz, Mx, My
    for k in 0..ring.len() {
        let a = ring[k];
        let b = ring[(k + 1) % ring.len()];
        let p = mesh.nodes[a].xy;
        let q = mesh.nodes[b].xy;
        let dx = (q[0] - p[0]) / 1000.;
        let dy = (q[1] - p[1]) / 1000.;
        let length = dx.hypot(dy);
        let t = [dx / length, dy / length];
        let normal = [t[1], -t[0]];
        let [nx, ny] = normal;
        let mnn = m[0] * nx * nx + m[1] * ny * ny + 2. * m[2] * nx * ny;
        let mnt = (m[0] * nx + m[2] * ny) * t[0] + (m[2] * nx + m[1] * ny) * t[1];
        let couple = if kind == ElementType::Kirchhoff {
            [mnn * ny, -mnn * nx]
        } else {
            [m[2] * nx + m[1] * ny, -m[0] * nx - m[2] * ny]
        };
        for node in [a, b] {
            let f = actions.entry(node).or_default();
            f[1] += couple[0] * length / 2.;
            f[2] += couple[1] * length / 2.;
        }
        if kind == ElementType::Kirchhoff {
            actions.entry(a).or_default()[0] -= mnt;
            actions.entry(b).or_default()[0] += mnt;
        }
    }
    for (node, values) in actions {
        for (component, value) in values
            .into_iter()
            .enumerate()
            .filter(|(_, v)| v.abs() > 1e-13)
        {
            let id = 10 + all.len() as u64;
            all.push(load(
                id,
                case,
                Kind::LoadPoint,
                vec![mesh.nodes[node].xy],
                if component == 0 { -value } else { value },
                [Direction::Z, Direction::X, Direction::Y][component],
                component != 0,
            ));
        }
    }
}

pub(super) fn patches(r: &mut Report, o: &Value) {
    for kind in [ElementType::Kirchhoff, ElementType::Mindlin] {
        for quads in [false, true] {
            for skew in [false, true] {
                let name = format!(
                    "bending_patch/{kind:?}/{}/{skew}",
                    if quads { "Q4" } else { "T3" }
                );
                for n in [2, 4, 8] {
                    let mut slab = contour(
                        1,
                        Kind::Slab,
                        vec![[0., 0.], [2000., 0.], [2000., 1000.], [0., 1000.]],
                    );
                    slab.support_open = false;
                    let mut all = vec![
                        slab,
                        restraint(2, vec![[0., 0.]], 31),
                        restraint(3, vec![[0., 1000.]], 1),
                    ];
                    let mut mesh = plate_mesh(n, 2000., 1000., quads, &all);
                    if skew {
                        distort(&mut mesh, n);
                    }
                    for (i, patch) in o["shell_patches"].as_array().unwrap().iter().enumerate() {
                        let target =
                            std::array::from_fn(|a| patch["moments_knm_m"][a].as_f64().unwrap());
                        patch_loads(&mesh, n, kind, i as u64 + 1, target, &mut all);
                    }
                    // Every source load belongs to the same explicit physical plane.
                    mesh.building.as_mut().unwrap().layout.owners =
                        all.iter().map(|c| (c.id, 1)).collect();
                    match solve(
                        &mesh,
                        &all,
                        Some(material(200., 30000., 0.2)),
                        &cases(3),
                        kind,
                        &settings(),
                    ) {
                        Err(e) => r.error(&name, n, e),
                        Ok(result) => {
                            for (i, case) in result.cases.iter().enumerate() {
                                let patch = &o["shell_patches"][i];
                                let label = patch["name"].as_str().unwrap();
                                let curvature: [f64; 3] = std::array::from_fn(|a| {
                                    patch["curvature_per_m"][a].as_f64().unwrap()
                                });
                                let sh = case.shell.as_ref().unwrap();
                                let mut errors = [0_f64; 6];
                                for (node, u) in mesh.nodes.iter().zip(&sh.translations_mm) {
                                    let [x, y] = node.xy.map(|v| v / 1000.);
                                    let w = (curvature[0] * x * x
                                        + curvature[1] * y * y
                                        + curvature[2] * x * y)
                                        / 2.
                                        * 1000.;
                                    errors[0] = errors[0].max((u[2] + w).abs());
                                }
                                for cell in &sh.surface_forces {
                                    let actual = global_forces(cell);
                                    for a in 0..5 {
                                        let expected = if a < 3 {
                                            patch["moments_knm_m"][a].as_f64().unwrap()
                                        } else {
                                            0.
                                        };
                                        errors[a + 1] =
                                            errors[a + 1].max((actual[a] - expected).abs());
                                    }
                                }
                                for (a, error) in errors.into_iter().enumerate() {
                                    r.check(
                                        &name,
                                        n,
                                        &format!(
                                            "{label}/max_{}_error",
                                            ["w_mm", "Mx", "My", "Mxy", "Qx", "Qy"][a]
                                        ),
                                        error,
                                        0.,
                                        if a == 0 { 1e-7 } else { 1e-6 },
                                        0.,
                                        true,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Uniform-load hard-SS Navier Mx,My,Mxy [kNm/m], Qx,Qy [kN/m].
fn navier_field(x: f64, y: f64, terms: usize) -> [f64; 5] {
    let mut field = [0.; 5];
    for m in (1..2 * terms).step_by(2) {
        let a = m as f64 * std::f64::consts::PI / 6.;
        let (sx, cx) = (a * x).sin_cos();
        for n in (1..2 * terms).step_by(2) {
            let b = n as f64 * std::f64::consts::PI / 6.;
            let (sy, cy) = (b * y).sin_cos();
            let k2 = a * a + b * b;
            let q = 16. / (std::f64::consts::PI.powi(2) * m as f64 * n as f64);
            field[0] += q * (a * a + 0.2 * b * b) / (k2 * k2) * sx * sy;
            field[1] += q * (b * b + 0.2 * a * a) / (k2 * k2) * sx * sy;
            field[2] -= q * 0.8 * a * b / (k2 * k2) * cx * cy;
        }
    }
    // Analytically sum one Fourier index: exponentially convergent Q series.
    for (axis, (u, v)) in [(x, y), (y, x)].into_iter().enumerate() {
        let mut correction = 0.;
        for m in (1..2 * terms).step_by(2) {
            let z = m as f64 * std::f64::consts::PI;
            let ratio = ((-z * v / 6.).exp() + (-z * (1. - v / 6.)).exp()) / (1. + (-z).exp());
            correction += (z * u / 6.).cos() * ratio / (m * m) as f64;
        }
        field[3 + axis] = 3. - u - 24. / std::f64::consts::PI.powi(2) * correction;
    }
    field
}

pub(super) fn fields(r: &mut Report, o: &Value) {
    for check in o["navier_fields"].as_array().unwrap() {
        let x = check["xy_m"][0].as_f64().unwrap();
        let y = check["xy_m"][1].as_f64().unwrap();
        for (a, value) in navier_field(x, y, 80).into_iter().enumerate() {
            r.check(
                "navier/independent_series",
                80,
                &format!("{x}_{y}/{}", ["Mx", "My", "Mxy", "Qx", "Qy"][a]),
                value,
                check["mx_my_mxy_qx_qy"][a].as_f64().unwrap(),
                2e-5,
                0.,
                true,
            );
        }
    }
    for kind in [ElementType::Kirchhoff, ElementType::Mindlin] {
        for quads in [false, true] {
            for skew in [false, true] {
                let name = format!(
                    "navier_fields/{kind:?}/{}/{skew}",
                    if quads { "Q4" } else { "T3" }
                );
                let t = o["plates"][format!("{kind:?}")]["thickness_mm"]
                    .as_f64()
                    .unwrap();
                let mut all = plate_contours(6000., 6000.);
                all.push(load(
                    8,
                    1,
                    Kind::LoadArea,
                    vec![[0., 0.], [6000., 0.], [6000., 6000.], [0., 6000.]],
                    1.,
                    Direction::Z,
                    false,
                ));
                for n in [8, 16, 32] {
                    let mut mesh = plate_mesh(n, 6000., 6000., quads, &all);
                    if skew {
                        distort(&mut mesh, n);
                    }
                    match solve(
                        &mesh,
                        &all,
                        Some(material(t, 30000., 0.2)),
                        &cases(1),
                        kind,
                        &settings(),
                    ) {
                        Err(e) => r.error(&name, n, e),
                        Ok(result) => {
                            r.check(
                                &name,
                                n,
                                "vertical_balance_kn",
                                result.cases[0].balance_kn,
                                0.,
                                1e-6,
                                0.,
                                true,
                            );
                            r.check(
                                &name,
                                n,
                                "relative_residual",
                                result.cases[0].relative_residual,
                                0.,
                                1e-8,
                                0.,
                                true,
                            );
                            let mut error = [0.; 5];
                            let mut norm = [0.; 5];
                            let mut mean = [0.; 5];
                            let mut exact_mean = [0.; 5];
                            let mut area = 0.;
                            for cell in &result.cases[0].shell.as_ref().unwrap().surface_forces {
                                let p: Point = std::array::from_fn(|a| {
                                    cell.nodes
                                        .iter()
                                        .map(|&i| mesh.nodes[i].xy[a] / 1000.)
                                        .sum::<f64>()
                                        / cell.nodes.len() as f64
                                });
                                if p.into_iter().any(|v| !(0.9..2.7).contains(&v)) {
                                    continue;
                                }
                                let actual = global_forces(cell);
                                let expected = navier_field(p[0], p[1], 80);
                                let weight = cell.area / 1e6;
                                area += weight;
                                for a in 0..5 {
                                    error[a] += (actual[a] - expected[a]).powi(2) * weight;
                                    norm[a] += expected[a].powi(2) * weight;
                                    mean[a] += actual[a] * weight;
                                    exact_mean[a] += expected[a] * weight;
                                }
                            }
                            assert!(area > 0.);
                            for a in 0..5 {
                                let component = ["Mx", "My", "Mxy", "Qx", "Qy"][a];
                                r.check(
                                    &name,
                                    n,
                                    &format!("{component}/relative_L2"),
                                    (error[a] / norm[a]).sqrt(),
                                    0.,
                                    if a < 3 { 0.03 } else { 0.10 },
                                    0.,
                                    n == 32,
                                );
                                r.check(
                                    &name,
                                    n,
                                    &format!("{component}/mean"),
                                    mean[a] / area,
                                    exact_mean[a] / area,
                                    2e-5,
                                    if a < 3 { 0.03 } else { 0.10 },
                                    n == 32,
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn recovery(r: &mut Report, o: &Value) {
    // Prescribe exact samples of the continuum cubic w=c*x^2*y. No load,
    // linear system or FEM displacement error participates in this diagnostic.
    // M=-D*[2cy,2nu*cy,2(1-nu)cx], so Q=(0,-2Dc), independent of h.
    let c = o["cubic_recovery"]["coefficient_per_m2"].as_f64().unwrap();
    for quads in [false, true] {
        let name = if quads {
            "raw_cubic_recovery/DKQ"
        } else {
            "raw_cubic_recovery/DKT"
        };
        for refinement in [1, 2, 4] {
            let h = 1. / refinement as f64;
            let xy = [[1., 1.], [1. + h, 1.], [1. + h, 1. + h], [1., 1. + h]];
            let dof = |i: usize| {
                let [x, y] = xy[i / 3];
                match i % 3 {
                    0 => c * x * x * y,
                    1 => 2. * c * x * y,
                    _ => c * x * x,
                }
            };
            let m = material(200., 30000., 0.2);
            let actual = if quads {
                super::super::dkq::Quad4::new(xy)
                    .unwrap()
                    .recover(m, std::array::from_fn(dof), [0., 0.])
                    .1
            } else {
                Triangle::new([xy[0], xy[1], xy[2]])
                    .unwrap()
                    .shears(m, std::array::from_fn(dof))
            };
            for a in 0..2 {
                r.check(
                    name,
                    refinement,
                    ["Qx", "Qy"][a],
                    actual[a],
                    o["cubic_recovery"][["qx_kn_m", "qy_kn_m"][a]]
                        .as_f64()
                        .unwrap(),
                    1e-6,
                    0.10,
                    true,
                );
            }
        }
    }
}

pub(super) fn thin(r: &mut Report, o: &Value) {
    for quads in [false, true] {
        for skew in [false, true] {
            for entry in o["thin_plates"].as_array().unwrap() {
                let t = entry["thickness_mm"].as_f64().unwrap();
                let pressure = entry["pressure_kn_m2"].as_f64().unwrap();
                let name = format!(
                    "thin/Mindlin/{}/{skew}/t{t}",
                    if quads { "Q4" } else { "T3" }
                );
                let mut all = plate_contours(6000., 6000.);
                all.push(load(
                    8,
                    1,
                    Kind::LoadArea,
                    vec![[0., 0.], [6000., 0.], [6000., 6000.], [0., 6000.]],
                    pressure,
                    Direction::Z,
                    false,
                ));
                for n in [8, 16, 32] {
                    let mut mesh = plate_mesh(n, 6000., 6000., quads, &all);
                    if skew {
                        distort(&mut mesh, n);
                    }
                    match solve(
                        &mesh,
                        &all,
                        Some(material(t, 30000., 0.2)),
                        &cases(1),
                        ElementType::Mindlin,
                        &settings(),
                    ) {
                        Err(e) => r.error(&name, n, e),
                        Ok(result) => {
                            r.check(
                                &name,
                                n,
                                "center_w_mm",
                                result.cases[0].w_mm[(n / 2) * (n + 1) + n / 2],
                                entry["center_w_mm"].as_f64().unwrap(),
                                1e-7,
                                0.02,
                                n == 32,
                            );
                            r.check(
                                &name,
                                n,
                                "vertical_balance_kn",
                                result.cases[0].balance_kn,
                                0.,
                                1e-6,
                                0.,
                                true,
                            );
                        }
                    }
                }
            }
        }
    }
}
