use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq)]
enum Comparison {
    Less,
    Greater,
}

impl Comparison {
    fn label(self) -> &'static str {
        match self {
            Self::Less => "Меньше",
            Self::Greater => "Больше",
        }
    }

    fn matches(self, actual: f64, limit: f64) -> bool {
        match self {
            Self::Less => actual < limit,
            Self::Greater => actual > limit,
        }
    }
}

enum ChoiceFilter {
    Single(u64),
    Multiple(BTreeSet<u64>),
}

impl ChoiceFilter {
    fn contains(&self, id: u64) -> bool {
        match self {
            Self::Single(selected) => *selected == id,
            Self::Multiple(selected) => selected.contains(&id),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum Criterion {
    Floor,
    Section,
    Thickness,
    Material,
    Design,
    RigidOffset,
    LoadMeshConstraint,
    MovementLock,
    LinkedFloors,
    Parent,
    LoadCase,
    LoadKind,
    LoadDirection,
    LoadAdditive,
    LevelAnchor,
    BottomAnchor,
    TopAnchor,
    RestraintX,
    RestraintY,
    RestraintZ,
    RotationX,
    RotationY,
    RotationZ,
    EffectiveLength,
    ColumnSubdivide,
    IndividualMesh,
    SlabCuts,
    SlabFoundation,
    ReceivesWind,
    SpaceType,
    IgnoreOpening,
    WallRigidZones,
    RigidLinkLinked,
    Closed,
    ParametricGrid,
    InactiveEdges,
    FoundationHorizontal,
    FoundationInterior,
    AnnotationColor,
    AnnotationWidth,
    BarRigidY,
    BarRigidZ,
    RegionMeshSize,
}

impl Criterion {
    const ALL: [Self; 43] = [
        Self::Floor,
        Self::MovementLock,
        Self::LinkedFloors,
        Self::Section,
        Self::Thickness,
        Self::Material,
        Self::Design,
        Self::RigidOffset,
        Self::BarRigidY,
        Self::BarRigidZ,
        Self::Parent,
        Self::LoadCase,
        Self::LoadKind,
        Self::LoadDirection,
        Self::LoadMeshConstraint,
        Self::LoadAdditive,
        Self::LevelAnchor,
        Self::BottomAnchor,
        Self::TopAnchor,
        Self::RestraintX,
        Self::RestraintY,
        Self::RestraintZ,
        Self::RotationX,
        Self::RotationY,
        Self::RotationZ,
        Self::EffectiveLength,
        Self::ColumnSubdivide,
        Self::IndividualMesh,
        Self::RegionMeshSize,
        Self::WallRigidZones,
        Self::SlabCuts,
        Self::SlabFoundation,
        Self::ReceivesWind,
        Self::SpaceType,
        Self::IgnoreOpening,
        Self::RigidLinkLinked,
        Self::Closed,
        Self::ParametricGrid,
        Self::InactiveEdges,
        Self::FoundationHorizontal,
        Self::FoundationInterior,
        Self::AnnotationColor,
        Self::AnnotationWidth,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Floor => "Этаж",
            Self::Section => "Сечение",
            Self::Thickness => "Толщина, мм",
            Self::Material => "Материал",
            Self::Design => "Конструирование",
            Self::RigidOffset => "Жёсткие вставки",
            Self::LoadMeshConstraint => crate::plan_trace::loads::MESH_CONSTRAINT_LABEL,
            Self::MovementLock => "Блокировать перемещение",
            Self::LinkedFloors => "Связь по этажам",
            Self::Parent => "Родительский объект",
            Self::LoadCase => "Загружение",
            Self::LoadKind => "Сила / момент",
            Self::LoadDirection => "Направление",
            Self::LoadAdditive => "Наложение нагрузок",
            Self::LevelAnchor => "Привязка уровня",
            Self::BottomAnchor => "Привязка низа",
            Self::TopAnchor => "Привязка верха",
            Self::RestraintX => "Связь X",
            Self::RestraintY => "Связь Y",
            Self::RestraintZ => "Связь Z",
            Self::RotationX => "Поворот вокруг X",
            Self::RotationY => "Поворот вокруг Y",
            Self::RotationZ => "Поворот вокруг Z",
            Self::EffectiveLength => "Вычислять расчётную длину",
            Self::ColumnSubdivide => "Разбивать на КЭ",
            Self::IndividualMesh => "Индивидуальный размер КЭ",
            Self::RegionMeshSize => "Размер КЭ области",
            Self::SlabCuts => "Вырезать из других плит",
            Self::SlabFoundation => "Основание C1",
            Self::ReceivesWind => "Воспринимает ветер",
            Self::SpaceType => "Тип пространства",
            Self::IgnoreOpening => "Не учитывать отверстие",
            Self::WallRigidZones => "Генерация АЖТ",
            Self::RigidLinkLinked => "Привязка АЖТ",
            Self::Closed => "Замкнутость",
            Self::ParametricGrid => "Параметрическая сетка",
            Self::InactiveEdges => "Исключённые стороны",
            Self::FoundationHorizontal => "Горизонтальная жёсткость",
            Self::FoundationInterior => "Внутренние точки C1",
            Self::AnnotationColor => "Цвет",
            Self::AnnotationWidth => "Толщина линии",
            Self::BarRigidY => "Жёсткая вставка Y",
            Self::BarRigidZ => "Жёсткая вставка Z",
        }
    }

    fn applies(self, kind: Kind) -> bool {
        match self {
            Self::SpaceType => kind == Kind::Space,
            Self::Floor | Self::LinkedFloors => kind != Kind::Axis,
            Self::MovementLock => true,
            Self::Thickness => matches!(kind, Kind::Slab | Kind::Support),
            Self::Section => matches!(kind, Kind::Beam | Kind::Column),
            Self::Material | Self::Design => section_family(kind).is_some(),
            Self::RigidOffset | Self::SlabCuts | Self::SlabFoundation | Self::ReceivesWind => {
                kind == Kind::Slab
            }
            Self::BarRigidY | Self::BarRigidZ => matches!(kind, Kind::Beam | Kind::Column),
            Self::LoadMeshConstraint => kind.is_load() && kind != Kind::LoadHole,
            Self::Parent => matches!(
                kind,
                Kind::Hole | Kind::WallOpening | Kind::MeshRegion | Kind::LoadHole | Kind::Punching
            ),
            Self::LoadCase | Self::LoadDirection => kind.is_load(),
            Self::LoadKind => kind == Kind::LoadPoint,
            Self::LoadAdditive => kind == Kind::LoadArea,
            Self::LevelAnchor => matches!(
                kind,
                Kind::Slab
                    | Kind::Beam
                    | Kind::LoadPoint
                    | Kind::LoadLine
                    | Kind::LoadArea
                    | Kind::Foundation
                    | Kind::Restraint
                    | Kind::PointRestraint
            ),
            Self::BottomAnchor | Self::TopAnchor => {
                matches!(kind, Kind::Support | Kind::Column | Kind::RigidLink)
            }
            Self::RestraintX
            | Self::RestraintY
            | Self::RestraintZ
            | Self::RotationX
            | Self::RotationY
            | Self::RotationZ => kind.is_restraint(),
            Self::EffectiveLength => matches!(kind, Kind::Support | Kind::Column),
            Self::ColumnSubdivide => kind == Kind::Column,
            Self::IndividualMesh => section_family(kind).is_some(),
            Self::RegionMeshSize => kind == Kind::MeshRegion,
            Self::IgnoreOpening => kind == Kind::Hole,
            Self::WallRigidZones => kind == Kind::Support,
            Self::RigidLinkLinked => kind == Kind::RigidLink,
            Self::Closed => matches!(
                kind,
                Kind::Support
                    | Kind::Beam
                    | Kind::Auxiliary
                    | Kind::Triangulation
                    | Kind::Restraint
                    | Kind::LoadLine
            ),
            Self::ParametricGrid => kind == Kind::Triangulation,
            Self::InactiveEdges => kind == Kind::Punching,
            Self::FoundationHorizontal | Self::FoundationInterior => kind == Kind::Foundation,
            Self::AnnotationColor | Self::AnnotationWidth => kind.is_annotation(),
        }
    }

    fn is_boolean(self) -> bool {
        !matches!(
            self,
            Self::Floor
                | Self::SpaceType
                | Self::Section
                | Self::Thickness
                | Self::Material
                | Self::Design
                | Self::RigidOffset
                | Self::BarRigidY
                | Self::BarRigidZ
                | Self::Parent
                | Self::LoadCase
                | Self::LoadDirection
                | Self::LevelAnchor
                | Self::BottomAnchor
                | Self::TopAnchor
                | Self::AnnotationColor
                | Self::AnnotationWidth
                | Self::RegionMeshSize
        )
    }

    fn value(self, app: &App, contour: &Contour) -> u64 {
        let library = &app.stiffnesses;
        let section = || {
            library.assignments.get(&contour.id).copied().filter(|id| {
                library.entries.get(id).is_some_and(|e| {
                    Some(e.family.section_family()) == section_family(contour.kind)
                })
            })
        };
        match self {
            Self::SpaceType => space_type_key(app.space_type_name(contour)),
            Self::Floor => app.building.owner(contour.id),
            Self::Section => section().unwrap_or(0),
            Self::Thickness => library
                .plate_thickness_mm
                .get(&contour.id)
                .map_or(0, |h| h.to_bits()),
            Self::Material => library
                .material_id(contour.id)
                .or_else(|| {
                    library
                        .elastic_assignments
                        .get(&section()?)
                        .copied()
                        .filter(|id| library.elastic.contains_key(id))
                })
                .unwrap_or(0),
            Self::Design => library
                .design_id(contour.id)
                .filter(|id| {
                    library
                        .designs
                        .get(id)
                        .is_some_and(|d| d.bar == matches!(contour.kind, Kind::Beam | Kind::Column))
                })
                .unwrap_or(0),
            Self::RigidOffset if contour.kind == Kind::Slab => {
                offset_key(contour.placement.slab_rigid_z_mm)
            }
            Self::RigidOffset => 0,
            Self::LoadMeshConstraint => {
                u64::from(filter_load(app, contour).is_some_and(|load| load.mesh_constraint))
            }
            Self::MovementLock => u64::from(contour.placement.movement_locked),
            Self::LinkedFloors => u64::from(contour.placement.floor_group.is_some()),
            Self::Parent => contour.parent.unwrap_or(0),
            Self::LoadCase => filter_load(app, contour).map_or(0, |load| load.case_id),
            Self::LoadKind => u64::from(filter_load(app, contour).is_some_and(|load| load.moment)),
            Self::LoadDirection => filter_load(app, contour).map_or(0, |load| {
                load.direction.index() as u64 + if load.moment { 4 } else { 0 }
            }),
            Self::LoadAdditive => {
                u64::from(filter_load(app, contour).is_some_and(|load| load.additive))
            }
            Self::LevelAnchor
                if contour.kind == Kind::Beam && contour.placement.beam_z_mm.is_some() =>
            {
                2
            }
            Self::LevelAnchor => anchor_key(contour.placement.slab.anchor),
            Self::BottomAnchor => anchor_key(contour.placement.bottom.anchor),
            Self::TopAnchor => anchor_key(contour.placement.top.anchor),
            Self::RestraintX
            | Self::RestraintY
            | Self::RestraintZ
            | Self::RotationX
            | Self::RotationY
            | Self::RotationZ => {
                let bit = match self {
                    Self::RestraintX => 0,
                    Self::RestraintY => 1,
                    Self::RestraintZ => 2,
                    Self::RotationX => 3,
                    Self::RotationY => 4,
                    _ => 5,
                };
                u64::from(contour.restraint_mask & (1 << bit) != 0)
            }
            Self::EffectiveLength => u64::from(contour.calculate_effective_length),
            Self::ColumnSubdivide => u64::from(contour.placement.column_subdivide),
            Self::IndividualMesh => u64::from(contour.mesh_size_mm > 0.),
            Self::RegionMeshSize => offset_key(contour.refinement.as_ref().map_or(0., |r| r.size)),
            Self::SlabCuts => u64::from(contour.placement.cut_other_slabs),
            Self::SlabFoundation => u64::from(contour.use_foundation),
            Self::ReceivesWind => u64::from(contour.placement.receives_wind),
            Self::IgnoreOpening => u64::from(contour.placement.ignore_opening),
            Self::WallRigidZones => u64::from(contour.placement.wall_rigid_zones),
            Self::RigidLinkLinked => u64::from(contour.placement.rigid_link_targets.is_some()),
            Self::Closed => u64::from(contour.closed()),
            Self::ParametricGrid => u64::from(contour.grid.is_some()),
            Self::InactiveEdges => u64::from(
                contour
                    .refinement
                    .as_ref()
                    .is_some_and(|r| !r.inactive_edges.is_empty()),
            ),
            Self::FoundationHorizontal => u64::from(
                contour
                    .foundation
                    .as_ref()
                    .is_some_and(|d| d.horizontal_enabled),
            ),
            Self::FoundationInterior => u64::from(
                contour
                    .foundation
                    .as_ref()
                    .is_some_and(|d| !d.interior.is_empty()),
            ),
            Self::AnnotationColor => {
                let [r, g, b] = app.annotation_style(contour).color;
                (u64::from(r) << 16) | (u64::from(g) << 8) | u64::from(b)
            }
            Self::AnnotationWidth => offset_key(f64::from(app.annotation_style(contour).width)),
            Self::BarRigidY => offset_key(contour.placement.rigid_yz_mm[0]),
            Self::BarRigidZ => offset_key(contour.placement.rigid_yz_mm[1]),
        }
    }
}

fn section_family(kind: Kind) -> Option<crate::plan_trace::stiffness::Family> {
    use crate::plan_trace::stiffness::Family;
    match kind {
        Kind::Slab | Kind::Support => Some(Family::Slab),
        Kind::Beam | Kind::Column => Some(Family::Beam),
        _ => None,
    }
}
fn space_type_key(value: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut state = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut state);
    state.finish()
}

fn anchor_key(anchor: crate::plan_trace::model::LevelAnchor) -> u64 {
    u64::from(anchor == crate::plan_trace::model::LevelAnchor::Top)
}

fn filter_load<'a>(
    app: &'a App,
    contour: &'a Contour,
) -> Option<&'a crate::plan_trace::loads::LoadData> {
    if contour.kind == Kind::LoadHole {
        if let Some(load) = contour
            .parent
            .and_then(|id| {
                app.contours
                    .iter()
                    .find(|c| c.id == id && c.kind == Kind::LoadArea)
            })
            .and_then(|c| c.load.as_ref())
        {
            return Some(load);
        }
    }
    contour.load.as_ref()
}

