//! Regressions for directional load views, explicit restraints and partial meshes.
use super::*;
use crate::plan_trace::{
    fem,
    loads::{Direction, ForceUnits, LoadCase, LoadType},
};

pub(super) fn plate_app() -> App {
    let mut app = App::default();
    app.building.enabled = true;
    app.load_units = ForceUnits::KiloNewton;
    app.gravity = 10.;
    app.mesh_size = 500.;
    app.contours=serde_json::from_value(serde_json::json!([
        {"id":1,"kind":"Slab","points":[[0,0],[10000,0],[10000,8000],[0,8000]],"parent":null,"support_open":false,"load":null,"refinement":null,"curves":[]},
        {"id":5,"kind":"Restraint","points":[[0,0],[0,8000]],"parent":null,"support_open":true,"restraint_mask":63,"load":null,"refinement":null,"curves":[]},
        {"id":6,"kind":"Restraint","points":[[10000,0],[10000,8000]],"parent":null,"support_open":true,"restraint_mask":63,"load":null,"refinement":null,"curves":[]}
    ])).unwrap();
    app.next_id = 7;
    app.load_cases = vec![LoadCase::new(1)];
    app.active_load = 1;
    app.sync_building_objects();
    app.sync_stiffness_sources();
    app
}

pub(super) fn load(
    app: &mut App,
    kind: Kind,
    direction: Direction,
    moment: bool,
    value: f64,
    points: Vec<Point>,
) {
    let mut c = app.contours[0].clone();
    c.id = app.next_id;
    app.next_id += 1;
    c.kind = kind;
    c.points = points;
    c.load = Some(crate::plan_trace::loads::LoadData {
        direction,
        moment,
        additive: false,
        name: String::new(),
        mesh_constraint: false,
        case_id: 1,
        magnitude: crate::plan_trace::loads::Magnitude {
            value,
            units: ForceUnits::KiloNewton,
        },
        closed: kind == Kind::LoadArea,
    });
    app.contours.push(c);
}

#[test]
fn plan_load_glyphs_distinguish_axial_forces_and_all_moment_axes() {
    let mut app = plate_app();
    app.show_loads = true;
    app.show_load_values = false;
    app.camera.center = [5000., 4000.];
    app.camera.zoom = 0.05;
    load(
        &mut app,
        Kind::LoadLine,
        Direction::Z,
        false,
        2.,
        vec![[3000., 3000.], [7000., 3000.]],
    );
    let index = app.contours.len() - 1;
    let ctx = egui::Context::default();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.));
    let frame = |app: &App| {
        crate::plan_trace::headless::pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ctx| {
                let painter = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Middle,
                    egui::Id::unique("plan_load_glyphs"),
                ));
                app.draw_loads(&painter, app.camera, rect);
            },
        )
    };
    let out = frame(&app);
    assert_eq!(
        out.shapes
            .iter()
            .filter(|s| matches!(&s.shape,egui::Shape::Circle(c) if c.radius==7.))
            .count(),
        3
    );
    assert!(!out
        .shapes
        .iter()
        .any(|s| matches!(&s.shape,egui::Shape::Path(p) if p.closed && p.fill.a()>0)));
    app.contours[index].load.as_mut().unwrap().magnitude.value = -2.;
    let out = frame(&app);
    assert_eq!(
        out.shapes
            .iter()
            .filter(|s| matches!(&s.shape,egui::Shape::Circle(c) if c.radius==2.3))
            .count(),
        3
    );
    app.contours[index].load.as_mut().unwrap().direction = Direction::X;
    let out = frame(&app);
    assert!(out
        .shapes
        .iter()
        .any(|s| matches!(&s.shape,egui::Shape::Path(p) if p.closed && p.fill.a()>0)));
    app.contours[index].kind = Kind::LoadPoint;
    app.contours[index].points.truncate(1);
    app.contours[index].load.as_mut().unwrap().moment = true;
    for (axis, direction) in [Direction::X, Direction::Y, Direction::Z]
        .into_iter()
        .enumerate()
    {
        for sign in [-1., 1.] {
            let data = app.contours[index].load.as_mut().unwrap();
            data.direction = direction;
            data.magnitude.value = 2. * sign;
            let out = frame(&app);
            assert!(!out
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Circle(c) if c.radius==7.)));
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.job.text==["Mx","My","Mz"][axis])));
            let heads = out
                .shapes
                .iter()
                .filter(
                    |s| matches!(&s.shape,egui::Shape::Path(p) if p.closed && p.points.len()==3),
                )
                .count();
            assert_eq!(heads, if axis == 2 { 1 } else { 2 });
            assert_eq!(out.shapes.iter().filter(|s|matches!(&s.shape,egui::Shape::Path(p) if !p.closed && p.points.len()==25)).count(),usize::from(axis==2));
        }
    }
}

