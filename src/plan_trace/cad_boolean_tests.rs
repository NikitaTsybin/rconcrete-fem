use super::*;
fn rectangle(id: u64, kind: Kind, x: f64, y: f64, w: f64, h: f64) -> Contour {
    serde_json::from_value(serde_json::json!({"id":id,"kind":kind,"support_open":false,"points":[[x,y],[x+w,y],[x+w,y+h],[x,y+h]],"curves":[],"parent":null,"load":null,"refinement":null})).unwrap()
}
fn fixture(kind: Kind) -> App {
    let mut app = App::default();
    app.contours = vec![
        rectangle(1, kind, 0., 0., 1000., 1000.),
        rectangle(2, kind, 500., 0., 1000., 1000.),
    ];
    if kind == Kind::LoadArea {
        for c in &mut app.contours {
            c.load = Some(serde_json::from_value(serde_json::json!({"case_id":1,"closed":true,"magnitude":{"value":2.,"units":"TonForce"}})).unwrap());
        }
    }
    app.next_id = 3;
    app.rebuild_index();
    app
}
fn area(app: &App) -> f64 {
    app.contours
        .iter()
        .filter(|c| matches!(c.kind, Kind::Slab | Kind::LoadArea))
        .map(|c| {
            model::slab_material(
                c,
                app.contours
                    .iter()
                    .filter(|h| h.parent == Some(c.id) && !h.placement.ignore_opening),
            )
            .unsigned_area()
        })
        .sum()
}

