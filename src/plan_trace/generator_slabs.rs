//! Closed CAD regions and explicitly supplied openings for the slab node.
use super::*;
use mini_fem::geo::{
    coordinate_position::CoordPos, dimensions::Dimensions, Area, BooleanOps, Contains, Euclidean,
    Intersects, Length, LineString, Polygon, Relate,
};

fn polygon(path: &DxfGeometry) -> Polygon<f64> {
    Polygon::new(LineString::from(path.points.clone()), vec![])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app() -> App {
        let mut app = App::new_project();
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Второй".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        let path = |name: &str, points| import::Path2 {
            layer: name.into(),
            points,
            closed: true,
            curves: vec![],
            color: crate::plan_trace::source_dxf::Color::Aci(7),
        };
        app.append_dxf(import::Drawing {
            paths: vec![
                path(
                    "Плиты",
                    vec![[0., 0.], [6000., 0.], [6000., 5000.], [0., 5000.]],
                ),
                path(
                    "Отверстия",
                    vec![
                        [1000., 1000.],
                        [2000., 1000.],
                        [2000., 2000.],
                        [1000., 2000.],
                    ],
                ),
            ],
            ..Default::default()
        });
        let mut source = Node::new(1, NodeKind::DxfImport, [0.; 2]);
        source.underlay = Some(app.underlays[0].id);
        let mut outer = Node::new(2, NodeKind::LayerFilter, [0.; 2]);
        outer.layers = Some(BTreeSet::from(["Плиты".into()]));
        let mut hole = Node::new(3, NodeKind::LayerFilter, [0.; 2]);
        hole.layers = Some(BTreeSet::from(["Отверстия".into()]));
        let mut slabs = Node::new(4, NodeKind::Slabs, [0.; 2]);
        slabs.target_floors = BTreeSet::from([1, 2]);
        slabs.z_offset = 150.;
        app.generator.data.nodes = vec![
            source,
            outer,
            hole,
            slabs,
            Node::new(5, NodeKind::Output, [0.; 2]),
        ];
        app.generator.data.edges.clear();
        for (a, b, input) in [(1, 2, 0), (1, 3, 0), (2, 4, 2), (3, 4, 3), (4, 5, 0)] {
            app.generator.data.connect(a, b, input).unwrap();
        }
        app
    }
    #[test]
    fn wind_receiver_parameter_reaches_generated_slabs_but_not_their_openings() {
        let mut app = app();
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.id == 4)
            .unwrap()
            .value
            .receives_wind = true;
        assert_eq!(app.apply_generator().unwrap(), 4);
        assert!(app
            .contours
            .iter()
            .filter(|c| c.kind == Kind::Slab)
            .all(|c| c.placement.receives_wind));
        assert!(app
            .contours
            .iter()
            .filter(|c| c.kind == Kind::Hole)
            .all(|c| !c.placement.receives_wind));
        let ids = app.generator.data.owned.clone();
        app.apply_generator().unwrap();
        assert_eq!(app.generator.data.owned, ids);
    }
    #[test]
    fn cad_slabs_create_parented_openings_on_each_floor_keep_ids_and_apply_atomically() {
        let mut app = app();
        assert_eq!(app.apply_generator().unwrap(), 4);
        let ids = app.generator.data.owned.clone();
        for hole in app.contours.iter().filter(|c| c.kind == Kind::Hole) {
            let slab = app
                .contours
                .iter()
                .find(|c| Some(c.id) == hole.parent)
                .unwrap();
            assert_eq!(slab.kind, Kind::Slab);
            assert_eq!(
                app.building.contour_floors[&slab.id],
                app.building.contour_floors[&hole.id]
            );
            assert!(!app.stiffnesses.assignments.contains_key(&hole.id));
            assert_eq!(hole.placement.slab.offset_mm, 150.);
        }
        app.apply_generator().unwrap();
        assert_eq!(app.generator.data.owned, ids);
        let before = app.contours.clone();
        let underlay::Data::Dxf(d) = &mut app.underlays[0].data else {
            panic!()
        };
        for p in &mut d.paths[1].points {
            p[0] += 8000.;
        }
        assert!(app.apply_generator().unwrap_err().contains("внутри"));
        assert_eq!(app.contours, before);
    }
    #[test]
    fn move_translates_slabs_and_openings_with_stable_ids_and_floors() {
        let mut app = app();
        app.apply_generator().unwrap();
        let original = app.contours.clone();
        let ids = app.generator.data.owned.clone();
        let floors = app.building.contour_floors.clone();
        let section_properties = |app: &App| {
            app.stiffnesses
                .plate_thickness_mm
                .keys()
                .map(|&id| {
                    let section = app.stiffnesses.resolved_entry(id).unwrap();
                    let material = section.material;
                    (
                        id,
                        [
                            section.width_mm,
                            material.thickness_mm,
                            material.e_mpa,
                            material.nu,
                        ],
                    )
                })
                .collect::<BTreeMap<_, _>>()
        };
        let sections = section_properties(&app);

        let graph = &mut app.generator.data;
        graph.edges.retain(|e| e.to != 5);
        let mut first = Node::new(6, NodeKind::Move, [0.; 2]);
        first.value.xyz = [700., -50., 100.];
        let second = Node::new(7, NodeKind::Move, [0.; 2]);
        let mut vector = Node::new(8, NodeKind::Vector, [0.; 2]);
        vector.value.xyz = [300., -200., 50.];
        graph.nodes.extend([
            first,
            second,
            vector,
            Node::new(9, NodeKind::InfoPanel, [0.; 2]),
        ]);
        for (from, to, port) in [(4, 6, 0), (6, 7, 0), (8, 7, 1), (7, 5, 0), (7, 9, 0)] {
            graph.connect(from, to, port).unwrap();
        }
        assert!(graph.connect(7, 4, 2).is_err());
        assert!(graph.connect(2, 6, 0).is_err());
        assert!(graph
            .inspect_input(9, &app.underlays, &app.building)
            .unwrap()
            .summary
            .contains("Объектов: 4"));
        assert_eq!(app.apply_generator().unwrap(), 4);
        assert_eq!(app.generator.data.owned, ids);
        assert_eq!(app.building.contour_floors, floors);
        assert_eq!(section_properties(&app), sections);
        for (after, before) in app.contours.iter().zip(original) {
            assert_eq!(after.parent, before.parent);
            assert_eq!(after.placement.slab.offset_mm, 300.);
            assert_eq!(
                after.points,
                before
                    .points
                    .iter()
                    .map(|p| [p[0] + 1000., p[1] - 250.])
                    .collect::<Vec<_>>()
            );
        }
        app.generator.data.connect(4, 5, 0).unwrap();
        assert_eq!(app.apply_generator().unwrap(), 8);
        assert!(app
            .contours
            .iter()
            .filter(|c| c.kind == Kind::Hole)
            .all(|hole| app
                .contours
                .iter()
                .any(|slab| Some(slab.id) == hole.parent
                    && slab.placement.slab == hole.placement.slab)));
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.id == 4)
            .unwrap()
            .enabled = false;
        assert_eq!(app.apply_generator().unwrap(), 0);
    }
    #[test]
    fn layer_selector_uses_upstream_payload_and_info_accepts_all_source_types_without_applying() {
        let mut app = app();
        assert_eq!(
            app.generator.data.dxf_layers(2, &app.underlays),
            BTreeSet::from(["Плиты".into(), "Отверстия".into()])
        );
        app.generator.data.connect(2, 3, 0).unwrap();
        assert_eq!(
            app.generator.data.dxf_layers(3, &app.underlays),
            BTreeSet::from(["Плиты".into()])
        );
        app.generator
            .data
            .nodes
            .push(Node::new(6, NodeKind::InfoPanel, [0.; 2]));
        app.generator
            .data
            .nodes
            .push(Node::new(7, NodeKind::Grid, [0.; 2]));
        app.generator
            .data
            .nodes
            .push(Node::new(8, NodeKind::Levels, [0.; 2]));
        for source in [1, 2, 7, 8] {
            app.generator.data.connect(source, 6, 0).unwrap();
            let result = app
                .generator
                .data
                .inspect_input(6, &app.underlays, &app.building)
                .unwrap();
            assert!(!result.summary.is_empty());
            assert!(app.contours.is_empty());
        }
        app.generator.data.connect(1, 3, 0).unwrap();
        app.generator.data.connect(5, 6, 0).unwrap();
        let result = app
            .generator
            .data
            .inspect_input(6, &app.underlays, &app.building)
            .unwrap();
        assert!(result.summary.contains("Объектов: 4"));
        assert!(app.contours.is_empty());
        assert!(app.generator.data.connect(6, 4, 2).is_err());
        let saved = serde_json::to_string(&app.generator.data).unwrap();
        let restored: Data = serde_json::from_str(&saved).unwrap();
        restored.validate().unwrap();
    }
    #[test]
    fn outer_port_supplies_closed_outlines_without_openings_or_floor_copies() {
        let mut app = app();
        let graph = &mut app.generator.data;
        let mut wall = Node::new(6, NodeKind::DxfWalls, [0.; 2]);
        wall.target_floors.insert(1);
        graph
            .nodes
            .extend([wall, Node::new(7, NodeKind::InfoPanel, [0.; 2])]);
        assert!(graph.connect_at(4, 1, 5, 0).is_err());
        graph.connect_at(4, 1, 6, 0).unwrap();
        graph.connect_at(4, 1, 7, 0).unwrap();
        graph.connect(6, 5, 0).unwrap();
        let outlines = graph.geometry_output(4, 1, &app.underlays).unwrap();
        assert_eq!(outlines.len(), 1);
        assert!(outlines[0].closed);
        assert!(graph
            .inspect_input(7, &app.underlays, &app.building)
            .unwrap()
            .summary
            .contains("Линий: 1"));
        let draft = graph.evaluate_with(&app.underlays, &app.building).unwrap();
        let wall = draft
            .specs
            .iter()
            .find(|s| s.kind == Kind::Support)
            .unwrap();
        assert_eq!(wall.points, outlines[0].points);
        assert_eq!(draft.specs.len(), 5);

        let grid_graph = Data::default();
        let grid_outline = grid_graph.geometry_output(3, 1, &[]).unwrap();
        let grid_draft = grid_graph.evaluate().unwrap();
        let slab = grid_draft
            .specs
            .iter()
            .find(|s| s.kind == Kind::Slab)
            .unwrap();
        assert_eq!(grid_outline.len(), 1);
        assert_eq!(grid_outline[0].points, slab.points);
    }
    #[test]
    fn cad_slabs_allow_shared_edges_and_vertices_and_reject_positive_overlap() {
        let mut app = app();
        let underlay::Data::Dxf(drawing) = &mut app.underlays[0].data else {
            unreachable!()
        };
        let mut neighbour = drawing.paths[0].clone();
        neighbour.points = vec![
            [6000., 1000.],
            [6000., 4000.],
            [9000., 4000.],
            [9000., 1000.],
        ];
        drawing.paths.push(neighbour.clone());
        neighbour.points = vec![
            [9000., 4000.],
            [10000., 4000.],
            [10000., 5000.],
            [9000., 5000.],
        ];
        drawing.paths.push(neighbour);
        assert_eq!(app.apply_generator().unwrap(), 8);
        let previous = app.contours.clone();
        let underlay::Data::Dxf(drawing) = &mut app.underlays[0].data else {
            unreachable!()
        };
        for p in &mut drawing.paths[2].points {
            p[0] -= 10.;
        }
        assert!(app.apply_generator().unwrap_err().contains("перекрывают"));
        assert_eq!(app.contours, previous);
    }

    #[test]
    fn open_contours_are_rejected_and_openings_input_is_optional() {
        let mut app = app();
        app.generator
            .data
            .edges
            .retain(|e| !(e.to == 4 && e.input == 3));
        assert_eq!(app.apply_generator().unwrap(), 2);
        let before = app.contours.clone();
        let underlay::Data::Dxf(d) = &mut app.underlays[0].data else {
            panic!()
        };
        d.paths[0].closed = false;
        assert!(app.apply_generator().unwrap_err().contains("не замкнута"));
        assert_eq!(app.contours, before);
    }
}
fn closed_paths(mut paths: Vec<DxfGeometry>, label: &str) -> Result<Vec<DxfGeometry>, String> {
    for p in &mut paths {
        if p.points.len() > 1
            && (p.points[0][0] - p.points.last().unwrap()[0])
                .hypot(p.points[0][1] - p.points.last().unwrap()[1])
                < 1e-5
        {
            p.points.pop();
            p.closed = true;
        }
        if !p.closed {
            return Err(format!(
                "{label}: линия {} слоя «{}» не замкнута",
                p.index + 1,
                p.layer
            ));
        }
        if p.points.len() > 4096 {
            return Err(format!("{label}: больше 4096 вершин в области"));
        }
        model::valid(&p.points).map_err(|e| format!("{label}, слой «{}»: {e}", p.layer))?;
    }
    Ok(paths)
}
impl Data {
    pub(super) fn slab_uses_contours(&self, id: u64) -> bool {
        self.input_edge(id, 2).is_some() || self.input_edge(id, 3).is_some()
    }

