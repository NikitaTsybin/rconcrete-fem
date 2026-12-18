// Included only in the isolated probe's project_ui module.
#[test]
#[ignore]
fn cut_refinement_probe() {
    use crate::plan_trace::{fem, load_combinations as lc};
    use fem::cut_forces::Method;
    use serde_json::json;
    let dir = PathBuf::from(std::env::var_os("CUT_DIR").unwrap());
    let model = dir.join("pylon.slab.zip");
    for step in [400, 200, 100, 50] {
        for detached in [false, true] {
            let tag = if detached { "free" } else { "fitted" };
            let mut app = App::default();
            app.load_project_path(model.clone()).unwrap();
            app.input_locked = false;
            app.mesh_size = step as f64;
            app.support_height.independent_cuts = detached;
            eprintln!("STEP {step} {tag} {:?}", app.mesh_options.backend);
            app.start_mesh(&egui::Context::default());
            while app.mesh_job.is_some() {
                std::thread::sleep(std::time::Duration::from_millis(10));
                app.poll_mesh();
            }
            let mesh = app
                .fe_mesh
                .as_ref()
                .unwrap_or_else(|| panic!("mesh: {}", app.status));
            assert_eq!(app.mesh_size, step as f64);
            assert!(!app.mesh_partial);
            let key = app.analysis_key();
            let mut results =
                fem::with_case_workers(1, || fem_ui::solve_snapshot(mesh, &key, &app.load_cases))
                    .unwrap();
            let shell = results.cases[0].shell.as_ref().unwrap();
            let node_count = shell.translations_mm.len();
            let surface_count = shell.surface_forces.len();
            let mut out = json!({
                "step":step,"grid":tag,"nodes":shell.translations_mm.len(),
                "shells":shell.surface_forces.len(),"plan_nodes":mesh.nodes.len(),
                "plan_triangles":mesh.elements.len()-2*mesh.quads.len(),
                "plan_quads":mesh.quads.len(),"options":app.mesh_options,
                "slab":app.materials[&270],"wall":app.support_height.materials[&304],"results":[]
            });
            let weights = app.combinations[0]
                .weights(&app.load_cases, lc::Variant::Design)
                .unwrap();
            // Like refresh_summation_results, choose the trace BEFORE combining.
            // Combined cases only retain the active edge resultants.
            let mut combine = |mode| {
                for case in &mut results.cases {
                    for r in case.punching.values_mut() {
                        r.select_method(mode);
                    }
                }
                lc::combine(&results, 1, &weights).unwrap()
            };
            let sum_faces = combine(Method::ElementEdges);
            let sum = combine(Method::NodalEquilibrium);
            for (index, case) in results.cases.iter().chain([&sum]).enumerate() {
                let mut rows = vec![];
                for c in app.contours.iter().filter(|c| fem::cut_forces::is_cut(c)) {
                    let inactive = &c.refinement.as_ref().unwrap().inactive_edges;
                    for (method, offset, mode) in [
                        ("old", 0, Method::NodalEquilibrium),
                        ("faces", 0, Method::ElementEdges),
                        ("direct", 100000, Method::ElementEdges),
                        ("balanced", 100000, Method::NodalEquilibrium),
                        ("shear", 300000, Method::NodalEquilibrium),
                        ("plate", 500000, Method::NodalEquilibrium),
                        ("couples", 700000, Method::NodalEquilibrium),
                    ] {
                        if detached && (offset == 0 || offset == 700000) {
                            continue;
                        }
                        let id = if detached { c.id + offset - 100000 } else { c.id + offset };
                        let source = if index == 2 && mode == Method::ElementEdges { &sum_faces } else { case };
                        let mut r = source.punching[&id].clone();
                        r.select_method(mode);
                        r.select_edges(inactive);
                        let mut full = r.clone();
                        full.select_edges(&[]);
                        if !r.diagnostic.is_empty() {
                            eprintln!("{} {} {}", c.id, method, r.diagnostic);
                        }
                        rows.push(
                            json!({"id":c.id,"method":method,"f":r.force,"mx":r.mx,"my":r.my,
                            "center":r.center,"edges":r.edge_forces,"error":r.diagnostic,
                            "full":[full.force,full.mx,full.my]}),
                        );
                    }
                }
                out["results"].as_array_mut().unwrap().push(json!({
                    "case":index+1,"applied":case.applied_kn,"balance":case.balance_kn,
                    "residual":case.relative_residual,"rows":rows
                }));
            }
            eprintln!(
                "DONE {step} {tag} nodes={} shells={} applied={} balance={}",
                node_count,
                surface_count,
                sum.applied_kn,
                sum.balance_kn
            );
            std::fs::write(
                dir.join(format!("{step}-{tag}.json")),
                serde_json::to_vec_pretty(&out).unwrap(),
            )
            .unwrap();
            let mut boundary = Vec::new();
            for e in &mesh.elements {
                let p = e.nodes.map(|i| mesh.nodes[i].xy);
                let sum_x = p.iter().map(|p| p[0]).sum::<f64>() / 3.;
                let sum_y = p.iter().map(|p| p[1]).sum::<f64>() / 3.;
                if (sum_x - 3500.).abs() < 1100. && (sum_y - 5500.).abs() < 1350. {
                    boundary.push(p);
                }
            }
            let quads = mesh
                .quads
                .iter()
                .map(|e| e.nodes.map(|i| mesh.nodes[i].xy))
                .collect::<Vec<_>>();
            std::fs::write(dir.join(format!("mesh-{step}-{tag}.json")),serde_json::to_vec(&json!({
                "triangles":boundary,"quads":quads,"points":mesh.nodes.iter().map(|n|n.xy).collect::<Vec<_>>()
            })).unwrap()).unwrap();
        }
    }
}