#[test]
fn trim_loads_by_slab_perimeter_preserves_properties_holes_and_undo() {
    let mut app = fixture(Kind::LoadArea);
    let mut load = app.contours[0].clone();
    load.points = rectangle(1, Kind::LoadArea, -2000., -2000., 8000., 8000.).points;
    let slab = rectangle(2, Kind::Slab, 0., 0., 4000., 4000.);
    let mut slab_hole = rectangle(3, Kind::Hole, 500., 500., 1000., 1000.);
    slab_hole.parent = Some(slab.id);
    let mut load_hole = rectangle(4, Kind::LoadHole, 2200., 2200., 500., 500.);
    load_hole.parent = Some(load.id);
    load_hole.load = load.load.clone();
    app.contours = vec![load.clone(), slab.clone(), slab_hole.clone(), load_hole];
    app.next_id = 5;
    app.rebuild_index();
    let original = app.contours.clone();
    app.cad_boolean(&[2, 1], BooleanOp::Intersection).unwrap();
    let trimmed = app.contours.iter().find(|c| c.id == 1).unwrap();
    assert_eq!(trimmed.load, load.load);
    assert!(
        polygon(&trimmed.points)
            .xor(&polygon(&slab.points))
            .unsigned_area()
            < 1e-6
    );
    assert_eq!(
        model::load_area_material(&app.contours, trimmed).unsigned_area(),
        15750000.
    );
    assert!(app.contours.contains(&slab) && app.contours.contains(&slab_hole));
    app.undo();
    assert_eq!(app.contours, original);

    load.kind = Kind::LoadLine;
    load.points = vec![
        [6000., 1000.],
        [-2000., 1000.],
        [-2000., 2000.],
        [6000., 2000.],
    ];
    load.load.as_mut().unwrap().closed = false;
    app.contours = vec![load.clone(), slab.clone(), slab_hole];
    app.rebuild_index();
    app.cad_boolean(&[1, 2], BooleanOp::Intersection).unwrap();
    let trimmed = app
        .contours
        .iter()
        .filter(|c| c.kind == Kind::LoadLine)
        .collect::<Vec<_>>();
    assert_eq!(trimmed.len(), 2);
    assert_eq!(trimmed[0].points, [[4000., 1000.], [0., 1000.]]);
    assert_eq!(trimmed[1].points, [[0., 2000.], [4000., 2000.]]);
    assert!(trimmed.iter().all(|c| c.load == load.load));
    assert!(app.contours.contains(&slab));
}
#[test]
fn boolean_truth_table_for_slabs_and_loads_preserves_resultants_and_undo() {
    for kind in [Kind::Slab, Kind::LoadArea] {
        for (op, expected, roots) in [
            (BooleanOp::Union, 1500000., 1),
            (BooleanOp::Intersection, 500000., 1),
            (BooleanOp::Difference, 500000., 1),
            (BooleanOp::Xor, 1000000., 2),
        ] {
            let mut app = fixture(kind);
            if kind == Kind::Slab && op == BooleanOp::Union {
                if let Some(path) = std::env::var_os("FEM_BOOLEAN_EDIT_PROJECT") {
                    app.write_soil_project(std::path::Path::new(&path)).unwrap();
                }
            }
            let before = app.contours.clone();
            let depth = app.history.len();
            app.cad_boolean(&[1, 2], op).unwrap();
            assert!((area(&app) - expected).abs() < 1e-5);
            assert_eq!(
                app.contours.iter().filter(|c| c.kind == kind).count(),
                roots
            );
            if kind == Kind::LoadArea {
                assert!(app
                    .contours
                    .iter()
                    .all(|c| c.load.as_ref().unwrap().magnitude.value == 2.));
            }
            assert_eq!(app.history.len(), depth + 1);
            assert!(app.contours.iter().any(|c| c.id == 1));
            app.undo();
            assert_eq!(app.contours, before);
        }
    }
}
#[test]
fn cutter_creates_real_hole_and_reversing_base_changes_the_difference() {
    for kind in [Kind::Slab, Kind::LoadArea] {
        let mut app = fixture(kind);
        app.contours[1].points = vec![[200., 200.], [800., 200.], [800., 800.], [200., 800.]];
        app.cad_boolean(&[1, 2], BooleanOp::Difference).unwrap();
        assert!((area(&app) - 640000.).abs() < 1e-5);
        let hole = app.contours.iter().find(|c| c.parent == Some(1)).unwrap();
        assert_eq!(
            hole.kind,
            if kind == Kind::Slab {
                Kind::Hole
            } else {
                Kind::LoadHole
            }
        );
        app.undo();
        app.cad_boolean(&[2, 1], BooleanOp::Difference).unwrap();
        assert!(app.contours.is_empty());
        app.undo();
        assert_eq!(app.contours.len(), 2);
    }
}
#[test]
fn union_accounts_for_holes_and_keeps_ignored_openings_inactive() {
    let mut app = fixture(Kind::Slab);
    let mut hole = rectangle(3, Kind::Hole, 100., 100., 200., 200.);
    hole.parent = Some(1);
    let mut inactive = rectangle(4, Kind::Hole, 350., 100., 100., 100.);
    inactive.parent = Some(1);
    inactive.placement.ignore_opening = true;
    app.contours.extend([hole, inactive]);
    app.next_id = 5;
    let before = app.contours.clone();
    app.cad_boolean(&[1, 2], BooleanOp::Union).unwrap();
    assert!((area(&app) - 1460000.).abs() < 1e-5);
    assert_eq!(
        app.contours.iter().filter(|c| c.kind == Kind::Hole).count(),
        2
    );
    assert_eq!(
        app.contours
            .iter()
            .filter(|c| c.placement.ignore_opening)
            .count(),
        1
    );
    assert!(app
        .contours
        .iter()
        .all(|c| c.parent.is_none() || c.parent == Some(1)));
    app.undo();
    assert_eq!(app.contours, before);
}