    pub(super) fn slab_outlines(
        &self,
        n: &Node,
        geometry: impl FnMut(usize) -> Result<Vec<DxfGeometry>, String>,
    ) -> Result<Vec<DxfGeometry>, String> {
        if self.slab_uses_contours(n.id) {
            return Ok(self.slab_plan(n, geometry)?.outers);
        }
        Ok(vec![DxfGeometry {
            block_instance: None,
            source: 0,
            index: 0,
            token: format!("slab:{}", n.id),
            layer: "Внешние контуры".into(),
            points: grid_slab_outline(self.input(n.id, 0)?),
            curves: vec![],
            closed: true,
        }])
    }

    fn slab_plan(
        &self,
        n: &Node,
        mut geometry: impl FnMut(usize) -> Result<Vec<DxfGeometry>, String>,
    ) -> Result<SlabPlan, String> {
        if self.input_edge(n.id, 2).is_none() {
            return Err(format!("Узел {}: подключите вход «Контуры» плиты", n.id));
        }
        let outers = closed_paths(geometry(2)?, "Контуры плит")?;
        if outers.is_empty() {
            return Err(format!("Узел {}: на входе «Контуры» нет областей", n.id));
        }
        let holes = if self.input_edge(n.id, 3).is_some() {
            closed_paths(geometry(3)?, "Отверстия плит")?
        } else {
            vec![]
        };
        let areas = outers.iter().map(polygon).collect::<Vec<_>>();
        for (i, a) in areas.iter().enumerate() {
            for b in &areas[..i] {
                if a.relate(b).get(CoordPos::Inside, CoordPos::Inside) == Dimensions::TwoDimensional
                    && a.intersection(b).0.iter().any(|overlap| {
                        let tolerance = crate::plan_trace::building_mesh::WELD_TOLERANCE_MM;
                        overlap.unsigned_area() > tolerance * Euclidean.length(overlap.exterior())
                    })
                {
                    return Err("Контуры плит перекрывают друг друга".into());
                }
            }
        }
        let mut parents = Vec::new();
        let mut hole_areas: Vec<Polygon<f64>> = Vec::new();
        for hole in &holes {
            let area = polygon(hole);
            let parents_here = areas
                .iter()
                .enumerate()
                .filter(|(_, p)| p.contains(&area) && !p.exterior().intersects(area.exterior()))
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            if parents_here.len() != 1 {
                return Err(format!(
                    "Отверстие {} слоя «{}» должно лежать строго внутри одной плиты",
                    hole.index + 1,
                    hole.layer
                ));
            }
            if hole_areas.iter().any(|p| p.intersects(&area)) {
                return Err("Отверстия пересекаются или вложены друг в друга".into());
            }
            parents.push(parents_here[0]);
            hole_areas.push(area);
        }
        Ok(SlabPlan {
            outers,
            holes,
            parents,
        })
    }