fn offset_key(mm: f64) -> u64 {
    if mm == 0. {
        0
    } else {
        mm.to_bits()
    }
}

struct Choice {
    id: u64,
    name: String,
    elevation_mm: Option<f64>,
}

impl Choice {
    fn named(id: u64, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            elevation_mm: None,
        }
    }
}

pub(super) struct State {
    pub open: bool,
    kind: Kind,
    use_area: bool,
    comparison: Comparison,
    value: String,
    choices: BTreeMap<Criterion, ChoiceFilter>,
    name: Option<String>,
    draft: Option<(Criterion, BTreeSet<u64>)>,
    matched: Option<usize>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            kind: Kind::Hole,
            use_area: true,
            comparison: Comparison::Less,
            value: String::new(),
            choices: BTreeMap::new(),
            name: None,
            draft: None,
            matched: None,
        }
    }
}

impl State {
    fn area_active(&self) -> bool {
        matches!(self.kind, Kind::Hole | Kind::WallOpening) && self.use_area
    }

    fn area_limit(&self) -> Option<f64> {
        mini_fem::numeric::parse(&self.value).filter(|limit| *limit >= 0.)
    }

    fn area_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Площадь отверстия, м²");
            if ui
                .small_button("×")
                .on_hover_text("Удалить фильтр площади")
                .clicked()
            {
                self.use_area = false;
                self.matched = None;
            }
        });
        ui.horizontal(|ui| {
            let previous = self.comparison;
            egui::ComboBox::from_id_salt("area_comparison")
                .width(68.)
                .selected_text(self.comparison.label())
                .show_ui(ui, |ui| {
                    for comparison in [Comparison::Less, Comparison::Greater] {
                        ui.selectable_value(&mut self.comparison, comparison, comparison.label());
                    }
                });
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.value)
                    .desired_width(64.)
                    .hint_text("м²"),
            );
            if response.changed() && self.value.contains(',') {
                self.value = self.value.replace(',', ".");
            }
            if response.changed() || previous != self.comparison {
                self.matched = None;
            }
        });
    }

    fn choice_controls(&mut self, ui: &mut egui::Ui, criterion: Criterion, options: &[Choice]) {
        let Some(filter) = self.choices.get(&criterion) else {
            return;
        };
        let multiple = matches!(filter, ChoiceFilter::Multiple(_));
        let selected = match filter {
            ChoiceFilter::Single(id) => options.iter().find(|option| option.id == *id).map_or_else(
                || "Значение удалено".to_owned(),
                |option| option.name.clone(),
            ),
            ChoiceFilter::Multiple(_) => {
                let count = options
                    .iter()
                    .filter(|option| filter.contains(option.id))
                    .count();
                format!("Несколько ({count})")
            }
        };
        let mut choose_multiple = false;
        let mut single = None;
        let remove = ui
            .horizontal(|ui| {
                ui.label(criterion.label());
                ui.small_button("×")
                    .on_hover_text("Удалить фильтр")
                    .clicked()
            })
            .inner;
        egui::ComboBox::from_id_salt(("contour_filter_choice", criterion))
            .width(ui.available_width().max(90.))
            .truncate()
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.set_min_width(220.);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                if !criterion.is_boolean() {
                    choose_multiple = ui.selectable_label(multiple, "Несколько…").clicked();
                }
                for option in options {
                    let name = option.elevation_mm.map_or_else(
                        || option.name.clone(),
                        |z| format!("{} · {z:.0} мм", option.name),
                    );
                    if ui
                        .selectable_label(!multiple && filter.contains(option.id), name)
                        .clicked()
                    {
                        single = Some(option.id);
                    }
                }
            });
        if remove {
            self.choices.remove(&criterion);
            self.matched = None;
        } else if let Some(id) = single {
            self.choices.insert(criterion, ChoiceFilter::Single(id));
            self.matched = None;
        } else if choose_multiple
            || multiple
                && ui
                    .button(if criterion == Criterion::Floor {
                        "Выбрать этажи…"
                    } else {
                        "Выбрать значения…"
                    })
                    .clicked()
        {
            self.draft = Some((
                criterion,
                options
                    .iter()
                    .filter(|option| filter.contains(option.id))
                    .map(|option| option.id)
                    .collect(),
            ));
        }
    }

    fn choices_dialog(&mut self, ctx: &egui::Context, options: &[Choice]) {
        let Some((criterion, selected)) = &mut self.draft else {
            return;
        };
        let criterion = *criterion;
        let mut confirm = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::unique(("contour_filter_values", criterion)))
            .show(ctx, |ui| {
                if criterion == Criterion::Floor {
                    ui.heading("Этажи для фильтра");
                } else {
                    ui.heading(criterion.label());
                }
                ui.set_min_width(220.);
                egui::ScrollArea::vertical()
                    .max_height(260.)
                    .show(ui, |ui| {
                        egui::Grid::new(("contour_filter_choice_table", criterion))
                            .striped(true)
                            .show(ui, |ui| {
                                let count = options
                                    .iter()
                                    .filter(|option| selected.contains(&option.id))
                                    .count();
                                let mut all_checked = !options.is_empty() && count == options.len();
                                let mixed = count > 0 && !all_checked;
                                if ui
                                    .add_enabled(
                                        !options.is_empty(),
                                        egui::Checkbox::new(&mut all_checked, "")
                                            .indeterminate(mixed),
                                    )
                                    .on_hover_text("Отметить / снять все")
                                    .changed()
                                {
                                    selected.clear();
                                    if all_checked {
                                        selected.extend(options.iter().map(|option| option.id));
                                    }
                                }
                                ui.strong(criterion.label());
                                if criterion == Criterion::Floor {
                                    ui.strong("Z, мм");
                                }
                                ui.end_row();
                                for option in options {
                                    let mut checked = selected.contains(&option.id);
                                    if ui
                                        .push_id(option.id, |ui| ui.checkbox(&mut checked, ""))
                                        .inner
                                        .changed()
                                    {
                                        if checked {
                                            selected.insert(option.id);
                                        } else {
                                            selected.remove(&option.id);
                                        }
                                    }
                                    ui.label(&option.name);
                                    if let Some(z) = option.elevation_mm {
                                        ui.label(format!("{z:.0}"));
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                ui.horizontal(|ui| {
                    confirm = ui
                        .add_enabled(
                            options.iter().any(|option| selected.contains(&option.id)),
                            egui::Button::new("Готово"),
                        )
                        .clicked();
                    cancel = ui.button("Отмена").clicked();
                });
            });
        if confirm {
            let (_, ids) = self.draft.take().unwrap();
            self.choices.insert(criterion, ChoiceFilter::Multiple(ids));
            self.matched = None;
        } else if cancel || response.should_close() {
            self.draft = None;
        }
    }
}

pub(super) fn window_button(ui: &mut egui::Ui, open: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::Vec2::splat(crate::plan_trace::app::ICON_BUTTON_SIZE),
        egui::Sense::click(),
    );
    let style = ui.style().interact_selectable(&response, open);
    let center = rect.center();
    let funnel = [
        [-8., -6.],
        [8., -6.],
        [2., 0.],
        [2., 5.],
        [-2., 7.],
        [-2., 0.],
    ]
    .map(|[x, y]| center + egui::vec2(x, y));
    ui.painter().rect_filled(rect, 3., style.bg_fill);
    ui.painter().add(egui::Shape::closed_line(
        funnel.to_vec(),
        Stroke::new(1.5_f32, style.fg_stroke.color),
    ));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), "Фильтр объектов")
    });
    response.on_hover_text("Фильтр объектов")
}

