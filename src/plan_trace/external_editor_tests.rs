use super::*;
fn new_contour(id: u64, kind: Kind) -> Contour {
    serde_json::from_value(serde_json::json!({"id":id,"kind":kind,"parent":null,"points":[],"curves":[],"support_open":false,"load":null,"refinement":null})).unwrap()
}

fn app() -> App {
    let mut app = App::new_project();
    app.building.enabled = true;
    app.contours = vec![
        new_contour(1, Kind::Slab),
        new_contour(2, Kind::Support),
        new_contour(3, Kind::Column),
        new_contour(4, Kind::Hole),
    ];
    app.contours[0].points = vec![[0., 0.], [6000., 0.], [6000., 4000.], [0., 4000.]];
    app.contours[1].points = vec![[0., 0.], [6000., 0.]];
    app.contours[1].support_open = true;
    app.contours[2].points = vec![[1000., 1000.]];
    app.contours[2].column_angle = 0.3;
    app.contours[3].parent = Some(1);
    app.contours[3].points = vec![
        [2000., 1000.],
        [3000., 1000.],
        [3000., 2000.],
        [2000., 2000.],
    ];
    app.next_id = 5;
    app.sync_building_objects();
    app.sync_stiffness_sources();
    app
}
fn exported(app: &App) -> Prepared {
    dxf::read(export(app, Scope::Model).unwrap().0.as_bytes()).unwrap()
}

#[test]
fn complete_dxf_roundtrip_is_noop_and_can_be_saved_for_real_cad_qa() {
    let mut app = app();
    let (text, _) = export(&app, Scope::Model).unwrap();
    let p = dxf::read(text.as_bytes()).unwrap();
    assert!(patch(&app, &p).unwrap().replacements.is_empty());
    assert_eq!(app.apply_external_editor(&p).unwrap(), 0);
    assert!(app.history.is_empty());
    assert!(text.contains("RCF_COL_3"));
    assert!(text.contains("1_plate"));
    if let Some(path) = std::env::var_os("FEM_EXTERNAL_DXF_FIXTURE") {
        std::fs::write(path, text).unwrap();
    }
}