#[test]
fn lira_horizontal_point_line_normal_and_pressure_keep_their_resultants() {
    let mut app = plate_app();
    load(
        &mut app,
        Kind::LoadPoint,
        Direction::X,
        false,
        10.,
        vec![[0., 0.]],
    );
    load(
        &mut app,
        Kind::LoadLine,
        Direction::Y,
        false,
        -2.,
        vec![[2000., 2000.], [6000., 2000.]],
    );
    load(
        &mut app,
        Kind::LoadLine,
        Direction::NormalXoy,
        false,
        3.,
        vec![[1000., 1000.], [4000., 5000.]],
    );
    load(
        &mut app,
        Kind::LoadArea,
        Direction::X,
        false,
        0.5,
        vec![[0., 0.], [10000., 0.], [10000., 8000.], [0., 8000.]],
    );
    load(
        &mut app,
        Kind::LoadPoint,
        Direction::Z,
        false,
        4.,
        vec![[10000., 8000.]],
    );
    app.sync_building_objects();
    app.sync_stiffness_sources();
    let mesh = crate::plan_trace::building_mesh::generate(
        &app.contours,
        app.mesh_size,
        app.building_layout().unwrap(),
        app.mesh_options,
    )
    .unwrap();
    let (scene, loads) = fem::lira_model(
        &mesh,
        &app.contours,
        &app.materials,
        &app.load_cases,
        app.gravity,
        app.mesh_size,
        &app.support_height,
    )
    .unwrap();
    assert_eq!(loads[0].components.len(), 2);
    let mut force = [0.; 3];
    for (axis, nodal, surface, beam) in
        std::iter::once((2, &loads[0].nodal, &loads[0].surface, &loads[0].beam)).chain(
            loads[0]
                .components
                .iter()
                .map(|c| (c.axis, &c.nodal, &c.surface, &c.beam)),
        )
    {
        let sign = if axis < 2 { -1. } else { 1. };
        force[axis] = sign
            * (nodal.iter().sum::<f64>()
                + surface
                    .iter()
                    .zip(&scene.surfaces)
                    .map(|(q, s)| {
                        let a = scene.xyz[s.nodes[0]];
                        q * (1..s.nodes.len() - 1)
                            .map(|i| {
                                let b = scene.xyz[s.nodes[i]];
                                let c = scene.xyz[s.nodes[i + 1]];
                                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]))
                                    .abs()
                                    / 2e6
                            })
                            .sum::<f64>()
                    })
                    .sum::<f64>()
                + beam
                    .iter()
                    .zip(&scene.beams)
                    .map(|(q, b)| {
                        let [a, b] = b.nodes.map(|n| scene.xyz[n]);
                        q * (0..3).map(|i| (b[i] - a[i]).powi(2)).sum::<f64>().sqrt() / 1000.
                    })
                    .sum::<f64>());
    }
    for (actual, expected) in force.into_iter().zip([38., 1., 4.]) {
        assert!((actual - expected).abs() < 1e-7, "{force:?}");
    }
    let text =
        crate::plan_trace::lira_export::encode(&scene, &loads, &app.load_cases, app.gravity, "XYZ")
            .unwrap()
            .text;
    let records = text
        .split("(6/\n")
        .nth(1)
        .unwrap()
        .split(')')
        .next()
        .unwrap();
    for axis in 1..=3 {
        assert!(records
            .lines()
            .any(|l| l.split_whitespace().nth(2) == Some(&axis.to_string())));
    }
    // Projection did not add horizontal self-weight or change the vertical sum.
    app.load_cases[0].kind = LoadType::SelfWeight;
    let (_, weight) = fem::lira_model(
        &mesh,
        &app.contours,
        &app.materials,
        &app.load_cases,
        app.gravity,
        app.mesh_size,
        &app.support_height,
    )
    .unwrap();
    for (a, b) in loads[0].components.iter().zip(&weight[0].components) {
        assert_eq!(a.nodal, b.nodal);
        assert_eq!(a.surface, b.surface);
    }
}

