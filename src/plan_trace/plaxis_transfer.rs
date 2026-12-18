//! Materialize the bottom actions of selected vertical members as point loads.
use super::*;
use crate::plan_trace::{
    building_mesh::WELD_TOLERANCE_MM as EPS,
    fem::shell::element_actions::{self, PhysicalElement},
    loads::{Direction, ForceUnits, LoadCase, LoadData, Magnitude},
};
use std::collections::BTreeSet;

impl App {
    fn reaction_loads_locked(&self) -> bool {
        // Meshing locks all categories. Only an explicit load lock prevents
        // creating a separate case from actions at existing nodes.
        self.loads_locked
            && self
                .locks_before_auto
                .as_ref()
                .is_none_or(|(_, flags)| flags[0])
    }

    pub(in crate::plan_trace::app) fn reaction_transfer_menu(&mut self, ui: &mut egui::Ui) {
        if !self.result_by_combinations
            || !self
                .contours
                .iter()
                .any(|c| matches!(c.kind, Kind::Support | Kind::Column) && self.is_selected(c.id))
        {
            return;
        }
        if ui
            .add_enabled(
                self.analysis.is_some() && !self.reaction_loads_locked(),
                egui::Button::new("Преобразовать в загружение"),
            )
            .on_disabled_hover_text(if self.analysis.is_none() {
                "Выполните линейный расчёт всего каркаса"
            } else {
                "Снимите флажок «Блокировать нагрузки» в разделе «Блокировка объектов»"
            })
            .on_hover_text(
                "Собирает силы и моменты по низу выделенных стен и колонн из текущего сочетания",
            )
            .clicked()
        {
            self.status = match self.create_reaction_load_case() {
                Ok(message) | Err(message) => message,
            };
            ui.close();
        }
    }