#[test]
fn union_of_three_areas_fills_only_the_covered_part_of_an_opening() {
    for kind in [Kind::Slab, Kind::LoadArea] {
        let mut app = fixture(kind);
        let mut cover = rectangle(3, kind, 100., 100., 100., 200.);
        cover.points.reverse();
        cover.load = app.contours[0].load.clone();
        let hole_kind = if kind == Kind::Slab {
            Kind::Hole
        } else {
            Kind::LoadHole
        };
        let mut hole = rectangle(4, hole_kind, 100., 100., 200., 200.);
        hole.parent = Some(1);
        hole.load = cover.load.clone();
        app.contours.extend([cover, hole]);
        app.next_id = 5;
        let before = app.contours.clone();

        assert!(app.cad_boolean(&[1, 3, 2], BooleanOp::Difference).is_err());
        app.cad_boolean(&[1, 3, 2], BooleanOp::Union).unwrap();
        assert!((area(&app) - 1480000.).abs() < 1e-5);
        assert_eq!(app.contours.len(), 2);
        assert_eq!(app.contours[0].id, 1);
        assert_eq!(app.contours[0].load, before[0].load);
        assert_eq!(app.contours[1].kind, hole_kind);
        assert_eq!(app.contours[1].parent, Some(1));
        assert_eq!(app.history.len(), 1);
        app.undo();
        assert_eq!(app.contours, before);

        if kind == Kind::LoadArea {
            app.contours[2].load.as_mut().unwrap().magnitude.value = 3.;
            let before = app.contours.clone();
            assert!(app.cad_boolean(&[1, 2, 3], BooleanOp::Union).is_err());
            assert_eq!(app.contours, before);
            assert!(app.history.is_empty());
        }
    }
}

#[test]
fn union_of_four_linked_areas_reuses_assignments_and_keeps_separate_pieces() {
    let mut app = fixture(Kind::Slab);
    app.contours.extend([
        rectangle(3, Kind::Slab, 1450., 0., 300., 1000.),
        rectangle(4, Kind::Slab, 3000., 0., 500., 500.),
    ]);
    app.next_id = 5;
    for c in &app.contours {
        app.stiffnesses.plate_thickness_mm.insert(c.id, 275.);
    }
    app.building.enabled = true;
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.sync_building_objects();
    app.replicate_contours_to_floors(&[1, 2, 3, 4], &std::collections::BTreeSet::from([1, 2]))
        .unwrap();
    app.spatial.enabled = true;
    app.selection_all_floors = true;
    let before = app.contours.clone();
    let assignments = app.stiffnesses.plate_thickness_mm.clone();
    let depth = app.history.len();
    let ids: Vec<_> = before.iter().map(|c| c.id).collect();

    app.cad_boolean(&ids, BooleanOp::Union).unwrap();
    assert_eq!(app.contours.len(), 4);
    assert!((area(&app) - 4000000.).abs() < 1e-5);
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for c in &app.contours {
        assert_eq!(app.stiffnesses.plate_thickness_mm.get(&c.id), Some(&275.));
        groups
            .entry(c.placement.floor_group.unwrap())
            .or_default()
            .push(app.building.owner(c.id));
    }
    assert_eq!(groups.len(), 2);
    for mut floors in groups.into_values() {
        floors.sort_unstable();
        assert_eq!(floors, [1, 2]);
    }
    assert_eq!(app.history.len(), depth + 1);
    app.undo();
    assert_eq!(app.contours, before);
    assert_eq!(app.stiffnesses.plate_thickness_mm, assignments);
}

