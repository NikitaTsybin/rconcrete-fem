use super::*;

const MATERIAL: Materials = Materials {
    concrete: 2,
    steel: 0,
    min_percent: 0.4,
    crack_short_mm: 0.25,
    crack_long_mm: 0.18,
};
const LAW: Law = Law {
    rb: 14.5,
    eb: 30000.,
    rt: 1.55,
    rs: 435.,
    rsc: 400.,
    intact: false,
};

#[test]
fn layout_counts_intervals_between_corner_bars() {
    let symmetric = Section::new(200., 800., Layout::default(), 0.4).unwrap();
    assert_eq!(symmetric.groups, [4, 8, 0, 0, 0]);
    let asymmetric = Section::new(
        200.,
        800.,
        Layout {
            symmetric: false,
            ..Layout::default()
        },
        0.4,
    )
    .unwrap();
    assert_eq!(asymmetric.groups, [4, 4, 4, 0, 0]);
    assert_eq!(asymmetric.bars[4].yz, [-50., -210.]);
    assert_eq!(asymmetric.bars[7].yz, [-50., 210.]);
}

#[test]
fn exact_elastic_integration_matches_rectangle_moments_under_biaxial_strain() {
    let section = Section::new(300., 700., Layout::default(), 0.4).unwrap();
    let strain = [-0.0001, 0.00003, -0.00005];
    let area = 300. * 700.;
    let expected = [
        area * LAW.eb * strain[0],
        area / 3. * LAW.eb * strain[1],
        area / 3. * LAW.eb * strain[2],
    ];
    let internal = section.response(strain, ZERO, LAW).force;
    for i in 0..3 {
        assert!((expected[i] - internal[i]).abs() < 1e-7);
    }
    let computed = section.equilibrium(expected, ZERO, LAW, [0.; 3]).unwrap();
    for i in 0..3 {
        assert!((computed[i] - strain[i]).abs() < 1e-11);
    }
}

#[test]
fn concrete_clipping_integrates_a_known_half_tension_free_section() {
    let section = Section::new(300., 700., Layout::default(), 0.4).unwrap();
    let h = 700.;
    let width = 300.;
    let strain = [0., 0.0002, 0.];
    let linear = LAW.eb * strain[1];
    let force = section.response(strain, ZERO, LAW).force;
    assert!((force[0] + linear * width * h / 4.).abs() < 1e-7);
    assert!((force[1] - linear * width * h / 6.).abs() < 1e-7);
    assert!(force[2].abs() < 1e-7);
}

#[test]
fn analytical_group_increment_matches_finite_difference_and_reflection() {
    let section = Section::new(400., 600., Layout::default(), 0.4).unwrap();
    let strain = [-0.0007, 0.0004, -0.0005];
    let areas = [600., 420., 360., 0., 0.];
    let base = section.response(strain, areas, LAW);
    for group in 0..3 {
        let mut next = areas;
        next[group] += 1.;
        let force = section.response(strain, next, LAW).force;
        for i in 0..3 {
            assert!((force[i] - base.force[i] - base.per_group[group][i]).abs() < 1e-7);
        }
    }
    let mirror = section.response([strain[0], -strain[1], strain[2]], areas, LAW);
    for (actual, value) in
        mirror
            .force
            .into_iter()
            .zip([base.force[0], -base.force[1], base.force[2]])
    {
        assert!((actual - value).abs() < 1e-7);
    }
}

fn demand(id: u64, section: usize, f: Force, full: f64, long: f64) -> Demand {
    Demand {
        combination: id,
        section,
        forces: [
            f,
            f.map(|v| v * 0.74),
            f.map(|v| v * full),
            f.map(|v| v * long),
        ],
    }
}

#[test]
fn strength_then_service_selects_continuous_areas_and_rejects_overload() {
    let forces = [
        demand(1, 0, [-900., 95., 33.], 0.8, 0.6),
        demand(2, 1, [-720., -100., 40.], 0.8, 0.5),
    ];
    let outcome = design(350., 550., Layout::default(), MATERIAL, &forces).unwrap();
    assert!(sum(outcome.final_areas) >= 350. * 550. * MATERIAL.min_percent / 100. - 1e-9);
    assert!(outcome
        .final_areas
        .iter()
        .zip(outcome.strength)
        .all(|(a, b)| *a >= b));
    assert!(outcome.crack_utilization <= 1. + 1e-8);
    assert!(outcome.strain_utilization <= 1. + 1e-8);
    let fail = demand(1, 0, [-10000., 950., 0.], 0.8, 0.65);
    assert!(design(350., 550., Layout::default(), MATERIAL, &[fail]).is_err());
}

