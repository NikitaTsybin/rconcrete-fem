//! Opt-in Winkler benchmarks with independently generated continuum references.
//! Run the generator and this test from target/verification-report/run.ps1.
use super::*;

fn foundation(id: u64, points: Vec<Point>, c1: f64) -> Contour {
    let mut c = contour(id, Kind::Foundation, points);
    c.support_open = false;
    c.foundation = Some(crate::plan_trace::foundation::Data {
        values: vec![
            Magnitude {
                value: c1,
                units: ForceUnits::KiloNewton
            };
            c.points.len()
        ],
        ..Default::default()
    });
    c
}

fn record_field(r: &mut Report, name: &str, n: usize, mesh: &Mesh, c: &CaseResult) {
    r.diagnostics.push(json!({
        "case": name, "mesh": n,
        "nodes_mm": mesh.nodes.iter().map(|p| p.xy).collect::<Vec<_>>(),
        "triangles": mesh.elements.iter().map(|e| e.nodes).collect::<Vec<_>>(),
        "quads": mesh.quads.iter().map(|q| q.nodes).collect::<Vec<_>>(),
        "w_mm": c.w_mm,
        "foundation_pressure_kn_m2": c.foundation_pressure_kn_m2,
        "applied_kn": c.applied_kn, "balance_kn": c.balance_kn,
        "relative_residual": c.relative_residual,
    }));
}

fn rectangular(r: &mut Report, oracle: &Value) {
    let a = 6000.;
    let b = 4000.;
    let c1 = 10000.;
    let pressure = 10.;
    for kind in [ElementType::Kirchhoff, ElementType::Mindlin] {
        for quads in [false, true] {
            let name = format!(
                "foundation/rectangle/{kind:?}/{}",
                if quads { "Q4" } else { "T3" }
            );
            let mut all = plate_contours(a, b);
            all[0].use_foundation = true;
            let outline = all[0].points.clone();
            all.push(foundation(20, outline.clone(), c1));
            all.push(load(
                21,
                1,
                Kind::LoadArea,
                outline,
                pressure,
                Direction::Z,
                false,
            ));
            let expected = oracle["rectangle"][format!("{kind:?}")]["center_w_mm"]
                .as_f64()
                .unwrap();
            for n in [4, 8, 16, 32] {
                let mesh = rectangular_mesh(n, n, a, b, quads, &all);
                match solve(
                    &mesh,
                    &all,
                    Some(material(200., 30000., 0.2)),
                    &cases(1),
                    kind,
                    &settings(),
                ) {
                    Err(e) => r.error(&name, n, e),
                    Ok(result) => {
                        let c = &result.cases[0];
                        let center = n / 2 * (n + 1) + n / 2;
                        r.check(
                            &name,
                            n,
                            "center_w_mm",
                            c.w_mm[center],
                            expected,
                            1e-8,
                            0.02,
                            n == 32,
                        );
                        r.check(
                            &name,
                            n,
                            "applied_kn",
                            c.applied_kn,
                            pressure * a * b / 1e6,
                            1e-7,
                            0.,
                            true,
                        );
                        r.check(
                            &name,
                            n,
                            "vertical_balance_kn",
                            c.balance_kn,
                            0.,
                            1e-6,
                            0.,
                            true,
                        );
                        r.check(
                            &name,
                            n,
                            "relative_residual",
                            c.relative_residual,
                            0.,
                            1e-8,
                            0.,
                            true,
                        );
                        record_field(r, &name, n, &mesh, c);
                    }
                }
            }
        }
    }
}

fn disk_mesh(rings: usize, sectors: usize, radius: f64, all: &[Contour]) -> Mesh {
    let mut xyz = vec![[0., 0., 0.]];
    for ring in 1..=rings {
        for i in 0..sectors {
            let theta = std::f64::consts::TAU * i as f64 / sectors as f64;
            let r = radius * ring as f64 / rings as f64;
            xyz.push([r * theta.cos(), r * theta.sin(), 0.]);
        }
    }
    let mut mesh = empty_mesh(xyz, all);
    let mut push = |nodes| {
        let id = mesh.elements.len() as u64 + 1;
        mesh.elements.push(Element {
            id,
            nodes,
            supports: vec![],
        });
    };
    for i in 0..sectors {
        push([0, 1 + i, 1 + (i + 1) % sectors]);
    }
    for ring in 1..rings {
        for i in 0..sectors {
            let a = 1 + (ring - 1) * sectors + i;
            let b = 1 + (ring - 1) * sectors + (i + 1) % sectors;
            let c = 1 + ring * sectors + (i + 1) % sectors;
            let d = 1 + ring * sectors + i;
            push([a, d, c]);
            push([a, c, b]);
        }
    }
    let data = mesh.building.as_mut().unwrap();
    data.element_floors = vec![1; mesh.elements.len()];
    data.element_slabs = vec![1; mesh.elements.len()];
    mesh
}

