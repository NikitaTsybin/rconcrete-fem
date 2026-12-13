//! Independent analytic verification through the production load/assembly/solve path.
//! Oracles are frozen by verification/generate.py, which never calls this solver.
use super::*;
use crate::plan_trace::{
    building_mesh::{self, Data, Layout, Level},
    loads::{Direction, LoadCase, LoadData, LoadType, Magnitude},
    meshing::{Element, Node, Quad},
};
use serde_json::{json, Value};
#[path = "reference_foundation.rs"]
mod foundation_checks;
#[path = "reference_plates_thin.rs"]
mod plates_thin;
#[path = "reference_shell_fields.rs"]
mod shell_fields;
#[path = "reference_timoshenko_beam6.rs"]
mod timoshenko_beam6;

fn oracle() -> Value {
    serde_json::from_str(include_str!("../../../verification/oracles.json")).unwrap()
}

#[derive(Default)]
struct Report {
    rows: Vec<Value>,
    failures: Vec<String>,
    diagnostics: Vec<Value>,
}
impl Report {
    fn check(
        &mut self,
        case: &str,
        mesh: usize,
        metric: &str,
        actual: f64,
        expected: f64,
        abs: f64,
        rel: f64,
        gate: bool,
    ) {
        let error = (actual - expected).abs();
        let passed = actual.is_finite() && error <= abs + rel * expected.abs();
        let relative = (expected != 0.).then(|| error / expected.abs());
        self.rows.push(json!({"case":case,"mesh":mesh,"metric":metric,"actual":actual,"expected":expected,
            "abs_error":error,"rel_error":relative,"abs_tolerance":abs,"rel_tolerance":rel,"gate":gate,"passed":passed}));
        println!(
            "REF {case} n={mesh} {metric}: {actual:.10e}, ref={expected:.10e}, abs={error:.3e} {}",
            if !gate {
                "convergence"
            } else if passed {
                "PASS"
            } else {
                "FAIL"
            }
        );
        if gate && !passed {
            self.failures.push(format!(
                "{case} n={mesh} {metric}: {actual:e} versus {expected:e}"
            ));
        }
    }
    fn error(&mut self, case: &str, mesh: usize, error: impl ToString) {
        let error = error.to_string();
        println!("REF {case} n={mesh} ERROR {error}");
        self.rows
            .push(json!({"case":case,"mesh":mesh,"error":error,"gate":true,"passed":false}));
        self.failures.push(format!("{case} n={mesh}: {error}"));
    }
}