#[test]
fn reused_crack_boundary_keeps_the_controlling_bar_and_width() {
    let section = Section::new(200., 800., Layout::default(), 0.4).unwrap();
    let areas = [696.8, 1393.6, 0., 0., 0.];
    let law = Law {
        rb: 18.5,
        rs: 500.,
        rsc: 500.,
        ..LAW
    };
    let load = section.scaled([-69.4144, 127.39584, 21.23264]);
    let long = section.scaled([-53.6384, 98.44224, 16.40704]);
    let mut boundary = None;
    let wide = section.width(load, areas, law, &mut boundary).unwrap();
    assert!(wide.0 > 0. && boundary.is_some());
    let shared = section.width(long, areas, law, &mut boundary).unwrap();
    let separate = section.width(long, areas, law, &mut None).unwrap();
    assert_eq!(shared.1, separate.1);
    assert!((shared.0 - separate.0).abs() < 1e-5);
}

#[test]
#[ignore = "explicit performance sample, requires MINI_FEM_COLUMN_REPORT"]
fn representative_column_timing() {
    use serde_json::json;
    use std::time::Instant;

    let widths = [
        (200., 800.),
        (300., 300.),
        (350., 550.),
        (400., 600.),
        (400., 400.),
        (500., 700.),
        (550., 900.),
        (600., 600.),
    ];
    let patterns = [
        ("central", [-0.60, 0., 0.], 0.78, 0.59),
        ("uniaxial", [-0.32, 0.112, 0.], 0.8, 0.54),
        ("biaxial", [-0.32, 0.082, 0.067], 0.80, 0.58),
        ("reversal", [-0.22, 0.086, -0.055], 0.85, 0.52),
        ("cracking", [-0.034, 0.078, 0.052], 0.88, 0.68),
        ("overload", [-2.5, 0.2, 0.21], 0.80, 0.65),
    ];
    let mut rows = Vec::new();
    for (width, height) in widths {
        let rab = LAW.rb * width * height * 1e-3;
        for (name, [n, my, mz], full, long) in patterns {
            let force = [n * rab, my * rab * height / 1000., mz * rab * width / 1000.];
            let mut combinations = Vec::new();
            for s in 0..3 {
                let ratio = [1., 0.85, 0.67][s];
                combinations.push(demand(
                    1,
                    s,
                    [force[0], force[1] * ratio, force[2] * ratio],
                    full,
                    long,
                ));
                combinations.push(demand(
                    2,
                    s,
                    [
                        0.85 * force[0],
                        -0.83 * force[1] * ratio,
                        0.82 * force[2] * ratio,
                    ],
                    full,
                    long,
                ));
            }
            for symmetric in [true, false] {
                let mut times = Vec::new();
                let mut outcome = None;
                for _ in 0..3 {
                    let start = Instant::now();
                    outcome = Some(design(
                        width,
                        height,
                        Layout {
                            symmetric,
                            ..Layout::default()
                        },
                        MATERIAL,
                        &combinations,
                    ));
                    times.push(start.elapsed().as_secs_f64() * 1000.);
                }
                times.sort_by(f64::total_cmp);
                let output = match outcome.unwrap() {
                    Ok(o) => {
                        json!({"groups":o.groups,"strength_mm2":o.strength,"provided_mm2":o.final_areas,"total_mm2":sum(o.final_areas),"short_mm":o.crack_short_mm,"long_mm":o.crack_long_mm,"strain_ratio":o.strain_utilization,"strength_at":o.strength_at,"crack_at":o.crack_at,"checks":o.checks})
                    }
                    Err(error) => json!({"error":error}),
                };
                rows.push(json!({"width_mm":width,"height_mm":height,"case":name,"symmetric":symmetric,"median_ms":times[1],"times_ms":times,"demands":combinations.iter().map(|c|json!({"combination":c.combination,"section":c.section,"forces":c.forces})).collect::<Vec<_>>(),"result":output}));
            }
        }
    }
    let path = std::env::var_os("MINI_FEM_COLUMN_REPORT").expect("set MINI_FEM_COLUMN_REPORT");
    std::fs::write(path, serde_json::to_vec_pretty(&rows).unwrap()).unwrap();
}
