use super::*;
fn fixture() -> App {
    let mut app = App::new_project();
    app.spatial.enabled = true;
    let mut d=crate::plan_trace::import::from_bytes(b"0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nCAD\n10\n0\n20\n0\n11\n1000\n21\n500\n0\nARC\n8\nCAD\n10\n200\n20\n200\n40\n100\n50\n0\n51\n90\n0\nENDSEC\n0\nEOF\n","test.dxf").unwrap();
    let color = crate::plan_trace::source_dxf::Color::Rgb(0x2080c0);
    d.hatch_lines.push(crate::plan_trace::import::HatchLine {
        points: [[100., 100.], [200., 200.]],
        color,
        layer: "CAD".into(),
    });
    d.fills.push((
        vec![[[0., 0.], [100., 0.], [0., 100.]]],
        color,
        "CAD".into(),
    ));
    d.labels.push(crate::plan_trace::import::Label {
        layer: "CAD".into(),
        anchor: [0., 0.],
        width_factor: 1.,
        point: [300., 200.],
        text: "Test\nтекст".into(),
        height: 30.,
        angle: 0.,
        color,
        axes: None,
        wrap_em: Some(10.),
    });
    app.underlays.push(Underlay {
        id: 17,
        name: "source.dwg".into(),
        visible: true,
        transparency: 0.,
        scale: 1.,
        scale_y: None,
        angle_rad: 0.,
        origin: [0.; 2],
        data: Data::Dxf(d),
    });
    app.sync_underlays();
    app
}
#[test]
fn cad_mesh_reuses_vectors_for_placement_and_rebuilds_for_style_changes() {
    let mut app = fixture();
    let mesh = app.cad_underlay_mesh(&app.underlays[0]).unwrap();
    let original = app.underlays[0].transform();
    assert!(!mesh.geometry.edges.is_empty() && !mesh.geometry.faces.is_empty());
    for i in 0..100 {
        app.underlays[0].origin = [i as f64 * 100., -50.];
        app.underlays[0].scale = 2.;
        app.underlays[0].angle_rad = 0.7;
        assert!(Arc::ptr_eq(
            &mesh,
            &app.cad_underlay_mesh(&app.underlays[0]).unwrap()
        ));
    }
    assert_eq!(app.spatial.cad_underlays.borrow().meshes.len(), 1);
    app.underlays[0].set_transform(original);
    let mut moved = original;
    moved.origin = [500., 700.];
    app.set_underlay_transform(17, moved);
    assert_eq!(
        app.drawing.as_ref().unwrap().hatch_lines[0].points,
        [[600., 800.], [700., 900.]],
        "hatching must move in the same event as paths"
    );
    let Data::Dxf(source) = &app.underlays[0].data else {
        unreachable!()
    };
    assert_eq!(source.hatch_lines[0].points, [[100., 100.], [200., 200.]]);
    app.layers.get_mut("#17 · CAD").unwrap().visible = false;
    let hidden = app.cad_underlay_mesh(&app.underlays[0]).unwrap();
    assert!(!Arc::ptr_eq(&mesh, &hidden));
    assert!(hidden.geometry.edges.is_empty() && hidden.geometry.faces.is_empty());
}
#[test]
fn cad_retained_matrix_matches_transformed_vectors_on_vertical_view() {
    let mut app = fixture();
    app.editing_views.data.items = vec![editing_views::Definition {
        id: 1,
        plane: sections::Plane {
            kind: Some(sections::Kind::Xoz),
            positive: true,
            offset_mm: 1500.,
            ..Default::default()
        },
        depth_mm: 5000.,
    }];
    app.building.underlay_views.insert(17, 1);
    app.underlays[0].origin = [500., 1000.];
    app.underlays[0].angle_rad = 0.4;
    app.underlays[0].scale_y = Some(1.7);
    let rect = Rect::from_min_size(egui::pos2(100., 50.), egui::vec2(1000., 800.));
    let project = |[x, y, z]: [f64; 3]| {
        (
            egui::pos2(
                (400. + x * 0.03 + y * 0.01) as f32,
                (650. - z * 0.04 - y * 0.02) as f32,
            ),
            x * 0.2 + y + z * 0.1,
        )
    };
    let depths = [(Pos2::ZERO, -10000.), (Pos2::ZERO, 10000.)];
    let u = &app.underlays[0];
    let mesh = app.cad_underlay_mesh(u).unwrap();
    let m = app.cad_underlay_matrix(u, &mesh, &project, rect, &depths);
    for p in [[0., 0.], [1000., 500.], [250., 300.]] {
        let q = app.underlay_frame(17).point(u.point(p));
        let (s, z) = project(q);
        let v = [
            (p[0] - mesh.center[0]) / mesh.extent,
            (p[1] - mesh.center[1]) / mesh.extent,
            0.,
            1.,
        ];
        let clip: [f64; 4] =
            std::array::from_fn(|i| (0..4).map(|j| f64::from(m[j][i]) * v[j]).sum());
        assert!((clip[0] - (2. * f64::from((s.x - rect.left()) / rect.width()) - 1.)).abs() < 1e-5);
        assert!((clip[1] - (1. - 2. * f64::from((s.y - rect.top()) / rect.height()))).abs() < 1e-5);
        assert!((clip[2] - ((10000. - z) / 20000. * 0.98 + 0.01)).abs() < 1e-6);
    }
}
#[test]
fn extracted_cad_is_byte_exact_after_transform_and_project_roundtrip() {
    let mut app = fixture();
    let original = match &app.underlays[0].data {
        Data::Dxf(d) => d.original.as_ref().unwrap().bytes.clone(),
        _ => unreachable!(),
    };
    app.underlays[0].origin = [30000., 50000.];
    app.underlays[0].scale = 2.;
    app.underlays[0].angle_rad = 0.7;
    let saved = serde_json::to_vec(&app.underlays[0]).unwrap();
    let mut restored: Underlay = serde_json::from_slice(&saved).unwrap();
    let (ext, bytes) = underlay_export::data(&restored).unwrap();
    assert_eq!(ext, "dxf");
    assert_eq!(bytes, *original);
    if let Data::Dxf(d) = &mut restored.data {
        d.original.as_mut().unwrap().name = "original.dwg".into();
        d.original.as_mut().unwrap().bytes = Arc::new(b"AC1032-original-binary".to_vec());
    }
    let saved = serde_json::to_vec(&restored).unwrap();
    let mut restored: Underlay = serde_json::from_slice(&saved).unwrap();
    let (ext, bytes) = underlay_export::data(&restored).unwrap();
    assert_eq!(ext, "dwg");
    assert_eq!(bytes, b"AC1032-original-binary");
    if let Data::Dxf(d) = &mut restored.data {
        d.original = None;
    }
    assert!(!underlay_export::available(&restored));
    assert!(underlay_export::data(&restored).is_err());
}
#[test]
#[ignore = "local performance probe; FEM_CAD_QA_PROJECT selects the user's project"]
fn cad_project_performance_probe() {
    use std::io::Read;
    let path = std::path::PathBuf::from(std::env::var("FEM_CAD_QA_PROJECT").unwrap());
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut bytes = Vec::new();
    zip.by_name("project.json")
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    let project: project_ui::Project = serde_json::from_slice(&bytes).unwrap();
    let mut app = App::new_project();
    let t = Instant::now();
    app.apply_project(project, path).unwrap();
    println!(
        "CAD_PROFILE load_ms={:.3}",
        t.elapsed().as_secs_f64() * 1000.
    );
    let t = Instant::now();
    app.open_editing_view(1);
    println!(
        "CAD_PROFILE open_view_ms={:.3}",
        t.elapsed().as_secs_f64() * 1000.
    );
    let t = Instant::now();
    for _ in 0..10 {
        app.rebuild_index();
    }
    println!(
        "CAD_PROFILE index_ms={:.3}",
        t.elapsed().as_secs_f64() * 100.
    );
    let t = Instant::now();
    let mesh = app.cad_underlay_mesh(&app.underlays[0]).unwrap();
    println!(
        "CAD_PROFILE cold_mesh_ms={:.3} edges={} faces={}",
        t.elapsed().as_secs_f64() * 1000.,
        mesh.geometry.edges.len(),
        mesh.geometry.faces.len()
    );
    let t = Instant::now();
    for i in 0..1000 {
        app.underlays[0].origin[0] = i as f64;
        let next = app.cad_underlay_mesh(&app.underlays[0]).unwrap();
        assert!(Arc::ptr_eq(&mesh, &next));
    }
    println!(
        "CAD_PROFILE warm_mesh_ms={:.6} versions={}",
        t.elapsed().as_secs_f64(),
        app.spatial.cad_underlays.borrow().meshes.len()
    );
}