fn contour(id: u64, kind: Kind, points: Vec<Point>) -> Contour {
    Contour {
        auxiliary_style: None,
        name: format!("Reference {id}"),
        placement: Default::default(),
        mesh_size_mm: 0.,
        column_angle: 0.,
        calculate_effective_length: false,
        restraint_mask: 4,
        use_foundation: false,
        foundation: None,
        grid: None,
        support_open: true,
        id,
        kind,
        points,
        curves: vec![],
        parent: None,
        refinement: None,
        load: None,
    }
}
fn restraint(id: u64, points: Vec<Point>, mask: u8) -> Contour {
    let mut c = contour(
        id,
        if points.len() == 1 {
            Kind::PointRestraint
        } else {
            Kind::Restraint
        },
        points,
    );
    c.restraint_mask = mask;
    c
}
fn load(
    id: u64,
    case: u64,
    kind: Kind,
    points: Vec<Point>,
    value: f64,
    direction: Direction,
    moment: bool,
) -> Contour {
    let mut c = contour(id, kind, points);
    c.load = Some(LoadData {
        direction,
        moment,
        additive: false,
        name: String::new(),
        mesh_constraint: true,
        case_id: case,
        magnitude: Magnitude {
            value,
            units: ForceUnits::KiloNewton,
        },
        closed: kind == Kind::LoadArea,
    });
    c
}
fn material(t: f64, e: f64, nu: f64) -> Material {
    Material {
        e_mpa: e,
        nu,
        thickness_mm: t,
        weight: Magnitude {
            value: 25.,
            units: ForceUnits::KiloNewton,
        },
    }
}
fn cases(count: u64) -> Vec<LoadCase> {
    (1..=count)
        .map(|id| LoadCase {
            id,
            name: format!("Reference {id}"),
            kind: LoadType::Temporary,
            gamma_f: 1.,
            gamma_l: 1.,
        })
        .collect()
}
fn settings() -> shell::Settings {
    shell::Settings {
        automatic_building_bottom: false,
        automatic_building_top: false,
        ..Default::default()
    }
}
fn empty_mesh(xyz: Vec<[f64; 3]>, all: &[Contour]) -> Mesh {
    let count = xyz.len();
    Mesh {
        nodes: xyz
            .iter()
            .enumerate()
            .map(|(i, p)| Node {
                id: i as u64 + 1,
                xy: [p[0], p[1]],
            })
            .collect(),
        building: Some(Box::new(Data {
            wall_mesh_step: 250.,
            wall_mesh: Some(vec![]),
            wall_quads: vec![],
            wall_quad_options: Default::default(),
            joint_alignment: Default::default(),
            rigid_alignment: Default::default(),
            contacts: vec![],
            rigid_links: vec![],
            layout: Layout {
                levels: vec![Level {
                    id: 1,
                    z: 0.,
                    top: 3000.,
                }],
                owners: all.iter().map(|c| (c.id, 1)).collect(),
                legacy_wall_extent: None,
            },
            z: xyz.iter().map(|p| p[2]).collect(),
            node_floors: vec![1; count],
            element_floors: vec![],
            element_slabs: vec![],
            walls: vec![],
            beams: vec![],
        })),
        quads: vec![],
        constrained_nodes: BTreeSet::new(),
        constrained_edges: BTreeSet::new(),
        elements: vec![],
        edges: vec![],
        support_boundary: BTreeMap::new(),
    }
}
fn beam_mesh(n: usize, length: f64, all: &[Contour]) -> Mesh {
    let mut mesh = empty_mesh(
        (0..=n)
            .map(|i| [length * i as f64 / n as f64, 0., 0.])
            .collect(),
        all,
    );
    mesh.building.as_mut().unwrap().beams = (0..n)
        .map(|i| building_mesh::Beam {
            roll_angle_rad: 0.,
            id: 1,
            nodes: [i, i + 1],
        })
        .collect();
    mesh
}
fn plate_mesh(n: usize, a: f64, b: f64, quads: bool, all: &[Contour]) -> Mesh {
    rectangular_mesh(n, n, a, b, quads, all)
}
fn rectangular_mesh(nx: usize, ny: usize, a: f64, b: f64, quads: bool, all: &[Contour]) -> Mesh {
    let mut mesh = empty_mesh(
        (0..=ny)
            .flat_map(|j| {
                (0..=nx).map(move |i| [a * i as f64 / nx as f64, b * j as f64 / ny as f64, 0.])
            })
            .collect(),
        all,
    );
    for j in 0..ny {
        for i in 0..nx {
            let p = j * (nx + 1) + i;
            let nodes = [p, p + 1, p + nx + 2, p + nx + 1];
            let id = mesh.elements.len() as u64 + 1;
            mesh.elements.push(Element {
                id,
                nodes: [nodes[0], nodes[1], nodes[2]],
                supports: vec![],
            });
            mesh.elements.push(Element {
                id: id + 1,
                nodes: [nodes[0], nodes[2], nodes[3]],
                supports: vec![],
            });
            if quads {
                mesh.quads.push(Quad {
                    id: (j * nx + i + 1) as u64,
                    nodes,
                    display_triangles: [id, id + 1],
                    diagonal: [nodes[0], nodes[2]],
                });
            }
        }
    }
    let data = mesh.building.as_mut().unwrap();
    data.element_floors = vec![1; mesh.elements.len()];
    data.element_slabs = vec![1; mesh.elements.len()];
    mesh
}
fn solve(
    mesh: &Mesh,
    all: &[Contour],
    mat: Option<Material>,
    cases: &[LoadCase],
    kind: ElementType,
    cfg: &shell::Settings,
) -> Result<Results, String> {
    let materials = mat.map_or_else(BTreeMap::new, |m| BTreeMap::from([(1, m)]));
    solve_with_modal(
        mesh, all, &materials, cases, 10., 250., kind, cfg, None, false, None,
    )
}
fn cantilever(r: &mut Report, o: &Value) {
    let source = contour(1, Kind::Beam, vec![[0., 0.], [3000., 0.]]);
    let mut all = vec![source, restraint(2, vec![[0., 0.]], 63)];
    let loads = [
        (120., Direction::X, false),
        (7., Direction::Y, false),
        (10., Direction::Z, false),
        (5., Direction::X, true),
        (3., Direction::Y, true),
        (2., Direction::Z, true),
    ];
    for (i, (v, d, m)) in loads.into_iter().enumerate() {
        all.push(load(
            10 + i as u64,
            i as u64 + 1,
            Kind::LoadPoint,
            vec![[3000., 0.]],
            v,
            d,
            m,
        ));
    }
    for theory in beam::Theory::ALL {
        let name = format!("cantilever/{theory:?}");
        let expected = &o["cantilever"][format!("{theory:?}")];
        let mut cfg = settings();
        cfg.beam_theory = theory;
        cfg.beams.insert(
            1,
            beam::Section {
                material: material(400., 30000., 0.2),
                width_mm: 200.,
            },
        );
        for n in [1, 4, 16] {
            let mesh = beam_mesh(n, 3000., &all);
            match solve(&mesh, &all, None, &cases(6), ElementType::Mindlin, &cfg) {
                Err(e) => r.error(&name, n, e),
                Ok(result) => {
                    for (i, c) in result.cases.iter().enumerate() {
                        let sh = c.shell.as_ref().unwrap();
                        for axis in 0..6 {
                            let actual = if axis < 3 {
                                sh.translations_mm[n][axis]
                            } else {
                                sh.rotations_rad[n][axis - 3]
                            };
                            r.check(
                                &name,
                                n,
                                &format!("case{}/tip{}", i + 1, axis),
                                actual,
                                expected[i][axis].as_f64().unwrap(),
                                1e-9,
                                2e-7,
                                true,
                            );
                        }
                        let mut applied = [0.; 3];
                        if !loads[i].2 {
                            applied[loads[i].1.index()] = if loads[i].1 == Direction::Z {
                                -loads[i].0
                            } else {
                                loads[i].0
                            };
                        }
                        for axis in 0..3 {
                            let reaction: f64 =
                                sh.restrained_reactions_kn.iter().map(|p| p[axis]).sum();
                            r.check(
                                &name,
                                n,
                                &format!("case{}/balance{}", i + 1, axis),
                                reaction + applied[axis],
                                0.,
                                1e-7,
                                0.,
                                true,
                            );
                        }
                        for axis in 0..6 {
                            r.check(
                                &name,
                                n,
                                &format!("case{}/root_section{}", i + 1, axis),
                                sh.beam_forces[0].ends[0][axis],
                                o["cantilever_root_forces"][i][axis].as_f64().unwrap(),
                                1e-7,
                                2e-7,
                                true,
                            );
                        }
                    }
                }
            }
        }
    }
}
fn plate_contours(a: f64, b: f64) -> Vec<Contour> {
    let mut slab = contour(1, Kind::Slab, vec![[0., 0.], [a, 0.], [a, b], [0., b]]);
    slab.support_open = false;
    vec![
        slab,
        restraint(2, vec![[0., 0.], [0., b]], 12),
        restraint(3, vec![[a, 0.], [a, b]], 12),
        restraint(4, vec![[0., 0.], [a, 0.]], 20),
        restraint(5, vec![[0., b], [a, b]], 20),
        restraint(6, vec![[0., 0.]], 3),
        restraint(7, vec![[0., b]], 1),
    ]
}
fn plates(r: &mut Report, o: &Value) {
    for kind in [ElementType::Kirchhoff, ElementType::Mindlin] {
        for quads in [false, true] {
            let name = format!("navier/{kind:?}/{}", if quads { "Q4" } else { "T3" });
            let expected = &o["plates"][format!("{kind:?}")];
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
            for n in [4, 8, 16, 32] {
                let mesh = plate_mesh(n, 6000., 6000., quads, &all);
                match solve(
                    &mesh,
                    &all,
                    Some(material(
                        expected["thickness_mm"].as_f64().unwrap(),
                        30000.,
                        0.2,
                    )),
                    &cases(1),
                    kind,
                    &settings(),
                ) {
                    Err(e) => r.error(&name, n, e),
                    Ok(result) => {
                        let c = &result.cases[0];
                        let index = (n / 2) * (n + 1) + n / 2;
                        r.check(
                            &name,
                            n,
                            "center_w_mm",
                            c.w_mm[index],
                            expected["center_w_mm"].as_f64().unwrap(),
                            1e-7,
                            0.02,
                            n == 32,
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
                    }
                }
            }
        }
    }
}
fn membrane(r: &mut Report, o: &Value) {
    for kind in [ElementType::Kirchhoff, ElementType::Mindlin] {
        for quads in [false, true] {
            let name = format!("membrane/{kind:?}/{}", if quads { "Q4" } else { "T3" });
            let mut all = plate_contours(2000., 1000.);
            all.push(restraint(8, vec![[0., 0.], [0., 1000.]], 1));
            // plate_contours' origin Uy constraint supplies the sole in-plane Y anchor.
            // Remove the second Ux anchor: it would suppress Poisson contraction.
            all.retain(|c| c.id != 7);
            all.push(load(
                9,
                1,
                Kind::LoadLine,
                vec![[2000., 0.], [2000., 1000.]],
                100.,
                Direction::X,
                false,
            ));
            for n in [2, 4, 8] {
                let mesh = plate_mesh(n, 2000., 1000., quads, &all);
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
                        let sh = result.cases[0].shell.as_ref().unwrap();
                        let mut max_u = 0_f64;
                        let mut max_n = 0_f64;
                        for (node, u) in mesh.nodes.iter().zip(&sh.translations_mm) {
                            max_u = max_u.max(
                                (u[0]
                                    - o["membrane"]["tip_u_mm"].as_f64().unwrap() * node.xy[0]
                                        / 2000.)
                                    .abs(),
                            );
                            max_u = max_u.max(
                                (u[1]
                                    - o["membrane"]["top_v_mm"].as_f64().unwrap() * node.xy[1]
                                        / 1000.)
                                    .abs(),
                            );
                        }
                        for cell in &sh.surface_forces {
                            let x = cell.axes[0][0];
                            let y = cell.axes[1][0];
                            for (actual, expected) in
                                cell.membrane
                                    .iter()
                                    .zip([100. * x * x, 100. * y * y, 100. * x * y])
                            {
                                max_n = max_n.max((actual - expected).abs());
                            }
                        }
                        r.check(
                            &name,
                            n,
                            "max_affine_displacement_error_mm",
                            max_u,
                            0.,
                            1e-8,
                            0.,
                            true,
                        );
                        r.check(
                            &name,
                            n,
                            "max_membrane_force_error_kn_m",
                            max_n,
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

fn pinned_beam(n: usize) -> (Mesh, Vec<Contour>, shell::Settings) {
    let all = vec![
        contour(1, Kind::Beam, vec![[0., 0.], [6000., 0.]]),
        restraint(2, vec![[0., 0.], [6000., 0.]], 10),
        restraint(3, vec![[0., 0.]], 5),
        restraint(4, vec![[6000., 0.]], 4),
        load(
            10,
            1,
            Kind::LoadPoint,
            vec![[3000., 0.]],
            10.,
            Direction::Z,
            false,
        ),
        load(
            11,
            2,
            Kind::LoadPoint,
            vec![[6000., 0.]],
            -100.,
            Direction::X,
            false,
        ),
    ];
    let mut cfg = settings();
    cfg.beam_theory = beam::Theory::EulerBernoulli;
    cfg.beams.insert(
        1,
        beam::Section {
            material: material(200., 9000., 0.),
            width_mm: 1000.,
        },
    );
    (beam_mesh(n, 6000., &all), all, cfg)
}
fn spectrum(r: &mut Report, o: &Value) {
    for n in [4, 8, 16, 32] {
        let (mesh, all, cfg) = pinned_beam(n);
        let mut cases = cases(3);
        cases[2].kind = LoadType::SelfWeight;
        let request = BucklingRequest {
            weights: vec![(2, 1.)],
            caption: "Euler beam".into(),
            forms: 1,
            max_factor: 40.,
        };
        match solve_with_buckling(
            &mesh,
            &all,
            &BTreeMap::new(),
            &cases,
            10.,
            250.,
            ElementType::Kirchhoff,
            &cfg,
            Some(&[(3, 1.)]),
            false,
            None,
            Some(&request),
        ) {
            Err(e) => r.error("spectrum/beam", n, e),
            Ok(result) => {
                r.check(
                    "spectrum/beam",
                    n,
                    "center_w_mm",
                    result.cases[0].w_mm[n / 2],
                    o["beam6"]["center_w_mm"].as_f64().unwrap(),
                    1e-7,
                    1e-7,
                    true,
                );
                match result.modal {
                    Some(Ok((mass, modes))) => {
                        r.check(
                            "spectrum/beam",
                            n,
                            "mass_t",
                            mass,
                            o["beam6"]["mass_t"].as_f64().unwrap(),
                            1e-9,
                            1e-9,
                            true,
                        );
                        if let Some(mode) = modes.first() {
                            r.check(
                                "spectrum/beam",
                                n,
                                "f1_hz",
                                mode.hz,
                                o["beam6"]["f1_hz"].as_f64().unwrap(),
                                1e-8,
                                0.01,
                                n == 32,
                            );
                        } else {
                            r.error("spectrum/beam", n, "No modes");
                        }
                    }
                    Some(Err(e)) => r.error("spectrum/beam", n, e),
                    None => r.error("spectrum/beam", n, "Modal result absent"),
                }
                match result.buckling {
                    Some(Ok(b)) => {
                        if let Some(mode) = b.modes.first() {
                            r.check(
                                "spectrum/beam",
                                n,
                                "euler_factor",
                                mode.factor,
                                o["beam6"]["buckling_factor"].as_f64().unwrap(),
                                1e-7,
                                0.005,
                                n == 32,
                            );
                        } else {
                            r.error("spectrum/beam", n, "No buckling modes");
                        }
                    }
                    Some(Err(e)) => r.error("spectrum/beam", n, e),
                    None => r.error("spectrum/beam", n, "Buckling result absent"),
                }
            }
        }
    }
    // Plate frequency exercises the assembled area mass, separate from beam mass.
    for n in [4, 8, 16] {
        let all = plate_contours(6000., 6000.);
        let mesh = plate_mesh(n, 6000., 6000., true, &all);
        let mut cases = cases(1);
        cases[0].kind = LoadType::SelfWeight;
        let mats = BTreeMap::from([(1, material(200., 30000., 0.2))]);
        match solve_with_modal(
            &mesh,
            &all,
            &mats,
            &cases,
            10.,
            250.,
            ElementType::Kirchhoff,
            &settings(),
            Some(&[(1, 1.)]),
            false,
            None,
        ) {
            Err(e) => r.error("spectrum/DKQ", n, e),
            Ok(result) => match result.modal {
                Some(Ok((mass, modes))) => {
                    r.check(
                        "spectrum/DKQ",
                        n,
                        "mass_t",
                        mass,
                        o["plates"]["Kirchhoff"]["mass_t"].as_f64().unwrap(),
                        1e-8,
                        1e-9,
                        true,
                    );
                    if let Some(mode) = modes.first() {
                        r.check(
                            "spectrum/DKQ",
                            n,
                            "f1_hz",
                            mode.hz,
                            o["plates"]["Kirchhoff"]["f1_hz"].as_f64().unwrap(),
                            1e-7,
                            0.01,
                            n == 16,
                        );
                    } else {
                        r.error("spectrum/DKQ", n, "No modes");
                    }
                }
                Some(Err(e)) => r.error("spectrum/DKQ", n, e),
                None => r.error("spectrum/DKQ", n, "No modal result"),
            },
        }
    }
}
fn p_delta(r: &mut Report, o: &Value) {
    for entry in o["p_delta"].as_array().unwrap() {
        let ratio = entry["ratio"].as_f64().unwrap();
        let name = format!("p_delta/beam/{ratio:.2}");
        for n in [12, 24, 48] {
            let (mesh, mut all, cfg) = pinned_beam(n);
            all[4].load.as_mut().unwrap().magnitude.value = entry["point_kn"].as_f64().unwrap();
            all[5].load.as_mut().unwrap().magnitude.value =
                -entry["compression_kn"].as_f64().unwrap();
            // A single combined load case makes the result directly the converged
            // nonlinear displacement; separate cases are tangent increments plus offset.
            all[5].load.as_mut().unwrap().case_id = 1;
            let request = NonlinearRequest {
                weights: vec![(1, 1.)],
                caption: name.clone(),
            };
            match solve_with_modal(
                &mesh,
                &all,
                &BTreeMap::new(),
                &cases(1),
                10.,
                125.,
                ElementType::Kirchhoff,
                &cfg,
                None,
                false,
                Some(&request),
            ) {
                Err(e) => r.error(&name, n, e),
                Ok(result) => {
                    r.check(
                        &name,
                        n,
                        "center_w_mm",
                        result.cases[0].w_mm[n / 2],
                        entry["w_mm"].as_f64().unwrap(),
                        1e-6,
                        0.01,
                        n == 48,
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

fn timoshenko_spectrum(r: &mut Report, o: &Value) {
    let expected = &o["timoshenko_spectrum"];
    for n in [4, 8, 16, 32] {
        let (mut mesh, mut all, mut cfg) = pinned_beam(n);
        for node in &mut mesh.nodes {
            node.xy[0] *= 0.5;
        }
        for source in &mut all {
            for p in &mut source.points {
                p[0] *= 0.5;
            }
        }
        cfg.beam_theory = beam::Theory::Timoshenko;
        cfg.beams.insert(
            1,
            beam::Section {
                material: material(600., 30000., 0.2),
                width_mm: 200.,
            },
        );
        all[5].load.as_mut().unwrap().magnitude.value = -1000.;
        let mut cases = cases(3);
        cases[2].kind = LoadType::SelfWeight;
        let request = BucklingRequest {
            weights: vec![(2, 1.)],
            caption: "Timoshenko Engesser".into(),
            forms: 1,
            max_factor: 300.,
        };
        match solve_with_buckling(
            &mesh,
            &all,
            &BTreeMap::new(),
            &cases,
            10.,
            100.,
            ElementType::Kirchhoff,
            &cfg,
            Some(&[(3, 1.)]),
            false,
            None,
            Some(&request),
        ) {
            Err(e) => r.error("timoshenko/spectrum", n, e),
            Ok(result) => {
                r.check(
                    "timoshenko/spectrum",
                    n,
                    "center_w_mm",
                    result.cases[0].w_mm[n / 2],
                    expected["center_w_mm"].as_f64().unwrap(),
                    1e-8,
                    1e-7,
                    true,
                );
                match result.modal {
                    Some(Ok((mass, modes))) => {
                        r.check(
                            "timoshenko/spectrum",
                            n,
                            "mass_t",
                            mass,
                            expected["mass_t"].as_f64().unwrap(),
                            1e-9,
                            1e-9,
                            true,
                        );
                        if let Some(mode) = modes.first() {
                            r.check(
                                "timoshenko/spectrum",
                                n,
                                "f1_no_rotary_hz",
                                mode.hz,
                                expected["f_no_rotary_hz"].as_f64().unwrap(),
                                1e-6,
                                0.002,
                                n == 32,
                            );
                        } else {
                            r.error("timoshenko/spectrum", n, "No modes");
                        }
                    }
                    Some(Err(e)) => r.error("timoshenko/spectrum", n, e),
                    None => r.error("timoshenko/spectrum", n, "No modal result"),
                }
                match result.buckling {
                    Some(Ok(b)) => {
                        if let Some(mode) = b.modes.first() {
                            r.check(
                                "timoshenko/spectrum",
                                n,
                                "critical_kn",
                                1000. * mode.factor,
                                expected["critical_kn"].as_f64().unwrap(),
                                1e-4,
                                0.002,
                                n == 32,
                            );
                        } else {
                            r.error("timoshenko/spectrum", n, "No buckling modes");
                        }
                    }
                    Some(Err(e)) => r.error("timoshenko/spectrum", n, e),
                    None => r.error("timoshenko/spectrum", n, "No buckling result"),
                }
            }
        }
    }
}

fn column_lengths(r: &mut Report) {
    for method in [shell::LengthMethod::Plane, shell::LengthMethod::Spatial] {
        let name = format!("lengths/pin-pin/{method:?}");
        for n in [1, 4, 16] {
            let mut column = contour(1, Kind::Column, vec![[0., 0.]]);
            column.calculate_effective_length = true;
            column.placement.column_subdivide = n > 1;
            column.mesh_size_mm = 3000. / n as f64;
            let mut top = restraint(3, vec![[0., 0.]], 3);
            top.placement.slab.offset_mm = 3000.;
            let mut force = load(
                4,
                1,
                Kind::LoadPoint,
                vec![[0., 0.]],
                10.,
                Direction::Z,
                false,
            );
            force.placement.slab.offset_mm = 3000.;
            let all = vec![column, restraint(2, vec![[0., 0.]], 39), top, force];
            let mesh = empty_mesh(
                (0..=n)
                    .map(|i| [0., 0., 3000. * i as f64 / n as f64])
                    .collect(),
                &all,
            );
            let mut cfg = settings();
            cfg.length_method = method;
            cfg.beam_theory = beam::Theory::EulerBernoulli;
            cfg.columns.insert(
                1,
                beam::Section {
                    material: material(400., 30000., 0.2),
                    width_mm: 200.,
                },
            );
            match solve_with_modal(
                &mesh,
                &all,
                &BTreeMap::new(),
                &cases(1),
                10.,
                250.,
                ElementType::Kirchhoff,
                &cfg,
                None,
                true,
                None,
            ) {
                Err(e) => r.error(&name, n, e),
                Ok(result) => match result.lengths {
                    Some(Ok(lengths)) => {
                        // Spatial mode also returns higher-mode/torsion diagnostics
                        // without L0. Exactly two governing principal L0 values
                        // belong to the whole source column, independent of FE count.
                        let lengths = lengths
                            .into_iter()
                            .filter(|l| l.effective_m.is_some())
                            .collect::<Vec<_>>();
                        r.check(
                            &name,
                            n,
                            "whole_column_rows",
                            lengths.len() as f64,
                            2.,
                            0.,
                            0.,
                            true,
                        );
                        for length in lengths {
                            r.check(
                                &name,
                                n,
                                &format!("{}/physical_length_m", length.axis),
                                length.length_m,
                                3.,
                                1e-9,
                                0.,
                                true,
                            );
                            if let Some(l0) = length.effective_m {
                                r.check(
                                    &name,
                                    n,
                                    &format!("{}/mu", length.axis),
                                    l0 / 3.,
                                    1.,
                                    1e-6,
                                    0.002,
                                    true,
                                );
                            } else {
                                r.error(&name, n, format!("No L0: {:?}", length.diagnostic));
                            }
                        }
                    }
                    Some(Err(e)) => r.error(&name, n, e),
                    None => r.error(&name, n, "No effective lengths"),
                },
            }
        }
    }
}

fn nonlinear_plate(r: &mut Report, o: &Value) {
    // nu=0, free long edges: the exact cylindrical linearized P-delta solution
    // is identical to a beam of the same 1m strip, without Poisson coupling.
    for entry in o["p_delta"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["ratio"].as_f64().unwrap() == 0. || v["ratio"].as_f64().unwrap() == 0.5)
    {
        let ratio = entry["ratio"].as_f64().unwrap();
        let name = format!("p_delta/DKQ/{ratio:.2}");
        for nx in [12, 24, 48] {
            let mut slab = contour(
                1,
                Kind::Slab,
                vec![[0., 0.], [6000., 0.], [6000., 1000.], [0., 1000.]],
            );
            slab.support_open = false;
            slab.mesh_size_mm = 125.;
            let all = vec![
                slab,
                restraint(2, vec![[0., 0.], [0., 1000.]], 13),
                restraint(3, vec![[6000., 0.], [6000., 1000.]], 12),
                restraint(4, vec![[0., 0.], [6000., 0.]], 2),
                load(
                    10,
                    1,
                    Kind::LoadLine,
                    vec![[3000., 0.], [3000., 1000.]],
                    entry["point_kn"].as_f64().unwrap(),
                    Direction::Z,
                    false,
                ),
                load(
                    11,
                    1,
                    Kind::LoadLine,
                    vec![[6000., 0.], [6000., 1000.]],
                    -entry["compression_kn"].as_f64().unwrap(),
                    Direction::X,
                    false,
                ),
            ];
            let mesh = rectangular_mesh(nx, 4, 6000., 1000., true, &all);
            let mats = BTreeMap::from([(1, material(200., 9000., 0.))]);
            let request = NonlinearRequest {
                weights: vec![(1, 1.)],
                caption: name.clone(),
            };
            match solve_with_modal(
                &mesh,
                &all,
                &mats,
                &cases(1),
                10.,
                125.,
                ElementType::Kirchhoff,
                &settings(),
                None,
                false,
                Some(&request),
            ) {
                Err(e) => r.error(&name, nx, e),
                Ok(result) => {
                    let center = 2 * (nx + 1) + nx / 2;
                    r.check(
                        &name,
                        nx,
                        "center_w_mm",
                        result.cases[0].w_mm[center],
                        entry["w_mm"].as_f64().unwrap(),
                        1e-6,
                        0.01,
                        nx == 48,
                    );
                    r.check(
                        &name,
                        nx,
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

#[test]
#[ignore = "Explicit analytic verification: run scripts/run-fem-references.ps1"]
fn independent_reference_package() {
    let o = oracle();
    let mut r = Report::default();
    let group = std::env::var("FEM_REFERENCE_GROUP").unwrap_or_default();
    if group.is_empty() || group == "cantilever" {
        cantilever(&mut r, &o);
    }
    if group.is_empty() || group == "plates" {
        plates(&mut r, &o);
    }
    if group.is_empty() || group == "membrane" {
        membrane(&mut r, &o);
    }
    if group.is_empty() || group == "spectrum" {
        spectrum(&mut r, &o);
    }
    if group.is_empty() || group == "nonlinear" {
        p_delta(&mut r, &o);
        nonlinear_plate(&mut r, &o);
    }
    if group.is_empty() || group == "lengths" {
        column_lengths(&mut r);
    }
    if group.is_empty() || group == "bending" {
        shell_fields::patches(&mut r, &o);
    }
    if group.is_empty() || group == "fields" {
        shell_fields::fields(&mut r, &o);
    }
    if group.is_empty() || group == "thin" {
        shell_fields::thin(&mut r, &o);
    }
    if group.is_empty() || group == "timoshenko" {
        timoshenko_spectrum(&mut r, &o);
    }
    if group.is_empty() || group == "recovery" {
        shell_fields::recovery(&mut r, &o);
    }
    if group.is_empty() || group == "plates_thin" {
        plates_thin::run(&mut r, &o);
    }
    if group.is_empty() || group == "timoshenko_beam6" {
        timoshenko_beam6::spectrum_timoshenko(&mut r, &o);
    }
    let path = std::env::var("FEM_REFERENCE_REPORT")
        .unwrap_or_else(|_| "target/verification/report.json".into());
    let path = std::path::Path::new(&path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        path,
        serde_json::to_vec_pretty(
            &json!({"schema":1,"rows":r.rows,"failures":r.failures,"diagnostics":r.diagnostics}),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(!r.rows.is_empty(), "Unknown FEM_REFERENCE_GROUP: {group}");
    assert!(
        r.failures.is_empty(),
        "{} reference checks failed; see {}",
        r.failures.len(),
        path.display()
    );
}