#[test]
fn lira_beam_only_model_keeps_point_and_uniform_xyz_loads_without_a_slab() {
    let mut app = plate_app();
    app.contours.truncate(1);
    app.contours[0].kind = Kind::Beam;
    app.contours[0].support_open = true;
    app.contours[0].points = vec![[0., 0.], [6000., 0.]];
    app.stiffnesses.assignments.insert(1, 3);
    load(
        &mut app,
        Kind::LoadPoint,
        Direction::X,
        false,
        10.,
        vec![[0., 0.]],
    );
    load(
        &mut app,
        Kind::LoadLine,
        Direction::Y,
        false,
        2.,
        vec![[0., 0.], [6000., 0.]],
    );
    load(
        &mut app,
        Kind::LoadLine,
        Direction::Z,
        false,
        3.,
        vec![[0., 0.], [6000., 0.]],
    );
    app.sync_building_objects();
    app.sync_stiffness_sources();
    let mesh = crate::plan_trace::building_mesh::generate(
        &app.contours,
        app.mesh_size,
        app.building_layout().unwrap(),
        app.mesh_options,
    )
    .unwrap();
    let (scene, loads) = fem::lira_model(
        &mesh,
        &app.contours,
        &app.materials,
        &app.load_cases,
        app.gravity,
        app.mesh_size,
        &app.support_height,
    )
    .unwrap();
    assert!(scene.surfaces.is_empty());
    assert!(!scene.beams.is_empty());
    let x = loads[0].components.iter().find(|c| c.axis == 0).unwrap();
    let y = loads[0].components.iter().find(|c| c.axis == 1).unwrap();
    assert!((x.nodal.iter().sum::<f64>() + 10.).abs() < 1e-10);
    assert!(x.beam.iter().all(|q| q.abs() < 1e-10));
    assert!(y.beam.iter().all(|q| (*q + 2.).abs() < 1e-10));
    assert!(loads[0].beam.iter().all(|q| (*q - 3.).abs() < 1e-10));
    assert!(y.nodal.iter().all(|q| q.abs() < 1e-10));
    let text = crate::plan_trace::lira_export::encode(
        &scene,
        &loads,
        &app.load_cases,
        app.gravity,
        "Beam only",
    )
    .unwrap()
    .text;
    let doc = text
        .split("(6/\n")
        .nth(1)
        .unwrap()
        .split(')')
        .next()
        .unwrap();
    for axis in [2, 3] {
        assert_eq!(
            doc.lines()
                .filter(|row| {
                    let v = row.split_whitespace().collect::<Vec<_>>();
                    v.get(1) == Some(&"16") && v.get(2).is_some_and(|v| **v == axis.to_string())
                })
                .count(),
            scene.beams.len()
        );
    }
}