fn circular(r: &mut Report, oracle: &Value) {
    let c1 = oracle["circle"]["c1_kn_m3"].as_f64().unwrap();
    let w0 = oracle["circle"]["w0_m"].as_f64().unwrap();
    let radius = oracle["circle"]["radius_m"].as_f64().unwrap();
    let q0 = oracle["circle"]["constant_bending_load_kn_m2"]
        .as_f64()
        .unwrap();
    for (rings, sectors) in [(4, 24), (8, 48), (16, 96)] {
        let outline = (0..sectors)
            .map(|i| {
                let theta = std::f64::consts::TAU * i as f64 / sectors as f64;
                [radius * 1000. * theta.cos(), radius * 1000. * theta.sin()]
            })
            .collect::<Vec<_>>();
        for free in [true, false] {
            let name = if free {
                "foundation/circle/uniform_free"
            } else {
                "foundation/circle/quartic_clamped"
            };
            let mut slab = contour(1, Kind::Slab, outline.clone());
            slab.use_foundation = true;
            slab.support_open = false;
            let mut all = vec![slab, foundation(20, outline.clone(), c1)];
            if free {
                all.push(restraint(2, vec![[0., 0.]], 3));
                all.push(restraint(3, vec![outline[0]], 2));
            } else {
                for (i, &p) in outline.iter().enumerate() {
                    all.push(restraint(30 + i as u64, vec![p], 63));
                }
            }
            let mut mesh = disk_mesh(rings, sectors, radius * 1000., &all);
            if free {
                all.push(load(
                    10000,
                    1,
                    Kind::LoadArea,
                    outline.clone(),
                    c1 * w0,
                    Direction::Z,
                    false,
                ));
            } else {
                // Independent degree-five Dunavant integration of N_i*q(x,y).
                // q = 64*D*w0/R^4 + C1*w0*(1-r^2/R^2)^2.
                let mut forces = vec![0.; mesh.nodes.len()];
                let mut rule = vec![([1. / 3.; 3], 0.225)];
                for (a, b, weight) in [
                    (0.470142064105115, 0.059715871789770, 0.132394152788506),
                    (0.101286507323456, 0.797426985353087, 0.125939180544827),
                ] {
                    rule.extend([
                        ([a, a, b], weight),
                        ([a, b, a], weight),
                        ([b, a, a], weight),
                    ]);
                }
                for e in &mesh.elements {
                    let xy = e.nodes.map(|n| mesh.nodes[n].xy.map(|v| v / 1000.));
                    let area = ((xy[1][0] - xy[0][0]) * (xy[2][1] - xy[0][1])
                        - (xy[1][1] - xy[0][1]) * (xy[2][0] - xy[0][0]))
                        .abs()
                        / 2.;
                    for &(l, weight) in &rule {
                        let p: Point =
                            std::array::from_fn(|a| (0..3).map(|i| l[i] * xy[i][a]).sum());
                        let ratio = (p[0] * p[0] + p[1] * p[1]) / (radius * radius);
                        let q = q0 + c1 * w0 * (1. - ratio).powi(2);
                        for i in 0..3 {
                            forces[e.nodes[i]] += area * weight * l[i] * q;
                        }
                    }
                }
                for (i, f) in forces.into_iter().enumerate() {
                    all.push(load(
                        10000 + i as u64,
                        1,
                        Kind::LoadPoint,
                        vec![mesh.nodes[i].xy],
                        f,
                        Direction::Z,
                        false,
                    ));
                }
            }
            mesh.building.as_mut().unwrap().layout.owners = all.iter().map(|c| (c.id, 1)).collect();
            match solve(
                &mesh,
                &all,
                Some(material(200., 30000., 0.2)),
                &cases(1),
                ElementType::Kirchhoff,
                &settings(),
            ) {
                Err(e) => r.error(name, rings, e),
                Ok(result) => {
                    let c = &result.cases[0];
                    r.check(
                        name,
                        rings,
                        "center_w_mm",
                        c.w_mm[0],
                        1000. * w0,
                        1e-8,
                        if free { 1e-6 } else { 0.02 },
                        free || rings == 16,
                    );
                    let mut sum = 0.;
                    let mut norm = 0.;
                    for (n, &w) in mesh.nodes.iter().zip(&c.w_mm) {
                        let ratio = (n.xy[0].powi(2) + n.xy[1].powi(2)) / (radius * 1000.).powi(2);
                        let expected = 1000. * w0 * if free { 1. } else { (1. - ratio).powi(2) };
                        sum += (w - expected).powi(2);
                        norm += expected.powi(2);
                    }
                    r.check(
                        name,
                        rings,
                        "nodal_relative_L2",
                        (sum / norm).sqrt(),
                        0.,
                        if free { 1e-6 } else { 0.03 },
                        0.,
                        free || rings == 16,
                    );
                    r.check(
                        name,
                        rings,
                        "vertical_balance_kn",
                        c.balance_kn,
                        0.,
                        1e-6,
                        0.,
                        true,
                    );
                    r.check(
                        name,
                        rings,
                        "relative_residual",
                        c.relative_residual,
                        0.,
                        1e-8,
                        0.,
                        true,
                    );
                    record_field(r, name, rings, &mesh, c);
                }
            }
        }
    }
}

#[test]
#[ignore = "Independent Winkler continuum references; run target/verification-report/run.ps1"]
fn independent_foundation_reference() {
    let dir = std::env::var("FEM_FOUNDATION_REPORT_DIR")
        .unwrap_or_else(|_| "target/verification-report".into());
    let dir = std::path::Path::new(&dir);
    let oracle: Value =
        serde_json::from_slice(&std::fs::read(dir.join("oracles-foundation.json")).unwrap())
            .unwrap();
    let mut r = Report::default();
    rectangular(&mut r, &oracle);
    circular(&mut r, &oracle);
    std::fs::write(
        dir.join("foundation-results.json"),
        serde_json::to_vec_pretty(
            &json!({"schema":1,"rows":r.rows,"failures":r.failures,"diagnostics":r.diagnostics}),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(
        r.failures.is_empty(),
        "{} foundation checks failed",
        r.failures.len()
    );
}
