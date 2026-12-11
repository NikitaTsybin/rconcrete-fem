use super::*;

pub(super) fn joined_path(
    first: &Contour,
    second: &Contour,
    prepend: bool,
) -> Result<Contour, String> {
    let (left, right) = if prepend {
        (second, first)
    } else {
        (first, second)
    };
    joined_paths(first, [left, right].into_iter())
}

pub(super) fn joined_paths<'a>(
    first: &Contour,
    paths: impl Iterator<Item = &'a Contour> + Clone,
) -> Result<Contour, String> {
    let mut merged = first.clone();
    if paths.clone().all(|c| c.curves.is_empty()) {
        merged.points = paths
            .clone()
            .enumerate()
            .flat_map(|(i, c)| c.points.iter().skip(usize::from(i > 0)).copied())
            .collect();
        if first.is_free_beam() {
            merged.placement.beam_z_mm = Some(
                paths
                    .enumerate()
                    .flat_map(|(i, c)| {
                        c.placement
                            .beam_z_mm
                            .as_ref()
                            .unwrap()
                            .iter()
                            .skip(usize::from(i > 0))
                            .copied()
                    })
                    .collect(),
            );
        }
    } else {
        merged.curves = paths
            .flat_map(|c| {
                if c.curves.is_empty() {
                    contour_reuse::curves(&c.points, false)
                } else {
                    c.curves.clone()
                }
            })
            .collect();
    }
    merged.rebuild()?;
    if merged.points.len() > 4096 || merged.curves.len() > 4096 {
        return Err("Объединённый объект превышает лимит 4096 вершин или сегментов".into());
    }
    Ok(merged)
}

pub(super) fn chain_order(
    ends: impl Iterator<Item = [[f64; 3]; 2]>,
) -> Result<Vec<(usize, bool)>, String> {
    let mut joints = BTreeMap::<_, Vec<(usize, usize)>>::new();
    let mut links = Vec::new();
    for (i, ends) in ends.enumerate() {
        for (side, point) in ends.into_iter().enumerate() {
            let key = point.map(|v| if v == 0. { 0 } else { v.to_bits() });
            joints.entry(key).or_default().push((i, side));
        }
        links.push([None; 2]);
    }
    let mut start = None;
    for joint in joints.values() {
        match joint.as_slice() {
            [end] => {
                start.get_or_insert(*end);
            }
            &[a, b] => {
                links[a.0][a.1] = Some(b);
                links[b.0][b.1] = Some(a);
            }
            _ => return Err("Выделенные контуры образуют разветвление".into()),
        }
    }
    let mut order = Vec::with_capacity(links.len());
    let mut next = start;
    while let Some((i, side)) = next {
        order.push((i, side == 1));
        next = links[i][1 - side];
    }
    if order.len() != links.len() {
        return Err("Конечные вершины должны образовывать одну незамкнутую цепочку".into());
    }
    // Keep the original direction of the contour that retains its identity.
    if order.contains(&(0, true)) {
        order.reverse();
        for (_, reverse) in &mut order {
            *reverse = !*reverse;
        }
    }
    Ok(order)
}

impl App {
    fn contour_merge_selection(&self) -> bool {
        let mut ids = self
            .selection_ids
            .iter()
            .copied()
            .chain(self.selected.filter(|id| !self.selection_ids.contains(id)));
        ids.clone().nth(1).is_some()
            && ids.all(|id| self.view_contour(id).is_some_and(|c| self.selectable(c)))
    }

    fn contour_merge_ready(&self) -> bool {
        !self.input_locked
            && self.mode.is_none()
            && self.drag.is_none()
            && self.arc_placement.is_none()
            && self.clipboard_op.is_none()
            && self.scaling_op.is_none()
            && !self.measurements.active
            && self.contour_merge_selection()
    }

    pub(super) fn contour_merge_controls(&mut self, ui: &mut egui::Ui) {
        if ui
            .add_enabled(self.contour_merge_ready(), egui::Button::new("Объединить объекты"))
            .on_hover_text("Соединить выделенные незамкнутые объекты одного типа в одну цепочку по общим конечным вершинам. Ctrl+Z — отменить.")
            .on_disabled_hover_text("Выделите два или больше объектов и завершите текущее редактирование.")
            .clicked()
        {
            if let Err(error) = self.merge_open_contours() {
                self.status = error;
            }
        }
    }

    fn merge_open_contours(&mut self) -> Result<(), String> {
        self.cad_join_selected()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(id: u64, points: [Point; 2]) -> Contour {
        serde_json::from_value(serde_json::json!({
            "id": id, "kind": "Auxiliary", "points": points, "curves": [],
            "parent": null, "support_open": true, "load": null, "refinement": null
        }))
        .unwrap()
    }

    #[test]
    fn joins_reversed_arc_and_undo_restores_nonactive_floor() {
        let mut app = App::default();
        app.building.enabled = true;
        app.spatial.enabled = true;
        app.selection_all_floors = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        let start = [0., 0.];
        let joint = [1000., 0.];
        let end = [2000., 0.];
        let through = [1500., 400.];
        let mut arc = path(2, [end, joint]);
        arc.curves.push(Curve::Arc([end, through, joint]));
        arc.rebuild().unwrap();
        app.contours = vec![path(1, [start, joint]), arc];
        app.building.contour_floors = BTreeMap::from([(1, 2), (2, 2)]);
        let original = app.contours.clone();
        app.select_ids([1, 2], egui::Modifiers::NONE);
        app.merge_open_contours().unwrap();
        assert_eq!(app.contours.len(), 1);
        let joined = &app.contours[0];
        assert_eq!(joined.id, 1);
        assert_eq!(
            joined.curves,
            [Curve::Line(start, joint), Curve::Arc([joint, through, end])]
        );
        assert_eq!(joined.points.iter().filter(|&&p| p == joint).count(), 1);
        assert_eq!(app.selected, Some(1));
        app.sync_building_objects();
        assert!(!app.building.contour_floors.contains_key(&2));
        app.undo();
        assert_eq!(app.contours, original);
        assert_eq!(app.building.owner(2), 2);
    }

    #[test]
    fn different_line_load_intensities_leave_both_contours_unchanged() {
        use crate::plan_trace::loads::{ForceUnits, LoadData, Magnitude};
        let mut app = App::default();
        app.contours = vec![
            path(1, [[0., 0.], [1000., 0.]]),
            path(2, [[1000., 0.], [1000., 1000.]]),
        ];
        for c in &mut app.contours {
            c.kind = Kind::LoadLine;
            c.load = Some(LoadData {
                direction: Default::default(),
                moment: false,
                additive: false,
                name: format!("Линия {}", c.id),
                mesh_constraint: false,
                case_id: 1,
                magnitude: Magnitude {
                    value: c.id as f64,
                    units: ForceUnits::TonForce,
                },
                closed: false,
            });
        }
        let original = app.contours.clone();
        app.select_ids([1, 2], egui::Modifiers::NONE);
        assert!(app
            .merge_open_contours()
            .unwrap_err()
            .contains("различаются"));
        assert_eq!(app.contours, original);
        assert!(app.history.is_empty());
    }
}
