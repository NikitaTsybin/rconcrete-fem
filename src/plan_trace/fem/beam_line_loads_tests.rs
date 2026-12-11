//! End-to-end analytic regression for an external LoadLine on a bare frame.
//! Geometry: mm; E: MPa; loads: kN/m. Global X is the beam axis, Z is up.
//! L=6m, b=1m (Y), h=.2m (Z), E=30e6 kN/m2, Euler--Bernoulli.
//! Fixed--fixed: Rz=qL/2=36kN, |My(end)|=qL²/12=36kNm,
//! |My(mid)|=qL²/24=18kNm, w(mid)=qL⁴/(384EI)=2.025mm.
//! This exercises source geometry -> building mesher -> physical loads -> solve;
//! no mesh, equivalent nodal loads, or element uniform loads are supplied by test.
use super::super::{beam, element::Material, shell, solve_with_support_height, ElementType};
use crate::plan_trace::{
    building_mesh::{self, Layout, Level},
    loads::{Direction, ForceUnits, LoadCase, LoadData, LoadType, Magnitude},
    model::{Contour, Kind, LevelAnchor},
};
use std::collections::BTreeMap;

fn source(id: u64, kind: Kind, points: Vec<[f64; 2]>) -> Contour {
    let mut c: Contour = serde_json::from_value(serde_json::json!({
        "id": id, "kind": kind, "points": points,
        "parent": null, "curves": [], "support_open": true,
        "load": null, "refinement": null
    }))
    .unwrap();
    c.placement.slab.anchor = LevelAnchor::Top;
    // Zero means the requested project step (250/500/1000mm), not a local override.
    c.mesh_size_mm = 0.;
    c
}

fn close(actual: f64, expected: f64, tolerance: f64, label: &str) {
    assert!(
        actual.is_finite() && (actual - expected).abs() <= tolerance,
        "{label}: actual={actual:.12e}, expected={expected:.12e}, tolerance={tolerance:.3e}"
    );
}

#[test]
fn a_line_load_crossing_the_plate_edge_keeps_its_outside_member_portion() {
    let slab = source(
        1,
        Kind::Slab,
        vec![[0., -1500.], [4000., -1500.], [4000., 1500.], [0., 1500.]],
    );
    let beam = source(2, Kind::Beam, vec![[0., 0.], [6000., 0.]]);
    let mut supports = [[0., -1500.], [0., 1500.], [0., 0.], [6000., 0.]]
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            let mut c = source(i as u64 + 3, Kind::PointRestraint, vec![p]);
            c.restraint_mask = 63;
            c
        })
        .collect::<Vec<_>>();
    let mut line = source(7, Kind::LoadLine, beam.points.clone());
    line.load = Some(LoadData {
        case_id: 1,
        magnitude: Magnitude {
            value: 12.,
            units: ForceUnits::KiloNewton,
        },
        direction: Direction::Z,
        moment: false,
        closed: false,
        mesh_constraint: false,
        additive: false,
        name: String::new(),
    });
    let layout = |all: &[Contour]| Layout {
        levels: vec![Level {
            id: 1,
            z: 0.,
            top: 3000.,
        }],
        owners: all.iter().map(|c| (c.id, 1)).collect(),
        legacy_wall_extent: None,
    };
    let material = Material {
        e_mpa: 30000.,
        nu: 0.2,
        thickness_mm: 200.,
        weight: Magnitude {
            value: 0.,
            units: ForceUnits::KiloNewton,
        },
    };
    let settings = shell::Settings {
        beams: BTreeMap::from([(
            beam.id,
            beam::Section {
                material,
                width_mm: 300.,
            },
        )]),
        ..Default::default()
    };
    let materials = BTreeMap::from([(slab.id, material)]);
    let cases = [LoadCase {
        id: 1,
        name: "Load across plate edge".into(),
        kind: LoadType::Permanent,
        gamma_f: 1.,
        gamma_l: 1.,
    }];
    let mut all = vec![slab, beam, line];
    all.append(&mut supports);

    // This step deliberately does not divide the length inside the slab evenly.
    let step = 750.;
    let mesh = building_mesh::generate(&all, step, layout(&all), Default::default()).unwrap();
    let result = solve_with_support_height(
        &mesh,
        &all,
        &materials,
        &cases,
        10.,
        step,
        ElementType::Mindlin,
        &settings,
    )
    .unwrap();
    let case = &result.cases[0];
    close(case.applied_kn, 72., 1e-7, "assembled total");
    close(case.balance_kn, 0., 1e-7, "vertical equilibrium");

    let (scene, loads) =
        super::super::lira_model(&mesh, &all, &materials, &cases, 10., step, &settings).unwrap();
    let loads = &loads[0];
    let mut force: f64 = loads.nodal.iter().sum();
    let mut first_moment: f64 = loads
        .nodal
        .iter()
        .zip(&scene.xyz)
        .map(|(f, p)| f * p[0] / 1000.)
        .sum();
    let mut outside = 0.;
    for (beam, q) in scene.beams.iter().zip(&loads.beam) {
        let [a, b] = beam.nodes.map(|n| scene.xyz[n]);
        let f = q * (a[0] - b[0]).abs() / 1000.;
        force += f;
        first_moment += f * (a[0] + b[0]) / 2000.;
        if a[0].min(b[0]) >= 4000. {
            outside += f;
        }
    }
    close(force, 72., 1e-7, "LIRA force");
    close(
        first_moment,
        216.,
        1e-7,
        "LIRA first moment relative to X=0",
    );
    close(outside, 24., 1e-7, "LIRA outside member force");
}

