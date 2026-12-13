use super::*;
#[derive(Default)]
pub(super) struct Hover {
    ids: Vec<u64>,
    index: usize,
    pub surface: Option<(Rect, egui::LayerId)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_load_and_slab_can_be_selected_and_deselected_in_both_views() {
        let mut app = App::new_project();
        let mut add_rectangle = |kind| {
            app.begin(kind);
            app.choose_tool(Tool::Rectangle);
            app.sketch_click([50., 50.], false);
            app.sketch_click([350., 350.], false);
            app.contours.last().unwrap().id
        };
        let slab = add_rectangle(Kind::Slab);
        let load = add_rectangle(Kind::LoadArea);
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.));
        let canvas = app.camera.screen([160., 200.], rect);
        app.select_only(None);
        app.update_contour_hover(Some(canvas), rect, false);
        assert_eq!(app.hover_pick.ids, [load, slab]);
        app.select_only(Some(load));
        app.update_contour_hover(Some(canvas), rect, false);
        assert_eq!(app.hover_pick.ids, [slab, load]);
        app.update_contour_hover(Some(canvas), rect, true);
        assert_eq!(app.hover_pick.ids, [load, slab]);
        app.selection_filter[0] = false;
        app.update_contour_hover(Some(canvas), rect, false);
        assert_eq!(app.hover_pick.ids, [load]);
        app.selection_filter[0] = true;

        app.spatial.enabled = true;
        let ctx = egui::Context::default();
        let at = Pos2::new(160., 200.);
        let project = |[x, y, z]: [f64; 3]| (Pos2::new(x as f32, y as f32), z);
        let frame = |app: &mut App, modifiers, events: Vec<egui::Event>| {
            let _ = crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(rect),
                    events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                        .chain(events)
                        .collect(),
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        let (rect, response) = ui.allocate_exact_size(
                            ui.available_size(),
                            egui::Sense::click_and_drag(),
                        );
                        if !app.spatial_edit(ui, &response, rect, &project, &[]) {
                            app.spatial_source_interaction(
                                ui,
                                &response,
                                rect,
                                &project,
                                0.,
                                &[],
                                None,
                            );
                        }
                    });
                },
            );
        };
        let click = |app: &mut App, modifiers| {
            for pressed in [true, false] {
                frame(
                    app,
                    modifiers,
                    vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    }],
                );
            }
        };
        frame(&mut app, egui::Modifiers::NONE, vec![]);
        frame(
            &mut app,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerMoved(at)],
        );
        assert_eq!(app.spatial.hover_ids, [slab, load]);
        click(&mut app, egui::Modifiers::NONE);
        assert!(app.is_selected(slab));
        assert!(!app.is_selected(load));
        click(&mut app, egui::Modifiers::SHIFT);
        assert!(app.is_selected(slab) && app.is_selected(load));
        // Ctrl puts selected objects first even when an unselected candidate is closer.
        app.select_only(Some(load));
        click(&mut app, egui::Modifiers::CTRL);
        assert!(!app.is_selected(load));
    }
}
impl Hover {
    pub(super) fn current(&self) -> Option<u64> {
        self.ids.get(self.index).copied()
    }
}
impl App {
    pub(super) fn selected_vertex_hit(
        &self,
        pointer: Pos2,
        rect: Rect,
        locked: &std::collections::BTreeSet<u64>,
    ) -> bool {
        self.selected
            .and_then(|id| self.contours.iter().find(|c| c.id == id))
            .is_some_and(|c| {
                self.selectable(c)
                    && !locked.contains(&c.id)
                    && self.contour_editable(c.id)
                    && (self
                        .plan_edit_handles(c)
                        .iter()
                        .any(|&p| self.camera.screen(p, rect).distance(pointer) <= 9.)
                        || c.straight_edges().into_iter().any(|(_, a, b)| {
                            self.camera
                                .screen([(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5], rect)
                                .distance(pointer)
                                <= 9.
                        }))
            })
    }
    pub(super) fn paint_selected_contours(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        locked: &std::collections::BTreeSet<u64>,
    ) {
        if self.mode.is_some() {
            return;
        }
        let accent = Color32::from_rgb(100, 225, 255);
        for c in self
            .contours
            .iter()
            .filter(|c| self.is_selected(c.id) && self.selectable(c))
        {
            self.paint_source_contour_outline(
                painter,
                c,
                rect,
                Stroke::new(6_f32, Color32::from_rgba_unmultiplied(15, 25, 35, 220)),
            );
            self.paint_source_contour_outline(painter, c, rect, Stroke::new(3_f32, accent));
            if !locked.contains(&c.id) && self.contour_editable(c.id) {
                for point in self.plan_edit_handles(c) {
                    let at = self.camera.screen(point, rect);
                    painter.rect_filled(
                        Rect::from_center_size(at, Vec2::splat(10.)),
                        0.,
                        Color32::from_rgb(15, 25, 35),
                    );
                    painter.rect_filled(Rect::from_center_size(at, Vec2::splat(6.)), 0., accent);
                }
            }
        }
    }
    fn hover_available(&self) -> bool {
        !self.spatial.enabled
            && self.mode.is_none()
            && self.load_value_edit.is_none()
            && self.drag.is_none()
            && self.underlay_drag.is_none()
            && self.arc_placement.is_none()
            && self.clipboard_op.is_none()
            && self.scaling_op.is_none()
            && !self.measurements.active
            && self.reuse_mode.is_none()
    }
    pub(super) fn selection_pick_priority(&self, id: u64, removing: bool) -> bool {
        self.property_copy.is_none() && (self.is_selected(id) != removing)
    }

    pub(super) fn update_contour_hover(
        &mut self,
        pointer: Option<Pos2>,
        rect: Rect,
        removing: bool,
    ) {
        if self.drag.is_some() {
            return;
        }
        let ids = if self.hover_available() {
            pointer
                .filter(|p| rect.contains(*p))
                .map(|p| {
                    let world = self.camera.world(p, rect);
                    let mut hits = self
                        .contours
                        .iter()
                        .rev()
                        .filter(|c| self.hit_contour(c, world, self.camera.zoom))
                        .collect::<Vec<_>>();
                    hits.sort_by_key(|c| {
                        let kind = draw_order::category(c.kind);
                        let layer = self
                            .draw_order
                            .items
                            .iter()
                            .position(|&v| v == kind)
                            .unwrap_or(usize::MAX);
                        (self.selection_pick_priority(c.id, removing), layer)
                    });
                    hits.into_iter().map(|c| c.id).collect()
                })
                .unwrap_or_default()
        } else {
            vec![]
        };
        if ids != self.hover_pick.ids {
            self.hover_pick.ids = ids;
            self.hover_pick.index = 0;
        }
    }
    pub(super) fn contour_hover_raw_input(
        &mut self,
        ctx: &egui::Context,
        input: &mut egui::RawInput,
    ) {
        if self.cad_edit.operation.is_some() {
            return;
        }
        if self.spatial.enabled {
            // Consume before egui begins focus traversal, not during canvas painting.
            let pointer = input
                .events
                .iter()
                .rev()
                .find_map(|e| match e {
                    egui::Event::PointerMoved(p) => Some(*p),
                    _ => None,
                })
                .or_else(|| ctx.pointer_hover_pos());
            if self.mode.is_none()
                && !ctx.output(|o| o.ime.is_some())
                && self.spatial.hover_ids.len() > 1
                && self.spatial.hover_surface.is_some_and(|(rect, layer)| {
                    pointer.is_some_and(|p| rect.contains(p) && ctx.layer_id_at(p) == Some(layer))
                })
            {
                input.events.retain(|e| {
                    if let egui::Event::Key {
                        key: egui::Key::Tab,
                        pressed,
                        modifiers,
                        ..
                    } = e
                    {
                        if !modifiers.ctrl && !modifiers.alt && !modifiers.command {
                            if *pressed {
                                self.spatial.hover_cycle += if modifiers.shift { -1 } else { 1 };
                            }
                            return false;
                        }
                    }
                    true
                });
            }
            return;
        }
        if !self.hover_available() {
            return;
        }
        let Some((rect, layer)) = self.hover_pick.surface else {
            return;
        };
        let pointer = input
            .events
            .iter()
            .rev()
            .find_map(|e| {
                if let egui::Event::PointerMoved(p) = e {
                    Some(*p)
                } else {
                    None
                }
            })
            .or_else(|| ctx.pointer_hover_pos());
        let Some(p) = pointer.filter(|p| rect.contains(*p) && ctx.layer_id_at(*p) == Some(layer))
        else {
            return;
        };
        if !input.events.iter().any(|e|matches!(e,egui::Event::Key{key:egui::Key::Tab,pressed:true,modifiers,..}if !modifiers.ctrl&&!modifiers.alt&&!modifiers.command)){return;}
        self.update_contour_hover(Some(p), rect, false);
        if self.hover_pick.ids.len() < 2 {
            return;
        }
        input.events.retain(|e| {
            if let egui::Event::Key {
                key: egui::Key::Tab,
                pressed,
                modifiers,
                ..
            } = e
            {
                if !modifiers.ctrl && !modifiers.alt && !modifiers.command {
                    if *pressed {
                        let n = self.hover_pick.ids.len();
                        self.hover_pick.index =
                            (self.hover_pick.index + if modifiers.shift { n - 1 } else { 1 }) % n;
                    }
                    return false;
                }
            }
            true
        });
    }
    pub(super) fn paint_contour_hover(&self, painter: &egui::Painter, rect: Rect) {
        let Some(c) = self
            .hover_pick
            .current()
            .and_then(|id| self.contours.iter().find(|c| c.id == id))
        else {
            return;
        };
        // Visibility may change after hover candidates were computed (sidebar,
        // load case or a cached candidate during a drag). Never paint hidden IDs.
        if !self.hover_available() || !self.selectable(c) {
            return;
        }
        if !(self.show_results
            && (self.selected_result().is_some() || self.punching_view.is_some()))
            && !painter.ctx().input(|i| i.pointer.any_down())
        {
            if let Some(pointer) = painter.ctx().pointer_hover_pos().filter(|p| {
                rect.contains(*p)
                    && self
                        .hover_pick
                        .surface
                        .is_some_and(|(_, layer)| painter.ctx().layer_id_at(*p) == Some(layer))
            }) {
                let _ = pointer;
                egui::Tooltip::always_open(
                    painter.ctx().clone(),
                    painter.layer_id(),
                    egui::Id::unique(("source_2d_object", c.id)),
                    egui::PopupAnchor::Pointer,
                )
                .show(|ui| {
                    ui.label(format!("{} · {}", c.kind.label(), c.id));
                    if let Some(value) = self.schema_hover(c.id) {
                        ui.label(value);
                    }
                    if !c.name.is_empty() {
                        ui.label(&c.name);
                    }
                    if self.building.enabled {
                        let floor = self.building.floor(self.building.owner(c.id));
                        ui.label(format!(
                            "Этаж: {} · Z={} мм",
                            floor.name,
                            self.display_text.number(floor.elevation_mm)
                        ));
                    }
                    if let Some(entry) = self
                        .stiffnesses
                        .assignments
                        .get(&c.id)
                        .and_then(|id| self.stiffnesses.entries.get(id))
                    {
                        ui.label(format!("Сечение · {}", entry.name));
                    } else if let Some(h) = self.stiffnesses.plate_thickness_mm.get(&c.id) {
                        ui.label(format!("Толщина · {h} мм"));
                        if let Some(m) = self
                            .stiffnesses
                            .material_id(c.id)
                            .and_then(|i| self.stiffnesses.elastic.get(&i))
                        {
                            ui.label(&m.name);
                        }
                    }
                    let count = self.hover_pick.ids.len();
                    if count > 1 {
                        ui.weak(format!(
                            "{} / {} · ещё {} · Tab / Shift+Tab",
                            self.hover_pick.index + 1,
                            count,
                            count - 1
                        ));
                    }
                });
            }
        }
        self.paint_source_contour_outline(
            painter,
            c,
            rect,
            Stroke::new(5_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 150)),
        );
        self.paint_source_contour_outline(
            painter,
            c,
            rect,
            Stroke::new(2_f32, self.object_ink(c.id, c.kind)),
        );
    }
}
