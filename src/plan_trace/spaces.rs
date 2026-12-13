//! Closed floor-bound spaces, shared type settings and derived area loads.
use super::*;
#[path = "space_loads.rs"]
mod loads;
#[path = "space_types.rs"]
mod types;
#[path = "space_volume.rs"]
mod volume;
pub(super) use types::{AreaLoad, Data, SpaceType, State};

impl App {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn smoke_spaces(&mut self) {
        self.building.enabled = true;
        if !self.contours.iter().any(|c| c.kind == Kind::Space) {
            self.begin(Kind::Space);
            self.choose_tool(Tool::Rectangle);
            self.sketch_click([0., 0.], false);
            self.sketch_click([6000., 4000.], false);
            self.cancel();
        }
        if let Some(c) = self.contours.iter_mut().find(|c| c.kind == Kind::Space) {
            c.name = "Пространство 1".into();
            c.placement.space_type = "Помещение".into();
        }
        let id = self
            .contours
            .iter()
            .find(|c| c.kind == Kind::Space)
            .map(|c| c.id);
        self.select_only(id);
        self.properties.open = true;
        self.fit = true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn smoke_sections(&mut self) {
        for (name, h) in [
            ("Плита 200", 200.),
            ("Плита 220", 220.),
            ("Плита 250", 250.),
            ("Стена 300", 300.),
            ("Стена 400", 400.),
        ] {
            let id = self.stiffnesses.add(
                crate::plan_trace::stiffness::Family::Slab,
                Default::default(),
            );
            let e = self.stiffnesses.entries.get_mut(&id).unwrap();
            e.name = name.into();
            e.material.thickness_mm = h;
        }
    }
    pub(super) fn space_button(&self, ui: &mut egui::Ui, enabled: bool) -> egui::Response {
        let response = ui.add_enabled(
            enabled,
            egui::Button::new("")
                .min_size(egui::Vec2::splat(34.))
                .selected(self.mode == Some(Kind::Space)),
        );
        let r = response.rect.shrink(7.);
        let color = if enabled {
            self.contour_color(Kind::Space)
        } else {
            ui.visuals().weak_text_color()
        };
        let points = vec![
            r.left_bottom(),
            r.left_top(),
            r.right_top(),
            r.right_center(),
            r.center(),
            r.center_bottom(),
        ];
        ui.painter()
            .add(egui::Shape::closed_line(points, Stroke::new(1.8, color)));
        ui.painter()
            .circle_filled(r.center() + egui::vec2(-3., -3.), 2., color);
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use object_properties::{Change, Item};
    fn fixture() -> App {
        let mut app = App::new_project();
        app.begin(Kind::Space);
        app.choose_tool(Tool::Rectangle);
        app.sketch_click([0., 0.], false);
        app.sketch_click([6000., 4000.], false);
        app.cancel();
        app.sync_building_objects();
        app
    }
    #[test]
    fn space_is_closed_independent_of_fe_and_invalid_open_regions_are_rejected() {
        let app = fixture();
        let c = &app.contours[0];
        assert_eq!(c.kind, Kind::Space);
        assert!(c.closed());
        assert!(!c.kind.affects_calculation());
        assert!(!c.is_mesh_input());
        assert_eq!(model::mesh_sources(&app.contours).count(), 0);
        assert_eq!(geometry::area(&c.points).abs(), 24e6);
        let mut invalid = c.clone();
        invalid.support_open = true;
        assert!(model::validate_candidate(&app.contours, &invalid).is_err());
        invalid.support_open = false;
        invalid.points.truncate(2);
        assert!(model::validate_candidate(&app.contours, &invalid).is_err());
    }
    #[test]
    fn type_changes_are_undoable_and_follow_linked_floors_without_clearing_mesh() {
        let mut app = fixture();
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        let id = app.contours[0].id;
        app.replicate_contours_to_floors(&[id], &std::collections::BTreeSet::from([1, 2]))
            .unwrap();
        app.mesh_input = app.contours.clone();
        let before = app.contours.clone();
        app.property_apply(
            &[Item::Contour(id)],
            Change::SpaceType("Помещение".into()),
            egui::Id::unique("space_test"),
        );
        app.sync_building_objects();
        assert!(app
            .contours
            .iter()
            .all(|c| c.placement.space_type == "Помещение"));
        assert!(!app.mesh_input.is_empty());
        app.undo();
        assert_eq!(app.contours, before);
    }
    #[test]
    fn visibility_selection_and_independent_locks_apply_to_space() {
        let mut app = fixture();
        let c = app.contours[0].clone();
        assert!(app.selectable(&c));
        let key = app.spatial_style_key();
        app.drawing_visibility.spaces = false;
        assert!(!app.selectable(&c));
        assert_ne!(key, app.spatial_style_key());
        app.drawing_visibility.spaces = true;
        let i = selection::KINDS
            .iter()
            .position(|k| *k == Kind::Space)
            .unwrap();
        app.selection_filter[i] = false;
        assert!(!app.selectable(&c));
        app.selection_filter[i] = true;
        app.set_kind_lock(Kind::Space, true);
        assert!(app.is_kind_locked(Kind::Space));
        assert!(!app.is_kind_locked(Kind::Slab));
        app.remember_manual_locks();
        app.set_kind_lock(Kind::Space, false);
        app.restore_manual_locks();
        assert!(app.is_kind_locked(Kind::Space));
    }
    #[test]
    fn closed_space_has_3d_lines_even_without_building_mode_and_hidden_space_has_none() {
        let mut app = fixture();
        app.building.enabled = false;
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(500., 500.));
        let projected = vec![(Pos2::new(0., 0.), 0.), (Pos2::new(300., 200.), 0.)];
        let project = |p: [f64; 3]| (Pos2::new((p[0] / 20.) as f32, (p[1] / 20.) as f32), p[2]);
        assert!(!app
            .spatial_source_line_vertices(&project, rect, &projected)
            .is_empty());
        app.drawing_visibility.spaces = false;
        assert!(app
            .spatial_source_line_vertices(&project, rect, &projected)
            .is_empty());
    }
    #[test]
    fn project_roundtrip_preserves_space_and_legacy_selection_filters_enable_it() {
        let mut app = fixture();
        app.contours[0].placement.space_type = "Тестовый тип".into();
        app.contours[0].name = "Пространство А".into();
        app.migrate_space_types();
        let path =
            std::env::temp_dir().join(format!("mini-fem-space-{}.slab.zip", std::process::id()));
        app.write_soil_project(&path).unwrap();
        let mut loaded = App::new_project();
        loaded.load_project_path(path.clone()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(app.contours, loaded.contours);
        #[derive(serde::Deserialize)]
        struct Legacy {
            #[serde(deserialize_with = "selection::read_filter")]
            filter: [bool; 17],
        }
        let old:Legacy=serde_json::from_value(serde_json::json!({"filter":[false,false,false,false,false,false,false,false,false,false,false,false,false,false,false,false]})).unwrap();
        assert!(old.filter[16]);
        assert!(old.filter[..16].iter().all(|v| !*v));
    }
}
