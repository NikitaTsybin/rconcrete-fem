use super::*;

fn options() -> Options {
    Options {
        name: "worker.lir".into(),
        unit: 1000.,
        units: crate::plan_trace::loads::ForceUnits::TonForce,
        gravity: 10.,
        rounding: None,
        selected: None,
        tolerance: 1.,
        vertical_tolerance: 5.,
        loads: false,
    }
}
#[test]
fn background_restore_preserves_geometry_and_worker_result_roundtrips() {
    let raw = super::super::touching_boundaries_tests::model_with_beam();
    let stages = std::cell::RefCell::new(vec![]);
    let restored = restore(&raw, None, None, options(), &|s| {
        stages.borrow_mut().push(s.to_string())
    })
    .unwrap();
    let regular = recover(&raw, "worker.lir".into(), 1000., options().units, 10.).unwrap();
    let bytes = serde_json::to_vec(&restored).unwrap();
    let decoded: Recovered = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        serde_json::to_value(&regular).unwrap(),
        serde_json::to_value(&decoded).unwrap()
    );
    let stages = stages.borrow();
    assert!(stages.first().unwrap().contains("координат"));
    assert!(stages.iter().any(|s| s.contains("плит:")));
    assert!(stages.iter().any(|s| s.contains("балок и колонн")));
    assert!(stages.iter().any(|s| s.contains("материалов")));
    assert!(stages.last().unwrap().contains("отчёта"));
    let mut bad = options();
    bad.unit = f64::NAN;
    assert!(restore(&raw, None, None, bad, &|_| {}).is_err());
}

fn frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
    let _ = crate::plan_trace::headless::pass(
        &ctx,
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 800.))),
            events,
            ..Default::default()
        },
        |ctx| app.lir_import_window(ctx),
    );
}
#[test]
fn progress_does_not_finish_the_job_and_result_stays_a_preview() {
    let mut app = App::new_project();
    let mut dialog = Dialog::new("test.lir".into(), 10.);
    let (tx, rx) = mpsc::channel();
    dialog.job = Some(rx);
    app.lir_dialog = Some(dialog);
    tx.send(Event::Progress("Чтение геометрии".into())).unwrap();
    tx.send(Event::Progress("Восстановление стен: 3 / 10".into()))
        .unwrap();
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let d = app.lir_dialog.as_ref().unwrap();
    assert!(d.job.is_some() && d.started.is_some());
    assert_eq!(d.stage, "Восстановление стен: 3 / 10");
    let raw = super::super::touching_boundaries_tests::model_with_beam();
    let restored = restore(&raw, None, None, options(), &|_| {}).unwrap();
    tx.send(Event::Recovered(Ok(restored))).unwrap();
    frame(&mut app, &ctx, vec![]);
    let d = app.lir_dialog.as_ref().unwrap();
    assert!(d.job.is_none() && d.started.is_none() && d.preview.is_some());
    assert!(d.floor_choices.as_ref().is_some_and(|v| !v.is_empty()));
    assert!(app.contours.is_empty());
}
#[test]
fn worker_error_disconnect_and_cancel_leave_the_project_unchanged() {
    let mut app = App::new_project();
    let ctx = egui::Context::default();
    let mut dialog = Dialog::new("bad.lir".into(), 10.);
    let (tx, rx) = mpsc::channel();
    dialog.job = Some(rx);
    app.lir_dialog = Some(dialog);
    tx.send(Event::Progress("Чтение".into())).unwrap();
    tx.send(Event::Failed("Повреждённый файл".into())).unwrap();
    frame(&mut app, &ctx, vec![]);
    let d = app.lir_dialog.as_ref().unwrap();
    assert!(d.job.is_none() && d.started.is_none() && d.preview.is_none());
    assert_eq!(d.error, "Повреждённый файл");
    let (tx, rx) = mpsc::channel();
    drop(tx);
    app.lir_dialog.as_mut().unwrap().job = Some(rx);
    frame(&mut app, &ctx, vec![]);
    assert!(app.lir_dialog.as_ref().unwrap().error.contains("прерван"));
    let (tx, rx) = mpsc::channel();
    app.lir_dialog.as_mut().unwrap().job = Some(rx);
    frame(
        &mut app,
        &ctx,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.lir_dialog.is_none());
    assert!(tx.send(Event::Progress("Поздний ответ".into())).is_err());
    assert!(app.contours.is_empty());
}

#[test]
#[ignore = "requires MINI_FEM_LIR_VIKT fixture"]
fn real_vikt_bar_sections_reach_recovered_members() {
    let path = std::env::var_os("MINI_FEM_LIR_VIKT").expect("LIR fixture path");
    let bytes = std::fs::read(path).unwrap();
    let raw = lir_asp_parser::read_model(&bytes).unwrap();
    drop(bytes);
    let bar_count = raw.elements.iter().filter(|e| e.kind == 10).count();
    assert_eq!(bar_count, 12189);
    assert_eq!(raw.sections.len(), 57);
    for e in raw.elements.iter().filter(|e| e.kind == 10) {
        assert_eq!(
            raw.sections[&raw.section_assignments[e.id as usize - 1]].kind,
            0
        );
    }
    let restored = restore(&raw, None, None, options(), &|stage| {
        if !stage.contains(" / ")
            || stage.contains(": 1 /")
            || stage.split(" / ").next().unwrap().ends_with('0')
        {
            println!("{stage}");
        }
    })
    .unwrap();
    let mut represented = BTreeSet::<u32>::new();
    let mut members = 0;
    for c in restored
        .contours
        .iter()
        .filter(|c| matches!(c.kind, Kind::Beam | Kind::Column))
    {
        let source = &restored.source.contour_elements[&c.id];
        assert!(!source.is_empty());
        let definition = raw.section_assignments[source[0] as usize - 1];
        assert!(source
            .iter()
            .all(|id| raw.section_assignments[*id as usize - 1] == definition));
        let expected = &raw.sections[&definition];
        let actual = &restored.library.entries[&restored.library.assignments[&c.id]];
        assert!(!actual.name.contains("временная"));
        assert!((actual.width_mm - expected.parameters[2] as f64 * 10.).abs() < 1e-6);
        assert!((actual.material.thickness_mm - expected.parameters[3] as f64 * 10.).abs() < 1e-6);
        assert!((actual.material.e_mpa - expected.parameters[1] as f64 * 0.01).abs() < 1e-6);
        represented.extend(source.iter().copied());
        members += 1;
    }
    assert!(members > 0);
    let report = serde_json::json!({"input_bars":bar_count,"represented_source_bars":represented.len(),"recovered_members":members,"sections":raw.sections.len(),"contours":restored.contours.len()});
    println!("{report}");
    std::fs::write(
        "target/vikt-lir-qa/recovery-report.json",
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
}
