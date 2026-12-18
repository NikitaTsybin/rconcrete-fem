use super::*;
use crate::plan_trace::{
    stiffness::Library,
    underlay::{Data as UnderlayData, Underlay},
};
use building::{Building, Floor};

#[path = "project_merge_apply.rs"]
mod apply;
pub(in crate::plan_trace::app) use apply::Undo;
#[path = "project_merge_tables.rs"]
mod tables;
#[cfg(test)]
#[path = "project_merge_tests.rs"]
mod tests;

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Category {
    Slabs,
    Walls,
    Beams,
    Columns,
    Supports,
    Spaces,
    Axes,
    Auxiliary,
    MeshRegions,
    LoadSummary,
    PointLoads,
    LineLoads,
    AreaLoads,
    Cases,
    Combinations,
    SpaceTypes,
    Materials,
    Sections,
    Designs,
    Underlays,
    Views,
    Dimensions,
}
use Category::*;

const TABS: [(&str, &[(Category, &str)]); 5] = [
    (
        "Конструкции",
        &[
            (Slabs, "Плиты и отверстия"),
            (Walls, "Стены и проёмы"),
            (Beams, "Балки"),
            (Columns, "Колонны"),
            (Supports, "Опоры, основания и АЖТ"),
            (Spaces, "Пространства"),
        ],
    ),
    (
        "Нагрузки",
        &[
            (PointLoads, "Силы и моменты"),
            (LineLoads, "Линейные нагрузки"),
            (AreaLoads, "Площадные нагрузки и отверстия"),
            (Cases, "Загружения"),
            (Combinations, "Сочетания"),
            (SpaceTypes, "Типы пространств"),
        ],
    ),
    (
        "Свойства",
        &[
            (Materials, "Материалы"),
            (Sections, "Сечения стержней"),
            (Designs, "Параметры конструирования"),
        ],
    ),
    (
        "Оформление",
        &[
            (Axes, "Оси"),
            (Auxiliary, "Вспомогательные линии"),
            (MeshRegions, "Области КЭ и ограничения сетки"),
            (LoadSummary, "Области суммирования"),
            (Underlays, "Подложки DXF / DWG / PDF и изображения"),
            (Views, "Сохранённые виды"),
            (Dimensions, "Размеры"),
        ],
    ),
    ("Этажи", &[]),
];

