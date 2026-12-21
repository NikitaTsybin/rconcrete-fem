//! Locate a reported source contour / FE without changing the calculation model.
use super::*;
#[path = "scene_diagnostics.rs"]
mod scan;
const REPORT_LIMIT: usize = 1000;
#[derive(Default)]
struct Report {
    issues: Vec<scan::Issue>,
    short_count: usize,
    warning: Option<String>,
}

fn check_segments<'a>(
    segments: impl Iterator<Item = (usize, &'a crate::plan_trace::intersections::Segment)>,
    threshold: f64,
    input: &[Contour],
) -> Report {
    let mut short = segments
        .filter_map(|(number, line)| {
            let [a, b] = line.ends.map(glam::DVec3::from_array);
            let length = a.distance(b);
            (length > 0. && length < threshold).then_some((length, number, line))
        })
        .collect::<Vec<_>>();
    short.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let short_count = short.len();
    let kinds = input
        .iter()
        .map(|c| (c.id, c.kind))
        .collect::<BTreeMap<_, _>>();
    let issues = short
        .into_iter()
        .take(REPORT_LIMIT)
        .map(|(length, number, line)| {
            let owners = line
                .owners
                .iter()
                .map(|id| match kinds.get(id) {
                    Some(kind) => format!("{} {id}", kind.label()),
                    None => format!("Объект {id}"),
                })
                .collect::<Vec<_>>()
                .join(", ");
            let z = (line.ends[0][2] + line.ends[1][2]) * 0.5;
            scan::Issue {
                ids: line.owners.clone(),
                points: line.ends.to_vec(),
                message: format!(
                    "Сегмент пересечения №{number} — {length:.5} мм · {owners} · Z={z:.3} мм"
                ),
            }
        })
        .collect();
    Report {
        issues,
        short_count,
        warning: None,
    }
}

pub(super) struct State {
    open: bool,
    issues: Vec<scan::Issue>,
    rx: Option<mpsc::Receiver<Result<Report, String>>>,
    input: Vec<Contour>,
    heights: BTreeMap<u64, Vec<f64>>,
    message: String,
    gap_mm: f64,
}
impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            issues: vec![],
            rx: None,
            input: vec![],
            heights: BTreeMap::new(),
            message: String::new(),
            gap_mm: 20.,
        }
    }
}

impl State {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }
}

