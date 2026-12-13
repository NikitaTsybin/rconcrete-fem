use super::*;
use std::collections::{BTreeMap, BTreeSet};

fn fixture(kind: Kind, free: bool) -> App {
    let mut app = App::new_project();
    let mut c: Contour = serde_json::from_value(serde_json::json!({
        "id":1,"kind":kind,"name":"Исходный элемент","points":[[0,0],[3000,0],[3000,4000],[6000,4000]],
        "curves":[],"parent":null,"support_open":true,"load":null,"refinement":null
    })).unwrap();
    c.mesh_size_mm = 350.;
    c.placement.slab = model::LevelRef {
        anchor: model::LevelAnchor::Top,
        offset_mm: -75.,
    };
    c.placement.bottom.offset_mm = 125.;
    c.placement.top.offset_mm = -50.;
    if kind == Kind::Support {
        c.placement.wall_rigid_zones = true;
        c.calculate_effective_length = true;
    } else if kind == Kind::Beam {
        c.column_angle = 0.5;
        c.placement.rigid_yz_mm = [75., -125.];
        if free {
            c.placement.beam_z_mm = Some(vec![0., 1000., 1250., 3000.]);
        }
    } else {
        c.load = Some(crate::plan_trace::loads::LoadData {
            direction: crate::plan_trace::loads::Direction::NormalXoy,
            moment: false,
            additive: true,
            name: "Горизонтальная линейная".into(),
            mesh_constraint: true,
            case_id: 1,
            magnitude: crate::plan_trace::loads::Magnitude {
                value: 1.75,
                units: crate::plan_trace::loads::ForceUnits::KiloNewton,
            },
            closed: false,
        });
    }
    app.contours = vec![c];
    app.next_id = 2;
    app.building.enabled = true;
    app.spatial.enabled = true;
    app.selection_all_floors = true;
    for id in 2..=3 {
        app.building.floors.push(building::Floor {
            id,
            name: format!("Этаж {id}"),
            elevation_mm: (id - 1) as f64 * 3000.,
            height_mm: 3000.,
        });
    }
    if kind != Kind::LoadLine {
        if kind == Kind::Beam {
            app.stiffnesses.assignments.insert(1, 3);
        } else {
            app.stiffnesses.plate_thickness_mm.insert(1, 275.);
        }
        app.sync_stiffness_sources();
        let mut material = app.stiffnesses.elastic.values().next().unwrap().clone();
        material.name = "Особый материал".into();
        material.concrete = None;
        material.primary.e_mpa = 23456.;
        material.alternative.e_mpa = 12345.;
        app.stiffnesses.elastic.insert(80, material);
        app.stiffnesses.designs.insert(
            90,
            crate::plan_trace::stiffness::Design {
                name: "Особое конструирование".into(),
                bar: kind == Kind::Beam,
                settings: Default::default(),
            },
        );
        app.stiffnesses.contour_materials.insert(1, 80);
        app.stiffnesses.contour_designs.insert(1, 90);
    }
    app.sync_building_objects();
    app.sync_stiffness_sources();
    app.rebuild_index();
    app.replicate_contours_to_floors(&[1], &BTreeSet::from([1, 2, 3]))
        .unwrap();
    assert_eq!(app.contours.len(), 3);
    app
}
fn groups(app: &App) -> BTreeMap<u64, Vec<u64>> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for c in &app.contours {
        groups
            .entry(c.placement.floor_group.unwrap())
            .or_default()
            .push(c.id);
    }
    groups
}
fn assert_unique_instances(app: &App, expected: usize) {
    assert_eq!(app.contours.len(), expected);
    assert_eq!(
        app.contours
            .iter()
            .map(|c| c.id)
            .collect::<BTreeSet<_>>()
            .len(),
        expected
    );
    let keys = app
        .contours
        .iter()
        .map(|c| (c.placement.floor_group.unwrap(), app.building.owner(c.id)))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        keys.len(),
        expected,
        "More than one segment instance on a storey"
    );
}