    pub(super) fn create_reaction_load_case(&mut self) -> Result<String, String> {
        if self.reaction_loads_locked() {
            return Err("Нагрузки заблокированы".into());
        }
        let combo = self
            .combinations
            .iter()
            .find(|c| self.result_by_combinations && c.id == self.active_combination)
            .ok_or("Выберите сочетание нагрузок")?;
        let weights = self.view_weights()?;
        let variant = combo.fixed_variant.unwrap_or(self.combination_variant);
        let members: BTreeMap<_, _> = self
            .contours
            .iter()
            .filter(|c| matches!(c.kind, Kind::Support | Kind::Column) && self.is_selected(c.id))
            .map(|c| (c.id, self.source_heights(c)[0]))
            .collect();
        if members.is_empty() {
            return Err("Выделите стены или колонны, которые передают нагрузку".into());
        }
        let actions = self.selected_bottom_actions(&members, &weights)?;
        let mut export_combo = combo.clone();
        let case_id = self.next_load;
        let next_load = case_id.checked_add(1).ok_or("Исчерпаны ID загружений")?;
        let next_combination = self
            .next_combination
            .checked_add(1)
            .ok_or("Исчерпаны ID сочетаний")?;
        let mut case = LoadCase::new(case_id);
        case.name = format!(
            "Усилия от стен и колонн {} · {} · {}",
            case_id,
            combo.display_name(),
            variant.label()
        );
        export_combo.id = self.next_combination;
        export_combo.name = format!(
            "{} · PLAXIS {} · {}",
            combo.display_name(),
            case_id,
            variant.label()
        );
        export_combo.fixed_variant = Some(variant);
        export_combo.coefficients.insert(case_id, 1.);
        let mut next_object = self.next_id;
        let mut generated = Vec::new();
        for action in actions.values() {
            let [x, y, z] = action.xyz;
            let floor = self
                .building
                .floors
                .iter()
                .min_by(|a, b| {
                    (a.elevation_mm - z)
                        .abs()
                        .total_cmp(&(b.elevation_mm - z).abs())
                })
                .ok_or("Нет этажей для размещения нагрузок")?;
            for (axis, direction) in [Direction::X, Direction::Y, Direction::Z]
                .into_iter()
                .enumerate()
            {
                let force = if direction == Direction::Z {
                    -action.force[axis]
                } else {
                    action.force[axis]
                };
                for (value, moment) in [(force, false), (action.moment[axis], true)] {
                    if value.abs() < 0.5e-9 {
                        continue;
                    }
                    let id = next_object;
                    next_object = next_object.checked_add(1).ok_or("Исчерпаны ID объектов")?;
                    let c = Contour {
                        id,
                        kind: Kind::LoadPoint,
                        points: vec![[x, y]],
                        parent: None,
                        support_open: true,
                        placement: model::Placement {
                            slab: model::LevelRef {
                                offset_mm: z - floor.elevation_mm,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                        load: Some(LoadData {
                            direction,
                            moment,
                            additive: false,
                            mesh_constraint: false,
                            name: format!("Передача · {}", direction.label(moment)),
                            case_id,
                            magnitude: Magnitude {
                                value,
                                units: ForceUnits::KiloNewton,
                            },
                            closed: false,
                        }),
                        auxiliary_style: None,
                        name: String::new(),
                        mesh_size_mm: 0.,
                        column_angle: 0.,
                        calculate_effective_length: false,
                        restraint_mask: 4,
                        use_foundation: false,
                        foundation: None,
                        grid: None,
                        refinement: None,
                        curves: vec![],
                    };
                    model::validate_candidate(&self.contours, &c)?;
                    generated.push((c, floor.id));
                }
            }
        }
        if generated.is_empty() {
            return Err(
                "В выбранном сочетании нет ненулевых усилий по низу выделенных объектов".into(),
            );
        }
        let combo_name = export_combo.name.clone();
        let count = generated.len();
        let ids = generated.iter().map(|(c, _)| c.id).collect::<Vec<_>>();
        let display_floor = generated[0].1;
        let added = self.next_id..next_object;
        self.push_load_transfer_undo();
        for combo in &mut self.combinations {
            // Missing coefficients of ordinary cases default to one.
            combo.coefficients.insert(case_id, 0.);
        }
        self.active_combination = export_combo.id;
        self.combinations.push(export_combo);
        self.active_load = case_id;
        self.load_cases.push(case);
        self.next_load = next_load;
        self.next_combination = next_combination;
        self.next_id = next_object;
        for (c, floor) in generated {
            self.building.contour_floors.insert(c.id, floor);
            // Point moments normally require mesh nodes. These came from
            // those very nodes, so their addition needs no retriangulation.
            self.mesh_input.push(c.clone());
            self.contours.push(c);
        }
        self.sync_mesh_object_owners();
        for key in [&mut self.analysis_input, &mut self.alternative_cache.input]
            .into_iter()
            .flatten()
        {
            key.transfers.push((case_id, added.clone()));
        }
        self.combination_cache = None;
        self.source_view = None;
        self.poll_analysis();
        self.input_locked = false;
        self.restore_manual_locks();
        self.show_results = false;
        self.show_loads = true;
        self.change_floor(display_floor);
        self.select_ids(ids, egui::Modifiers::NONE);
        self.rebuild_index();
        self.invalidate_scene_buffers();
        Ok(format!(
            "Нагрузок {count}, узлов {}. Выбрано сочетание «{combo_name}». Ctrl+Z — отменить",
            actions.len()
        ))
    }

    fn selected_bottom_actions(
        &self,
        members: &BTreeMap<u64, f64>,
        weights: &[(u64, f64)],
    ) -> Result<BTreeMap<[i64; 3], PointAction>, String> {
        let (mesh, analysis) = self.plaxis_static_solution(weights)?;
        let sources = mesh.calculation_sources(&self.contours)?;
        self.with_numbering_scene(|scene| {
            let selected = scene
                .surfaces
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    Some((s.support?, PhysicalElement::Surface(i), s.nodes.as_slice()))
                })
                .chain(
                    scene
                        .beams
                        .iter()
                        .enumerate()
                        .map(|(i, b)| (b.id, PhysicalElement::Beam(i), b.nodes.as_slice())),
                )
                .filter_map(|(id, element, nodes)| Some((id, *members.get(&id)?, element, nodes)))
                .collect::<Vec<_>>();
            let mut interior = vec![false; scene.xyz.len()];
            let mut found = BTreeSet::new();
            for &(id, bottom, _, nodes) in &selected {
                for &n in nodes {
                    let z = scene.xyz[n][2];
                    if z > bottom + EPS {
                        interior[n] = true;
                    } else if (z - bottom).abs() <= EPS {
                        found.insert(id);
                    }
                }
            }
            if let Some(id) = members.keys().find(|id| !found.contains(id)) {
                return Err(format!(
                    "У объекта {id} нет расчётных узлов на нижней отметке"
                ));
            }
            let mut points = BTreeMap::new();
            for (_, bottom, element, nodes) in selected {
                let transfers = |n: usize| !interior[n] && (scene.xyz[n][2] - bottom).abs() <= EPS;
                if !nodes.iter().copied().any(transfers) {
                    continue;
                }
                for action in element_actions::nodal_actions(
                    mesh,
                    scene,
                    &sources,
                    &self.load_cases,
                    &self.materials,
                    self.element_type,
                    &self.support_height,
                    self.gravity,
                    self.mesh_built_size,
                    &analysis.cases,
                    None,
                    weights,
                    element,
                )? {
                    if transfers(action.node) {
                        add_point_action(
                            &mut points,
                            scene.xyz[action.node],
                            action.force_kn.map(|v| -v),
                            action.moment_knm.map(|v| -v),
                        )?;
                    }
                }
            }
            points.retain(|_, p| nonzero(p.force) || nonzero(p.moment));
            Ok(points)
        })?
    }
}
