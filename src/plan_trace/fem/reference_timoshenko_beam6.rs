//! Uniform simply supported beam: continuum and independent discrete dispersion.
//! No change to production elasticity, geometric stiffness, masses or eigensolver.
use super::*;

fn mac(shape: &[[f64; 3]], n: usize, harmonic: usize) -> f64 {
    let mut product = 0.;
    let mut actual = 0.;
    let mut expected = 0.;
    for (i, point) in shape.iter().enumerate() {
        let weight = if i == 0 || i == n { 0.5 } else { 1. };
        let sine = (harmonic as f64 * std::f64::consts::PI * i as f64 / n as f64).sin();
        product += weight * point[2] * sine;
        actual += weight * point.iter().map(|v| v * v).sum::<f64>();
        expected += weight * sine * sine;
    }
    product * product / (actual * expected).max(1e-300)
}

fn oracle_discrete<'a>(entry: &'a Value, n: usize, theory: &str) -> &'a Value {
    entry["discrete_diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["mesh"].as_u64() == Some(n as u64) && d["theory"] == theory)
        .unwrap()
}

pub(super) fn spectrum_timoshenko(r: &mut Report, o: &Value) {
    for entry in o["timoshenko_beam6"]["cases"].as_array().unwrap() {
        let height = entry["height_mm"].as_f64().unwrap();
        for theory in [beam::Theory::Timoshenko, beam::Theory::EulerBernoulli] {
            let theory_name = match theory {
                beam::Theory::Timoshenko => "Timoshenko",
                beam::Theory::EulerBernoulli => "EulerBernoulli",
            };
            let name = format!("timoshenko_beam6/h{height}/{theory_name}");
            for n in [4, 8, 16, 32, 64] {
                let (mesh, all, mut cfg) = pinned_beam(n);
                let section = beam::Section {
                    material: material(height, 9000., 0.),
                    width_mm: 1000.,
                };
                cfg.beam_theory = theory;
                cfg.beams.insert(1, section.clone());
                let mut cases = cases(3);
                cases[2].kind = LoadType::SelfWeight;
                let request = BucklingRequest {
                    weights: vec![(2, 1.)],
                    caption: name.clone(),
                    forms: 1,
                    max_factor: entry["initial_max_factor"].as_f64().unwrap(),
                };
                let discrete = oracle_discrete(entry, n, theory_name);
                let continuum = entry["harmonics"].as_array().unwrap();
                let (w_key, f_key, n_key) = if theory == beam::Theory::Timoshenko {
                    ("w_tim_mm", "f_tim_no_rotary_hz", "ncr_tim_kn")
                } else {
                    ("w_eb_mm", "f_eb_hz", "ncr_eb_kn")
                };
                let result = solve_with_buckling(
                    &mesh,
                    &all,
                    &BTreeMap::new(),
                    &cases,
                    10.,
                    // Public solve API requires search/quadrature step >=100mm.
                    // The actual input mesh still contains exactly n beam FEs.
                    (6000. / n as f64).max(100.),
                    ElementType::Kirchhoff,
                    &cfg,
                    Some(&[(3, 1.)]),
                    false,
                    None,
                    Some(&request),
                );
                let result = match result {
                    Ok(result) => result,
                    Err(error) => {
                        r.error(&name, n, error);
                        continue;
                    }
                };
                let w = result.cases[0].w_mm[n / 2];
                r.check(
                    &name,
                    n,
                    "center_w_mm",
                    w,
                    entry[w_key].as_f64().unwrap(),
                    1e-7,
                    1e-7,
                    true,
                );
                r.check(
                    &name,
                    n,
                    "static_vertical_balance_kn",
                    result.cases[0].balance_kn,
                    0.,
                    1e-8,
                    0.,
                    true,
                );
                let mut facts = json!({"study":"timoshenko_beam6", "height_mm":height,
                    "theory":theory_name,"n":n,"actual_w_mm":w,"reference_w_mm":entry[w_key],
                    "bounded_max_factor":request.max_factor,"modal":[],"buckling":[]});
                match &result.modal {
                    Some(Ok((mass, modes))) => {
                        r.check(
                            &name,
                            n,
                            "mass_t",
                            *mass,
                            entry["mass_t"].as_f64().unwrap(),
                            1e-9,
                            1e-9,
                            true,
                        );
                        facts["mass_t"] = json!(mass);
                        facts["returned_mode_frequencies_hz"] =
                            json!(modes.iter().map(|m| m.hz).collect::<Vec<_>>());
                        let mut used = BTreeSet::new();
                        for (j, reference) in continuum.iter().enumerate() {
                            let harmonic = j + 1;
                            let best = modes
                                .iter()
                                .enumerate()
                                .filter(|(i, _)| !used.contains(i))
                                .map(|(i, m)| (i, m, mac(&m.shape, n, harmonic)))
                                .max_by(|a, b| a.2.total_cmp(&b.2));
                            let Some((index, mode, correlation)) = best else {
                                r.error(&name, n, format!("Missing bending harmonic {harmonic}"));
                                continue;
                            };
                            used.insert(index);
                            if correlation < 0.5 || !correlation.is_finite() {
                                r.error(&name,n,format!("Unidentified bending harmonic {harmonic}, MAC={correlation}"));
                                continue;
                            }
                            let expected = reference[f_key].as_f64().unwrap();
                            let expected_discrete =
                                discrete["harmonics"][j]["f_hz"].as_f64().unwrap();
                            r.check(
                                &name,
                                n,
                                &format!("f{harmonic}_hz"),
                                mode.hz,
                                expected,
                                0.,
                                0.0002,
                                n == 64 && harmonic == 1,
                            );
                            r.check(
                                &name,
                                n,
                                &format!("f{harmonic}_discrete_relative"),
                                (mode.hz / expected_discrete - 1.).abs(),
                                0.,
                                1e-8,
                                0.,
                                true,
                            );
                            r.check(
                                &name,
                                n,
                                &format!("f{harmonic}_MAC"),
                                correlation,
                                1.,
                                1e-4,
                                0.,
                                n == 64,
                            );
                            facts["modal"].as_array_mut().unwrap().push(json!({"harmonic":harmonic,
                                "returned_index":index+1,"hz":mode.hz,"reference_hz":expected,
                                "discrete_reference_hz":expected_discrete,"MAC":correlation,
                                "reference_full_rotary_hz":reference["f_tim_full_hz"],"shape":mode.shape}));
                        }
                    }
                    Some(Err(error)) => r.error(&name, n, format!("Modal: {error}")),
                    None => r.error(&name, n, "Missing modal result"),
                }
                match &result.buckling {
                    Some(Ok(b)) => {
                        if let Some(mode) = b.modes.first() {
                            let critical = 100. * mode.factor;
                            r.check(
                                &name,
                                n,
                                "Ncr1_kn",
                                critical,
                                continuum[0][n_key].as_f64().unwrap(),
                                0.,
                                0.0005,
                                n == 64,
                            );
                            r.check(
                                &name,
                                n,
                                "Ncr1_discrete_relative",
                                (critical / discrete["harmonics"][0]["ncr_kn"].as_f64().unwrap()
                                    - 1.)
                                    .abs(),
                                0.,
                                1e-8,
                                0.,
                                true,
                            );
                            r.check(
                                &name,
                                n,
                                "Ncr1_MAC",
                                mac(&mode.shape, n, 1),
                                1.,
                                1e-4,
                                0.,
                                n == 64,
                            );
                            facts["bounded_Ncr_kn"] = json!(critical);
                        } else {
                            r.error(&name, n, "No buckling mode within initial bound");
                        }
                    }
                    Some(Err(error)) => r.error(&name, n, format!("Buckling: {error}")),
                    None => r.error(&name, n, "Missing buckling result"),
                }
                // Additional wider search is explicitly separate from the initial
                // factor40/3000 run, so three spatial harmonics can be identified.
                let extended = BucklingRequest {
                    forms: 8,
                    max_factor: 1.25 * discrete["harmonics"][2]["ncr_kn"].as_f64().unwrap() / 100.,
                    ..request
                };
                match solve_with_buckling(
                    &mesh,
                    &all,
                    &BTreeMap::new(),
                    &cases,
                    10.,
                    (6000. / n as f64).max(100.),
                    ElementType::Kirchhoff,
                    &cfg,
                    None,
                    false,
                    None,
                    Some(&extended),
                ) {
                    Ok(solution) => match solution.buckling {
                        Some(Ok(b)) => {
                            let mut used = BTreeSet::new();
                            facts["extended_max_factor"] = json!(extended.max_factor);
                            for (j, reference) in continuum.iter().enumerate() {
                                let harmonic = j + 1;
                                let best = b
                                    .modes
                                    .iter()
                                    .enumerate()
                                    .filter(|(i, _)| !used.contains(i))
                                    .map(|(i, m)| (i, m, mac(&m.shape, n, harmonic)))
                                    .max_by(|a, b| a.2.total_cmp(&b.2));
                                let Some((index, mode, correlation)) = best else {
                                    r.error(
                                        &name,
                                        n,
                                        format!("Missing buckling harmonic {harmonic}"),
                                    );
                                    continue;
                                };
                                used.insert(index);
                                if correlation < 0.5 || !correlation.is_finite() {
                                    r.error(&name,n,format!("Unidentified buckling harmonic {harmonic}, MAC={correlation}"));
                                    continue;
                                }
                                let critical = 100. * mode.factor;
                                let expected = reference[n_key].as_f64().unwrap();
                                let predicted =
                                    discrete["harmonics"][j]["ncr_kn"].as_f64().unwrap();
                                r.check(
                                    &name,
                                    n,
                                    &format!("Ncr{harmonic}_extended_kn"),
                                    critical,
                                    expected,
                                    0.,
                                    0.0005,
                                    n == 64 && harmonic == 1,
                                );
                                r.check(
                                    &name,
                                    n,
                                    &format!("Ncr{harmonic}_extended_discrete_relative"),
                                    (critical / predicted - 1.).abs(),
                                    0.,
                                    1e-8,
                                    0.,
                                    true,
                                );
                                r.check(
                                    &name,
                                    n,
                                    &format!("Ncr{harmonic}_extended_MAC"),
                                    correlation,
                                    1.,
                                    1e-4,
                                    0.,
                                    n == 64,
                                );
                                facts["buckling"].as_array_mut().unwrap().push(json!({"harmonic":harmonic,
                                    "returned_index":index+1,"Ncr_kn":critical,"reference_kn":expected,
                                    "discrete_reference_kn":predicted,"MAC":correlation,
                                    "discrete_reference_EB_G_kn":discrete["harmonics"][j]["ncr_with_eb_G_kn"],"shape":mode.shape}));
                            }
                        }
                        Some(Err(error)) => {
                            r.error(&name, n, format!("Extended buckling: {error}"))
                        }
                        None => r.error(&name, n, "Missing extended buckling"),
                    },
                    Err(error) => r.error(&name, n, format!("Extended solve: {error}")),
                }
                // Compare the actual geometric matrix to polynomial integrals
                // derived independently from the unloaded static beam solution.
                let element = beam::Element::new_with_theory(
                    [0., 0.],
                    [6000. / n as f64, 0.],
                    section,
                    theory,
                )
                .unwrap();
                let geometric = shell::reference_diagnostics::beam_geometric_matrix(&element);
                let indices = [2, 4, 8, 10];
                let signs = [1., -1., 1., -1.];
                let mut error = 0_f64;
                let mut norm = 0_f64;
                for i in 0..4 {
                    for j in i..4 {
                        let expected = discrete["geometric_unit_compression"][i][j]
                            .as_f64()
                            .unwrap();
                        error = error.max(
                            (geometric[indices[i]][indices[j]] * signs[i] * signs[j] - expected)
                                .abs(),
                        );
                        norm = norm.max(expected.abs());
                    }
                }
                r.check(
                    &name,
                    n,
                    "unit_G_polynomial_integral_relative",
                    error / norm,
                    0.,
                    1e-10,
                    0.,
                    true,
                );
                facts["unit_G_integral_relative_error"] = json!(error / norm);
                r.diagnostics.push(facts);
            }
        }
    }
}