#[test]
fn lira_nodal_moments_keep_xyz_sign_units_cases_and_do_not_become_forces() {
    let mut app = plate_app();
    for (axis, direction) in [Direction::X, Direction::Y, Direction::Z]
        .into_iter()
        .enumerate()
    {
        load(
            &mut app,
            Kind::LoadPoint,
            direction,
            true,
            (axis + 1) as f64,
            vec![[0., 0.]],
        );
        app.contours
            .last_mut()
            .unwrap()
            .load
            .as_mut()
            .unwrap()
            .magnitude
            .units = ForceUnits::TonForce;
        load(
            &mut app,
            Kind::LoadPoint,
            direction,
            true,
            -((axis + 4) as f64),
            vec![[10000., 8000.]],
        );
    }
    load(
        &mut app,
        Kind::LoadPoint,
        Direction::X,
        false,
        5.,
        vec![[0., 0.]],
    );
    load(
        &mut app,
        Kind::LoadPoint,
        Direction::Z,
        false,
        7.,
        vec![[10000., 8000.]],
    );
    app.sync_building_objects();
    app.sync_stiffness_sources();
    let mesh = crate::plan_trace::building_mesh::generate(
        &app.contours,
        app.mesh_size,
        app.building_layout().unwrap(),
        app.mesh_options,
    )
    .unwrap();
    for g in [10., 9.81] {
        let (scene, loads) = fem::lira_model(
            &mesh,
            &app.contours,
            &app.materials,
            &app.load_cases,
            g,
            app.mesh_size,
            &app.support_height,
        )
        .unwrap();
        let a = scene.xyz.iter().position(|p| p == &[0., 0., 0.]).unwrap();
        let b = scene
            .xyz
            .iter()
            .position(|p| p == &[10000., 8000., 0.])
            .unwrap();
        assert_eq!(loads[0].nodal_moments[a], [g, 2. * g, 3. * g]);
        assert_eq!(loads[0].nodal_moments[b], [-4., -5., -6.]);
        assert!((loads[0].nodal.iter().sum::<f64>() - 7.).abs() < 1e-10);
        assert!((loads[0].components[0].nodal.iter().sum::<f64>() + 5.).abs() < 1e-10);
        for (actual, expected) in
            loads[0]
                .resultant(&scene)
                .into_iter()
                .zip([-7., g - 60., 2. * g + 65.])
        {
            assert!((actual - expected).abs() < 1e-10);
        }
        let text =
            crate::plan_trace::lira_export::encode(&scene, &loads, &app.load_cases, g, "Moments")
                .unwrap()
                .text;
        let rows = |doc: usize| {
            text.split(&format!("({doc}/\n"))
                .nth(1)
                .unwrap()
                .split(')')
                .next()
                .unwrap()
                .lines()
                .filter(|s| !s.trim().is_empty())
                .map(|s| {
                    s.trim_end_matches('/')
                        .split_whitespace()
                        .map(|s| s.parse::<f64>().unwrap())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        let values = rows(7)
            .into_iter()
            .map(|r| (r[0] as usize, r[1]))
            .collect::<std::collections::BTreeMap<_, _>>();
        let moments = rows(6)
            .into_iter()
            .filter(|r| r[2] >= 4.)
            .collect::<Vec<_>>();
        assert_eq!(moments.len(), 6);
        for r in moments {
            assert_eq!(r[1], 0.);
            assert_eq!(r[4], 1.);
            let node = r[0] as usize - 1;
            let axis = r[2] as usize - 4;
            assert!(node == a || node == b);
            assert!(axis < 3);
            assert!(
                (values[&(r[3] as usize)] + loads[0].nodal_moments[node][axis] / g).abs() < 1e-10
            );
        }
    }
    // A separate case and opposite couples at the same joint stay independent.
    app.load_cases.push(LoadCase::new(9));
    let mut c = app
        .contours
        .iter()
        .find(|c| c.load.as_ref().is_some_and(|d| d.moment))
        .unwrap()
        .clone();
    c.id = 100;
    c.load.as_mut().unwrap().case_id = 9;
    c.load.as_mut().unwrap().magnitude.value = -2.;
    app.contours.push(c);
    app.sync_building_objects();
    app.sync_stiffness_sources();
    let mesh = crate::plan_trace::building_mesh::generate(
        &app.contours,
        app.mesh_size,
        app.building_layout().unwrap(),
        app.mesh_options,
    )
    .unwrap();
    let (_, loads) = fem::lira_model(
        &mesh,
        &app.contours,
        &app.materials,
        &app.load_cases,
        10.,
        app.mesh_size,
        &app.support_height,
    )
    .unwrap();
    assert!((loads[1].nodal_moments.iter().map(|m| m[0]).sum::<f64>() + 20.).abs() < 1e-10);
    assert!(loads[1].nodal.iter().all(|f| *f == 0.));
    // Off-node couples are never silently changed into forces or moved elsewhere.
    app.contours.last_mut().unwrap().points = vec![[123.456, 321.789]];
    let error = fem::lira_model(
        &mesh,
        &app.contours,
        &app.materials,
        &app.load_cases,
        10.,
        app.mesh_size,
        &app.support_height,
    )
    .err()
    .unwrap();
    assert!(error.contains("нет узла КЭ"));
}

pub(super) fn solve(app: &mut App) -> fem::shell::Scene {
    app.sync_building_objects();
    app.sync_stiffness_sources();
    let mesh = crate::plan_trace::building_mesh::generate(
        &app.contours,
        app.mesh_size,
        app.building_layout().unwrap(),
        app.mesh_options,
    )
    .unwrap();
    app.mesh_built_size = app.mesh_size;
    let key = app.analysis_key();
    let result = fem_ui::solve_snapshot(&mesh, &key, &app.load_cases).unwrap();
    let cells = fem::prepare_cells(
        &mesh,
        &app.contours,
        &app.materials,
        app.mesh_size,
        app.gravity,
    )
    .unwrap();
    let scene = fem::shell::scene(
        &mesh,
        &cells.iter().map(|c| c.material).collect::<Vec<_>>(),
        &app.support_height,
        app.mesh_size,
        &app.contours,
    )
    .unwrap();
    app.mesh_input = app.contours.clone();
    app.fe_mesh = Some(mesh);
    app.mesh_generation += 1;
    app.analysis = Some(result);
    app.analysis_input = Some(key);
    app.result_generation += 1;
    app.show_results = true;
    scene
}

#[test]
fn released_truss_diagonals_match_axial_equilibrium_and_roundtrip_lir() {
    use crate::plan_trace::stiffness::Family;
    let mut app = plate_app();
    app.mesh_size = 6000.;
    let coordinates = [[0., 0., 0.], [4000., 0., 0.], [2000., 0., 2000.]];
    let template = app.contours[0].clone();
    app.contours.clear();
    app.stiffnesses.contour_materials.clear();
    let section = app.stiffnesses.add(
        Family::Beam,
        fem::element::Material {
            e_mpa: 200000.,
            nu: 0.3,
            thickness_mm: 100.,
            ..Default::default()
        },
    );
    app.stiffnesses.entries.get_mut(&section).unwrap().width_mm = 100.;
    for (i, [a, b]) in [[0, 1], [0, 2], [2, 1]].into_iter().enumerate() {
        let [p, q] = [coordinates[a], coordinates[b]];
        let id = i as u64 + 1;
        let mut beam = Contour {
            id,
            kind: Kind::Beam,
            support_open: true,
            points: vec![[p[0], p[1]], [q[0], q[1]]],
            ..template.clone()
        };
        beam.placement.beam_z_mm = Some(vec![p[2], q[2]]);
        beam.placement.beam_releases = if i == 0 { [0; 2] } else { [48; 2] };
        app.stiffnesses.assignments.insert(id, section);
        app.contours.push(beam);
    }
    for (i, ([x, y, z], restraint_mask)) in coordinates.into_iter().zip([63, 62, 58]).enumerate() {
        let mut restraint = Contour {
            id: i as u64 + 4,
            kind: Kind::PointRestraint,
            restraint_mask,
            points: vec![[x, y]],
            ..template.clone()
        };
        restraint.placement.slab.offset_mm = z;
        app.contours.push(restraint);
    }
    app.next_id = 7;
    load(
        &mut app,
        Kind::LoadPoint,
        Direction::Z,
        false,
        100.,
        vec![[2000., 0.]],
    );
    let force = app.contours.last_mut().unwrap();
    force.placement = template.placement;
    force.placement.slab.offset_mm = 2000.;
    let scene = solve(&mut app);
    assert_eq!(scene.beams.len(), 3);
    assert!(scene
        .beams
        .iter()
        .all(|beam| beam.section.material.e_mpa == 200000.));
    let apex = scene.xyz.iter().position(|&p| p == coordinates[2]).unwrap();
    let case = &app.analysis.as_ref().unwrap().cases[0];
    let shell = case.shell.as_ref().unwrap();
    let expected = -(2. * 2f64.sqrt() + 1.) * 0.05;
    let dz = shell.translations_mm[apex][2];
    assert!(
        (dz - expected).abs() < 1e-8,
        "apex UZ={dz}, expected {expected}"
    );
    for forces in &shell.beam_forces {
        let expected = if forces.id == 1 {
            50.
        } else {
            -100. / 2f64.sqrt()
        };
        for [n, _, my, mz, _, _] in forces.ends {
            assert!((n - expected).abs() < 1e-6 && my.abs() < 1e-6 && mz.abs() < 1e-6);
        }
    }
    let mut nodal = vec![0.; scene.xyz.len()];
    nodal[apex] = 100.;
    let load = crate::plan_trace::lira_export::CaseLoads {
        nodal,
        nodal_moments: vec![],
        components: vec![],
        surface: vec![],
        beam: vec![0.; 3],
    };
    let exported = crate::plan_trace::lira_export::encode(
        &scene,
        &[load],
        &app.load_cases,
        app.gravity,
        "FEM truss",
    )
    .unwrap();
    let binary =
        lir_binary_writer::write_mesh_with_progress(&exported.text, "FEM truss", || Ok(()))
            .unwrap();
    let imported = lir_asp_parser::read_model(&binary).unwrap();
    assert_eq!(imported.bar_end_releases.len(), 2);
    assert!(imported.bar_end_releases.values().all(|&m| m == [48; 2]));
    if let Some(dir) = std::env::var_os("MINI_FEM_TRUSS_REPORT") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        app.project_snapshot()
            .write(&dir.join("TrussFEM.slab.zip"))
            .unwrap();
        std::fs::write(dir.join("TrussFEM.txt"), exported.text).unwrap();
        std::fs::write(dir.join("TrussFEM.lir"), binary).unwrap();
        let f = shell
            .beam_forces
            .iter()
            .map(|f| (f.id, f.ends))
            .collect::<Vec<_>>();
        std::fs::write(
            dir.join("fem-results.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "apex_dz_mm": dz, "beam_ends": f, "vertical_balance_kn": case.balance_kn,
            }))
            .unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn project19_moments_have_visible_explicit_restraint_reactions_and_separate_mosaics() {
    let mut app = plate_app();
    for (axis, x) in [
        (Direction::X, 2000.),
        (Direction::Y, 3000.),
        (Direction::Z, 4000.),
    ] {
        load(&mut app, Kind::LoadPoint, axis, true, 10., vec![[x, 1000.]]);
    }
    let scene = solve(&mut app);
    let case = &app.analysis.as_ref().unwrap().cases[0];
    assert!(case.relative_residual < 1e-9);
    assert!(case.balance_kn.abs() < 1e-8);
    let shell = case.shell.as_ref().unwrap();
    assert_eq!(shell.restraint_groups.len(), 2);
    assert!(shell
        .restrained_reactions_kn
        .iter()
        .any(|v| v[2].abs() > 0.01));
    app.result_field = 6;
    assert!(!app.support_node_indices().is_empty());
    let totals = app.support_reaction_totals();
    assert_eq!(totals.len(), 2);
    assert!(totals.iter().any(|t| t.value.abs() > 0.01));
    app.spatial.enabled = true;
    let values = app.spatial_point_results(&scene);
    assert!(values.iter().any(|(_, v)| v.abs() > 0.01));
    app.result_field = 9;
    app.load_result_moment = true;
    for direction in [Direction::X, Direction::Y, Direction::Z] {
        app.load_result_direction = direction;
        let shapes = app.load_mosaic_shapes();
        assert_eq!(shapes.len(), 1);
        assert_eq!(shapes[0].value, 10.);
        assert!(app.result_field_label(9).contains("·м"));
        app.sync_load_scale();
        assert_eq!(app.result_extrema_cached(), Some([10., 10.]));
    }
    app.load_result_moment = false;
    assert!(app.load_mosaic_shapes().is_empty());
    app.analysis = None;
    app.analysis_input = None;
    load(
        &mut app,
        Kind::LoadPoint,
        Direction::X,
        false,
        2.,
        vec![[2000., 1000.]],
    );
    app.contours.last_mut().unwrap().placement.slab.offset_mm = 500.;
    app.sync_building_objects();
    app.sync_source_view();
    app.load_result_direction = Direction::X;
    let forces = app.load_mosaic_shapes();
    assert_eq!(forces.len(), 1);
    assert_eq!(forces[0].value, 2.);
    assert_eq!(forces[0].z, 500.);
    app.load_result_moment = true;
    assert_eq!(app.load_mosaic_shapes()[0].value, 10.);
    load(
        &mut app,
        Kind::LoadLine,
        Direction::NormalXoy,
        false,
        4.,
        vec![[0., 0.], [1000., 1000.]],
    );
    app.result_field = 8;
    app.sync_source_view();
    for (direction, expected) in [
        (Direction::X, -4. / 2_f64.sqrt()),
        (Direction::Y, 4. / 2_f64.sqrt()),
    ] {
        app.load_result_direction = direction;
        let shapes = app.load_mosaic_shapes();
        assert_eq!(shapes.len(), 1);
        assert!((shapes[0].value - expected).abs() < 1e-10);
    }
    app.load_result_direction = Direction::Z;
    assert!(app.load_mosaic_shapes().is_empty());
}

#[test]
fn area_load_components_match_solve_source_projection_and_fast_combinations() {
    let mut app = plate_app();
    let points = app.contours[0].points.clone();
    for (axis, q) in [(Direction::X, 3.), (Direction::Y, 5.), (Direction::Z, 7.)] {
        load(&mut app, Kind::LoadArea, axis, false, q, points.clone());
    }
    let mut own = LoadCase::new(2);
    own.kind = LoadType::SelfWeight;
    app.load_cases.push(own);
    solve(&mut app);
    let results = app.analysis.as_ref().unwrap();
    assert!(results.cases[0]
        .loads_xy_kn_m2
        .iter()
        .all(|q| *q == [3., 5.]));
    assert!(results.cases[1]
        .loads_xy_kn_m2
        .iter()
        .all(|q| *q == [0., 0.]));
    let weights = [(1, 2.), (2, -0.5)];
    let full = crate::plan_trace::load_combinations::combine(results, 42, &weights).unwrap();
    let fast =
        crate::plan_trace::load_combinations::combine_area_loads(results, 42, &weights).unwrap();
    assert_eq!(full.loads_xy_kn_m2, fast.loads_xy_kn_m2);
    assert!(fast.loads_xy_kn_m2.iter().all(|q| *q == [6., 10.]));
    app.analysis = None;
    app.analysis_input = None;
    app.result_field = 7;
    for (axis, q) in [(Direction::X, 3.), (Direction::Y, 5.), (Direction::Z, 7.)] {
        app.load_result_direction = axis;
        app.sync_source_view();
        let result = app.selected_result().unwrap();
        assert!((app.result_element_value(result, 0) - q).abs() < 1e-10);
    }
}

#[test]
fn an_empty_load_component_has_no_mosaic_range_or_labels() {
    let mut app = plate_app();
    let points = app.contours[0].points.clone();
    load(&mut app, Kind::LoadArea, Direction::X, false, 3., points);
    solve(&mut app);
    app.analysis = None;
    app.analysis_input = None;
    app.show_results = true;
    app.result_field = 7;
    app.load_result_direction = Direction::X;
    app.sync_source_view();
    assert!(app.result_range_cached().is_some());
    assert!(!app.result_label_positions().is_empty());
    app.load_result_direction = Direction::Z;
    app.sync_source_view();
    assert!(app.result_range_cached().is_none());
    assert!(app.result_range_cached().is_none());
    assert!(app.result_label_positions().is_empty());
}

#[test]
fn partial_source_mesh_keeps_interior_nodes_and_never_falls_back_for_unmeshed_restraints() {
    let mut app = plate_app();
    let mut outside = app.contours[0].clone();
    outside.id = 7;
    outside.points.iter_mut().for_each(|p| p[0] += 20000.);
    app.contours.push(outside);
    app.sync_building_objects();
    app.sync_stiffness_sources();
    app.select_only(Some(1));
    app.view_visibility.contours.extend([5, 6, 7]);
    app.view_visibility_changed();
    let ctx = egui::Context::default();
    app.start_mesh(&ctx);
    let start = std::time::Instant::now();
    while app.mesh_job.is_some() && start.elapsed().as_secs_f64() < 10. {
        app.poll_mesh();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let mesh = app.fe_mesh.as_ref().expect(&app.status);
    assert!(mesh.nodes.len() > 100 && mesh.elements.len() > 100);
    assert!(app.mesh_partial);
    assert_eq!(app.meshed_contours().len(), 1);
    let materials = vec![fem::element::Material::default(); mesh.elements.len()];
    // The excluded right-hand contour does not belong to this partial mesh.
    let mut off_mesh = app.contours.clone();
    off_mesh
        .iter_mut()
        .filter(|c| c.kind.is_restraint())
        .for_each(|c| c.points.iter_mut().for_each(|p| p[0] += 30000.));
    assert!(fem::shell::scene(mesh, &materials, &app.support_height, 500., &off_mesh).is_err());
    let scene = fem::shell::scene(
        mesh,
        &materials,
        &app.support_height,
        500.,
        &app.meshed_contours(),
    )
    .unwrap();
    assert!(scene.surfaces.len() > 100);
}

#[test]
fn splitting_storey_instances_preserves_geometry_and_ids_and_is_undoable() {
    let mut app = plate_app();
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.replicate_contours_to_floors(&[1], &std::collections::BTreeSet::from([1, 2]))
        .unwrap();
    let before = app.contours.clone();
    let owners = app.building.contour_floors.clone();
    app.split_floor_instances(&[1]).unwrap();
    assert!(app
        .contours
        .iter()
        .all(|c| c.placement.floor_group.is_none()));
    assert!(model::same_mesh_input(&before, &app.contours));
    assert_eq!(app.building.contour_floors, owners);
    app.undo();
    assert_eq!(app.contours, before);
}

#[test]
fn expanded_materials_do_not_grow_the_sidebar_across_frames() {
    for alternate in [false, true] {
        let mut app = plate_app();
        app.stiffnesses.alternative_enabled = alternate;
        for material in app.stiffnesses.elastic.values_mut() {
            material.name = "Длинное имя материала ".repeat(12);
        }
        assert!(!app.stiffnesses.elastic.is_empty());
        let ctx = egui::Context::default();
        ctx.memory_mut(|m| m.set_everything_is_visible(true));
        let mut widths = Vec::new();
        for i in 0..30 {
            let _ = crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1200., 800.))),
                    time: Some(i as f64 / 60.),
                    ..Default::default()
                },
                |root| {
                    let panel = egui::Panel::left("qa_material_panel")
                        .default_size(300.)
                        .max_size(700.)
                        .show(root, |ui| app.stiffness_controls(ui));
                    widths.push(panel.response.rect.width());
                },
            );
        }
        assert!(widths.last().unwrap() <= &(widths[2] + 1.), "{widths:?}");
        assert!(*widths.last().unwrap() < 500., "{widths:?}");
    }
}