#[test]
fn export_format_switches_the_actual_file_for_model_and_selection() {
    use mini_fem_dwg_reader::{read_drawing, Limits, Version};
    let mut app = app();
    let old: Ledger = serde_json::from_str(r#"{"export":"","shapes":{}}"#).unwrap();
    assert_eq!(old.export_format, ExportFormat::Dxf);
    let (bytes, _) = export_file(&app, Scope::Model).unwrap();
    assert_eq!(dxf::read(&bytes).unwrap().shapes.len(), 4);

    app.external_editor.ledger.export_format = ExportFormat::Dwg;
    app.external_editor.ledger.layer_order = LayerOrder::TypeFloor;
    let limits = Limits::default();
    let (bytes, _) = export_file(&app, Scope::Model).unwrap();
    let drawing = read_drawing(&bytes, &limits).unwrap();
    assert_eq!(drawing.version, Version::R2000);
    assert_eq!(drawing.header.units.insunits, 4);
    assert_eq!(drawing.inserts.len(), 1);
    assert!((drawing.inserts[0].rotation - 0.3).abs() < 1e-10);
    assert!(drawing
        .layers
        .values()
        .any(|layer| layer.name.to_utf8().unwrap() == "plate_1"));
    assert!(export_file(&app, Scope::Selection).is_err());
    app.select_ids([2], egui::Modifiers::NONE);
    let (bytes, _) = export_file(&app, Scope::Selection).unwrap();
    let selected = read_drawing(&bytes, &limits).unwrap();
    assert!(selected.inserts.is_empty());
    assert_eq!(selected.polylines.len(), 1);
    assert!(selected
        .layers
        .values()
        .any(|layer| layer.name.to_utf8().unwrap() == "wall_1"));
    app.external_editor.ledger.export_format = ExportFormat::Dxf;
    let (bytes, _) = export_file(&app, Scope::Selection).unwrap();
    assert_eq!(
        dxf::read(&bytes)
            .unwrap()
            .shapes
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [2]
    );
}

#[test]
fn dwg_update_checks_ids_applies_only_changed_geometry_and_undoes_once() {
    let mut app = app();
    let before = app.contours.clone();
    let (text, _) = export(&app, Scope::Model).unwrap();
    let dwg = |s: &str| mini_fem_dwg_reader::write_dwg_from_dxf(s.as_bytes()).unwrap();
    let original = dwg(&text);
    let read = dxf::read_update(&original).unwrap();
    assert_eq!(read.shapes.len(), before.len());
    assert_eq!(app.apply_external_editor(&read).unwrap(), 0);
    assert!(dxf::read_update(&original[..original.len() / 2]).is_err());
    let duplicate = dwg(&text.replace("\"id\":2}", "\"id\":1}"));
    assert!(patch(&app, &dxf::read_update(&duplicate).unwrap()).is_err());
    let other = self::app();
    assert!(patch(&other, &read).is_err());

    // Move only the block insertion, retaining the original manifest and layer.
    let changed = text.replacen(
        "\n10\n1000\n20\n1000\n30\n0\n50\n",
        "\n10\n1350\n20\n1100\n30\n0\n50\n",
        1,
    );
    assert_ne!(changed, text);
    let edited = dxf::read_update(&dwg(&changed)).unwrap();
    assert_eq!(app.apply_external_editor(&edited).unwrap(), 1);
    assert_eq!(app.contours[2].points, [[1350., 1100.]]);
    assert!((app.contours[2].column_angle - 0.3).abs() < 1e-10);
    assert_eq!(app.apply_external_editor(&edited).unwrap(), 0);
    app.undo();
    assert_eq!(app.contours, before);
}

#[test]
fn selected_dxf_roundtrip_updates_wall_and_opening_without_exporting_host() {
    let mut app = app();
    app.external_editor.ledger.export_format = ExportFormat::Dwg;
    assert!(export(&app, Scope::Selection).is_err());
    let original = app.contours.clone();
    app.select_ids([2, 4], egui::Modifiers::NONE);
    let (text, _) = export(&app, Scope::Selection).unwrap();
    let mut p = dxf::read(text.as_bytes()).unwrap();
    assert_eq!(p.shapes.keys().copied().collect::<Vec<_>>(), [2, 4]);
    assert_eq!(
        p.manifest.items.iter().map(|i| i.id).collect::<Vec<_>>(),
        [2, 4]
    );
    assert_eq!(p.manifest.items[1].parent, Some(1));
    assert!(patch(&app, &p).unwrap().replacements.is_empty());
    p.shapes.get_mut(&2).unwrap().vertices[1].point[0] += 250.;
    for vertex in &mut p.shapes.get_mut(&4).unwrap().vertices {
        vertex.point[0] += 300.;
    }
    assert_eq!(app.apply_external_editor(&p).unwrap(), 2);
    assert_eq!(app.external_editor.ledger.export_format, ExportFormat::Dwg);
    assert_eq!(app.contours[0], original[0]);
    assert_eq!(app.contours[2], original[2]);
    assert_eq!(app.contours[1].points[1][0], 6250.);
    assert_eq!(app.contours[3].points[0][0], 2300.);
    assert_eq!(app.apply_external_editor(&p).unwrap(), 0);
    app.undo();
    assert_eq!(app.contours, original);
}

#[test]
fn selected_dxf_respects_selection_filter_and_preserves_linked_floor_updates() {
    let mut app = app();
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Второй".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.replicate_contours_to_floors(&[2], &BTreeSet::from([1, 2]))
        .unwrap();
    app.select_ids([1, 2], egui::Modifiers::NONE);
    let slab_filter = selection::KINDS
        .iter()
        .position(|k| *k == Kind::Slab)
        .unwrap();
    app.selection_filter[slab_filter] = false;
    let (text, _) = export(&app, Scope::Selection).unwrap();
    let mut p = dxf::read(text.as_bytes()).unwrap();
    assert_eq!(p.shapes.keys().copied().collect::<Vec<_>>(), [2]);
    assert_eq!(p.manifest.items.len(), 1);
    p.shapes.get_mut(&2).unwrap().vertices[1].point[0] += 250.;
    assert_eq!(app.apply_external_editor(&p).unwrap(), 2);
    assert_eq!(
        app.contours
            .iter()
            .filter(|c| c.kind == Kind::Support && c.points[1][0] == 6250.)
            .count(),
        2
    );
}

#[test]
fn added_removed_vertices_and_arc_preserve_properties_and_undo() {
    let mut app = app();
    let original = app.contours.clone();
    let mut p = exported(&app);
    let shape = p.shapes.get_mut(&1).unwrap();
    shape.vertices.insert(
        1,
        Vertex {
            point: [3000., -500.],
            bulge: 0.2,
        },
    );
    shape.vertices[0].bulge = 0.15;
    // The hole remains within the final slab.
    assert_eq!(app.apply_external_editor(&p).unwrap(), 1);
    assert_eq!(app.contours[0].id, 1);
    assert!(!app.contours[0].curves.is_empty());
    assert_eq!(app.contours[0].placement, original[0].placement);
    let again = exported(&app);
    assert!(patch(&app, &again).unwrap().replacements.is_empty());
    app.undo();
    assert_eq!(app.contours, original);
}

#[test]
fn dxf_exports_source_slabs_and_rebuilds_derived_openings_after_edit() {
    for legacy in [false, true] {
        let mut app = app();
        let mut cutter = new_contour(5, Kind::Slab);
        cutter.points = vec![[500., 2600.], [1500., 2600.], [1500., 3400.], [500., 3400.]];
        cutter.placement.cut_other_slabs = true;
        app.contours.push(cutter);
        app.next_id = 6;
        app.sync_building_objects();
        app.sync_slab_cuts();
        let original = app.contours.clone();
        let cut = original
            .iter()
            .find(|c| c.placement.cut_source == Some(5))
            .unwrap();
        let mut p = exported(&app);
        assert_eq!(
            p.shapes.keys().copied().collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        assert!(p.manifest.items.iter().all(|i| i.id != cut.id));
        if legacy {
            let mut item = p.manifest.items.iter().find(|i| i.id == 4).unwrap().clone();
            item.id = cut.id;
            item.original = Shape::from_contour(cut).unwrap();
            item.readonly = readonly(cut);
            p.manifest.items.push(item);
            p = dxf::read(dxf::write(&p.manifest).unwrap().as_bytes()).unwrap();
            p.shapes.get_mut(&cut.id).unwrap().vertices[0].point[1] += 50.;
        }

        for v in &mut p.shapes.get_mut(&1).unwrap().vertices {
            if v.point[0] == 0. {
                v.point[0] = 1800.;
            }
        }
        for v in &mut p.shapes.get_mut(&5).unwrap().vertices {
            v.point[0] += 1800.;
        }
        assert_eq!(app.apply_external_editor(&p).unwrap(), 2);
        let refreshed = app.contours.iter().find(|c| c.id == cut.id).unwrap();
        let cutter = app.contours.iter().find(|c| c.id == 5).unwrap();
        assert_eq!(refreshed.points, cutter.points);
        assert_eq!(refreshed.parent, Some(1));
        assert_eq!(refreshed.placement.cut_source, Some(5));
        assert_eq!(app.contours.iter().find(|c| c.id == 4), Some(&original[3]));
        assert_eq!(app.apply_external_editor(&p).unwrap(), 0);
        app.undo();
        assert_eq!(app.contours, original);
    }
}

#[test]
fn column_move_rotation_and_repeated_edit_keep_section_and_ids() {
    let mut app = app();
    let material = app.stiffnesses.clone();
    let mut p = exported(&app);
    let c = p.shapes.get_mut(&3).unwrap();
    c.vertices[0].point = [1500., 1600.];
    c.angle = 0.7;
    assert_eq!(app.apply_external_editor(&p).unwrap(), 1);
    assert_eq!(app.contours[2].points, vec![[1500., 1600.]]);
    assert_eq!(app.stiffnesses, material);
    assert_eq!(app.apply_external_editor(&p).unwrap(), 0);
    p.shapes.get_mut(&3).unwrap().vertices[0].point[0] += 100.;
    assert_eq!(app.apply_external_editor(&p).unwrap(), 1);
    assert_eq!(app.contours[2].id, 3);
}

#[test]
fn geometry_conflicts_foreign_projects_locks_and_invalid_holes_are_atomic() {
    let mut app = app();
    let mut p = exported(&app);
    p.shapes.get_mut(&2).unwrap().vertices[1].point[0] += 100.;
    app.contours[1].points[1][0] += 200.;
    let before = app.contours.clone();
    assert!(app.apply_external_editor(&p).is_err());
    assert_eq!(app.contours, before);
    let mut p = exported(&app);
    p.shapes.get_mut(&2).unwrap().vertices[1].point[0] += 100.;
    app.contours[1].placement.movement_locked = true;
    assert!(app.apply_external_editor(&p).is_err());
    app.contours[1].placement.movement_locked = false;
    p.manifest.project = "foreign".into();
    assert!(app.apply_external_editor(&p).is_err());
    let mut p = exported(&app);
    for v in &mut p.shapes.get_mut(&4).unwrap().vertices {
        v.point[0] += 20000.;
    }
    let before = app.contours.clone();
    assert!(app.apply_external_editor(&p).is_err());
    assert_eq!(app.contours, before);
}

#[test]
fn original_geometry_changes_in_fem_are_not_overwritten_by_unchanged_dxf() {
    let mut app = app();
    let p = exported(&app);
    app.contours[1].points[1][0] = 7000.;
    assert!(patch(&app, &p).unwrap().replacements.is_empty());
}

#[test]
fn update_from_dxf_skips_deleted_fem_objects_and_updates_survivors() {
    for variant in 0..3 {
        let mut app = app();
        let (text, _) = export(&app, Scope::Model).unwrap();
        let tag = serde_json::to_string(&Tag {
            project: app.revit_identity.project_id().into(),
            id: 3,
        })
        .unwrap();
        let key = format!("1001\n{APPID}\n1000\n{tag}");
        assert!(text.contains(&key));
        let text = match variant {
            1 => text.replace(&key, &format!("1001\nOTHER\n1000\n{tag}")),
            2 => text.replacen("0\nINSERT\n", "0\nINSERT\n41\n2\n", 1),
            _ => text,
        };
        let mut p = dxf::read(text.as_bytes()).unwrap();
        p.shapes.get_mut(&2).unwrap().vertices[1].point[0] += 250.;
        match variant {
            0 => {
                p.shapes.get_mut(&3).unwrap().vertices[0].point = [1700., 1400.];
                assert_eq!(patch(&app, &p).unwrap().replacements.len(), 2);
            }
            1 => {
                let review = patch(&app, &p).unwrap();
                assert_eq!(review.skipped_missing_dxf, 1);
                assert_eq!(review.replacements.keys().copied().collect::<Vec<_>>(), [2]);
            }
            _ => assert!(patch(&app, &p).is_err()),
        }
        app.select_only(Some(3));
        app.remove();
        let before = app.contours.clone();
        assert!(before.iter().all(|c| c.id != 3));
        let review = patch(&app, &p).unwrap();
        assert_eq!(review.skipped_deleted, 1);
        assert_eq!(review.replacements.keys().copied().collect::<Vec<_>>(), [2]);
        assert_eq!(app.apply_external_editor(&p).unwrap(), 1);
        assert_eq!(
            app.contours.iter().find(|c| c.id == 2).unwrap().points[1][0],
            6250.
        );
        assert!(app.contours.iter().all(|c| c.id != 3));
        assert_eq!(app.apply_external_editor(&p).unwrap(), 0);
        app.undo();
        assert_eq!(app.contours, before);
    }
}

#[test]
fn linked_floor_geometry_propagates_and_different_edits_are_rejected() {
    let mut app = app();
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Второй".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.replicate_contours_to_floors(&[2], &BTreeSet::from([1, 2]))
        .unwrap();
    let copy = app
        .contours
        .iter()
        .find(|c| c.kind == Kind::Support && c.id != 2)
        .unwrap()
        .id;
    let mut p = exported(&app);
    p.shapes.get_mut(&2).unwrap().vertices[1].point[0] += 250.;
    p.shapes.get_mut(&copy).unwrap().vertices[1].point[0] += 500.;
    let before = app.contours.clone();
    assert!(app.apply_external_editor(&p).is_err());
    assert_eq!(app.contours, before);
    p.shapes.get_mut(&copy).unwrap().vertices[1].point[0] -= 500.;
    assert_eq!(app.apply_external_editor(&p).unwrap(), 2);
    assert!(app
        .contours
        .iter()
        .filter(|c| c.kind == Kind::Support)
        .all(|c| c.points[1][0] == 6250.));
    assert_eq!(app.apply_external_editor(&p).unwrap(), 0);
    p.shapes.get_mut(&2).unwrap().vertices[1].point[0] -= 250.;
    assert_eq!(app.apply_external_editor(&p).unwrap(), 2);
    assert!(app
        .contours
        .iter()
        .filter(|c| c.kind == Kind::Support)
        .all(|c| c.points[1][0] == 6000.));
}

#[test]
fn arc_bulge_roundtrip_preserves_minor_major_and_reversed_arcs() {
    for bulge in [-2., -1., -0.2, 0.2, 1., 2.] {
        let c = new_contour(1, Kind::Support);
        let mut c = Contour {
            points: vec![[0., 0.], [4000., 0.]],
            support_open: true,
            ..c
        };
        let shape = Shape {
            vertices: vec![
                Vertex {
                    point: [0., 0.],
                    bulge,
                },
                Vertex {
                    point: [4000., 0.],
                    bulge: 0.,
                },
            ],
            closed: false,
            angle: 0.,
        };
        c = shape.apply(&c).unwrap();
        assert!(Shape::from_contour(&c).unwrap().same(&shape), "{bulge}");
    }
}

#[test]
fn partial_dxf_updates_remaining_contours_without_deleting_fem_objects() {
    let mut app = app();
    let original = app.contours.clone();
    let (text, _) = export(&app, Scope::Model).unwrap();
    let mut edited = text.clone();
    let insert_start = edited.find("0\nINSERT\n").unwrap();
    let column_tag_end = "\"id\":3}\n";
    let insert_end =
        edited[insert_start..].find(column_tag_end).unwrap() + insert_start + column_tag_end.len();
    edited.replace_range(insert_start..insert_end, "");
    let mut p = dxf::read(edited.as_bytes()).unwrap();
    assert!(!p.shapes.contains_key(&3));
    p.shapes.get_mut(&2).unwrap().vertices[1].point[0] = 6250.;

    let review = patch(&app, &p).unwrap();
    assert_eq!(review.skipped_missing_dxf, 1);
    assert_eq!(review.skipped_deleted, 0);
    assert_eq!(review.replacements.keys().copied().collect::<Vec<_>>(), [2]);
    assert_eq!(app.apply_external_editor(&p).unwrap(), 1);
    assert_eq!(app.contours[2], original[2]);
    assert_eq!(app.contours[1].points[1][0], 6250.);
    assert_eq!(app.apply_external_editor(&p).unwrap(), 0);

    let mut with_column = dxf::read(text.as_bytes()).unwrap();
    with_column.shapes.insert(2, p.shapes[&2].clone());
    with_column.shapes.get_mut(&3).unwrap().vertices[0].point[0] += 200.;
    assert_eq!(app.apply_external_editor(&with_column).unwrap(), 1);
    assert_eq!(app.contours[2].points[0][0], 1200.);
    assert_eq!(app.contours[1].points[1][0], 6250.);
}

#[test]
fn modified_dxf_with_duplicate_or_unknown_ids_or_invalid_geometry_is_rejected() {
    let app = app();
    let (text, _) = export(&app, Scope::Model).unwrap();
    for invalid in [
        text.replace("\"id\":2}", "\"id\":1}"),
        text.replacen("0\nINSERT\n", "0\nINSERT\n41\n2\n", 1),
    ] {
        let p = dxf::read(invalid.as_bytes()).unwrap();
        assert!(patch(&app, &p).is_err());
    }
    assert!(dxf::read(text.replace("\"id\":2}", "\"id\":999999}").as_bytes()).is_err());
    assert!(dxf::read(
        text.replace("$INSUNITS\n70\n4", "$INSUNITS\n70\n6")
            .as_bytes()
    )
    .is_err());
}

#[test]
fn acknowledged_external_edit_survives_project_save_reopen_and_undo() {
    let mut app = app();
    let mut p = exported(&app);
    p.shapes.get_mut(&3).unwrap().vertices[0].point[0] += 100.;
    app.apply_external_editor(&p).unwrap();
    let saved = app.project_snapshot();
    let mut restored = App::default();
    restored
        .apply_project(saved, "external.slab.zip".into())
        .unwrap();
    p.shapes.get_mut(&3).unwrap().vertices[0].point[0] += 200.;
    assert_eq!(restored.apply_external_editor(&p).unwrap(), 1);
    app.undo();
    assert_eq!(app.apply_external_editor(&p).unwrap(), 1);
}

#[test]
fn properties_changed_in_fem_are_preserved_and_dxf_readonly_changes_are_rejected() {
    let mut app = app();
    let mut p = exported(&app);
    app.contours[1].name = "New wall name".into();
    app.contours[1].mesh_size_mm = 125.;
    p.shapes.get_mut(&2).unwrap().vertices[1].point[0] += 100.;
    app.apply_external_editor(&p).unwrap();
    assert_eq!(app.contours[1].name, "New wall name");
    assert_eq!(app.contours[1].mesh_size_mm, 125.);
    p.manifest
        .items
        .iter_mut()
        .find(|i| i.id == 2)
        .unwrap()
        .readonly = Some("Read-only fixture".into());
    p.shapes.get_mut(&2).unwrap().vertices[1].point[0] += 100.;
    assert!(app.apply_external_editor(&p).is_err());
}

#[test]
#[ignore = "requires FEM_EXTERNAL_DXF_REOPEN"]
fn independently_saved_dxf_is_read_without_guessing_entity_ids() {
    let path = std::env::var_os("FEM_EXTERNAL_DXF_REOPEN").expect("set FEM_EXTERNAL_DXF_REOPEN");
    let p = dxf::read_update(&std::fs::read(path).unwrap()).unwrap();
    let mut app = app();
    app.revit_identity =
        serde_json::from_value(serde_json::json!({"project_id":p.manifest.project})).unwrap();
    let expected = std::env::var("FEM_EXTERNAL_DXF_EDITS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    assert_eq!(app.apply_external_editor(&p).unwrap(), expected);
    if expected > 0 {
        assert!(app.contours.iter().any(|c| !c.curves.is_empty()));
    }
}

#[test]
fn coincident_storeys_keep_absolute_xy_in_both_layer_orders_and_read_old_offsets() {
    let mut app = app();
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.replicate_contours_to_floors(&[1, 2, 3], &BTreeSet::from([1, 2]))
        .unwrap();
    for c in &mut app.contours {
        c.translate([123000., -45000.]).unwrap();
    }
    let mut axis = new_contour(100, Kind::Axis);
    axis.points = vec![[120000., -45000.], [130000., -45000.]];
    app.contours.push(axis);
    let original = app.contours.clone();
    for order in [LayerOrder::FloorType, LayerOrder::TypeFloor] {
        app.external_editor.ledger.layer_order = order;
        let p = exported(&app);
        assert!(p.manifest.items.iter().all(|i| i.offset == [0., 0.]));
        assert_eq!(
            p.manifest.items.iter().find(|i| i.id == 1).unwrap().layer,
            if order == LayerOrder::FloorType {
                "1_plate"
            } else {
                "plate_1"
            }
        );
        assert_eq!(
            p.manifest.items.iter().find(|i| i.id == 100).unwrap().layer,
            if order == LayerOrder::FloorType {
                "global_axis"
            } else {
                "axis_global"
            }
        );
        for c in &app.contours {
            assert!(p.shapes[&c.id].same(&Shape::from_contour(c).unwrap()));
        }
        assert!(patch(&app, &p).unwrap().replacements.is_empty());
        let mut legacy = p.manifest.clone();
        for i in &mut legacy.items {
            i.offset = [i.floor as f64 * 20000. - 123000., 45000.];
        }
        let old = dxf::read(dxf::write(&legacy).unwrap().as_bytes()).unwrap();
        assert!(patch(&app, &old).unwrap().replacements.is_empty());
    }
    assert_eq!(app.contours, original);
    app.external_editor.ledger.export_format = ExportFormat::Dwg;
    let snapshot = app.project_snapshot();
    let mut restored = App::default();
    restored
        .apply_project(snapshot, "layers.slab.zip".into())
        .unwrap();
    assert!(restored.external_editor.ledger.layer_order == LayerOrder::TypeFloor);
    assert_eq!(
        restored.external_editor.ledger.export_format,
        ExportFormat::Dwg
    );
}

#[test]
fn layer_names_keep_load_case_and_moment_type() {
    let mut force = new_contour(1, Kind::LoadPoint);
    force.load=Some(serde_json::from_value(serde_json::json!({"case_id":2,"magnitude":{"value":1.,"units":"TonForce"},"closed":false,"direction":"Z","moment":false,"mesh_constraint":false,"additive":false})).unwrap());
    assert_eq!(
        dxf::source_layer(&force, 1, LayerOrder::FloorType),
        "1_point_load_L2"
    );
    force.load.as_mut().unwrap().moment = true;
    assert_eq!(
        dxf::source_layer(&force, 1, LayerOrder::TypeFloor),
        "point_moment_1_L2"
    );
}