#[test]
fn split_inherits_all_object_properties_assignments_and_three_storeys_without_duplicate_processing()
{
    for (kind, free) in [
        (Kind::Support, false),
        (Kind::Beam, false),
        (Kind::Beam, true),
        (Kind::LoadLine, false),
    ] {
        let mut app = fixture(kind, free);
        let before = app.contours.clone();
        let library = app.stiffnesses.clone();
        let depth = app.history.len();
        // Selecting several instances of the same source must not split it repeatedly.
        app.select_ids(before.iter().map(|c| c.id), egui::Modifiers::NONE);
        app.cad_split_selected().unwrap();
        assert_unique_instances(&app, 9);
        assert_eq!(groups(&app).len(), 3);
        assert_eq!(app.history.len(), depth + 1);
        assert_eq!(app.stiffnesses.entries, library.entries);
        for c in &app.contours {
            let source = before
                .iter()
                .find(|s| app.building.owner(s.id) == app.building.owner(c.id))
                .unwrap();
            let segment = (0..3)
                .find(|&i| c.points == source.points[i..=i + 1])
                .unwrap();
            let mut inherited = source.clone();
            inherited.id = c.id;
            inherited.points = c.points.clone();
            inherited.curves = c.curves.clone();
            inherited.placement.floor_group = c.placement.floor_group;
            if let Some(z) = &source.placement.beam_z_mm {
                inherited.placement.beam_z_mm = Some(z[segment..=segment + 1].to_vec());
            }
            assert_eq!(c, &inherited, "{kind:?}, free={free}");
            if kind != Kind::LoadLine {
                assert_eq!(
                    app.stiffnesses.plate_thickness_mm.get(&c.id),
                    library.plate_thickness_mm.get(&source.id)
                );
                assert_eq!(
                    app.stiffnesses.assignments.get(&c.id),
                    library.assignments.get(&source.id)
                );
                assert_eq!(app.stiffnesses.material_id(c.id), Some(80));
                assert_eq!(app.stiffnesses.design_id(c.id), Some(90));
                assert_eq!(
                    app.stiffnesses.resolved_entry(c.id),
                    library.resolved_entry(source.id)
                );
            }
        }
        for ids in groups(&app).values() {
            assert_eq!(ids.len(), 3);
            assert_eq!(
                app.linked_instance_floors(&[ids[0]]),
                BTreeSet::from([1, 2, 3])
            );
            let shape = &app.contours.iter().find(|c| c.id == ids[0]).unwrap().points;
            assert!(ids.iter().all(|id| &app
                .contours
                .iter()
                .find(|c| c.id == *id)
                .unwrap()
                .points
                == shape));
        }
        app.undo();
        assert_eq!(app.contours, before);
        assert_eq!(app.stiffnesses, library);
    }
}

#[test]
fn split_groups_stay_independent_and_reapplying_storeys_does_not_grow_the_model_after_save_load() {
    for (kind, free) in [
        (Kind::Support, false),
        (Kind::Beam, false),
        (Kind::Beam, true),
        (Kind::LoadLine, false),
    ] {
        let mut app = fixture(kind, free);
        app.select_only(Some(1));
        app.cad_split_selected().unwrap();
        let before = app.contours.clone();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("mini-fem-split-{kind:?}-{free}-{stamp}.slab.zip"));
        app.write_soil_project(&path).unwrap();
        let mut loaded = App::new_project();
        loaded.load_project_path(path.clone()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(loaded.contours, before);
        loaded.spatial.enabled = true;
        loaded.selection_all_floors = true;
        let ids = loaded
            .contours
            .iter()
            .map(|c| c.id)
            .collect::<BTreeSet<_>>();
        let history = loaded.history.len();
        for _ in 0..3 {
            loaded.sync_building_objects();
            for id in &ids {
                assert_eq!(
                    loaded
                        .replicate_contours_to_floors(&[*id], &BTreeSet::from([1, 2, 3]))
                        .unwrap(),
                    0
                );
            }
            assert_unique_instances(&loaded, 9);
            assert_eq!(
                loaded
                    .contours
                    .iter()
                    .map(|c| c.id)
                    .collect::<BTreeSet<_>>(),
                ids
            );
        }
        assert_eq!(loaded.history.len(), history);
        let (&group, members) = groups(&loaded)
            .iter()
            .next()
            .map(|(g, ids)| (g, ids.clone()))
            .unwrap();
        let edited = *members
            .iter()
            .find(|id| loaded.building.owner(**id) == 2)
            .unwrap();
        let unrelated = loaded
            .contours
            .iter()
            .filter(|c| c.placement.floor_group != Some(group))
            .cloned()
            .collect::<Vec<_>>();
        loaded.push_contour_property_undo();
        let c = loaded.contours.iter_mut().find(|c| c.id == edited).unwrap();
        c.name = "Изменён только один сегмент".into();
        c.mesh_size_mm = 450.;
        loaded.sync_building_objects();
        assert!(loaded
            .contours
            .iter()
            .filter(|c| c.placement.floor_group == Some(group))
            .all(|c| c.name == "Изменён только один сегмент" && c.mesh_size_mm == 450.));
        assert_eq!(
            loaded
                .contours
                .iter()
                .filter(|c| c.placement.floor_group != Some(group))
                .cloned()
                .collect::<Vec<_>>(),
            unrelated
        );
        loaded.building.floors.push(building::Floor {
            id: 4,
            name: "Этаж 4".into(),
            elevation_mm: 9000.,
            height_mm: 3000.,
        });
        loaded.sync_building_objects();
        assert_eq!(
            loaded
                .replicate_contours_to_floors(&[edited], &BTreeSet::from([1, 2, 3, 4]))
                .unwrap(),
            1
        );
        assert_unique_instances(&loaded, 10);
        assert_eq!(groups(&loaded)[&group].len(), 4);
        assert!(groups(&loaded)
            .iter()
            .filter(|(g, _)| **g != group)
            .all(|(_, ids)| ids.len() == 3));
        assert_eq!(
            loaded
                .replicate_contours_to_floors(&[edited], &BTreeSet::from([1, 2, 3, 4]))
                .unwrap(),
            0
        );
        assert_unique_instances(&loaded, 10);
    }
}
