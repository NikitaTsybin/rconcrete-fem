//! Touch navigation follows mini's plot/3D gestures, with ownership until release.
use super::*;
#[derive(Clone, Default)]
struct Touches {
    points: BTreeMap<(u64, u64), Pos2>,
    owned: bool,
    allowed: bool,
}
#[derive(Default)]
struct Motion {
    consumed: bool,
    orbit: Vec2,
    pan: Vec2,
    anchor: Option<Pos2>,
    zoom: f64,
}
impl Touches {
    fn frame(&mut self, events: &[egui::Event], start: impl Fn(Pos2) -> bool) -> Motion {
        let previous = self.points.clone();
        let mut consumed = self.owned;
        for event in events {
            match event {
                egui::Event::WindowFocused(false) => {
                    *self = Self::default();
                    return Motion {
                        consumed,
                        ..Default::default()
                    };
                }
                egui::Event::Touch {
                    device_id,
                    id,
                    phase,
                    pos,
                    ..
                } => {
                    let key = (device_id.0, id.0);
                    match phase {
                        egui::TouchPhase::Start => {
                            let here = start(*pos);
                            if self.points.is_empty() {
                                self.owned = here;
                                self.allowed = here;
                            } else if !here {
                                self.allowed = false;
                            }
                            self.points.insert(key, *pos);
                            consumed |= self.owned;
                        }
                        egui::TouchPhase::Move => {
                            if let Some(p) = self.points.get_mut(&key) {
                                *p = *pos;
                            }
                        }
                        egui::TouchPhase::End | egui::TouchPhase::Cancel => {
                            if *phase == egui::TouchPhase::Cancel {
                                self.allowed = false;
                            }
                            self.points.remove(&key);
                        }
                    }
                }
                _ => {}
            }
        }
        let mut motion = Motion {
            consumed,
            zoom: 1.,
            ..Default::default()
        };
        if self.owned && self.allowed && previous.keys().eq(self.points.keys()) {
            match self.points.len() {
                1 => {
                    motion.orbit =
                        *self.points.values().next().unwrap() - *previous.values().next().unwrap();
                }
                2 => {
                    let pair = |points: &BTreeMap<_, Pos2>| {
                        let mut it = points.values();
                        let a = *it.next().unwrap();
                        let b = *it.next().unwrap();
                        (a + (b - a) * 0.5, a.distance(b))
                    };
                    let (old, old_distance) = pair(&previous);
                    let (new, new_distance) = pair(&self.points);
                    motion.pan = new - old;
                    motion.anchor = Some(old);
                    if old_distance > 1. && new_distance > 1. {
                        motion.zoom = (new_distance / old_distance) as f64;
                    }
                }
                _ => {}
            }
        }
        if self.points.is_empty() {
            *self = Self::default();
        }
        motion
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn touch(id: u64, phase: egui::TouchPhase, x: f32, y: f32) -> egui::Event {
        egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(id),
            phase,
            pos: egui::pos2(x, y),
            force: None,
        }
    }
    #[test]
    fn stable_fingers_orbit_pan_and_pinch_without_jumps_on_count_changes() {
        use egui::TouchPhase::*;
        let mut state = Touches::default();
        assert!(
            state
                .frame(&[touch(1, Start, 100., 100.)], |_| true)
                .consumed
        );
        let m = state.frame(&[touch(1, Move, 120., 110.)], |_| true);
        assert_eq!(m.orbit, egui::vec2(20., 10.));
        assert_eq!(
            state.frame(&[touch(2, Start, 220., 110.)], |_| true).orbit,
            Vec2::ZERO
        );
        let m = state.frame(
            &[touch(1, Move, 120., 120.), touch(2, Move, 240., 120.)],
            |_| true,
        );
        assert_eq!(m.orbit, Vec2::ZERO);
        assert_eq!(m.pan, egui::vec2(10., 10.));
        assert_eq!(m.anchor, Some(egui::pos2(170., 110.)));
        assert!((m.zoom - 1.2).abs() < 1e-6);
        assert_eq!(
            state.frame(&[touch(2, End, 240., 120.)], |_| true).orbit,
            Vec2::ZERO
        );
        assert!(state.frame(&[touch(1, End, 120., 120.)], |_| true).consumed);
        assert!(!state.frame(&[], |_| true).consumed);
    }
    #[test]
    fn outside_overlays_cancel_and_focus_loss_do_not_capture_or_leak_a_gesture() {
        use egui::TouchPhase::*;
        let mut state = Touches::default();
        assert!(!state.frame(&[touch(1, Start, 0., 0.)], |_| false).consumed);
        let m = state.frame(&[touch(1, Move, 100., 100.)], |_| true);
        assert!(!m.consumed);
        assert_eq!(m.orbit, Vec2::ZERO);
        state.frame(&[touch(1, End, 100., 100.)], |_| true);
        state.frame(&[touch(1, Start, 100., 100.)], |_| true);
        state.frame(&[touch(2, Start, 0., 0.)], |_| false);
        let m = state.frame(&[touch(1, Move, 200., 200.)], |_| true);
        assert!(m.consumed);
        assert_eq!(m.orbit, Vec2::ZERO);
        assert_eq!(m.pan, Vec2::ZERO);
        assert!(
            state
                .frame(&[egui::Event::WindowFocused(false)], |_| true)
                .consumed
        );
        assert!(state.points.is_empty());
        state.frame(&[touch(1, Start, 100., 100.)], |_| true);
        assert!(
            state
                .frame(&[touch(1, Cancel, 100., 100.)], |_| true)
                .consumed
        );
        assert!(!state.frame(&[], |_| true).consumed);
    }
    #[test]
    fn browser_primary_touch_moves_camera_without_editing_or_release_selection() {
        use egui::TouchPhase::*;
        let ctx = egui::Context::default();
        mobile_view::choose(&ctx, true);
        let mut app = App::new_project();
        app.begin(Kind::Slab);
        app.choose_tool(Tool::Rectangle);
        app.sketch_click([0., 0.], false);
        app.sketch_click([6000., 4000.], false);
        app.cancel();
        let before = app.contours.clone();
        let history = app.history.len();
        let frame = |app: &mut App, events| {
            let _ = crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(390., 844.))),
                    events,
                    ..Default::default()
                },
                |root| {
                    let ctx = &root.ctx().clone();
                    app.prepare_mobile_view(ctx);
                    app.mobile_view_bar(root);
                    egui::CentralPanel::default().show(root, |ui| app.spatial_canvas(ui));
                },
            );
        };
        frame(&mut app, vec![]);
        let yaw = app.spatial.yaw;
        frame(
            &mut app,
            vec![
                egui::Event::PointerButton {
                    pos: egui::pos2(170., 400.),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
                touch(1, Start, 170., 400.),
            ],
        );
        frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(egui::pos2(200., 420.)),
                touch(1, Move, 200., 420.),
            ],
        );
        assert!((app.spatial.yaw - yaw - 0.21).abs() < 1e-8);
        frame(
            &mut app,
            vec![
                egui::Event::PointerButton {
                    pos: egui::pos2(200., 420.),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
                touch(1, End, 200., 420.),
                egui::Event::PointerGone,
            ],
        );
        frame(&mut app, vec![]);
        assert_eq!(app.contours, before);
        assert_eq!(app.history.len(), history);
        assert!(app.selected.is_none());
        assert!(app.selection_start.is_none());
        assert!(app.drag.is_none());
    }
}
impl View {
    pub(super) fn touch_navigation(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: Rect,
        locked: bool,
        orbit_allowed: bool,
    ) -> bool {
        // Layout changes and switching interfaces must not orphan an active gesture.
        let id = egui::Id::unique("fem_spatial_touch_navigation");
        let mut state = ui
            .ctx()
            .data(|d| d.get_temp::<Touches>(id))
            .unwrap_or_default();
        let motion = state.frame(&ui.input(|i| i.events.clone()), |p| {
            rect.contains(p) && ui.ctx().layer_id_at(p) == Some(response.layer_id)
        });
        // Touches can end while another tab, dialog or the 2D canvas is active.
        if !ui.input(|i| i.any_touches()) {
            state = Touches::default();
        }
        ui.ctx().data_mut(|d| d.insert_temp(id, state));
        if motion.consumed && !locked {
            if orbit_allowed {
                self.yaw += motion.orbit.x as f64 * 0.007;
                self.pitch =
                    (self.pitch + motion.orbit.y as f64 * 0.007).rem_euclid(std::f64::consts::TAU);
            }
            if let Some(at) = motion.anchor {
                self.zoom_to(rect, at, (self.zoom * motion.zoom).clamp(0.02, MAX_ZOOM));
            }
            self.pan += motion.pan;
            self.camera_busy_until = ui.input(|i| i.time) + 0.15;
            ui.ctx().request_repaint();
        }
        motion.consumed
    }
}
