//! Explicit source-geometry repair. It never changes levels or merges FE nodes.
use super::*;
use rstar::{RTree, RTreeObject, AABB};
use std::collections::BTreeSet;

const NUM: f64 = 1e-7;

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Options {
    pub tolerance_mm: f64,
    pub angle_deg: f64,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            tolerance_mm: 1.,
            angle_deg: 1.,
        }
    }
}
impl Options {
    pub(super) fn valid(&self) -> bool {
        self.tolerance_mm.is_finite()
            && (0.001..=1000.).contains(&self.tolerance_mm)
            && self.angle_deg.is_finite()
            && (0. ..=5.).contains(&self.angle_deg)
    }
}
#[derive(Default)]
pub(super) struct State {
    pub options: Options,
    preview: Option<Preview>,
}
impl State {
    pub(super) fn with_options(options: Options) -> Self {
        Self {
            options,
            preview: None,
        }
    }
}
struct Preview {
    before: Vec<Contour>,
    after: Vec<Contour>,
    changes: Vec<(u64, String, usize, f64)>,
    tolerance: f64,
    skipped: usize,
    layout: Option<crate::plan_trace::building_mesh::Layout>,
    legacy: [f64; 2],
}
#[derive(Clone)]
struct Boundary {
    id: u64,
    points: Vec<Point>,
    z: [f64; 2],
    closed: bool,
    movable: bool,
    rank: u8,
}
#[derive(Clone)]
struct Edge {
    a: Point,
    b: Point,
    z: [f64; 2],
    order: usize,
}
impl RTreeObject for Edge {
    type Envelope = AABB<[f64; 3]>;
    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(
            [
                self.a[0].min(self.b[0]),
                self.a[1].min(self.b[1]),
                self.z[0] - NUM,
            ],
            [
                self.a[0].max(self.b[0]),
                self.a[1].max(self.b[1]),
                self.z[1] + NUM,
            ],
        )
    }
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn compatible(a: [f64; 2], b: [f64; 2]) -> bool {
    let overlap = a[1].min(b[1]) - a[0].max(b[0]);
    // Walls on consecutive storeys merely touch in Z: do not align their axes.
    if a[1] - a[0] > NUM && b[1] - b[0] > NUM {
        overlap > NUM
    } else {
        overlap >= -NUM
    }
}
fn projection(p: Point, e: &Edge) -> (Point, f64) {
    let d = sub(e.b, e.a);
    let t = dot(sub(p, e.a), d) / dot(d, d);
    ([e.a[0] + t * d[0], e.a[1] + t * d[1]], t)
}
fn query_box(a: Point, b: Point, z: [f64; 2], tol: f64) -> AABB<[f64; 3]> {
    AABB::from_corners(
        [a[0].min(b[0]) - tol, a[1].min(b[1]) - tol, z[0] - NUM],
        [a[0].max(b[0]) + tol, a[1].max(b[1]) + tol, z[1] + NUM],
    )
}
#[derive(Clone)]
struct Constraint {
    edge: Edge,
    extend: bool,
}
impl Constraint {
    fn accepts(&self, p: Point) -> bool {
        let (q, t) = projection(p, &self.edge);
        distance(p, q) <= NUM && (self.extend || (0. ..=1.).contains(&t))
    }
}