fn number_after(text: &str, marker: &str) -> Option<u64> {
    text.match_indices(marker).find_map(|(i, _)| {
        text[i + marker.len()..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .ok()
    })
}
fn coordinates(text: &str, z: f64) -> Vec<[f64; 3]> {
    text.split("X=")
        .skip(1)
        .filter_map(|part| {
            let (x, rest) = part.split_once(',')?;
            let rest = rest.split_once("Y=")?.1;
            let y = rest
                .chars()
                .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'))
                .collect::<String>();
            let actual_z = rest
                .split_once("Z=")
                .and_then(|(_, value)| {
                    value
                        .chars()
                        .take_while(|c| {
                            c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')
                        })
                        .collect::<String>()
                        .parse::<f64>()
                        .ok()
                })
                .unwrap_or(z);
            Some([x.trim().parse().ok()?, y.parse().ok()?, actual_z])
        })
        .collect()
}
impl App {
    fn warning_target(&self) -> Option<(Vec<[f64; 3]>, Option<u64>)> {
        if self.status.contains("Совпадающие стержни здания:") {
            let points = coordinates(&self.status, 0.);
            if !points.is_empty() {
                let floor = number_after(&self.status, "объект ")
                    .or_else(|| number_after(&self.status, "контур "))
                    .filter(|id| self.contours.iter().any(|c| c.id == *id))
                    .map(|id| self.building.owner(id));
                return Some((points, floor));
            }
        }
        if let Some(id) = ["Объект ", "объект ", "АЖТ ", "Контур ", "контур "]
            .iter()
            .find_map(|prefix| number_after(&self.status, prefix))
        {
            if let Some(c) = self.contours.iter().find(|c| c.id == id) {
                let z = self.source_heights(c)[0];
                return Some((
                    c.points.iter().map(|p| [p[0], p[1], z]).collect(),
                    Some(self.building.owner(id)),
                ));
            }
        }
        if let Some(id) = number_after(&self.status, "КЭ ") {
            if let Some(mesh) = &self.fe_mesh {
                if let Some((i, e)) = mesh.elements.iter().enumerate().find(|(_, e)| e.id == id) {
                    let points = e
                        .nodes
                        .iter()
                        .map(|&n| [mesh.nodes[n].xy[0], mesh.nodes[n].xy[1], mesh.node_z(n)])
                        .collect();
                    let floor = mesh
                        .building
                        .as_ref()
                        .and_then(|d| d.element_slabs.get(i))
                        .map(|id| self.building.owner(*id));
                    return Some((points, floor));
                }
            }
        }
        let z = if self.building.enabled {
            self.building.floor(self.building.active).elevation_mm
        } else {
            0.
        };
        let points = coordinates(&self.status, z);
        (!points.is_empty()).then_some((points, None))
    }
    pub(super) fn open_diagnostics(&mut self, ctx: &egui::Context) {
        self.diagnostics.open = true;
        self.start_diagnostics(ctx);
    }
    fn start_diagnostics(&mut self, ctx: &egui::Context) {
        if self.diagnostics.rx.is_some() {
            return;
        }
        self.sync_stiffness_sources();
        let input = self.contours.clone();
        let heights: BTreeMap<u64, Vec<f64>> = input
            .iter()
            .map(|c| (c.id, self.source_heights(c)))
            .collect();
        let step = self.mesh_size;
        let gap = self.diagnostics.gap_mm;
        // The visible preview may cover only the selection, or be out of date.
        let cached = if !(gap.is_finite() && gap > 0.) {
            Some(Report::default())
        } else if self.full_preview_matches() {
            Some(check_segments(
                self.intersection_segments(true),
                gap,
                &input,
            ))
        } else {
            None
        };
        let rebuild = cached.is_none().then(|| {
            (
                self.building_layout(),
                self.support_height.clone(),
                self.mesh_options.align_joints,
            )
        });
        let rigid_conflicts = self
            .fe_mesh
            .as_ref()
            .and_then(|m| m.building.as_ref())
            .map(|d| d.rigid_alignment.conflicts.clone())
            .unwrap_or_default();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.diagnostics.issues.clear();
        self.diagnostics.input = input.clone();
        self.diagnostics.heights = heights.clone();
        self.diagnostics.rx = Some(rx);
        self.diagnostics.message = "Проверка всей схемы…".into();
        crate::plan_trace::platform::spawn(move || {
            let result = std::panic::catch_unwind(|| {
                let mut issues = rigid_conflicts.into_iter().map(|(column, point)| scan::Issue {
                    ids: vec![column],
                    points: vec![point],
                    message: format!("АЖТ колонны {column}: несколько вариантов привязки у X={:.3}, Y={:.3}, Z={:.3} мм", point[0], point[1], point[2]),
                }).collect::<Vec<_>>();
                issues.extend(scan::find(&input, &heights, step)?);
                issues.truncate(REPORT_LIMIT);
                let mut report = cached.unwrap_or_default();
                if let Some((layout, settings, align)) = rebuild {
                    match intersections_ui::build_preview(&input, layout.as_ref(), &settings, align) {
                        Ok((graph, preview)) => {
                            let lines = intersections_ui::numbered_segments(&graph, preview.as_ref().ok().and_then(Option::as_deref));
                            report = check_segments(lines.map(|(n, _, line)| (n, line)), gap, &input);
                            if let Err(error) = preview {
                                report.warning = Some(format!("Без контуров АЖТ — {error}"));
                            }
                        }
                        Err(error) => report.warning = Some(format!("Пересечения не проверены — {error}")),
                    }
                }
                report.issues.extend(scan::nearby(&input, &heights, step, gap)?);
                report.issues.extend(issues);
                Ok(report)
            })
            .unwrap_or_else(|_| Err("Ошибка проверки геометрии объектов".into()));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub(super) fn diagnostics_window(&mut self, ctx: &egui::Context) {
        let done = self
            .diagnostics
            .rx
            .as_ref()
            .and_then(|rx| match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("Проверка прервана".into())),
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(result) = done {
            self.diagnostics.rx = None;
            match result {
                Ok(report) => {
                    self.diagnostics.message = format!(
                        "Показано {} · Коротких сегментов {}. ПКМ по сообщению — выделить в схеме",
                        report.issues.len(),
                        report.short_count
                    );
                    if let Some(warning) = report.warning {
                        self.diagnostics
                            .message
                            .push_str(&format!("\nПроверка неполная. {warning}"));
                    }
                    self.diagnostics.issues = report.issues;
                }
                Err(e) => self.diagnostics.message = e,
            }
        }
        if !self.diagnostics.open {
            return;
        }
        let mut open = true;
        let mut refresh = false;
        let mut chosen = None;
        egui::Window::new("Диагностика").open(&mut open).default_size(egui::vec2(680.,420.)).show(ctx,|ui|{
            ui.add_enabled_ui(self.diagnostics.rx.is_none(), |ui| {
                ui.horizontal(|ui| {
                    ui.label("Зазор или длина сегмента меньше, мм");
                    ui.add(mini_fem::numeric::drag(&mut self.diagnostics.gap_mm).range(0.0..=10000.).speed(1.));
                });
            });
            ui.horizontal(|ui|{refresh=ui.add_enabled(self.diagnostics.rx.is_none(),egui::Button::new("Проверить заново")).clicked();if self.diagnostics.rx.is_some(){ui.spinner();ctx.request_repaint_after(Duration::from_millis(100));}});
            ui.label(&self.diagnostics.message);
            ui.small("Номера сегментов для всей схемы. Намеренные наложения тоже отображаются. Автоматических изменений нет.");
            egui::ScrollArea::vertical().max_height(560.).show(ui,|ui|{
                for issue in &self.diagnostics.issues{
                    let response=ui.add(egui::Label::new(&issue.message).wrap().sense(egui::Sense::click()));
                    response.context_menu(|ui|{
                        if ui.button("Выделить в схеме").clicked(){chosen=Some(issue.clone());ui.close();}
                    });ui.separator();
                }
            });
            if self.diagnostics.issues.len()>=REPORT_LIMIT{ui.label("Показано до 1000 замечаний каждой группы — короткие сегменты, зазоры и прочие.");}
        });
        self.diagnostics.open = open;
        if refresh {
            self.start_diagnostics(ctx);
        }
        if let Some(issue) = chosen {
            self.focus_issue(issue);
            ctx.request_repaint();
        }
    }
    fn focus_issue(&mut self, issue: scan::Issue) {
        if self.contours != self.diagnostics.input
            || issue.ids.iter().any(|id| {
                self.contours.iter().find(|c| c.id == *id).is_none_or(|c| {
                    self.diagnostics.heights.get(id) != Some(&self.source_heights(c))
                })
            })
        {
            self.diagnostics.message = "Схема изменилась. Нажмите «Проверить заново»".into();
            return;
        }
        if self.building.enabled
            && issue
                .ids
                .iter()
                .map(|&id| self.building.owner(id))
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                > 1
        {
            self.spatial.enabled = true;
        }
        if self.active_floor_only() {
            self.toggle_active_floor_only();
        }
        if let Some(&id) = issue.ids.first() {
            if self.building.enabled {
                self.change_floor(self.building.owner(id));
            }
        }
        for &id in &issue.ids {
            self.view_visibility.contours.remove(&id);
            self.building.hidden_floors.remove(&self.building.owner(id));
            if let Some(c) = self.contours.iter().find(|c| c.id == id) {
                match c.kind {
                    Kind::Slab => {
                        self.drawing_visibility.contours[0] = true;
                        self.selection_filter[0] = true;
                    }
                    Kind::Support => {
                        self.drawing_visibility.contours[2] = true;
                        self.selection_filter[2] = true;
                        self.drawing_visibility.support_storeys = 2;
                    }
                    Kind::Beam => {
                        self.drawing_visibility.beam = true;
                        self.selection_filter[9] = true;
                    }
                    Kind::Column => {
                        self.drawing_visibility.columns = true;
                        self.columns_selectable = true;
                    }
                    _ => {}
                }
            }
        }
        self.view_visibility_changed();
        self.selection_all_floors = true;
        self.select_ids(issue.ids, egui::Modifiers::NONE);
        if !issue.points.is_empty() {
            let lo: [f64; 3] = std::array::from_fn(|a| {
                issue
                    .points
                    .iter()
                    .map(|p| p[a])
                    .fold(f64::INFINITY, f64::min)
            });
            let hi: [f64; 3] = std::array::from_fn(|a| {
                issue
                    .points
                    .iter()
                    .map(|p| p[a])
                    .fold(f64::NEG_INFINITY, f64::max)
            });
            let center = std::array::from_fn(|a| (lo[a] + hi[a]) * 0.5);
            self.camera.center = [center[0], center[1]];
            self.camera.zoom =
                (500. / (hi[0] - lo[0]).max(hi[1] - lo[1]).max(500.)).clamp(1e-8, 1000.);
            self.fit = false;
            self.spatial.focus_warning(
                center,
                (hi[0] - lo[0])
                    .hypot(hi[1] - lo[1])
                    .max(hi[2] - lo[2])
                    .max(700.),
            );
            self.diagnostic_points = issue.points;
        }
    }
    pub(super) fn status_message(&mut self, ui: &mut egui::Ui) {
        let response = ui.add(egui::Label::new(&self.status).wrap());
        response.context_menu(|ui| {
            let target = self.warning_target();
            if ui
                .add_enabled(target.is_some(), egui::Button::new("Найти в схеме"))
                .clicked()
            {
                if let Some((points, floor)) = target {
                    if let Some(floor) = floor {
                        if self.building.enabled {
                            self.change_floor(floor);
                        }
                    }
                    let lo: [f64; 3] = std::array::from_fn(|a| {
                        points.iter().map(|p| p[a]).fold(f64::INFINITY, f64::min)
                    });
                    let hi: [f64; 3] = std::array::from_fn(|a| {
                        points
                            .iter()
                            .map(|p| p[a])
                            .fold(f64::NEG_INFINITY, f64::max)
                    });
                    let center = std::array::from_fn(|a| 0.5 * (lo[a] + hi[a]));
                    self.camera.center = [center[0], center[1]];
                    self.camera.zoom =
                        (500. / (hi[0] - lo[0]).max(hi[1] - lo[1]).max(500.)).clamp(1e-8, 1000.);
                    self.fit = false;
                    self.spatial.focus_warning(
                        center,
                        (hi[0] - lo[0])
                            .hypot(hi[1] - lo[1])
                            .max(hi[2] - lo[2])
                            .max(700.),
                    );
                    self.diagnostic_points = points;
                    ui.ctx().request_repaint();
                }
                ui.close();
            }
        });
    }
    pub(super) fn paint_warning(
        &self,
        painter: &egui::Painter,
        project: impl Fn([f64; 3]) -> Pos2,
    ) {
        if self.diagnostic_points.is_empty() {
            return;
        }
        let p = self
            .diagnostic_points
            .iter()
            .copied()
            .map(project)
            .collect::<Vec<_>>();
        for edge in p.windows(2) {
            painter.line_segment([edge[0], edge[1]], Stroke::new(3., Color32::RED));
        }
        if p.len() > 2 {
            painter.line_segment([p[p.len() - 1], p[0]], Stroke::new(3., Color32::RED));
        }
        for at in p {
            painter.circle_stroke(at, 7., Stroke::new(2., Color32::YELLOW));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run_report(a: &mut App, gap: f64) -> Report {
        a.diagnostics.gap_mm = gap;
        a.start_diagnostics(&egui::Context::default());
        let result = a
            .diagnostics
            .rx
            .take()
            .unwrap()
            .recv_timeout(Duration::from_secs(180))
            .unwrap()
            .unwrap();
        assert_eq!(result.warning, None);
        result
    }

    #[test]
    fn segment_lengths_use_xyz_strict_threshold_and_global_numbers() {
        use crate::plan_trace::intersections::Segment;
        let lines = [20., 0.5, 0., 0.03].map(|z| Segment {
            ends: [[0., 0., 0.], [0., 0., z]],
            owners: vec![4, 7],
        });
        let check = |gap| {
            check_segments(
                lines.iter().enumerate().map(|(i, line)| (i + 1, line)),
                gap,
                &[],
            )
        };
        let report = check(20.);
        assert_eq!(report.short_count, 2);
        assert!(report.issues[0].message.contains("№4"));
        assert_eq!(report.issues[0].points, lines[3].ends);
        assert!(report.issues[1].message.contains("№2"));
        assert_eq!(report.issues[1].ids, [4, 7]);
        assert_eq!(check(0.).short_count, 0);
    }

    #[test]
    fn short_segments_include_hole_cuts_without_running_intersect_or_changing_selection() {
        let mut a = App::default();
        a.contours = serde_json::from_value(serde_json::json!([
            {"kind":"Slab","id":1,"support_open":false,"curves":[],"points":[[0.,0.],[2000.,0.],[2000.,2000.],[0.,2000.]]},
            {"kind":"Hole","id":2,"parent":1,"support_open":false,"curves":[],"points":[[500.5,500.],[1000.,500.],[1000.,1000.],[500.5,1000.]]},
            {"kind":"Beam","id":3,"support_open":true,"curves":[],"points":[[500.,750.],[1500.,750.]]}
        ])).unwrap();
        let original = a.contours.clone();
        a.select_ids(vec![1], egui::Modifiers::NONE);
        let report = run_report(&mut a, 20.);
        assert_eq!(report.short_count, 1);
        assert!(report.issues[0].message.contains("0.50000 мм"));
        assert!(a.is_selected(1) && !a.is_selected(3));
        assert!(a.contours == original && !a.intersections.show);
        assert_eq!(run_report(&mut a, 0.5).short_count, 0);
        a.contours[1].placement.ignore_opening = true;
        assert_eq!(run_report(&mut a, 20.).short_count, 0);
    }

    #[test]
    #[ignore = "requires original Viktorenko archive via MINI_FEM_INTERSECTION_PROJECT"]
    fn viktorenko_short_segment_diagnostics() {
        let mut a = App::default();
        a.load_project_path(
            std::env::var_os("MINI_FEM_INTERSECTION_PROJECT")
                .unwrap()
                .into(),
        )
        .unwrap();
        let start = std::time::Instant::now();
        let report = run_report(&mut a, 20.);
        println!(
            "Full scan {:?}, {} issues, {} short",
            start.elapsed(),
            report.issues.len(),
            report.short_count
        );
        assert_eq!(report.short_count, 52);
        let ctx = egui::Context::default();
        a.start_intersections(&ctx);
        while !a.intersections.current {
            assert!(start.elapsed() < Duration::from_secs(240), "{}", a.status);
            a.poll_intersections(&ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(a.full_preview_matches());
        let start = std::time::Instant::now();
        let cached = run_report(&mut a, 20.);
        println!("Cached scan {:?}", start.elapsed());
        assert_eq!(cached.short_count, 52);
        for (left, right) in report.issues.iter().zip(&cached.issues).take(52) {
            assert_eq!(left.message, right.message);
            assert_eq!(left.points, right.points);
        }
        assert_eq!(run_report(&mut a, 1.).short_count, 48);
        for n in [1982, 10061, 10016] {
            let issue = report
                .issues
                .iter()
                .find(|i| i.message.contains(&format!("№{n} ")))
                .unwrap();
            println!("{}", issue.message);
            let ends = a
                .intersection_segments(true)
                .find(|(i, _)| *i == n)
                .unwrap()
                .1
                .ends;
            a.focus_issue(issue.clone());
            assert_eq!(a.diagnostic_points, ends);
            assert!(issue.ids.iter().all(|&id| a.is_selected(id)));
        }
    }
    #[test]
    fn duplicate_beam_focus_uses_exact_xyz_segment_instead_of_the_whole_contour() {
        let mut a = App::default();
        a.status="Совпадающие стержни здания: балка 4015 (объект 4015, этаж ID 31) и балка 4019 (объект 4019, этаж ID 31). Общий участок: X=77880.000000, Y=60680.000000, Z=38600.000000; X=77880.000000, Y=60670.000000, Z=38600.000000 мм".into();
        let (points, _) = a.warning_target().unwrap();
        assert_eq!(
            points,
            vec![[77880., 60680., 38600.], [77880., 60670., 38600.]]
        );
    }
    #[test]
    fn repeated_node_degenerate_element_remains_locatable_from_message() {
        let mut a = App::default();
        a.status="Проекция нагрузок: Вырожденный КЭ. КЭ 37. Узлы: 28 (X=9350.000000341, Y=16619.999997641); 29 (X=9540.898965423, Y=16619.999999986); 28 (X=9350.000000341, Y=16619.999997641)".into();
        let (p, _) = a.warning_target().unwrap();
        assert_eq!(p.len(), 3);
        assert_eq!(p[0], p[2]);
        assert!((p[1][0] - 9540.898965423).abs() < 1e-8);
    }
}