#[test]
fn bare_fixed_beam_external_line_matches_analytic_solution_at_real_elevation() {
    let length_m: f64 = 6.;
    let q_kn_m: f64 = 12.;
    let e_kn_m2: f64 = 30_000_000.;
    let inertia_m4 = 1. * 0.2_f64.powi(3) / 12.;
    let expected_total = q_kn_m * length_m;
    let expected_end_moment = q_kn_m * length_m.powi(2) / 12.;
    let expected_mid_moment = q_kn_m * length_m.powi(2) / 24.;
    let expected_w_mm = q_kn_m * length_m.powi(4) / (384. * e_kn_m2 * inertia_m4) * 1000.;

    // Reverse the load independently of the beam: world Z must not depend on
    // either line orientation. All requested steps place a node at X=3000mm.
    for step_mm in [250., 500., 1000.] {
        for reverse_beam in [false, true] {
            for reverse_load in [false, true] {
                let context = format!(
                    "step={step_mm}, reverse_beam={reverse_beam}, reverse_load={reverse_load}"
                );
                let mut beam_points = vec![[0., 0.], [6000., 0.]];
                let mut load_points = beam_points.clone();
                if reverse_beam {
                    beam_points.reverse();
                }
                if reverse_load {
                    load_points.reverse();
                }
                let beam_source = source(1, Kind::Beam, beam_points);
                let mut left = source(2, Kind::PointRestraint, vec![[0., 0.]]);
                let mut right = source(3, Kind::PointRestraint, vec![[6000., 0.]]);
                left.restraint_mask = 63;
                right.restraint_mask = 63;
                let mut line = source(4, Kind::LoadLine, load_points);
                line.load = Some(LoadData {
                    case_id: 1,
                    magnitude: Magnitude {
                        value: q_kn_m,
                        units: ForceUnits::KiloNewton,
                    },
                    direction: Direction::Z,
                    moment: false,
                    closed: false,
                    mesh_constraint: true,
                    additive: false,
                    name: "External uniform line".into(),
                });
                let all = vec![beam_source, left, right, line];
                let layout = Layout {
                    levels: vec![Level {
                        id: 1,
                        z: 0.,
                        top: 3000.,
                    }],
                    owners: all.iter().map(|c| (c.id, 1)).collect(),
                    legacy_wall_extent: None,
                };
                let mesh = building_mesh::generate(&all, step_mm, layout, Default::default())
                    .unwrap_or_else(|e| panic!("{context}: meshing: {e}"));
                assert!(
                    mesh.elements.is_empty(),
                    "{context}: no plate may carry the load"
                );
                assert!(
                    mesh.quads.is_empty(),
                    "{context}: no plate may carry the load"
                );
                let data = mesh.building.as_ref().expect("building mesh");
                assert!(!data.beams.is_empty(), "{context}: beam cells missing");
                assert!(data.walls.is_empty(), "{context}: unexpected walls");
                assert!(
                    data.z.iter().all(|z| (*z - 3000.).abs() < 1e-8),
                    "{context}: the source beam must stay at its Top elevation"
                );
                let material = Material {
                    e_mpa: 30000.,
                    nu: 0.2,
                    thickness_mm: 200.,
                    // Exclude selfweight explicitly; this case must be external LoadLine.
                    weight: Magnitude {
                        value: 0.,
                        units: ForceUnits::KiloNewton,
                    },
                };
                let settings = shell::Settings {
                    enabled: false,
                    automatic_building_bottom: false,
                    automatic_building_top: false,
                    beam_theory: beam::Theory::EulerBernoulli,
                    beams: BTreeMap::from([(
                        1,
                        beam::Section {
                            material,
                            width_mm: 1000.,
                        },
                    )]),
                    ..Default::default()
                };
                let cases = [LoadCase {
                    id: 1,
                    name: "Uniform 12 kN/m".into(),
                    kind: LoadType::Temporary,
                    gamma_f: 1.,
                    gamma_l: 1.,
                }];
                let results = solve_with_support_height(
                    &mesh,
                    &all,
                    &BTreeMap::new(),
                    &cases,
                    10.,
                    step_mm,
                    ElementType::Kirchhoff,
                    &settings,
                )
                .unwrap_or_else(|e| panic!("{context}: solve: {e}"));
                let result = &results.cases[0];
                let shell = result.shell.as_ref().expect("spatial frame results");
                close(
                    result.applied_kn,
                    expected_total,
                    1e-7,
                    &format!("{context}: applied kN"),
                );
                close(
                    result.balance_kn,
                    0.,
                    1e-7,
                    &format!("{context}: balance kN"),
                );
                close(
                    shell.restrained_reactions_kn.iter().map(|r| r[2]).sum(),
                    expected_total,
                    1e-7,
                    &format!("{context}: total restraint reaction kN"),
                );
                let mid = mesh
                    .nodes
                    .iter()
                    .position(|n| (n.xy[0] - 3000.).abs() < 1e-8)
                    .expect("a midpoint node exists on all tested grids");
                close(
                    result.w_mm[mid],
                    expected_w_mm,
                    1e-7,
                    &format!("{context}: center w mm"),
                );
                for x in [0., 6000.] {
                    let end = mesh
                        .nodes
                        .iter()
                        .position(|n| (n.xy[0] - x).abs() < 1e-8)
                        .unwrap();
                    close(
                        shell.restrained_reactions_kn[end][2],
                        expected_total / 2.,
                        1e-7,
                        &format!("{context}: reaction at X={x}"),
                    );
                    close(
                        result.w_mm[end],
                        0.,
                        1e-9,
                        &format!("{context}: fixed-end w"),
                    );
                }
                let mut end_moments = 0;
                let mut mid_sections = 0;
                for forces in shell.beam_forces.iter().filter(|b| b.id == 1) {
                    for (end, p) in forces.points.iter().enumerate() {
                        if p[0].abs() < 1e-8 || (p[0] - 6000.).abs() < 1e-8 {
                            close(
                                forces.ends[end][2].abs(),
                                expected_end_moment,
                                1e-7,
                                &format!("{context}: end My at X={}", p[0]),
                            );
                            end_moments += 1;
                        }
                    }
                    let [a, b] = forces.points.map(|p| p[0]);
                    let t = (3000. - a) / (b - a);
                    if (-1e-9..=1. + 1e-9).contains(&t) {
                        close(
                            forces.at(t.clamp(0., 1.))[2].abs(),
                            expected_mid_moment,
                            1e-7,
                            &format!("{context}: middle My"),
                        );
                        mid_sections += 1;
                    }
                }
                assert_eq!(
                    end_moments, 2,
                    "{context}: both end sections must be checked"
                );
                assert!(mid_sections > 0, "{context}: no central section checked");
            }
        }
    }
}
