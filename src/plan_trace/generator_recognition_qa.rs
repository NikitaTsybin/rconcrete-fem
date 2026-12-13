//! Opt-in end-to-end CAD fixture audit through the real importer and generator.
use super::*;
use mini_fem::geo::{Area, BooleanOps, LineString, MultiPolygon, Polygon};
use serde_json::{json, Value as Json};

fn number(v: &Json, key: &str) -> f64 {
    v[key].as_f64().unwrap()
}
fn points(v: &Json) -> Vec<Point> {
    serde_json::from_value(v.clone()).unwrap()
}
fn polygon(p: Vec<Point>) -> MultiPolygon<f64> {
    MultiPolygon(vec![Polygon::new(LineString::from(p), vec![])])
}
fn distance_to_boundary(p: Point, area: &MultiPolygon<f64>) -> f64 {
    area.0
        .iter()
        .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
        .flat_map(|r| r.0.windows(2))
        .map(|edge| {
            let a = [edge[0].x, edge[0].y];
            let b = [edge[1].x, edge[1].y];
            let d = [b[0] - a[0], b[1] - a[1]];
            let len = d[0] * d[0] + d[1] * d[1];
            let t = (if len > 0. {
                ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len
            } else {
                0.
            })
            .clamp(0., 1.);
            (p[0] - a[0] - t * d[0]).hypot(p[1] - a[1] - t * d[1])
        })
        .fold(f64::INFINITY, f64::min)
}
fn boundary_error(a: &MultiPolygon<f64>, b: &MultiPolygon<f64>) -> f64 {
    let one = |a: &MultiPolygon<f64>, b: &MultiPolygon<f64>| {
        a.0.iter()
            .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
            .flat_map(|r| &r.0)
            .map(|v| distance_to_boundary([v.x, v.y], b))
            .fold(0., f64::max)
    };
    one(a, b).max(one(b, a))
}
fn wall_footprint(c: &Contour, thickness: f64, angle: f64) -> MultiPolygon<f64> {
    let mut area = MultiPolygon(vec![]);
    let half = thickness / 2.;
    for w in c.points.windows(2) {
        let d = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
        let len = d[0].hypot(d[1]);
        let n = [-d[1] * half / len, d[0] * half / len];
        area = area.union(&polygon(vec![
            [w[0][0] + n[0], w[0][1] + n[1]],
            [w[1][0] + n[0], w[1][1] + n[1]],
            [w[1][0] - n[0], w[1][1] - n[1]],
            [w[0][0] - n[0], w[0][1] - n[1]],
        ]));
    }
    let (s, co) = angle.sin_cos();
    for p in c
        .points
        .iter()
        .skip(1)
        .take(c.points.len().saturating_sub(2))
    {
        area = area.union(&polygon(
            [[-half, -half], [half, -half], [half, half], [-half, half]]
                .into_iter()
                .map(|[x, y]| [p[0] + co * x - s * y, p[1] + s * x + co * y])
                .collect(),
        ));
    }
    area
}