fn contour_category(c: &Contour) -> Category {
    if punching::is_punching(c) {
        return LoadSummary;
    }
    match c.kind {
        Kind::Slab | Kind::Hole => Slabs,
        Kind::Support | Kind::WallOpening => Walls,
        Kind::Beam => Beams,
        Kind::Column => Columns,
        Kind::Restraint | Kind::PointRestraint | Kind::Foundation | Kind::RigidLink => Supports,
        Kind::Space => Spaces,
        Kind::Axis => Axes,
        Kind::Auxiliary => Auxiliary,
        Kind::MeshRegion | Kind::Triangulation => MeshRegions,
        Kind::Punching => LoadSummary,
        Kind::LoadPoint => PointLoads,
        Kind::LoadLine => LineLoads,
        Kind::LoadArea | Kind::LoadHole => AreaLoads,
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FloorMatch {
    #[default]
    Number,
    Elevation,
}

#[derive(Default)]
struct Options {
    categories: BTreeSet<Category>,
    floor_match: FloorMatch,
    add_missing: bool,
}

type ReadResult = Result<Option<(String, Project)>, String>;

#[derive(Default)]
pub(in crate::plan_trace::app) struct State {
    read: Option<mpsc::Receiver<ReadResult>>,
    dialog: Option<Dialog>,
}

struct Dialog {
    name: String,
    source: Project,
    counts: BTreeMap<Category, usize>,
    tab: usize,
    options: Options,
    error: Option<String>,
}

impl Dialog {
    fn new(name: String, mut source: Project) -> Self {
        if source.underlays.is_empty() {
            if let Some(drawing) = source.drawing.take() {
                source.layers = std::mem::take(&mut source.layers)
                    .into_iter()
                    .map(|(name, style)| (format!("#1 · {name}"), style))
                    .collect();
                source.underlays.push(Underlay {
                    id: 1,
                    name: drawing.name.clone(),
                    visible: true,
                    transparency: 0.,
                    origin: [0.; 2],
                    scale: 1.,
                    scale_y: None,
                    angle_rad: 0.,
                    data: UnderlayData::Dxf(drawing),
                });
            }
        }
        let library = source.stiffnesses.get_or_insert_with(Library::default);
        library.reconcile(
            &source.contours,
            &source.materials,
            &source.settings.support_height.materials,
        );
        library.split_legacy_entries();
        let mut counts = BTreeMap::from([
            (Cases, source.cases.len()),
            (Combinations, source.combinations.len()),
            (SpaceTypes, source.spaces.types.len()),
            (Materials, library.elastic.len()),
            (Sections, library.entries.len()),
            (Designs, library.designs.len()),
            (Underlays, source.underlays.len()),
            (Views, source.settings.editing_views.items.len()),
            (Dimensions, source.measurements.len()),
        ]);
        for contour in &source.contours {
            if contour.placement.cut_source.is_none() {
                *counts.entry(contour_category(contour)).or_default() += 1;
            }
        }
        Self {
            name,
            source,
            counts,
            tab: 0,
            options: Options::default(),
            error: None,
        }
    }
}

fn sorted_floors(building: &Building) -> Vec<&Floor> {
    let mut floors: Vec<_> = building.floors.iter().collect();
    floors.sort_by(|a, b| a.elevation_mm.total_cmp(&b.elevation_mm));
    floors
}

const Z_TOLERANCE_MM: f64 = 1.;

fn paired_floor<'a>(
    source: &Floor,
    number: usize,
    target: &[&'a Floor],
    method: FloorMatch,
) -> Option<&'a Floor> {
    match method {
        FloorMatch::Number => target.get(number).copied(),
        FloorMatch::Elevation => target
            .iter()
            .copied()
            .find(|f| (f.elevation_mm - source.elevation_mm).abs() <= Z_TOLERANCE_MM),
    }
}

impl App {
    fn project_merge_ready(&self) -> bool {
        !self.input_locked
            && self.load.is_none()
            && !self.pdf_busy()
            && self.lir_dialog.is_none()
            && self.spf_dialog.is_none()
            && self.mesh_job.is_none()
            && self.analysis_job.is_none()
            && self.alternative_job.is_none()
            && self.mode.is_none()
            && self.drag.is_none()
            && self.underlay_drag.is_none()
            && self.arc_placement.is_none()
            && self.scaling_op.is_none()
            && self.clipboard_op.is_none()
            && self.cad_edit.operation.is_none()
            && self.property_copy.is_none()
            && !self.measurements.active
    }
    pub(in crate::plan_trace::app) fn project_merge_button(&mut self, ui: &mut egui::Ui) {
        let enabled = self.project_merge_ready()
            && self.project_merge.read.is_none()
            && self.project_merge.dialog.is_none();
        if ui
            .add_enabled(enabled, egui::Button::new("Импорт FEM"))
            .on_hover_text("Добавить выбранные данные из архива другого проекта FEM")
            .clicked()
        {
            let (send, receive) = mpsc::channel();
            self.project_merge.read = Some(receive);
            let ctx = ui.ctx().clone();
            #[cfg(not(target_arch = "wasm32"))]
            crate::plan_trace::platform::spawn(move || {
                let result = ::rfd::FileDialog::new()
                    .add_filter("Проект FEM", &["zip"])
                    .pick_file()
                    .map(|path| {
                        Project::read(&path).map(|project| {
                            (
                                path.file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned(),
                                project,
                            )
                        })
                    })
                    .transpose();
                let _ = send.send(result);
                ctx.request_repaint();
            });
            #[cfg(target_arch = "wasm32")]
            wasm_bindgen_futures::spawn_local(async move {
                let Some(file) = ::rfd::AsyncFileDialog::new()
                    .add_filter("Проект FEM", &["zip"])
                    .pick_file()
                    .await
                else {
                    let _ = send.send(Ok(None));
                    ctx.request_repaint();
                    return;
                };
                let name = file.file_name();
                let bytes = file.read().await;
                crate::plan_trace::platform::spawn(move || {
                    let _ = send
                        .send(Project::read_archive(bytes).map(|project| Some((name, project))));
                    ctx.request_repaint();
                });
            });
        }
        if self.project_merge.read.is_some() {
            ui.spinner();
        }
    }

    pub(in crate::plan_trace::app) fn project_merge_window(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.project_merge.read {
            match rx.try_recv() {
                Ok(result) => {
                    self.project_merge.read = None;
                    match result {
                        Ok(Some((name, source))) => {
                            self.project_merge.dialog = Some(Dialog::new(name, source))
                        }
                        Ok(None) => {}
                        Err(error) => self.status = format!("Импорт FEM: {error}"),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.project_merge.read = None;
                    self.status = "Чтение архива FEM прервано".into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(mut dialog) = self.project_merge.dialog.take() else {
            return;
        };
        let mut open = true;
        let mut import = false;
        let ready = self.project_merge_ready();
        egui::Window::new("Импорт FEM").id(egui::Id::unique("merge_fem_project")).open(&mut open)
            .default_width(620.).resizable(true).show(ctx, |ui| {
                ui.label(&dialog.name);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Совмещение этажей");
                    ui.selectable_value(&mut dialog.options.floor_match, FloorMatch::Number, "По номеру").on_hover_text("Порядковый номер снизу вверх");
                    ui.selectable_value(&mut dialog.options.floor_match, FloorMatch::Elevation, "По отметке Z").on_hover_text("Совпадение с допуском 1 мм");
                });
                ui.checkbox(&mut dialog.options.add_missing, "Добавить отсутствующие этажи");
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    for (i, (title, _)) in TABS.iter().enumerate() {
                        ui.selectable_value(&mut dialog.tab, i, *title);
                    }
                });
                let categories = TABS[dialog.tab].1;
                if categories.is_empty() {
                    show_floor_matches(ui, &dialog.source.building, &self.building, &dialog.options);
                } else {
                    for &(category, label) in categories {
                        let count = dialog.counts.get(&category).copied().unwrap_or(0);
                        let mut checked = dialog.options.categories.contains(&category);
                        if ui.add_enabled(count > 0, egui::Checkbox::new(&mut checked, format!("{label} ({count})"))).changed() {
                            if checked { dialog.options.categories.insert(category); }
                            else { dialog.options.categories.remove(&category); }
                        }
                    }
                }
                ui.separator();
                ui.small("Связанные с выбранными объектами сечения, материалы, загружения и другие обязательные данные добавляются автоматически.");
                if let Some(error) = &dialog.error { ui.colored_label(Color32::LIGHT_RED, error); }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Выбрать всё").clicked() { dialog.options.categories = dialog.counts.iter().filter(|(_, n)| **n > 0).map(|(&c, _)| c).collect(); }
                    if ui.button("Снять всё").clicked() { dialog.options.categories.clear(); }
                    import = ui.add_enabled(ready && (!dialog.options.categories.is_empty() || dialog.options.add_missing), egui::Button::new("Импортировать")).clicked();
                });
            });
        if import {
            match self.merge_fem_project(&dialog.source, &dialog.options) {
                Ok(status) => {
                    self.status = status;
                    return;
                }
                Err(error) => dialog.error = Some(error),
            }
        }
        if open {
            self.project_merge.dialog = Some(dialog);
        }
    }
}

fn show_floor_matches(ui: &mut egui::Ui, source: &Building, target: &Building, options: &Options) {
    let target = sorted_floors(target);
    let level = |floor: &Floor| format!("{} · {} мм", floor.name, floor.elevation_mm);
    egui::ScrollArea::vertical()
        .max_height(300.)
        .show(ui, |ui| {
            egui::Grid::new("fem_import_floor_matches")
                .striped(true)
                .show(ui, |ui| {
                    ui.strong("Из архива");
                    ui.strong("В текущем проекте");
                    ui.end_row();
                    for (i, source) in sorted_floors(source).into_iter().enumerate() {
                        ui.label(format!("{}. {}", i + 1, level(source)));
                        ui.label(
                            paired_floor(source, i, &target, options.floor_match)
                                .map(level)
                                .unwrap_or_else(|| {
                                    if options.add_missing {
                                        "Новый этаж".into()
                                    } else {
                                        "Пропустить".into()
                                    }
                                }),
                        );
                        ui.end_row();
                    }
                });
        });
}
