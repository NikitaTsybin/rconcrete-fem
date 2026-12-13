use super::*;
fn contour(id: u64, kind: Kind) -> Contour {
    let points = match kind {
        Kind::Column | Kind::PointRestraint | Kind::LoadPoint => vec![[500., 500.]],
        Kind::Support
        | Kind::Beam
        | Kind::Auxiliary
        | Kind::LoadLine
        | Kind::Restraint
        | Kind::RigidLink => vec![[0., 0.], [2000., 0.]],
        _ => vec![[0., 0.], [2000., 0.], [2000., 2000.], [0., 2000.]],
    };
    let mut c: Contour = serde_json::from_value(serde_json::json!({"id":id,"kind":kind,"points":points,"support_open":true,"parent":null,"load":null,"refinement":null,"curves":[]})).unwrap();
    if kind.is_load() {
        c.load = Some(serde_json::from_value(serde_json::json!({"case_id":1,"magnitude":{"value":2.,"units":"TonForce"},"closed":kind==Kind::LoadArea})).unwrap());
    }
    c
}
fn fixture() -> App {
    let mut a = App::default();
    a.building.enabled = true;
    a.building.floors[0].elevation_mm = -3000.;
    a.building.floors[0].name = "Подземный".into();
    for (id, z) in [(2, 0.), (3, 3000.)] {
        a.building.floors.push(building::Floor {
            id,
            name: format!("Этаж {id}"),
            elevation_mm: z,
            height_mm: 3000.,
        });
    }
    a.contours = vec![contour(1, Kind::Slab)];
    a.contours[0].placement.slab = LevelRef {
        anchor: LevelAnchor::Top,
        offset_mm: -500.,
    };
    a.stiffnesses.plate_thickness_mm.insert(1, 240.);
    a.next_id = 100;
    a.sync_building_objects();
    a
}
fn heights(a: &App) -> BTreeMap<u64, Vec<f64>> {
    a.contours
        .iter()
        .map(|c| (c.id, a.source_heights(c)))
        .collect()
}
#[test]
fn depressed_slab_and_mixed_loads_change_owner_not_world_position_or_properties() {
    let mut a = fixture();
    for (i, k) in [
        Kind::LoadPoint,
        Kind::LoadLine,
        Kind::LoadArea,
        Kind::Auxiliary,
        Kind::Beam,
        Kind::Restraint,
        Kind::PointRestraint,
        Kind::Foundation,
    ]
    .into_iter()
    .enumerate()
    {
        let mut c = contour(i as u64 + 2, k);
        c.placement.slab = a.contours[0].placement.slab;
        a.contours.push(c);
    }
    let mut moment = contour(10, Kind::LoadPoint);
    moment.load.as_mut().unwrap().moment = true;
    moment.load.as_mut().unwrap().direction = crate::plan_trace::loads::Direction::Y;
    moment.placement.slab = a.contours[0].placement.slab;
    a.contours.push(moment);
    a.sync_building_objects();
    let before = a.contours.clone();
    let world = heights(&a);
    let owners = a.building.contour_floors.clone();
    let assignments = a.stiffnesses.plate_thickness_mm.clone();
    let ids: Vec<_> = a.contours.iter().map(|c| c.id).collect();
    let depth = a.history.len();
    a.transfer_to_floor(&ids, &[], 2).unwrap();
    assert_eq!(heights(&a), world);
    assert!(a.contours.iter().all(|c| a.building.owner(c.id) == 2
        && c.placement.slab
            == LevelRef {
                anchor: LevelAnchor::Bottom,
                offset_mm: -500.
            }));
    for (old, new) in before.iter().zip(&a.contours) {
        assert_eq!(old.points, new.points);
        assert_eq!(old.curves, new.curves);
        assert_eq!(old.load, new.load);
    }
    assert_eq!(a.stiffnesses.plate_thickness_mm, assignments);
    assert_eq!(a.history.len(), depth + 1);
    a.building.active = 2;
    a.transfer_to_floor(&ids, &[], 2).unwrap();
    assert_eq!(a.history.len(), depth + 1);
    a.press_undo_after_control_release();
    assert_eq!(a.contours, before);
    assert_eq!(a.building.contour_floors, owners);
}
#[test]
fn wall_column_free_beam_and_wall_opening_keep_all_world_heights() {
    let mut a = fixture();
    a.contours = vec![
        contour(1, Kind::Support),
        contour(2, Kind::Column),
        contour(3, Kind::Beam),
    ];
    for c in &mut a.contours[..2] {
        c.placement.bottom.offset_mm = 500.;
        c.placement.top.offset_mm = 2700.;
    }
    a.contours[2].points.push([3000., 1000.]);
    a.contours[2].placement.beam_z_mm = Some(vec![-2500., -500., 1800.]);
    let mut opening = contour(4, Kind::WallOpening);
    opening.points = vec![[200., 0.], [800., 0.]];
    opening.parent = Some(1);
    opening.placement.wall_opening_bottom_mm = 600.;
    opening.placement.wall_opening_height_mm = 1500.;
    a.contours.push(opening);
    a.sync_building_objects();
    let before = a.contours.clone();
    let world = heights(&a);
    let beam = a.source_beam_path(&a.contours[2]);
    a.transfer_to_floor(&[1, 2, 3], &[], 2).unwrap();
    assert_eq!(heights(&a), world);
    assert_eq!(a.source_beam_path(&a.contours[2]), beam);
    for c in &a.contours[..2] {
        assert_eq!(
            c.placement.bottom,
            LevelRef {
                anchor: LevelAnchor::Bottom,
                offset_mm: -2500.
            }
        );
        assert_eq!(
            c.placement.top,
            LevelRef {
                anchor: LevelAnchor::Top,
                offset_mm: -300.
            }
        );
    }
    assert_eq!(a.building.owner(4), 2);
    assert_eq!(a.contours[3].placement.wall_opening_bottom_mm, 600.);
    a.undo();
    assert_eq!(a.contours, before);
}
#[test]
fn nested_slab_and_load_holes_follow_parents_and_cannot_be_orphaned() {
    let mut a = fixture();
    let mut load = contour(2, Kind::LoadArea);
    load.placement.slab = a.contours[0].placement.slab;
    let mut hole = contour(3, Kind::Hole);
    hole.points = vec![[100., 100.], [300., 100.], [300., 300.], [100., 300.]];
    hole.parent = Some(1);
    let mut load_hole = hole.clone();
    load_hole.id = 4;
    load_hole.kind = Kind::LoadHole;
    load_hole.parent = Some(2);
    load_hole.load = load.load.clone();
    a.contours.extend([load, hole, load_hole]);
    a.sync_building_objects();
    let before = a.contours.clone();
    let world = heights(&a);
    let depth = a.history.len();
    assert!(a.transfer_to_floor(&[3], &[], 2).is_err());
    assert_eq!(a.contours, before);
    assert_eq!(a.history.len(), depth);
    a.transfer_to_floor(&[1, 2], &[], 2).unwrap();
    assert_eq!(heights(&a), world);
    assert!(a.contours.iter().all(|c| a.building.owner(c.id) == 2));
    assert_eq!(a.contours[2].parent, Some(1));
    assert_eq!(a.contours[3].parent, Some(2));
    a.undo();
    assert_eq!(a.contours, before);
}
#[test]
fn transferring_group_leader_does_not_move_or_rejoin_other_floor_instances() {
    let mut a = fixture();
    a.replicate_contours_to_floors(&[1], &BTreeSet::from([1, 2, 3]))
        .unwrap();
    let before = a.contours.clone();
    let world = heights(&a);
    let owners = a.building.contour_floors.clone();
    a.transfer_to_floor(&[1], &[], 2).unwrap();
    a.sync_building_objects();
    a.sync_building_objects();
    assert_eq!(heights(&a), world);
    assert_eq!(a.contours[0].placement.floor_group, None);
    assert_eq!(a.contours[1].placement.floor_group, Some(a.contours[1].id));
    assert_eq!(
        a.contours[1].placement.floor_group,
        a.contours[2].placement.floor_group
    );
    let bytes = serde_json::to_vec(&a.project_snapshot()).unwrap();
    let mut restored = App::default();
    restored
        .apply_project(
            serde_json::from_slice(&bytes).unwrap(),
            "floor-transfer.slab.zip".into(),
        )
        .unwrap();
    restored.sync_building_objects();
    assert_eq!(heights(&restored), world);
    a.undo();
    assert_eq!(a.contours, before);
    assert_eq!(a.building.contour_floors, owners);
    a.transfer_to_floor(&[1], &[], 2).unwrap();
    a.building.active = 2;
    let remaining: Vec<_> = a.contours.iter().skip(1).cloned().collect();
    a.replicate_contours_to_floors(&[1], &BTreeSet::from([2, 3]))
        .unwrap();
    assert!(remaining.iter().all(|c| a.contours.contains(c)));
    assert_eq!(a.contours.len(), 4);
}
#[test]
fn errors_are_atomic_and_movement_lock_does_not_prevent_metadata_only_transfer() {
    for case in 0..4 {
        let mut a = fixture();
        match case {
            0 => a.input_locked = true,
            1 => a.set_kind_lock(Kind::Slab, true),
            2 => a.selection_filter[0] = false,
            _ => {}
        }
        let before = a.contours.clone();
        let building = serde_json::to_value(&a.building).unwrap();
        let depth = a.history.len();
        assert!(a
            .transfer_to_floor(&[1], &[], if case == 3 { 999 } else { 2 })
            .is_err());
        assert_eq!(a.contours, before);
        assert_eq!(serde_json::to_value(&a.building).unwrap(), building);
        assert_eq!(a.history.len(), depth);
    }
    let mut a = fixture();
    a.contours[0].placement.movement_locked = true;
    let world = heights(&a);
    a.transfer_to_floor(&[1], &[], 2).unwrap();
    assert!(a.contours[0].placement.movement_locked);
    assert_eq!(heights(&a), world);
    a.undo();
    assert_eq!(a.building.owner(1), 1);
    assert_eq!(heights(&a), world);
}
#[test]
fn mixed_underlay_transfer_and_undo_preserve_world_z_and_xy_transform() {
    use crate::plan_trace::underlay::{Data, Underlay};
    let mut a = fixture();
    a.underlays.push(Underlay {
        id: 17,
        name: "PDF".into(),
        visible: true,
        transparency: 0.,
        scale: 2.,
        scale_y: Some(3.),
        angle_rad: 0.4,
        origin: [100., 200.],
        data: Data::Pdf {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
            size_mm: [210., 297.],
            page: 1,
            source: None,
        },
    });
    a.building.underlay_floors.insert(17, 1);
    a.building.underlay_offsets.insert(17, 2450.);
    a.sync_building_objects();
    let z = a.underlay_z(17);
    let transform = a.underlays[0].transform();
    let before = a.contours.clone();
    let depth = a.history.len();
    a.underlays_locked = true;
    assert!(a.transfer_to_floor(&[1], &[17], 2).is_err());
    assert_eq!(a.contours, before);
    assert_eq!(a.history.len(), depth);
    a.underlays_locked = false;
    a.transfer_to_floor(&[1], &[17], 2).unwrap();
    assert_eq!(a.underlay_z(17), z);
    assert_eq!(a.underlays[0].transform(), transform);
    assert_eq!(a.building.underlay_floors[&17], 2);
    a.undo();
    assert_eq!(a.contours, before);
    assert_eq!(a.underlay_z(17), z);
    assert_eq!(a.building.underlay_floors[&17], 1);
}
#[test]
fn attached_rigid_link_follows_column_ownership_without_moving_wall_or_endpoints() {
    let mut a = fixture();
    a.contours = vec![contour(1, Kind::Support), contour(2, Kind::Column)];
    a.contours[1].points[0] = [1000., 400.];
    a.next_id = 3;
    a.sync_building_objects();
    a.add_bound_rigid_links(1, &[2]).unwrap();
    let before = a.contours.clone();
    let world = heights(&a);
    a.transfer_to_floor(&[2], &[], 2).unwrap();
    a.sync_building_objects();
    assert_eq!(heights(&a), world);
    assert_eq!(a.building.owner(1), 1);
    assert_eq!(a.building.owner(2), 2);
    assert_eq!(a.building.owner(3), 2);
    assert_eq!(a.contours[2].points, before[2].points);
    a.undo();
    a.sync_building_objects();
    assert_eq!(a.contours, before);
}
#[test]
fn nearest_level_has_deterministic_ties_and_transfer_preserves_analytic_curves() {
    assert_eq!(
        nearest_level(1500., [0., 3000.]),
        LevelRef {
            anchor: LevelAnchor::Bottom,
            offset_mm: 1500.
        }
    );
    assert_eq!(
        nearest_level(2900., [0., 3000.]),
        LevelRef {
            anchor: LevelAnchor::Top,
            offset_mm: -100.
        }
    );
    let mut a = fixture();
    a.contours[0].kind = Kind::Auxiliary;
    let curve = Curve::Arc([[0., 0.], [1000., 1000.], [2000., 0.]]);
    a.contours[0].points = curve.sample().unwrap();
    a.contours[0].curves = vec![curve];
    let before = a.contours.clone();
    a.transfer_to_floor(&[1], &[], 2).unwrap();
    assert_eq!(a.contours[0].points, before[0].points);
    assert_eq!(a.contours[0].curves, before[0].curves);
    assert_eq!(a.source_heights(&a.contours[0]), vec![-500.]);
    a.undo();
    assert_eq!(a.contours, before);
}