fn repair(boundaries: &mut [Boundary], options: &Options) -> Result<(), String> {
    if !options.valid() {
        return Err("Некорректные допуски согласования границ".into());
    }
    let tol = options.tolerance_mm;
    let sine = options.angle_deg.to_radians().sin();
    let mut order = (0..boundaries.len()).collect::<Vec<_>>();
    let longest = |b: &Boundary| {
        b.points
            .windows(2)
            .map(|p| distance(p[0], p[1]))
            .chain(
                (b.closed && b.points.len() > 1)
                    .then(|| distance(b.points[0], *b.points.last().unwrap())),
            )
            .fold(0_f64, f64::max)
    };
    let lengths = boundaries.iter().map(longest).collect::<Vec<_>>();
    order.sort_by(|&i, &j| {
        let (a, b) = (&boundaries[i], &boundaries[j]);
        a.movable
            .cmp(&b.movable)
            .then(a.rank.cmp(&b.rank))
            .then_with(|| lengths[j].total_cmp(&lengths[i]))
            .then(a.id.cmp(&b.id))
    });
    // Only finalized earlier boundaries are references. This makes the result
    // independent of input order and prevents mutually moving reference edges.
    let mut tree = RTree::<Edge>::new();
    let mut edge_order = 0;
    for index in order {
        crate::plan_trace::fem::progress::check_cancel()?;
        let b = &mut boundaries[index];
        if b.movable {
            let mut constraints = vec![Vec::<Constraint>::new(); b.points.len()];
            let count = if b.closed {
                b.points.len()
            } else {
                b.points.len().saturating_sub(1)
            };
            for i in 0..count {
                let j = (i + 1) % b.points.len();
                let [a, c] = [b.points[i], b.points[j]];
                let d = sub(c, a);
                let length = distance(a, c);
                if length <= NUM {
                    continue;
                }
                let mut candidates = tree
                    .locate_in_envelope_intersecting(&query_box(a, c, b.z, tol))
                    .filter(|e| compatible(b.z, e.z))
                    .filter_map(|e| {
                        let v = sub(e.b, e.a);
                        if cross(d, v).abs() > (sine + 1e-12) * length * distance(e.a, e.b) {
                            return None;
                        }
                        let (pa, ta) = projection(a, e);
                        let (pc, tc) = projection(c, e);
                        let deviation = distance(a, pa).max(distance(c, pc));
                        let overlap =
                            (ta.max(tc).min(1.) - ta.min(tc).max(0.)) * distance(e.a, e.b);
                        (deviation <= tol && overlap > tol.max(NUM)).then_some((e, deviation))
                    })
                    .collect::<Vec<_>>();
                candidates.sort_by(|(a, da), (b, db)| da.total_cmp(db).then(a.order.cmp(&b.order)));
                if let Some((e, _)) = candidates.first() {
                    for k in [i, j] {
                        constraints[k].push(Constraint {
                            edge: (*e).clone(),
                            extend: true,
                        });
                    }
                }
            }
            let original_points = b.points.clone();
            for (i, p) in b.points.iter_mut().enumerate() {
                let original = *p;
                let mut incident = Vec::with_capacity(2);
                if i < count {
                    incident.push(sub(
                        original_points[(i + 1) % original_points.len()],
                        original,
                    ));
                }
                if i > 0 || b.closed {
                    incident.push(sub(
                        original,
                        original_points[(i + original_points.len() - 1) % original_points.len()],
                    ));
                }
                let mut nearby = tree
                    .locate_in_envelope_intersecting(&query_box(original, original, b.z, tol))
                    .filter(|e| compatible(b.z, e.z))
                    .filter_map(|e| {
                        let (q, t) = projection(original, e);
                        let q = if t < 0. {
                            e.a
                        } else if t > 1. {
                            e.b
                        } else {
                            q
                        };
                        let dist = distance(original, q);
                        // A nearly parallel edge outside the angular tolerance
                        // must not be flattened through two independent T snaps.
                        let corner = distance(original, e.a).min(distance(original, e.b)) <= tol;
                        let aligned = constraints[i].iter().any(|c| c.edge.order == e.order);
                        let transversal = incident.iter().any(|&d| {
                            let v = sub(e.b, e.a);
                            cross(d, v).abs()
                                > 0.25881904510252074 * d[0].hypot(d[1]) * distance(e.a, e.b)
                        });
                        (dist <= tol && (corner || aligned || transversal)).then_some((e, dist))
                    })
                    .collect::<Vec<_>>();
                nearby.sort_by(|(a, da), (b, db)| da.total_cmp(db).then(a.order.cmp(&b.order)));
                // A real shared reference vertex must stay shared.
                if nearby
                    .iter()
                    .any(|(e, _)| distance(original, e.a).min(distance(original, e.b)) <= NUM)
                {
                    continue;
                }
                for (e, _) in nearby.into_iter().take(32) {
                    if !constraints[i].iter().any(|c| c.edge.order == e.order) {
                        constraints[i].push(Constraint {
                            edge: e.clone(),
                            extend: false,
                        });
                    }
                }
                let cs = &constraints[i];
                if cs.is_empty() {
                    continue;
                }
                let mut proposals = vec![original];
                for c in cs {
                    proposals.push(projection(original, &c.edge).0);
                    proposals.extend([c.edge.a, c.edge.b]);
                }
                for (j, a) in cs.iter().enumerate() {
                    let u = sub(a.edge.b, a.edge.a);
                    for b in &cs[j + 1..] {
                        let v = sub(b.edge.b, b.edge.a);
                        let det = cross(u, v);
                        if det.abs()
                            <= 1e-10 * distance(a.edge.a, a.edge.b) * distance(b.edge.a, b.edge.b)
                        {
                            continue;
                        }
                        let t = cross(sub(b.edge.a, a.edge.a), v) / det;
                        proposals.push([a.edge.a[0] + t * u[0], a.edge.a[1] + t * u[1]]);
                    }
                }
                let exact = cs
                    .iter()
                    .filter(|c| c.accepts(original))
                    .collect::<Vec<_>>();
                let mut best = (original, 0_usize, false, f64::INFINITY);
                for q in proposals {
                    let shift = distance(original, q);
                    if !shift.is_finite()
                        || shift > tol + NUM
                        || exact.iter().any(|c| !c.accepts(q))
                    {
                        continue;
                    }
                    let score = cs.iter().filter(|c| c.accepts(q)).count();
                    let vertex = cs
                        .iter()
                        .any(|c| distance(q, c.edge.a).min(distance(q, c.edge.b)) <= NUM);
                    if score > best.1
                        || score == best.1
                            && (vertex > best.2 || vertex == best.2 && shift < best.3)
                    {
                        best = (q, score, vertex, shift);
                    }
                }
                if best.1 > 0 && distance(original, best.0) > NUM {
                    *p = best.0;
                }
            }
        }
        let count = if b.closed {
            b.points.len()
        } else {
            b.points.len().saturating_sub(1)
        };
        for i in 0..count {
            let [a, c] = [b.points[i], b.points[(i + 1) % b.points.len()]];
            if distance(a, c) > NUM {
                tree.insert(Edge {
                    a,
                    b: c,
                    z: b.z,
                    order: edge_order,
                });
                edge_order += 1;
            }
        }
    }
    Ok(())
}