    pub(super) fn slabs_from_contours(
        &self,
        n: &Node,
        underlays: &[underlay::Underlay],
        building: &building::Building,
    ) -> Result<Draft, String> {
        let SlabPlan {
            outers,
            holes,
            parents,
        } = self.slab_plan(n, |port| self.geometry_input(n.id, port, underlays))?;
        let levels = self
            .floor_levels(n, building)?
            .into_iter()
            .enumerate()
            .map(|(i, (key, z, _))| {
                (
                    if n.level_source.is_some() {
                        format!("level{i}")
                    } else {
                        key
                    },
                    z,
                )
            })
            .collect::<Vec<_>>();
        if (outers.len() + holes.len()).saturating_mul(levels.len()) > LIMIT {
            return Err(format!("Генератор ограничен {LIMIT} элементами"));
        }
        let mut draft = Draft::default();
        for (floor_key, base) in levels {
            draft.floors.push(base);
            let key = |p: &DxfGeometry| format!("{}:{floor_key}:slab{}", n.id, p.token);
            let make = |path: &DxfGeometry, kind, parent_key| Spec {
                receives_wind: kind == Kind::Slab && n.value.receives_wind,
                key: if kind == Kind::Slab {
                    key(path)
                } else {
                    format!("{}:{floor_key}:hole{}", n.id, path.token)
                },
                parent_key,
                node: n.id,
                kind,
                points: path.points.clone(),
                curves: path.curves.clone(),
                closed: true,
                floor_z: base,
                z: base + n.z_offset,
                top: base + n.z_offset,
                depth: n.depth,
                width: n.width,
                e: n.e,
                nu: n.nu,
                angle: 0.,
                section_shape: None,
            };
            // Parents must precede openings in the atomic application transaction.
            for path in &outers {
                draft.specs.push(make(path, Kind::Slab, None));
            }
            for (hole, &parent) in holes.iter().zip(&parents) {
                draft
                    .specs
                    .push(make(hole, Kind::Hole, Some(key(&outers[parent]))));
            }
        }
        Ok(draft)
    }
}

struct SlabPlan {
    outers: Vec<DxfGeometry>,
    holes: Vec<DxfGeometry>,
    parents: Vec<usize>,
}