impl App {
    fn contour_filter_choices(&self, kind: Kind, criterion: Criterion) -> Vec<Choice> {
        if criterion == Criterion::SpaceType {
            return self
                .contours
                .iter()
                .filter(|c| c.kind == Kind::Space)
                .map(|c| self.space_type_name(c).to_owned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|value| {
                    Choice::named(
                        space_type_key(&value),
                        if value.is_empty() {
                            "Не задан".into()
                        } else {
                            value
                        },
                    )
                })
                .collect();
        }
        if !criterion.applies(kind) {
            return vec![];
        }
        let library = &self.stiffnesses;
        match criterion {
            Criterion::Floor => self
                .building
                .floors
                .iter()
                .map(|f| Choice {
                    id: f.id,
                    name: f.name.clone(),
                    elevation_mm: Some(f.elevation_mm),
                })
                .collect(),
            Criterion::Thickness => self
                .contours
                .iter()
                .filter(|c| c.kind == kind)
                .filter_map(|c| library.plate_thickness_mm.get(&c.id).map(|h| h.to_bits()))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(|h| Choice::named(h, format!("{} мм", f64::from_bits(h))))
                .collect(),
            Criterion::Section => std::iter::once(Choice::named(0, "Без сечения"))
                .chain(
                    library
                        .entries
                        .iter()
                        .filter(|(_, entry)| {
                            Some(entry.family.section_family()) == section_family(kind)
                        })
                        .map(|(&id, entry)| Choice::named(id, format!("{} · №{id}", entry.name))),
                )
                .collect(),
            Criterion::Material => {
                std::iter::once(Choice::named(0, "Без материала"))
                    .chain(library.elastic.iter().map(|(&id, material)| {
                        Choice::named(id, format!("{} · №{id}", material.name))
                    }))
                    .collect()
            }
            Criterion::Design => std::iter::once(Choice::named(0, "Без конструирования"))
                .chain(
                    library
                        .designs
                        .iter()
                        .filter(|(_, design)| {
                            design.bar == matches!(kind, Kind::Beam | Kind::Column)
                        })
                        .map(|(&id, design)| Choice::named(id, format!("{} · №{id}", design.name))),
                )
                .collect(),
            Criterion::Parent => std::iter::once(Choice::named(0, "Без родительского объекта"))
                .chain(
                    self.contours
                        .iter()
                        .filter(|c| match kind {
                            Kind::WallOpening => c.kind == Kind::Support,
                            Kind::LoadHole => c.kind == Kind::LoadArea,
                            _ => c.kind == Kind::Slab,
                        })
                        .map(|c| Choice::named(c.id, c.display_name())),
                )
                .collect(),
            Criterion::LoadCase => self
                .load_cases
                .iter()
                .map(|case| Choice::named(case.id, case.display_name()))
                .collect(),
            Criterion::LoadKind => vec![Choice::named(0, "Сила"), Choice::named(1, "Момент")],
            Criterion::LoadDirection => {
                let mut options = vec![
                    Choice::named(0, "X"),
                    Choice::named(1, "Y"),
                    Choice::named(2, "Z"),
                ];
                if kind == Kind::LoadLine {
                    options.push(Choice::named(3, "n(XOY)"));
                }
                if kind == Kind::LoadPoint {
                    options.extend([
                        Choice::named(4, "Mx"),
                        Choice::named(5, "My"),
                        Choice::named(6, "Mz"),
                    ]);
                }
                options
            }
            Criterion::LevelAnchor | Criterion::BottomAnchor | Criterion::TopAnchor => {
                let mut options = vec![
                    Choice::named(0, "От низа этажа"),
                    Choice::named(1, "От верха этажа"),
                ];
                if kind == Kind::Beam && criterion == Criterion::LevelAnchor {
                    options.push(Choice::named(2, "Свободная"));
                }
                options
            }
            Criterion::LinkedFloors => vec![
                Choice::named(1, "Связанные"),
                Choice::named(0, "Независимые"),
            ],
            Criterion::RigidLinkLinked => vec![
                Choice::named(1, "Связана с объектами"),
                Choice::named(0, "Ручная"),
            ],
            Criterion::Closed => vec![
                Choice::named(1, "Замкнутый"),
                Choice::named(0, "Незамкнутый"),
            ],
            Criterion::IndividualMesh => vec![
                Choice::named(1, "Индивидуальный"),
                Choice::named(0, "Из проекта (0)"),
            ],
            Criterion::RigidOffset
            | Criterion::BarRigidY
            | Criterion::BarRigidZ
            | Criterion::RegionMeshSize
            | Criterion::AnnotationWidth => {
                let mut values = self
                    .contours
                    .iter()
                    .filter(|c| c.kind == kind)
                    .map(|c| f64::from_bits(criterion.value(self, c)))
                    .filter(|v| v.is_finite())
                    .collect::<Vec<_>>();
                values.sort_unstable_by(f64::total_cmp);
                values.dedup();
                let mut options = if matches!(
                    criterion,
                    Criterion::RigidOffset | Criterion::BarRigidY | Criterion::BarRigidZ
                ) {
                    vec![Choice::named(0, "Без вставки (0 мм)")]
                } else {
                    vec![]
                };
                let include_zero = options.is_empty();
                options.extend(values.into_iter().filter(|v| *v != 0. || include_zero).map(
                    |value| {
                        let unit = if criterion == Criterion::AnnotationWidth {
                            "пкс"
                        } else {
                            "мм"
                        };
                        Choice::named(
                            offset_key(value),
                            if value == 0. && criterion == Criterion::RegionMeshSize {
                                "Не задан".into()
                            } else {
                                format!("{value} {unit}")
                            },
                        )
                    },
                ));
                options
            }
            Criterion::AnnotationColor => self
                .contours
                .iter()
                .filter(|c| c.kind == kind)
                .map(|c| criterion.value(self, c))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|color| Choice::named(color, format!("#{color:06X}")))
                .collect(),
            _ => vec![Choice::named(1, "Да"), Choice::named(0, "Нет")],
        }
    }

    #[cfg(test)]
    fn filtered_contour_ids(
        &self,
        kind: Kind,
        area: Option<(Comparison, f64)>,
        choices: &BTreeMap<Criterion, ChoiceFilter>,
    ) -> Vec<u64> {
        self.filtered_contour_ids_named(kind, area, choices, None)
    }

    fn filtered_contour_ids_named(
        &self,
        kind: Kind,
        area: Option<(Comparison, f64)>,
        choices: &BTreeMap<Criterion, ChoiceFilter>,
        name: Option<&str>,
    ) -> Vec<u64> {
        let name = name
            .map(|name| name.trim().to_lowercase())
            .filter(|name| !name.is_empty());
        self.contours
            .iter()
            .filter(|c| {
                c.kind == kind
                    && name
                        .as_ref()
                        .is_none_or(|name| c.display_name().to_lowercase().contains(name))
                    && choices.iter().all(|(&criterion, filter)| {
                        !criterion.applies(kind) || filter.contains(criterion.value(self, c))
                    })
                    && self.selectable(c)
            })
            .filter(|c| {
                area.is_none_or(|(comparison, limit)| {
                    let area_m2 = if c.kind == Kind::WallOpening {
                        let z = self.source_heights(c);
                        c.points.first().zip(c.points.get(1)).map_or(0., |(a, b)| {
                            (a[0] - b[0]).hypot(a[1] - b[1])
                                * (z.last().copied().unwrap_or(z[0]) - z[0]).abs()
                                / 1e6
                        })
                    } else {
                        geometry::area(&c.points) / 1e6
                    };
                    (c.points.len() >= 3 || c.kind == Kind::WallOpening && c.points.len() == 2)
                        && area_m2.is_finite()
                        && comparison.matches(area_m2, limit)
                })
            })
            .map(|c| c.id)
            .collect()
    }

    pub(super) fn contour_filter_window(&mut self, ctx: &egui::Context) {
        if !self.contour_filter.open {
            self.contour_filter.draft = None;
            return;
        }

        let mut open = self.contour_filter.open;
        let mut apply = None;
        let mut filter = std::mem::take(&mut self.contour_filter);
        egui::Window::new("Фильтр объектов")
            .open(&mut open)
            .collapsible(false)
            .default_size(egui::vec2(680., 440.))
            .min_size(egui::vec2(540., 250.))
            .resizable(true)
            .show(ctx, |ui| {
                ui.spacing_mut().scroll.floating = false;
                ui.spacing_mut().scroll.bar_width = 10.;
                let width = ui.available_width();
                let height = ui.available_height().max(180.);
                let types_width = (0.36 * width).clamp(185., 300.);
                let filters_width = (width - types_width - 2. * ui.spacing().item_spacing.x - 6.).max(260.);
                let types_height = (height - 28.).max(100.);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(types_width);
                        ui.set_min_height(height);
                        ui.strong("Тип объекта");
                        egui::ScrollArea::vertical()
                            .id_salt("filter_object_types")
                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                            .auto_shrink([false, false])
                            .max_height(types_height)
                            .show(ui, |ui| {
                                for kind in selection::KINDS
                                    .into_iter()
                                    .chain([Kind::Column, Kind::Foundation, Kind::PointRestraint])
                                {
                                    if kind == Kind::RigidLink && !self.building.enabled {
                                        continue;
                                    }
                                    let button = egui::Button::new(kind.label())
                                        .frame(false)
                                        .selected(filter.kind == kind)
                                        .wrap();
                                    if ui.add_sized([ui.available_width(), 24.], button).clicked() && filter.kind != kind {
                                        filter.kind = kind;
                                        filter.choices.retain(|criterion, choice| criterion.applies(kind) && self.contour_filter_choices(kind,*criterion).iter().any(|option|choice.contains(option.id)));
                                        filter.draft = None;
                                        filter.matched = None;
                                    }
                                }
                            });
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.set_width(filters_width);
                        ui.set_min_height(height);
                        ui.strong("Параметр и значение");
                        egui::ScrollArea::vertical()
                            .id_salt("filter_parameters")
                            .auto_shrink([false, false])
                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                            .max_height(types_height)
                            .show(ui, |ui| {
                        ui.set_min_width((filters_width - 20.).max(200.));
                        if filter.area_active() {
                            filter.area_controls(ui);
                        }
                        let mut invalid_choice = None;
                        let mut any_choice = filter.name.is_some();
                        let mut remove_name = false;
                        if let Some(name) = &mut filter.name {
                            ui.horizontal(|ui| {
                                ui.label("Наименование содержит");
                                remove_name = ui.small_button("×").on_hover_text("Удалить фильтр имени").clicked();
                            });
                            if ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY).hint_text("Часть наименования")).changed() {
                                filter.matched = None;
                            }
                        }
                        if remove_name {
                            filter.name = None;
                            filter.matched = None;
                            any_choice = false;
                        }
                        for criterion in Criterion::ALL {
                            if !criterion.applies(filter.kind) || !filter.choices.contains_key(&criterion) {
                                continue;
                            }
                            let options = self.contour_filter_choices(filter.kind, criterion);
                            filter.choice_controls(ui, criterion, &options);
                            if let Some(choice) = filter.choices.get(&criterion) {
                                any_choice = true;
                                if !options.iter().any(|option| choice.contains(option.id)) {
                                    invalid_choice = Some(criterion);
                                }
                            }
                        }
                        if !filter.area_active() && !any_choice {
                            ui.label("По типу объекта");
                        }
                        ui.menu_button("Добавить фильтр", |ui| {
                            // A menu with only one short item otherwise inherits
                            // an almost zero width inside this resizable pane.
                            ui.set_min_width(240.);
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            if ui.add_enabled(filter.name.is_none(),egui::Button::new("Наименование")).clicked() {
                                filter.name = Some(String::new());
                                filter.matched = None;
                                ui.close();
                            }
                            for criterion in Criterion::ALL {
                                if !criterion.applies(filter.kind) {
                                    continue;
                                }
                                if ui.add_enabled(!filter.choices.contains_key(&criterion), egui::Button::new(criterion.label())).clicked() {
                                    let value = match criterion {
                                        Criterion::Floor => self.building.active,
                                        Criterion::LoadCase => self.active_load,
                                        _ => self.contour_filter_choices(filter.kind,criterion).first().map_or(0, |choice|choice.id),
                                    };
                                    filter.choices.insert(criterion, ChoiceFilter::Single(value));
                                    filter.matched = None;
                                    ui.close();
                                }
                            }
                            if matches!(filter.kind, Kind::Hole | Kind::WallOpening) && ui.add_enabled(!filter.use_area, egui::Button::new("Площадь отверстия")).clicked() {
                                filter.use_area = true;
                                filter.matched = None;
                                ui.close();
                            }
                        });
                        let area = filter.area_active()
                            .then(|| filter.area_limit())
                            .flatten()
                            .map(|limit| (filter.comparison, limit));
                        let invalid = if filter.area_active() && area.is_none() {
                            Some("Введите неотрицательную площадь в м²".into())
                        } else {
                            invalid_choice.map(|criterion| format!("Выберите значения фильтра «{}»", criterion.label()))
                        };
                        let response = ui.add_enabled(invalid.is_none(), egui::Button::new("Выделить"));
                        if response
                            .on_hover_text("Учитываются видимость объектов и текущая область выделения по этажам")
                            .on_disabled_hover_text(invalid.unwrap_or_default())
                            .clicked()
                        {
                            apply = Some((filter.kind, area));
                        }
                        if let Some(count) = filter.matched {
                            ui.label(format!("Найдено: {count}"));
                        }
                        });
                    });
                });
            });
        filter.open = open;
        if open {
            if let Some((criterion, _)) = &filter.draft {
                let options = self.contour_filter_choices(filter.kind, *criterion);
                filter.choices_dialog(ctx, &options);
            }
        } else {
            filter.draft = None;
        }
        if let Some((kind, area)) = apply {
            let ids = self.filtered_contour_ids_named(
                kind,
                area,
                &filter.choices,
                filter.name.as_deref(),
            );
            filter.matched = Some(ids.len());
            self.status = format!("Выделено объектов: {}", ids.len());
            if !ids.is_empty() {
                self.select_ids(ids, egui::Modifiers::NONE);
            }
        }
        self.contour_filter = filter;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_window_resize_expands_the_parameter_fields() {
        let mut app = App::default();
        app.contour_filter.open = true;
        app.contour_filter.kind = Kind::Support;
        app.contour_filter
            .choices
            .insert(Criterion::Material, ChoiceFilter::Single(0));
        let ctx = egui::Context::default();
        let mut time = 0.;
        let mut frame = |app: &mut App, events: Vec<egui::Event>| {
            time += 0.1;
            crate::plan_trace::headless::pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1600., 1000.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| app.contour_filter_window(ctx),
            )
        };
        frame(&mut app, vec![]);
        frame(&mut app, vec![]);
        // Window::new hashes the optional text of its atoms in egui 0.38.
        let window = egui::Id::unique(Some("Фильтр объектов"));
        let before = ctx.memory(|m| m.area_rect(window)).unwrap();
        let fields = |out: &egui::FullOutput| {
            let header = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == "Параметр и значение" => {
                        Some(t.pos.x)
                    }
                    _ => None,
                })
                .unwrap();
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if r.rect.left() >= header - 1. && r.rect.height() < 40. =>
                    {
                        Some(r.rect.width())
                    }
                    _ => None,
                })
                .fold(0., f32::max)
        };
        let narrow = fields(&frame(&mut app, vec![]));
        let start = before.max - egui::vec2(3., 3.);
        let end = start + egui::vec2(350., 150.);
        frame(&mut app, vec![egui::Event::PointerMoved(start)]);
        frame(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(&mut app, vec![egui::Event::PointerMoved(end)]);
        frame(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: end,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let out = frame(&mut app, vec![]);
        let after = ctx.memory(|m| m.area_rect(window)).unwrap();
        assert!(
            after.width() > before.width() + 200.,
            "{before:?} => {after:?}"
        );
        assert!(
            fields(&out) > narrow + 150.,
            "fields: {narrow} => {}",
            fields(&out)
        );
    }

    fn rectangle(id: u64, kind: Kind, width: f64) -> Contour {
        Contour {
            auxiliary_style: None,
            id,
            kind,
            points: vec![[0., 0.], [width, 0.], [width, 1000.], [0., 1000.]],
            name: String::new(),
            placement: Default::default(),
            mesh_size_mm: 0.,
            column_angle: 0.,
            calculate_effective_length: false,
            restraint_mask: 4,
            use_foundation: false,
            foundation: None,
            grid: None,
            support_open: false,
            load: None,
            refinement: None,
            parent: None,
            curves: vec![],
        }
    }

    #[test]
    fn load_mesh_constraint_filter_combines_with_the_floor_and_visibility() {
        use crate::plan_trace::loads::{ForceUnits, LoadData, Magnitude};

        let mut app = App::default();
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        app.spatial.enabled = true;
        app.selection_all_floors = true;
        let criterion = Criterion::LoadMeshConstraint;
        for kind in [Kind::LoadPoint, Kind::LoadLine, Kind::LoadArea] {
            assert!(criterion.applies(kind));
            app.contours = (1..=4)
                .map(|id| {
                    let mut contour = rectangle(id, kind, 1000.);
                    if kind != Kind::LoadArea {
                        contour
                            .points
                            .truncate(if kind == Kind::LoadPoint { 1 } else { 2 });
                    }
                    contour.load = Some(LoadData {
                        direction: Default::default(),
                        moment: false,
                        additive: false,
                        name: String::new(),
                        mesh_constraint: id != 2,
                        case_id: 1,
                        magnitude: Magnitude {
                            value: 5.,
                            units: ForceUnits::TonForce,
                        },
                        closed: kind == Kind::LoadArea,
                    });
                    contour
                })
                .collect();
            app.building.contour_floors.insert(3, 2);
            app.view_visibility.contours.insert(4);
            let mut filters = BTreeMap::from([(criterion, ChoiceFilter::Single(1))]);
            assert_eq!(app.filtered_contour_ids(kind, None, &filters), vec![1, 3]);
            filters.insert(Criterion::Floor, ChoiceFilter::Single(2));
            assert_eq!(app.filtered_contour_ids(kind, None, &filters), vec![3]);
            filters.remove(&Criterion::Floor);
            filters.insert(criterion, ChoiceFilter::Single(0));
            assert_eq!(app.filtered_contour_ids(kind, None, &filters), vec![2]);
        }
        assert!(!criterion.applies(Kind::LoadHole));
        assert!(!criterion.applies(Kind::Slab));
    }

    #[test]
    fn hole_area_uses_strict_comparison_and_current_selection_scope() {
        let mut app = App::default();
        app.contours = vec![
            rectangle(1, Kind::Hole, 500.),
            rectangle(2, Kind::Hole, 1250.),
            rectangle(3, Kind::Hole, 2000.),
            rectangle(4, Kind::Hole, 2500.),
            rectangle(5, Kind::Hole, 3000.),
            rectangle(6, Kind::Slab, 4000.),
        ];
        app.contours[2].points.reverse();
        app.view_visibility.contours.insert(4);
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        app.building.contour_floors.insert(5, 2);
        app.contour_filter.value = "1,25".into();
        let limit = app.contour_filter.area_limit().unwrap();
        let empty = BTreeMap::new();
        let holes = |app: &App, comparison| {
            app.filtered_contour_ids(Kind::Hole, Some((comparison, limit)), &empty)
        };
        assert_eq!(holes(&app, Comparison::Less), vec![1]);
        assert_eq!(holes(&app, Comparison::Greater), vec![3]);
        assert_eq!(app.filtered_contour_ids(Kind::Slab, None, &empty), vec![6]);

        app.spatial.enabled = true;
        assert_eq!(holes(&app, Comparison::Greater), vec![3]);
        let single = BTreeMap::from([(Criterion::Floor, ChoiceFilter::Single(2))]);
        assert!(app
            .filtered_contour_ids(Kind::Hole, None, &single)
            .is_empty());
        app.selection_all_floors = true;
        assert_eq!(holes(&app, Comparison::Greater), vec![3, 5]);
        assert_eq!(app.filtered_contour_ids(Kind::Hole, None, &single), vec![5]);
        let multiple = BTreeMap::from([(
            Criterion::Floor,
            ChoiceFilter::Multiple(BTreeSet::from([1, 2])),
        )]);
        let area = Some((Comparison::Greater, limit));
        assert_eq!(
            app.filtered_contour_ids(Kind::Hole, area, &multiple),
            vec![3, 5]
        );
        assert_eq!(
            app.filtered_contour_ids(Kind::Slab, None, &multiple),
            vec![6]
        );
        app.building.hidden_floors.insert(2);
        assert_eq!(holes(&app, Comparison::Greater), vec![3]);
        assert!(app
            .filtered_contour_ids(Kind::Hole, None, &single)
            .is_empty());
        app.selection_filter[1] = false;
        assert!(holes(&app, Comparison::Greater).is_empty());
    }

    #[test]
    fn slab_filters_intersect_and_follow_current_assignments() {
        use crate::plan_trace::loads::{ForceUnits, Magnitude};
        use crate::plan_trace::stiffness::{Design, ElasticMaterial, NamedMaterial};
        let mut app = App::default();
        app.contours = (1..=5).map(|id| rectangle(id, Kind::Slab, 1000.)).collect();
        app.contours[0].placement.slab_rigid_z_mm = 100.;
        app.contours[1].placement.slab_rigid_z_mm = -125.;
        app.contours[2].placement.slab_rigid_z_mm = 100.;
        app.contours[3].placement.slab_rigid_z_mm = -0.;
        app.contours[4].placement.slab_rigid_z_mm = 100.;
        app.view_visibility.contours.insert(5);
        app.stiffnesses.plate_thickness_mm =
            BTreeMap::from([(1, 200.), (2, 300.), (3, 200.), (4, 300.), (5, 300.)]);
        let elastic = ElasticMaterial {
            e_mpa: 30000.,
            nu: 0.2,
            rho: Magnitude {
                value: 2.5,
                units: ForceUnits::TonForce,
            },
        };
        for id in [10, 11] {
            app.stiffnesses.elastic.insert(
                id,
                NamedMaterial {
                    name: "Бетон".into(),
                    primary: elastic,
                    alternative: elastic,
                    concrete: None,
                },
            );
        }

        app.stiffnesses.contour_materials = BTreeMap::from([(1, 10), (2, 10), (3, 11), (5, 10)]);
        for id in [20, 21] {
            app.stiffnesses.designs.insert(
                id,
                Design {
                    name: "Плита".into(),
                    bar: false,
                    settings: Default::default(),
                },
            );
        }

        app.stiffnesses.contour_designs = BTreeMap::from([(1, 20), (2, 20), (3, 21), (5, 20)]);
        let choices = BTreeMap::from([
            (
                Criterion::Thickness,
                ChoiceFilter::Multiple(BTreeSet::from([200f64.to_bits(), 300f64.to_bits()])),
            ),
            (Criterion::Material, ChoiceFilter::Single(10)),
            (Criterion::Design, ChoiceFilter::Single(20)),
            (
                Criterion::RigidOffset,
                ChoiceFilter::Multiple(BTreeSet::from([offset_key(100.), offset_key(-125.)])),
            ),
        ]);
        assert_eq!(app.filtered_contour_ids(Kind::Slab, None, &choices), [1, 2]);

        let absent = BTreeMap::from([
            (Criterion::Material, ChoiceFilter::Single(0)),
            (Criterion::Design, ChoiceFilter::Single(0)),
            (Criterion::RigidOffset, ChoiceFilter::Single(0)),
        ]);
        assert_eq!(app.filtered_contour_ids(Kind::Slab, None, &absent), [4]);
        assert_eq!(
            app.contour_filter_choices(Kind::Slab, Criterion::RigidOffset)
                .iter()
                .map(|option| option.id)
                .collect::<Vec<_>>(),
            [0, offset_key(-125.), offset_key(100.)]
        );
    }

    #[test]
    fn wall_uses_rigid_zone_generation_instead_of_a_fictitious_insert() {
        let mut app = App::default();
        app.contours = vec![
            rectangle(1, Kind::Support, 1000.),
            rectangle(2, Kind::Hole, 1000.),
        ];
        app.stiffnesses.plate_thickness_mm.insert(1, 200.);
        app.contours[0].placement.wall_rigid_zones = true;
        let wall = BTreeMap::from([
            (Criterion::Thickness, ChoiceFilter::Single(200f64.to_bits())),
            (Criterion::WallRigidZones, ChoiceFilter::Single(1)),
        ]);
        assert_eq!(app.filtered_contour_ids(Kind::Support, None, &wall), [1]);
        assert!(!Criterion::RigidOffset.applies(Kind::Support));
        assert!(app
            .contour_filter_choices(Kind::Support, Criterion::RigidOffset)
            .is_empty());
        assert_eq!(app.filtered_contour_ids(Kind::Hole, None, &wall), [2]);
    }

    fn source(id: u64, kind: Kind) -> Contour {
        let mut c = rectangle(id, kind, 1000.);
        if matches!(kind, Kind::Column | Kind::LoadPoint | Kind::PointRestraint) {
            c.points.truncate(1);
        } else if matches!(
            kind,
            Kind::Beam
                | Kind::Support
                | Kind::Restraint
                | Kind::RigidLink
                | Kind::WallOpening
                | Kind::LoadLine
                | Kind::Auxiliary
                | Kind::Axis
        ) {
            c.points.truncate(2);
            c.support_open = true;
        }
        c
    }

    #[test]
    fn wind_receiver_filter_combines_with_floor_and_excludes_hidden_slabs() {
        let mut app = App::default();
        app.contours = (1..=4).map(|id| rectangle(id, Kind::Slab, 3000.)).collect();
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        app.spatial.enabled = true;
        app.selection_all_floors = true;
        for c in &mut app.contours {
            c.placement.receives_wind = c.id != 2;
        }
        app.building.contour_floors.insert(3, 2);
        app.view_visibility.contours.insert(4);
        let mut filters = BTreeMap::from([(Criterion::ReceivesWind, ChoiceFilter::Single(1))]);
        assert_eq!(
            app.filtered_contour_ids(Kind::Slab, None, &filters),
            vec![1, 3]
        );
        filters.insert(Criterion::Floor, ChoiceFilter::Single(2));
        assert_eq!(
            app.filtered_contour_ids(Kind::Slab, None, &filters),
            vec![3]
        );
        assert!(!Criterion::ReceivesWind.applies(Kind::Beam));
    }
    #[test]
    fn space_types_filter_exact_classifications_including_unassigned() {
        let mut app = App::default();
        app.contours = (1..=3)
            .map(|id| rectangle(id, Kind::Space, 3000.))
            .collect();
        app.contours[0].placement.space_type = "Помещение".into();
        app.contours[1].placement.space_type = "Лестница".into();
        let filters = BTreeMap::from([(
            Criterion::SpaceType,
            ChoiceFilter::Single(space_type_key("Помещение")),
        )]);
        assert_eq!(
            app.filtered_contour_ids(Kind::Space, None, &filters),
            vec![1]
        );
        assert_eq!(
            app.contour_filter_choices(Kind::Space, Criterion::SpaceType)
                .len(),
            3
        );
        assert!(!Criterion::SpaceType.applies(Kind::Slab));
    }
    #[test]
    fn structural_families_filter_real_materials_designs_and_bar_offsets() {
        use crate::plan_trace::stiffness::{Design, ElasticMaterial, Family, NamedMaterial};
        let mut app = App::default();
        app.contours = vec![
            source(1, Kind::Beam),
            source(2, Kind::Column),
            source(3, Kind::Slab),
            source(4, Kind::Beam),
        ];
        let elastic = ElasticMaterial {
            e_mpa: 30000.,
            nu: 0.2,
            rho: crate::plan_trace::loads::Magnitude {
                value: 2.5,
                units: crate::plan_trace::loads::ForceUnits::TonForce,
            },
        };
        for id in [10, 11] {
            app.stiffnesses.elastic.insert(
                id,
                NamedMaterial {
                    name: format!("Материал {id}"),
                    primary: elastic,
                    alternative: elastic,
                    concrete: None,
                },
            );
        }
        for (id, bar) in [(20, true), (21, false)] {
            app.stiffnesses.designs.insert(
                id,
                Design {
                    name: format!("Конструирование {id}"),
                    bar,
                    settings: Default::default(),
                },
            );
        }
        for (kind, id, family, design) in [
            (Kind::Beam, 1, Family::Beam, 20),
            (Kind::Column, 2, Family::Column, 20),
            (Kind::Slab, 3, Family::Slab, 21),
        ] {
            let (criterion, section) = if family.is_plate() {
                app.stiffnesses.plate_thickness_mm.insert(id, 200.);
                app.stiffnesses.contour_materials.insert(id, 10);
                app.stiffnesses.contour_designs.insert(id, design);
                (Criterion::Thickness, 200f64.to_bits())
            } else {
                let section = app.stiffnesses.add(family, Default::default());
                app.stiffnesses.assignments.insert(id, section);
                app.stiffnesses.elastic_assignments.insert(section, 10);
                app.stiffnesses.design_assignments.insert(section, design);
                (Criterion::Section, section)
            };
            if kind == Kind::Beam {
                app.stiffnesses.assignments.insert(4, section);
                app.stiffnesses.contour_materials.insert(4, 11);
            }
            let filters = BTreeMap::from([
                (criterion, ChoiceFilter::Single(section)),
                (Criterion::Material, ChoiceFilter::Single(10)),
                (Criterion::Design, ChoiceFilter::Single(design)),
            ]);
            assert_eq!(app.filtered_contour_ids(kind, None, &filters), vec![id]);
            assert!(app
                .contour_filter_choices(kind, criterion)
                .iter()
                .any(|c| c.id == section));
            assert!(!app
                .contour_filter_choices(kind, Criterion::Design)
                .iter()
                .any(|c| c.id == if design == 20 { 21 } else { 20 }));
        }
        app.contours[0].placement.rigid_yz_mm = [-100., 250.];
        app.contours[3].placement.rigid_yz_mm = [-100., 0.];
        let filters = BTreeMap::from([
            (
                Criterion::BarRigidY,
                ChoiceFilter::Single(offset_key(-100.)),
            ),
            (Criterion::BarRigidZ, ChoiceFilter::Single(offset_key(250.))),
        ]);
        assert_eq!(app.filtered_contour_ids(Kind::Beam, None, &filters), [1]);
        assert!(app
            .contour_filter_choices(Kind::Beam, Criterion::BarRigidY)
            .iter()
            .any(|c| c.id == offset_key(-100.)));
    }

    #[test]
    fn point_forces_moments_and_load_holes_filter_their_actual_meaning() {
        use crate::plan_trace::loads::{
            Direction, ForceUnits, LoadCase, LoadData, LoadType, Magnitude,
        };
        let mut app = App::default();
        app.show_loads = true;
        app.load_cases.push(LoadCase {
            id: 2,
            name: "Ветер".into(),
            kind: LoadType::Temporary,
            gamma_f: 1.,
            gamma_l: 1.,
        });
        let load = |case_id, direction, moment| LoadData {
            case_id,
            direction,
            moment,
            magnitude: Magnitude {
                value: 2.,
                units: ForceUnits::TonForce,
            },
            name: String::new(),
            mesh_constraint: true,
            additive: false,
            closed: false,
        };
        app.contours = vec![
            source(1, Kind::LoadArea),
            source(2, Kind::LoadHole),
            source(3, Kind::LoadPoint),
            source(4, Kind::LoadPoint),
            source(5, Kind::LoadLine),
        ];
        app.contours[0].load = Some(load(2, Direction::Z, false));
        app.contours[1].parent = Some(1);
        app.contours[1].load = Some(load(1, Direction::Y, false)); // A stale legacy copy must not override the owner.
        app.contours[2].load = Some(load(1, Direction::X, false));
        app.contours[3].load = Some(load(2, Direction::X, true));
        app.contours[4].load = Some(load(1, Direction::NormalXoy, false));
        // An explicit tree selection makes these case objects visible together.
        app.tree_load_selection.extend(1..=5);
        let force = BTreeMap::from([
            (Criterion::LoadKind, ChoiceFilter::Single(0)),
            (Criterion::LoadDirection, ChoiceFilter::Single(0)),
        ]);
        let moment = BTreeMap::from([
            (Criterion::LoadKind, ChoiceFilter::Single(1)),
            (Criterion::LoadDirection, ChoiceFilter::Single(4)),
        ]);
        assert_eq!(app.filtered_contour_ids(Kind::LoadPoint, None, &force), [3]);
        assert_eq!(
            app.filtered_contour_ids(Kind::LoadPoint, None, &moment),
            [4]
        );
        let normal = BTreeMap::from([(Criterion::LoadDirection, ChoiceFilter::Single(3))]);
        assert_eq!(app.filtered_contour_ids(Kind::LoadLine, None, &normal), [5]);
        let hole = BTreeMap::from([
            (Criterion::Parent, ChoiceFilter::Single(1)),
            (Criterion::LoadCase, ChoiceFilter::Single(2)),
            (Criterion::LoadDirection, ChoiceFilter::Single(2)),
        ]);
        assert_eq!(app.filtered_contour_ids(Kind::LoadHole, None, &hole), [2]);
        assert!(!Criterion::LoadMeshConstraint.applies(Kind::LoadHole));
        app.view_visibility.contours.insert(4);
        assert!(app
            .filtered_contour_ids(Kind::LoadPoint, None, &moment)
            .is_empty());
    }

    #[test]
    fn restraint_dofs_floor_links_movement_and_name_combine_without_hidden_objects() {
        let mut app = App::default();
        app.contours = (1..=4).map(|id| source(id, Kind::PointRestraint)).collect();
        app.contours[0].name = "Опора у ЯДРА".into();
        for c in &mut app.contours {
            c.restraint_mask = 1 | 4 | 16;
        }
        for c in &mut app.contours[..2] {
            c.placement.floor_group = Some(100);
        }
        app.contours[0].placement.movement_locked = true;
        let filters = BTreeMap::from([
            (Criterion::LinkedFloors, ChoiceFilter::Single(1)),
            (Criterion::MovementLock, ChoiceFilter::Single(1)),
            (Criterion::RestraintZ, ChoiceFilter::Single(1)),
            (Criterion::RotationY, ChoiceFilter::Single(1)),
            (Criterion::RotationZ, ChoiceFilter::Single(0)),
        ]);
        assert_eq!(
            app.filtered_contour_ids_named(Kind::PointRestraint, None, &filters, Some(" ядра ")),
            [1]
        );
        assert!(app
            .filtered_contour_ids_named(Kind::PointRestraint, None, &filters, Some("фасад"))
            .is_empty());
        app.view_visibility.contours.insert(1);
        assert!(app
            .filtered_contour_ids_named(Kind::PointRestraint, None, &filters, Some("ядра"))
            .is_empty());
        assert!(!Criterion::Floor.applies(Kind::Axis));
        assert!(!Criterion::LinkedFloors.applies(Kind::Axis));
        assert!(Criterion::MovementLock.applies(Kind::Axis));
        assert!(Criterion::AnnotationColor.applies(Kind::Axis));
    }

    #[test]
    fn annotation_choices_are_unique_and_follow_shared_style_defaults() {
        let mut app = App::default();
        app.drawing_visibility.axes_color = [12, 34, 56];
        app.contours = vec![
            source(1, Kind::Axis),
            source(2, Kind::Axis),
            source(3, Kind::Axis),
        ];
        app.contours[2].auxiliary_style = Some(crate::plan_trace::model::LineStyle {
            color: [255, 0, 0],
            width: 5.,
        });
        let colors = app.contour_filter_choices(Kind::Axis, Criterion::AnnotationColor);
        assert_eq!(colors.len(), 2);
        let shared = Criterion::AnnotationColor.value(&app, &app.contours[0]);
        let filters = BTreeMap::from([
            (Criterion::AnnotationColor, ChoiceFilter::Single(shared)),
            (
                Criterion::AnnotationWidth,
                ChoiceFilter::Single(offset_key(2.)),
            ),
        ]);
        assert_eq!(app.filtered_contour_ids(Kind::Axis, None, &filters), [1, 2]);
        let widths = app.contour_filter_choices(Kind::Axis, Criterion::AnnotationWidth);
        assert_eq!(
            widths.iter().map(|v| v.id).collect::<Vec<_>>(),
            [offset_key(2.), offset_key(5.)]
        );
    }

    #[test]
    fn wall_opening_filters_use_clipped_vertical_area_and_floor() {
        let mut app = App::default();
        app.begin(Kind::Support);
        app.sketch_click([0., 0.], false);
        app.sketch_click([6000., 0.], false);
        app.finish();
        let parent = app.selected.unwrap();
        app.begin(Kind::WallOpening);
        app.sketch_click([1000., 0.], false);
        app.sketch_click([2500., 0.], false);
        let id = app.selected.unwrap();
        app.contours
            .iter_mut()
            .find(|c| c.id == id)
            .unwrap()
            .placement
            .wall_opening_bottom_mm = -500.;
        let floor = app.building.owner(parent);
        let choices = BTreeMap::from([(
            Criterion::Floor,
            ChoiceFilter::Multiple(BTreeSet::from([floor])),
        )]);
        assert_eq!(
            app.filtered_contour_ids(Kind::WallOpening, Some((Comparison::Less, 2.5)), &choices),
            [id]
        );
        assert!(app
            .filtered_contour_ids(
                Kind::WallOpening,
                Some((Comparison::Greater, 2.5)),
                &choices
            )
            .is_empty());
        app.selection_filter[14] = false;
        assert!(app
            .filtered_contour_ids(Kind::WallOpening, None, &choices)
            .is_empty());
    }
}