fn rank(c: &Contour) -> Option<u8> {
    match c.kind {
        Kind::Slab => Some(0),
        Kind::Support => Some(1),
        Kind::Beam if !c.is_free_beam() => Some(2),
        Kind::Restraint => Some(2),
        Kind::LoadLine | Kind::LoadArea if c.load.as_ref().is_some_and(|l| l.mesh_constraint) => {
            Some(3)
        }
        Kind::Triangulation => Some(4),
        _ => None,
    }
}
fn set_points(c: &mut Contour, points: &[Point]) -> Result<(), String> {
    let map = c
        .points
        .iter()
        .zip(points)
        .map(|(a, &b)| (a.map(f64::to_bits), b))
        .collect::<BTreeMap<_, _>>();
    for curve in &mut c.curves {
        curve.map(|p| {
            if let Some(&q) = map.get(&p.map(f64::to_bits)) {
                *p = q;
            }
        });
    }
    c.points = points.to_vec();
    c.rebuild()
}

impl App {
    fn boundary_alignment_ready(&self) -> bool {
        !self.input_locked
            && self.mesh_job.is_none()
            && self.mode.is_none()
            && self.drag.is_none()
            && self.arc_placement.is_none()
            && self.clipboard_op.is_none()
            && self.scaling_op.is_none()
            && !self.measurements.active
            && !self.contours.is_empty()
    }
    pub(super) fn boundary_alignment_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Допуск границ");
            ui.add(egui::DragValue::new(&mut self.boundary_alignment.options.tolerance_mm).range(0.001..=1000.).speed(0.1).suffix(" мм"));
            ui.add(egui::DragValue::new(&mut self.boundary_alignment.options.angle_deg).range(0. ..=5.).speed(0.1).suffix("°"))
                .on_hover_text("Максимальный угол между почти совпадающими рёбрами");
            if ui.add_enabled(self.boundary_alignment_ready(), egui::Button::new("Согласовать границы"))
                .on_hover_text("Предварительный просмотр привязки близких прямых границ и вершин к рёбрам. Выделенные объекты, иначе видимые объекты текущего вида. Заблокированные и невыделенные объекты — ориентиры. Z сохраняется; связанные этажи изменяются вместе. Ctrl+Z — отмена.")
                .clicked() {
                match self.prepare_boundary_alignment() {
                    Ok(preview) if preview.changes.is_empty() => self.status = format!("Изменений границ нет. Пропущено кривых/параметрических объектов: {}", preview.skipped),
                    Ok(preview) => self.boundary_alignment.preview = Some(preview),
                    Err(error) => self.status = error,
                }
            }
        });
    }
    fn prepare_boundary_alignment(&mut self) -> Result<Preview, String> {
        if !self.boundary_alignment_ready() {
            return Err("Завершите текущую операцию и снимите блокировку исходных данных".into());
        }
        self.sync_building_objects();
        let options = self.boundary_alignment.options.clone();
        let mut locked = self.movement_locked_contours();
        locked.extend(
            self.contours
                .iter()
                .filter(|c| self.is_kind_locked(c.kind))
                .map(|c| c.id),
        );
        let locked_groups = self
            .contours
            .iter()
            .filter(|c| locked.contains(&c.id))
            .filter_map(|c| c.placement.floor_group)
            .collect::<BTreeSet<_>>();
        locked.extend(
            self.contours
                .iter()
                .filter(|c| {
                    c.placement
                        .floor_group
                        .is_some_and(|g| locked_groups.contains(&g))
                })
                .map(|c| c.id),
        );
        let mut group_sources = BTreeSet::new();
        let mut skipped = 0;
        let mut boundaries = Vec::new();
        // Contour IDs provide a stable representative for linked storeys.
        let mut sources = self.contours.iter().collect::<Vec<_>>();
        sources.sort_by_key(|c| c.id);
        for c in sources {
            let Some(rank) = rank(c) else {
                continue;
            };
            if !self.contour_visible(c) || c.placement.cut_source.is_some() {
                continue;
            }
            if c.grid.is_some() || c.curves.iter().any(|c| !matches!(c, Curve::Line(..))) {
                skipped += 1;
                continue;
            }
            let heights = self.source_heights(c);
            let movable = self.operation_target(c.id)
                && !locked.contains(&c.id)
                && c.placement
                    .floor_group
                    .is_none_or(|g| group_sources.insert(g));
            boundaries.push(Boundary {
                id: c.id,
                points: c.points.clone(),
                z: [heights[0], *heights.last().unwrap()],
                closed: c.closed(),
                movable,
                rank,
            });
        }
        repair(&mut boundaries, &options)?;
        let before = self.contours.clone();
        let mut after = before.clone();
        let by_id = after
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id, i))
            .collect::<BTreeMap<_, _>>();
        let mut groups = BTreeMap::new();
        for b in boundaries {
            let c = &mut after[by_id[&b.id]];
            if b.points == c.points {
                continue;
            }
            set_points(c, &b.points)?;
            if let Some(group) = c.placement.floor_group {
                groups.insert(group, (c.points.clone(), c.curves.clone()));
            }
        }
        for c in &mut after {
            if let Some((points, curves)) = c.placement.floor_group.and_then(|g| groups.get(&g)) {
                c.points = points.clone();
                c.curves = curves.clone();
                c.rebuild()?;
            }
        }
        self.remap_wall_opening_children(&before, &mut after)?;
        let mut changes = Vec::new();
        for (a, b) in before.iter().zip(&after).filter(|(a, b)| a != b) {
            if locked.contains(&a.id) {
                return Err(format!(
                    "Согласование не применено: объект {} заблокирован",
                    a.id
                ));
            }
            model::validate_candidate(&after, b).map_err(|error| {
                format!(
                    "Согласование не применено. {} {}: {error}. Уменьшите допуск",
                    b.kind.label(),
                    b.id
                )
            })?;
            let shifts = a
                .points
                .iter()
                .zip(&b.points)
                .map(|(&a, &b)| distance(a, b))
                .collect::<Vec<_>>();
            let max = shifts.iter().copied().fold(0_f64, f64::max);
            if max > options.tolerance_mm + NUM {
                return Err("Согласование не применено: превышен максимальный сдвиг".into());
            }
            changes.push((
                b.id,
                b.kind.label().into(),
                shifts.iter().filter(|&&d| d > NUM).count(),
                max,
            ));
        }
        Ok(Preview {
            before,
            after,
            changes,
            tolerance: options.tolerance_mm,
            skipped,
            layout: self.building_layout(),
            legacy: self.support_height.extent(),
        })
    }
    fn apply_boundary_alignment(&mut self, preview: Preview) -> Result<(), String> {
        let locked = self.movement_locked_contours();
        if !self.boundary_alignment_ready()
            || self.contours != preview.before
            || self.building_layout() != preview.layout
            || self.support_height.extent() != preview.legacy
            || preview.changes.iter().any(|(id, ..)| {
                locked.contains(id)
                    || self
                        .contours
                        .iter()
                        .any(|c| c.id == *id && self.is_kind_locked(c.kind))
            })
        {
            return Err("Геометрия изменилась. Повторите согласование границ".into());
        }
        if preview.changes.is_empty() {
            return Ok(());
        }
        self.history.push(preview.before);
        self.contours = preview.after;
        self.clear_mesh();
        self.slab_cache = None;
        self.sync_floor_instances();
        self.invalidate_scene_buffers();
        let maximum = preview.changes.iter().map(|c| c.3).fold(0_f64, f64::max);
        self.status = format!("Согласованы границы: объектов {}, максимальный сдвиг {maximum:.4} мм. Выполните пересечение и триангуляцию. Ctrl+Z — отменить", preview.changes.len());
        Ok(())
    }
    pub(super) fn boundary_alignment_window(&mut self, ctx: &egui::Context) {
        let Some(preview) = &self.boundary_alignment.preview else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        egui::Window::new("Согласование границ — предварительный просмотр")
            .id(egui::Id::new("boundary_alignment_preview"))
            .open(&mut open)
            .default_width(510.)
            .resizable(true)
            .show(ctx, |ui| {
                ui.label(format!(
                    "Изменится объектов: {}. Максимальный допустимый сдвиг: {} мм",
                    preview.changes.len(),
                    preview.tolerance
                ));
                ui.label(
                    "Отметки Z сохраняются. После применения перестройте пересечения и сетку.",
                );
                if preview.skipped > 0 {
                    ui.label(format!(
                        "Кривые и параметрические сетки пропущены: {}",
                        preview.skipped
                    ));
                }
                let height = ui.text_style_height(&egui::TextStyle::Body).max(20.);
                egui::ScrollArea::both().max_height(300.).show_rows(
                    ui,
                    height,
                    preview.changes.len() + 1,
                    |ui, rows| {
                        for row in rows {
                            let cells = if row == 0 {
                                [
                                    "№".into(),
                                    "Тип".into(),
                                    "Вершин".into(),
                                    "Макс. сдвиг, мм".into(),
                                ]
                            } else {
                                let (id, kind, vertices, shift) = &preview.changes[row - 1];
                                [
                                    id.to_string(),
                                    kind.clone(),
                                    vertices.to_string(),
                                    format!("{shift:.4}"),
                                ]
                            };
                            ui.horizontal(|ui| {
                                for (text, width) in cells.into_iter().zip([48., 150., 70., 140.]) {
                                    ui.add_sized(
                                        [width, height],
                                        egui::Label::new(&text).truncate(),
                                    )
                                    .on_hover_text(text);
                                }
                            });
                        }
                    },
                );
                ui.horizontal(|ui| {
                    apply = ui
                        .add_enabled(
                            self.boundary_alignment_ready(),
                            egui::Button::new("Применить"),
                        )
                        .clicked();
                    cancel = ui.button("Отмена").clicked();
                });
            });
        if apply {
            if let Some(preview) = self.boundary_alignment.preview.take() {
                if let Err(error) = self.apply_boundary_alignment(preview) {
                    self.status = error;
                }
            }
        } else if cancel || !open {
            self.boundary_alignment.preview = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn line(id: u64, points: &[Point], movable: bool) -> Boundary {
        Boundary {
            id,
            points: points.to_vec(),
            z: [0., 0.],
            closed: false,
            movable,
            rank: 0,
        }
    }
    fn contour(id: u64, kind: Kind, points: &[Point]) -> Contour {
        let mut c: Contour = serde_json::from_value(serde_json::json!({
            "id": id, "kind": kind, "points": points, "parent": null,
            "support_open": true, "load": null, "refinement": null, "curves": []
        }))
        .unwrap();
        c.rebuild().unwrap();
        c
    }
    fn slabs() -> App {
        let mut app = App::default();
        app.contours = vec![
            contour(
                1,
                Kind::Slab,
                &[[0., 0.], [1000., 0.], [1000., 1000.], [0., 1000.]],
            ),
            contour(
                2,
                Kind::Slab,
                &[[1000.8, 250.], [2000., 250.], [2000., 750.], [1000.8, 750.]],
            ),
        ];
        app.next_id = 3;
        app.sync_building_objects();
        app
    }
    #[test]
    fn boundary_alignment_partial_overlap_different_sampling_is_order_independent_and_idempotent() {
        let original = vec![
            line(1, &[[0., 0.], [1000., 0.]], false),
            line(2, &[[100., 0.8], [400., 0.6], [900., 0.4]], true),
        ];
        let mut a = original.clone();
        repair(&mut a, &Options::default()).unwrap();
        assert_eq!(a[0].points, original[0].points);
        assert_eq!(a[1].points, vec![[100., 0.], [400., 0.], [900., 0.]]);
        let once = a.clone();
        repair(&mut a, &Options::default()).unwrap();
        assert_eq!(a[1].points, once[1].points);
        let mut reversed = original.into_iter().rev().collect::<Vec<_>>();
        repair(&mut reversed, &Options::default()).unwrap();
        assert_eq!(reversed[0].points, once[1].points);
    }
    #[test]
    fn boundary_alignment_t_junction_and_corner_snap_to_finite_edges_and_vertices() {
        let mut a = vec![
            line(1, &[[0., 1000.], [0., 0.], [1000., 0.]], false),
            line(2, &[[250., 0.6], [250., 500.]], true),
            line(3, &[[-0.4, -0.3], [-100., -100.]], true),
            line(4, &[[1002., 0.], [1002., 500.]], true),
        ];
        repair(&mut a, &Options::default()).unwrap();
        assert_eq!(a[1].points[0], [250., 0.]);
        assert_eq!(a[2].points[0], [0., 0.]);
        assert_eq!(a[3].points[0], [1002., 0.]);
    }
    #[test]
    fn boundary_alignment_preserves_levels_angle_limit_and_displacement_bound() {
        let mut a = vec![
            line(1, &[[0., 0.], [1000., 0.]], false),
            line(2, &[[100., 0.5], [900., 0.5]], true),
            line(3, &[[100., 1.1], [900., 1.1]], true),
            line(4, &[[100., 0.], [900., 28.]], true),
        ];
        a[1].z = [0.5, 0.5];
        let original = a.clone();
        repair(
            &mut a,
            &Options {
                tolerance_mm: 30.,
                angle_deg: 1.,
            },
        )
        .unwrap();
        assert_eq!(a[1].points, original[1].points);
        assert_eq!(a[3].points, original[3].points);
        for (before, after) in original.iter().zip(&a) {
            assert_eq!(before.z, after.z);
            for (&p, &q) in before.points.iter().zip(&after.points) {
                assert!(distance(p, q) <= 30. + NUM);
            }
        }
        assert!(!compatible([0., 3000.], [3000., 6000.]));
        assert!(compatible([0., 3000.], [3000., 3000.]));
    }
    #[test]
    fn boundary_alignment_preview_apply_undo_and_conforming_mesh() {
        let mut app = slabs();
        let before = app.contours.clone();
        let preview = app.prepare_boundary_alignment().unwrap();
        assert_eq!(app.contours, before, "preview must not edit the source");
        assert_eq!(preview.changes.len(), 1);
        app.apply_boundary_alignment(preview).unwrap();
        assert_eq!(app.contours[1].points[0], [1000., 250.]);
        assert_eq!(app.contours[1].points[3], [1000., 750.]);
        assert!(app.prepare_boundary_alignment().unwrap().changes.is_empty());
        let mesh = crate::plan_trace::meshing::generate(&app.contours, 250.).unwrap();
        assert!(mesh
            .elements
            .iter()
            .all(
                |e| crate::plan_trace::mesh_pack::valid_triangle(e.nodes.map(|n| {
                    let p = mesh.nodes[n].xy;
                    [p[0], p[1], 0.]
                }))
            ));
        for y in [250., 500., 750.] {
            assert_eq!(
                mesh.nodes
                    .iter()
                    .filter(|n| distance(n.xy, [1000., y]) < 1e-5)
                    .count(),
                1
            );
        }
        app.undo();
        assert_eq!(app.contours, before);
    }
    #[test]
    fn boundary_alignment_selection_locked_reference_and_stale_preview() {
        let mut app = slabs();
        app.selected = Some(1);
        app.selection_ids.insert(1);
        app.contours[1].placement.movement_locked = true;
        let fixed = app.contours[1].clone();
        let preview = app.prepare_boundary_alignment().unwrap();
        assert!(!preview.changes.is_empty());
        assert_eq!(preview.after[1], fixed);
        app.contour_locks[0] = true;
        assert!(app.apply_boundary_alignment(preview).is_err());
        assert!(app.history.is_empty());
        app.contour_locks[0] = false;
        let preview = app.prepare_boundary_alignment().unwrap();
        app.contours[0].name = "changed after preview".into();
        assert!(app.apply_boundary_alignment(preview).is_err());
        assert!(app.history.is_empty());
    }
    #[test]
    fn boundary_alignment_invalid_collapse_is_atomic_and_curves_are_preserved() {
        let mut app = slabs();
        app.contours[1].points = vec![
            [1000.2, 250.],
            [1000.8, 250.],
            [1000.8, 750.],
            [1000.2, 750.],
        ];
        let before = app.contours.clone();
        assert!(app.prepare_boundary_alignment().is_err());
        assert_eq!(app.contours, before);
        assert!(app.history.is_empty());
        let mut app = slabs();
        app.contours[1].curves = vec![Curve::Arc([[1000.8, 250.], [1200., 500.], [1000.8, 750.]])];
        let before = app.contours.clone();
        let p = app.prepare_boundary_alignment().unwrap();
        assert_eq!(p.skipped, 1);
        assert!(p.changes.is_empty());
        assert_eq!(app.contours, before);
        let mut app = slabs();
        let points = app.contours[1].points.clone();
        app.contours[1].curves = (0..points.len())
            .map(|i| Curve::Line(points[i], points[(i + 1) % points.len()]))
            .collect();
        let p = app.prepare_boundary_alignment().unwrap();
        assert_eq!(p.after[1].points[0], [1000., 250.]);
        assert!(matches!(
            p.after[1].curves[0],
            Curve::Line([1000., 250.], [2000., 250.])
        ));
    }
    #[test]
    fn boundary_alignment_settings_roundtrip_and_legacy_defaults() {
        let mut app = slabs();
        app.boundary_alignment.options = Options {
            tolerance_mm: 2.5,
            angle_deg: 0.4,
        };
        let project = app.project_snapshot();
        let mut data = serde_json::to_value(project).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(
                serde_json::from_value(data.clone()).unwrap(),
                PathBuf::from("boundary-test.slab.zip"),
            )
            .unwrap();
        assert!(restored.boundary_alignment.options == app.boundary_alignment.options);
        data["settings"]
            .as_object_mut()
            .unwrap()
            .remove("boundary_alignment_options");
        restored
            .apply_project(
                serde_json::from_value(data).unwrap(),
                PathBuf::from("boundary-test.slab.zip"),
            )
            .unwrap();
        assert!(restored.boundary_alignment.options == Options::default());
        assert!(!Options {
            tolerance_mm: f64::NAN,
            angle_deg: 1.
        }
        .valid());
    }
    #[test]
    fn boundary_alignment_linked_storeys_follow_together_and_locked_copy_is_an_anchor() {
        let mut app = slabs();
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        app.replicate_contours_to_floors(&[2], &BTreeSet::from([1, 2]))
            .unwrap();
        app.selected = Some(2);
        app.selection_ids.insert(2);
        let before = app.contours.clone();
        let preview = app.prepare_boundary_alignment().unwrap();
        assert_eq!(preview.changes.len(), 2);
        app.apply_boundary_alignment(preview).unwrap();
        assert!(app
            .contours
            .iter()
            .filter(|c| c.id != 1)
            .all(|c| c.points[0][0] == 1000.));
        app.undo();
        assert_eq!(app.contours, before);
        // Undo deliberately clears the selection; select the linked slab again.
        app.selected = Some(2);
        app.selection_ids.insert(2);
        let copy = app
            .contours
            .iter_mut()
            .find(|c| c.id != 1 && c.id != 2)
            .unwrap();
        copy.placement.movement_locked = true;
        app.sync_building_objects();
        let before = app.contours.clone();
        assert!(app.prepare_boundary_alignment().unwrap().changes.is_empty());
        assert_eq!(app.contours, before);
    }
    #[test]
    fn boundary_alignment_wall_openings_follow_and_load_values_survive() {
        let mut app = App::default();
        app.building.enabled = true;
        let mut wall = contour(2, Kind::Support, &[[100., 0.6], [900., 0.6]]);
        wall.placement.movement_locked = false;
        let mut hole = contour(3, Kind::WallOpening, &[[300., 0.6], [500., 0.6]]);
        hole.parent = Some(2);
        hole.placement.wall_opening_bottom_mm = 500.;
        hole.placement.wall_opening_height_mm = 1000.;
        app.contours = vec![
            contour(
                1,
                Kind::Slab,
                &[[0., 0.], [1000., 0.], [1000., 1000.], [0., 1000.]],
            ),
            wall,
            hole,
        ];
        app.next_id = 4;
        app.sync_building_objects();
        let before = app.contours.clone();
        let preview = app.prepare_boundary_alignment().unwrap();
        assert_eq!(preview.after[1].points, vec![[100., 0.], [900., 0.]]);
        assert_eq!(preview.after[2].points, vec![[300., 0.], [500., 0.]]);
        assert_eq!(preview.after[2].placement, before[2].placement);
        app.apply_boundary_alignment(preview).unwrap();
        app.undo();
        assert_eq!(app.contours, before);
        let mut app = slabs();
        let mut load = contour(3, Kind::LoadLine, &[[1000.6, 300.], [1000.6, 700.]]);
        load.load = Some(serde_json::from_value(serde_json::json!({"case_id": 1, "magnitude": {"value": 7.5, "units": "TonForce"}, "mesh_constraint": true, "closed": false})).unwrap());
        let original = load.load.clone();
        app.contours.push(load);
        app.next_id = 4;
        app.sync_building_objects();
        let preview = app.prepare_boundary_alignment().unwrap();
        assert_eq!(preview.after[2].points, vec![[1000., 300.], [1000., 700.]]);
        assert_eq!(preview.after[2].load, original);
    }
}