#[test]
#[ignore = "Requires generated DXF fixture; set FEM_RECOGNITION_QA to its folder"]
fn dxf_file_recognition_matches_actual_column_and_wall_footprints() {
    let folder = std::path::PathBuf::from(
        std::env::var_os("FEM_RECOGNITION_QA").expect("FEM_RECOGNITION_QA"),
    );
    let expected: Json =
        serde_json::from_slice(&std::fs::read(folder.join("expected.json")).unwrap()).unwrap();
    let drawing = import::read(&folder.join("wall-column-recognition.dxf")).unwrap();
    assert_eq!(drawing.unit_mm, 1.);
    let parsed = json!({"paths":drawing.paths.len(),"labels":drawing.labels.len(),"skipped":drawing.skipped,"layers":drawing.layers.iter().map(|l|l.name.clone()).collect::<Vec<_>>()});
    let mut app = App::new_project();
    app.append_dxf(drawing);
    let mut source = Node::new(1, NodeKind::DxfImport, [30., 150.]);
    source.underlay = Some(app.underlays[0].id);
    let mut cfilter = Node::new(2, NodeKind::LayerFilter, [270., 30.]);
    cfilter.layers = Some(BTreeSet::from(["C_POS".into()]));
    let mut columns = Node::new(3, NodeKind::Columns, [510., 30.]);
    columns.target_floors.insert(app.building.active);
    let mut wfilter = Node::new(4, NodeKind::LayerFilter, [270., 270.]);
    wfilter.layers = Some(BTreeSet::from(["W_POS".into()]));
    let mut walls = Node::new(5, NodeKind::DxfWalls, [510., 270.]);
    walls.target_floors.insert(app.building.active);
    walls.value.recognize_wall_thickness = true;
    app.generator.data.nodes = vec![
        source,
        cfilter,
        columns,
        wfilter,
        walls,
        Node::new(6, NodeKind::Output, [750., 150.]),
    ];
    app.generator.data.edges = [(1, 2), (2, 3), (1, 4), (4, 5), (3, 6), (5, 6)]
        .into_iter()
        .map(|(from, to)| Edge {
            from,
            to,
            input: 0,
            output: 0,
        })
        .collect();
    let result = app.apply_generator();
    if let Err(e) = &result {
        std::fs::write(
            folder.join("recognition-report.json"),
            serde_json::to_vec_pretty(&json!({"parsed":parsed,"error":e})).unwrap(),
        )
        .unwrap();
    }
    result.expect("recognize the full imported DXF through the generator");
    let mut rows = Vec::new();
    let mut csections = BTreeSet::new();
    let mut wsections = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for case in expected["columns"].as_array().unwrap() {
        let center: Point = serde_json::from_value(case["center"].clone()).unwrap();
        let matches: Vec<_> = app
            .contours
            .iter()
            .filter(|c| {
                c.kind == Kind::Column
                    && (c.points[0][0] - center[0]).hypot(c.points[0][1] - center[1]) < 1.
            })
            .collect();
        assert_eq!(matches.len(), 1, "column {}", case["id"]);
        let c = matches[0];
        assert!(seen.insert(c.id));
        let e = app.stiffnesses.resolved_entry(c.id).unwrap();
        let corners =
            crate::plan_trace::columns::section_corners(c, &app.support_height.columns[&c.id]);
        let nominal = polygon(points(&case["outline"]));
        let actual = polygon(corners.to_vec());
        let error = boundary_error(&nominal, &actual);
        assert!(
            error < 1.1,
            "column {}: boundary error {error} mm",
            case["id"]
        );
        assert!((e.width_mm.min(e.material.thickness_mm) - number(case, "width")).abs() < 1.1);
        assert!((e.width_mm.max(e.material.thickness_mm) - number(case, "depth")).abs() < 1.1);
        let section = app.stiffnesses.assignments[&c.id];
        csections.insert(section);
        rows.push(json!({"case":case["id"],"kind":"Column","contour_ids":[c.id],"width_mm":e.width_mm,"depth_mm":e.material.thickness_mm,"angle_deg":c.column_angle.to_degrees(),"section":section,"boundary_error_mm":error,"outline":corners}));
    }
    for case in expected["walls"].as_array().unwrap() {
        let source_points = points(&case["outline"]);
        let original = polygon(source_points.clone());
        let bbox = source_points.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |a, p| {
                [
                    a[0].min(p[0]),
                    a[1].min(p[1]),
                    a[2].max(p[0]),
                    a[3].max(p[1]),
                ]
            },
        );
        let members: Vec<_> = app
            .contours
            .iter()
            .filter(|c| {
                c.kind == Kind::Support
                    && c.points.iter().all(|p| {
                        p[0] >= bbox[0] - 1.
                            && p[0] <= bbox[2] + 1.
                            && p[1] >= bbox[1] - 1.
                            && p[1] <= bbox[3] + 1.
                    })
            })
            .collect();
        assert_eq!(members.len(), 1, "wall {}", case["id"]);
        let mut actual = MultiPolygon(vec![]);
        let mut axes = Vec::new();
        let mut ids = Vec::new();
        for c in members {
            assert!(seen.insert(c.id));
            ids.push(c.id);
            let e = app.stiffnesses.resolved_entry(c.id).unwrap();
            assert_eq!(e.material.thickness_mm, number(case, "thickness"));
            wsections.insert(e.material.thickness_mm.to_bits());
            actual = actual.union(&wall_footprint(
                c,
                e.material.thickness_mm,
                number(case, "angle").to_radians(),
            ));
            axes.push(c.points.clone());
        }
        let error = boundary_error(&original, &actual);
        assert!(
            error < 1.1,
            "wall {}: boundary error {error} mm",
            case["id"]
        );
        rows.push(json!({"case":case["id"],"kind":"Wall","contour_ids":ids,"thickness_mm":case["thickness"],"boundary_error_mm":error,"symmetric_area_mm2":original.xor(&actual).unsigned_area(),"axes":axes,"outlines":actual.0.iter().map(|p|p.exterior().0.iter().map(|v|[v.x,v.y]).collect::<Vec<_>>()).collect::<Vec<_>>()}));
    }
    assert_eq!(seen.len(), 18);
    assert_eq!(app.contours.len(), 18);
    assert_eq!(csections.len(), 5);
    assert_eq!(wsections.len(), 3);
    let mut controls = Vec::new();
    for layer in ["C_NEG", "W_NEG", "C_OPEN"] {
        let mut trial = app.generator.data.clone();
        let wall = layer == "W_NEG";
        trial
            .nodes
            .iter_mut()
            .find(|n| n.id == if wall { 4 } else { 2 })
            .unwrap()
            .layers = Some(BTreeSet::from([layer.into()]));
        trial
            .edges
            .retain(|e| e.to != 6 || e.from == if wall { 5 } else { 3 });
        let error = trial
            .evaluate_with(&app.underlays, &app.building)
            .err()
            .expect("unsupported/open footprint must be rejected");
        controls.push(json!({"layer":layer,"result":"rejected","message":error}));
    }
    let mut mixed = app.generator.data.clone();
    mixed.nodes.iter_mut().find(|n| n.id == 2).unwrap().layers =
        Some(BTreeSet::from(["C_POS".into(), "C_OPEN".into()]));
    mixed.edges.retain(|e| e.to != 6 || e.from == 3);
    let mixed = mixed.evaluate_with(&app.underlays, &app.building).unwrap();
    assert_eq!(mixed.specs.len(), 10);
    let ids = app.generator.data.owned.clone();
    let section_count = app.stiffnesses.entries.len();
    app.apply_generator().unwrap();
    assert_eq!(app.generator.data.owned, ids);
    assert_eq!(app.stiffnesses.entries.len(), section_count);
    assert_eq!(app.contours.len(), 18);
    app.generator.open = false;
    app.write_soil_project(&folder.join("recognized.slab.zip"))
        .unwrap();
    // Opening through the same project loader verifies a standalone, reviewable artifact.
    let mut restored = App::new_project();
    restored
        .load_project_path(folder.join("recognized.slab.zip"))
        .unwrap();
    assert_eq!(restored.contours.len(), 18);
    let notes = app
        .generator
        .data
        .evaluate_with(&app.underlays, &app.building)
        .unwrap()
        .notes;
    let report = json!({"status":"ok","parsed":parsed,"columns":10,"walls":8,"column_sections":csections,"wall_thickness_mm":wsections.iter().copied().map(f64::from_bits).collect::<Vec<_>>(),"total_library_sections":section_count,"cases":rows,"controls":controls,"notes":notes,"mixed_open_chain_notes":mixed.notes,"repeat_stable":true,"save_load":true});
    std::fs::write(
        folder.join("recognition-report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    println!("{}", serde_json::to_string(&report).unwrap());
}

fn axis_coverage(reference: &[Point], thickness: f64, actual: &[Json]) -> f64 {
    let [a, b] = [reference[0], reference[1]];
    let d = [b[0] - a[0], b[1] - a[1]];
    let len = d[0].hypot(d[1]);
    let mut intervals = Vec::new();
    for wall in actual
        .iter()
        .filter(|wall| (number(wall, "thickness_mm") - thickness).abs() <= 0.51)
    {
        let p = points(&wall["points"]);
        for edge in p.windows(2) {
            if edge
                .iter()
                .any(|p| ((p[0] - a[0]) * d[1] - (p[1] - a[1]) * d[0]).abs() / len > 1.)
            {
                continue;
            }
            let t = [edge[0], edge[1]]
                .map(|p| ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / (len * len));
            let lo = t[0].min(t[1]).max(0.);
            let hi = t[0].max(t[1]).min(1.);
            if hi > lo {
                intervals.push((lo, hi));
            }
        }
    }
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = 0_f64;
    let mut covered = 0.;
    for (lo, hi) in intervals {
        if hi > end {
            covered += hi - lo.max(end);
            end = hi;
        }
    }
    covered
}

/// Acceptance audit, including all cases before failing, so an unsupported topology is visible.
#[test]
#[ignore = "Requires nested network fixture; set FEM_WALL_NETWORK_QA to its folder"]
fn nested_wall_networks_preserve_each_wall_thickness_and_axis() {
    let folder = std::path::PathBuf::from(
        std::env::var_os("FEM_WALL_NETWORK_QA").expect("FEM_WALL_NETWORK_QA"),
    );
    let expected: Json =
        serde_json::from_slice(&std::fs::read(folder.join("expected-networks.json")).unwrap())
            .unwrap();
    let drawing = import::read(&folder.join("nested-wall-networks.dxf")).unwrap();
    assert_eq!(drawing.unit_mm, 1.);
    let parsed = json!({"paths":drawing.paths.len(),"labels":drawing.labels.len(),"skipped":drawing.skipped});
    let mut rows = Vec::new();
    let mut failures = Vec::new();
    for case in expected["cases"].as_array().unwrap() {
        let mut app = App::new_project();
        app.append_dxf(drawing.clone());
        app.generator
            .data
            .dxf_template(Some(app.underlays[0].id), app.building.active);
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.id == 2)
            .unwrap()
            .layers = Some(BTreeSet::from([case["layer"].as_str().unwrap().into()]));
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.id == 3)
            .unwrap()
            .value
            .recognize_wall_thickness = true;
        if let Err(e) = app.apply_generator() {
            failures.push(case["id"].clone());
            rows.push(
                json!({"case":case["id"],"name":case["name"],"matches_expected":false,"error":e}),
            );
            continue;
        }
        let actual:Vec<_>=app.contours.iter().filter(|c|c.kind==Kind::Support).map(|c|json!({"id":c.id,"points":c.points,"thickness_mm":app.stiffnesses.resolved_entry(c.id).unwrap().material.thickness_mm})).collect();
        let coverage:Vec<_>=case["references"].as_array().unwrap().iter().map(|r|json!({"name":r["name"],"thickness_mm":r["thickness"],"coverage":axis_coverage(&points(&r["points"]),number(r,"thickness"),&actual)})).collect();
        let desired: Vec<_> = case["expected_thicknesses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let unexpected = actual
            .iter()
            .filter(|wall| {
                !desired
                    .iter()
                    .any(|t| (number(wall, "thickness_mm") - t).abs() <= 0.51)
            })
            .count();
        let matches = unexpected == 0
            && actual.len() == case["expected_walls"].as_u64().unwrap() as usize
            && coverage.iter().all(|r| number(r, "coverage") >= 0.999);
        if !matches {
            failures.push(case["id"].clone());
        }
        let owned = app.generator.data.owned.clone();
        let sections = app.stiffnesses.entries.len();
        let contours = app.contours.clone();
        app.apply_generator().unwrap();
        assert_eq!(app.generator.data.owned, owned);
        assert_eq!(app.stiffnesses.entries.len(), sections);
        assert_eq!(app.contours, contours);
        app.generator.open = false;
        let filename = format!("recognized-{}.slab.zip", case["id"].as_str().unwrap());
        app.write_soil_project(&folder.join(&filename)).unwrap();
        let mut restored = App::new_project();
        restored.load_project_path(folder.join(&filename)).unwrap();
        assert_eq!(restored.contours.len(), contours.len());
        for (loaded, original) in restored.contours.iter().zip(&contours) {
            assert_eq!(loaded.points.len(), original.points.len());
            for (a, b) in loaded.points.iter().zip(&original.points) {
                assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-8);
            }
            let mut metadata = loaded.clone();
            metadata.points = original.points.clone();
            assert_eq!(&metadata, original);
        }
        rows.push(json!({"case":case["id"],"name":case["name"],"matches_expected":matches,"expected_walls":case["expected_walls"],"expected_thicknesses":desired,"actual_walls":actual.len(),"actual":actual,"reference_coverage":coverage,"unexpected_thickness_count":unexpected,"project":filename,"repeat_stable":true,"save_load":true}));
    }
    let report = json!({"parsed":parsed,"matches_expected":failures.is_empty(),"failing_cases":failures,"cases":rows});
    std::fs::write(
        folder.join("network-report.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    for row in report["cases"].as_array().unwrap() {
        println!(
            "{}: expected {}, got {}, correct={}",
            row["case"], row["expected_walls"], row["actual_walls"], row["matches_expected"]
        );
    }
    assert!(
        report["failing_cases"].as_array().unwrap().is_empty(),
        "Nested wall topology was not recognized; inspect network-report.json"
    );
}