#[test]
fn boolean_refuses_unequal_loads_locks_dependencies_and_mixed_kinds_atomically() {
    for variant in 0..5 {
        let mut app = fixture(Kind::LoadArea);
        match variant {
            0 => app.contours[1].load.as_mut().unwrap().magnitude.value = 3.,
            1 => app.contours[1].placement.movement_locked = true,
            2 => {
                let mut child = rectangle(3, Kind::Punching, 100., 100., 100., 100.);
                child.parent = Some(1);
                app.contours.push(child);
                app.next_id = 4;
            }
            3 => app.contours[1].kind = Kind::Slab,
            _ => app.contours[1].placement.slab.offset_mm = 100.,
        }
        let before = app.contours.clone();
        assert!(app.cad_boolean(&[1, 2], BooleanOp::Union).is_err());
        assert_eq!(app.contours, before);
        assert!(app.history.is_empty());
    }
    let mut app = fixture(Kind::LoadArea);
    app.contours[1].load.as_mut().unwrap().magnitude.value = 3.;
    app.cad_boolean(&[1, 2], BooleanOp::Difference).unwrap();
    assert_eq!(app.contours[0].load.as_ref().unwrap().magnitude.value, 2.);
}
#[test]
fn disconnected_results_copy_assignments_and_linked_floors_as_one_operation() {
    let mut app = fixture(Kind::Slab);
    for c in &app.contours {
        app.stiffnesses.plate_thickness_mm.insert(c.id, 275.);
    }
    app.building.enabled = true;
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.sync_building_objects();
    app.replicate_contours_to_floors(&[1, 2], &std::collections::BTreeSet::from([1, 2]))
        .unwrap();
    let before = app.contours.clone();
    let assignments = app.stiffnesses.plate_thickness_mm.clone();
    let depth = app.history.len();
    app.cad_boolean(&[1, 2], BooleanOp::Xor).unwrap();
    assert_eq!(app.contours.len(), 4);
    assert_eq!(app.history.len(), depth + 1);
    assert!(app
        .contours
        .iter()
        .all(|c| app.stiffnesses.plate_thickness_mm.get(&c.id) == Some(&275.)));
    let groups: std::collections::BTreeSet<_> = app
        .contours
        .iter()
        .map(|c| c.placement.floor_group.unwrap())
        .collect();
    assert_eq!(groups.len(), 2);
    for group in groups {
        let floors: std::collections::BTreeSet<_> = app
            .contours
            .iter()
            .filter(|c| c.placement.floor_group == Some(group))
            .map(|c| app.building.owner(c.id))
            .collect();
        assert_eq!(floors, std::collections::BTreeSet::from([1, 2]));
    }
    app.undo();
    assert_eq!(app.contours, before);
    assert_eq!(app.stiffnesses.plate_thickness_mm, assignments);
    app.contours
        .iter_mut()
        .find(|c| app.building.owner(c.id) == 2)
        .unwrap()
        .placement
        .movement_locked = true;
    let before = app.contours.clone();
    assert!(app.cad_boolean(&[1, 2], BooleanOp::Union).is_err());
    assert_eq!(app.contours, before);
}
#[test]
fn empty_intersection_is_undoable_and_hidden_inputs_are_never_modified() {
    let mut app = fixture(Kind::Slab);
    app.contours[1]
        .points
        .iter_mut()
        .for_each(|p| p[0] += 2000.);
    let before = app.contours.clone();
    app.cad_boolean(&[1, 2], BooleanOp::Intersection).unwrap();
    assert!(app.contours.is_empty());
    app.undo();
    assert_eq!(app.contours, before);
    app.selection_filter[selection::KINDS
        .iter()
        .position(|k| *k == Kind::Slab)
        .unwrap()] = false;
    assert!(app.cad_boolean(&[1, 2], BooleanOp::Union).is_err());
    assert_eq!(app.contours, before);
}

#[test]
fn linked_holes_keep_parents_groups_and_same_group_selection_is_rejected() {
    let mut app = fixture(Kind::Slab);
    app.contours[1].points = vec![[200., 200.], [800., 200.], [800., 800.], [200., 800.]];
    app.building.enabled = true;
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.sync_building_objects();
    app.replicate_contours_to_floors(&[1, 2], &std::collections::BTreeSet::from([1, 2]))
        .unwrap();
    let before = app.contours.clone();
    app.cad_boolean(&[1, 2], BooleanOp::Difference).unwrap();
    let holes: Vec<_> = app
        .contours
        .iter()
        .filter(|c| c.kind == Kind::Hole)
        .collect();
    assert_eq!(holes.len(), 2);
    assert_eq!(
        holes[0].placement.floor_group,
        holes[1].placement.floor_group
    );
    assert_ne!(holes[0].placement.floor_group, None);
    for hole in holes {
        assert_eq!(
            app.building.owner(hole.id),
            app.building.owner(hole.parent.unwrap())
        );
    }
    app.undo();
    assert_eq!(app.contours, before);
    let other = app
        .contours
        .iter()
        .find(|c| c.id != 1 && c.placement.floor_group == app.contours[0].placement.floor_group)
        .unwrap()
        .id;
    app.spatial.enabled = true;
    app.selection_all_floors = true;
    assert!(app.cad_boolean(&[1, other], BooleanOp::Union).is_err());
    assert_eq!(app.contours, before);
}
