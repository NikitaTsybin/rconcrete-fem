//! MITC3/MITC4/DKT thin limit with independent Navier/Levy references.
//! The source/load/BC/assembly/solve path is production; diagnostics are cfg(test).
use super::*;

fn diagonal(mesh: &mut Mesh, n: usize, pattern: &str) {
    for j in 0..n {
        for i in 0..n {
            let flip = pattern == "slash" || pattern == "checkerboard" && (i + j) % 2 == 1;
            if flip {
                let a = j * (n + 1) + i;
                let b = a + 1;
                let c = a + n + 2;
                let d = a + n + 1;
                let k = 2 * (j * n + i);
                mesh.elements[k].nodes = [a, b, d];
                mesh.elements[k + 1].nodes = [b, c, d];
            }
        }
    }
}

pub(super) fn run(r: &mut Report, o: &Value) {
    let oracle = &o["plates_thin"];
    let wk = oracle["kirchhoff_mm"].as_f64().unwrap();
    // The literal w/wK criterion is audited against the continuum itself. Its
    // failure at 600mm is physical transverse shear, not numerical locking.
    r.check(
        "plates_thin/reference_compatibility",
        0,
        "literal_K_ratio_thickness_change",
        oracle["analytic_w_over_K_thickness_change"]
            .as_f64()
            .unwrap(),
        0.,
        0.02,
        0.,
        true,
    );
    for formulation in ["MITC3", "MITC4", "DKT"] {
        let quads = formulation == "MITC4";
        let kind = if formulation == "DKT" {
            ElementType::Kirchhoff
        } else {
            ElementType::Mindlin
        };
        let patterns: &[&str] = if quads {
            &["quad"]
        } else {
            &["backslash", "slash", "checkerboard"]
        };
        for &pattern in patterns {
            let name = format!("plates_thin/{formulation}/{pattern}");
            let mut ratios = BTreeMap::<usize, Vec<(f64, f64)>>::new();
            for entry in oracle["cases"].as_array().unwrap() {
                let thickness = entry["thickness_mm"].as_f64().unwrap();
                let pressure = entry["pressure_kn_m2"].as_f64().unwrap();
                let expected = entry[if formulation == "DKT" {
                    "bending_mm"
                } else {
                    "mindlin_mm"
                }]
                .as_f64()
                .unwrap();
                let label = format!("{name}/h{thickness}");
                let mut all = plate_contours(6000., 6000.);
                for (id, case, factor) in [(8, 1, 1.), (9, 2, 2.)] {
                    all.push(load(
                        id,
                        case,
                        Kind::LoadArea,
                        vec![[0., 0.], [6000., 0.], [6000., 6000.], [0., 6000.]],
                        pressure * factor,
                        Direction::Z,
                        false,
                    ));
                }
                for n in [4, 8, 16, 32] {
                    let step = 6000. / n as f64;
                    let mut mesh = plate_mesh(n, 6000., 6000., quads, &all);
                    if !quads {
                        diagonal(&mut mesh, n, pattern);
                    }
                    let materials = BTreeMap::from([(1, material(thickness, 30000., 0.2))]);
                    let cfg = settings();
                    let cases = cases(2);
                    let result = solve_with_modal(
                        &mesh, &all, &materials, &cases, 10., step, kind, &cfg, None, false, None,
                    );
                    match result {
                        Err(e) => r.error(&label, n, e),
                        Ok(results) => {
                            let center = (n / 2) * (n + 1) + n / 2;
                            let c = &results.cases[0];
                            let w = c.w_mm[center];
                            let w2 = results.cases[1].w_mm[center];
                            r.check(&label, n, "center_w_mm", w, expected, 0., 0.02, n == 32);
                            r.check(
                                &label,
                                n,
                                "linearity_relative",
                                (w2 / (2. * w) - 1.).abs(),
                                0.,
                                1e-10,
                                0.,
                                true,
                            );
                            for (i, case) in results.cases.iter().enumerate() {
                                let total = 36. * pressure * (i + 1) as f64;
                                r.check(
                                    &label,
                                    n,
                                    &format!("case{}/applied_kn", i + 1),
                                    case.applied_kn,
                                    total,
                                    0.,
                                    1e-10,
                                    true,
                                );
                                r.check(
                                    &label,
                                    n,
                                    &format!("case{}/relative_vertical_balance", i + 1),
                                    case.balance_kn.abs() / total.abs(),
                                    0.,
                                    1e-6,
                                    0.,
                                    true,
                                );
                            }
                            ratios.entry(n).or_default().push((w / expected, w / wk));
                            match shell::reference_diagnostics::diagnose(
                                &mesh,
                                &all,
                                &materials,
                                &cases[0],
                                kind,
                                &cfg,
                                step,
                                center,
                                n <= 8 && thickness == 6.,
                            ) {
                                Err(e) => r.error(&label, n, format!("matrix diagnostic: {e}")),
                                Ok(diag) => {
                                    r.check(
                                        &label,
                                        n,
                                        "diagnostic_native_solution_relative",
                                        (diag.center_w_scaled_mm / w - 1.).abs(),
                                        0.,
                                        1e-5,
                                        0.,
                                        true,
                                    );
                                    r.check(
                                        &label,
                                        n,
                                        "raw_scaled_solution_relative",
                                        diag.raw_scaled_relative_solution_difference,
                                        0.,
                                        1e-5,
                                        0.,
                                        true,
                                    );
                                    r.check(
                                        &label,
                                        n,
                                        "componentwise_backward_error",
                                        diag.componentwise_backward_error,
                                        0.,
                                        1e-8,
                                        0.,
                                        true,
                                    );
                                    r.check(
                                        &label,
                                        n,
                                        "raw_componentwise_backward_error",
                                        diag.raw_componentwise_backward_error,
                                        0.,
                                        1e-8,
                                        0.,
                                        true,
                                    );
                                    let total_energy =
                                        diag.bending_energy_knm + diag.shear_energy_knm;
                                    r.check(
                                        &label,
                                        n,
                                        "energy_work_relative",
                                        (total_energy / diag.half_external_work_knm - 1.).abs(),
                                        0.,
                                        1e-7,
                                        0.,
                                        true,
                                    );
                                    r.diagnostics.push(json!({"study":"plates_thin","formulation":formulation,"diagonal":pattern,"n":n,
                                        "thickness_mm":thickness,"pressure_kn_m2":pressure,"actual_w_mm":w,"double_load_w_mm":w2,
                                        "reference_w_mm":expected,"reference_K_mm":wk,"w_over_theory":w/expected,"w_over_K":w/wk,
                                        "reference_bending_energy_knm":entry["bending_energy_knm"],
                                        "reference_shear_energy_knm":if formulation=="DKT"{json!(0.)}else{entry["shear_energy_knm"].clone()},
                                        "matrix":diag}));
                                }
                            }
                        }
                    }
                }
            }
            for (n, values) in ratios {
                if values.len() != 3 {
                    r.error(&name, n, "Incomplete thickness series");
                    continue;
                }
                let accuracy = values
                    .iter()
                    .map(|v| (v.0 / values[0].0 - 1.).abs())
                    .fold(0., f64::max);
                let literal = values
                    .iter()
                    .map(|v| (v.1 / values[0].1 - 1.).abs())
                    .fold(0., f64::max);
                r.check(
                    &name,
                    n,
                    "thickness_change_w_over_theory",
                    accuracy,
                    0.,
                    0.02,
                    0.,
                    true,
                );
                r.check(
                    &name,
                    n,
                    "thickness_change_w_over_K_literal",
                    literal,
                    0.,
                    0.02,
                    0.,
                    true,
                );
                if formulation == "DKT" {
                    r.check(
                        &name,
                        n,
                        "DKT_thickness_invariance",
                        literal,
                        0.,
                        1e-5,
                        0.,
                        true,
                    );
                }
            }
        }
    }
}
