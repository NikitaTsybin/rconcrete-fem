//! Project-owned named graphs; only the active graph is held by the editor.
use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Named {
    pub id: u64,
    pub name: String,
    pub graph: Data,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Collection {
    pub active: u64,
    pub entries: Vec<Named>,
}
impl Collection {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.entries.len() > 64 {
            return Err("В проекте допускается до 64 генераторов".into());
        }
        let mut ids = BTreeSet::new();
        let mut objects = BTreeSet::new();
        for entry in &self.entries {
            if entry.id == 0
                || entry.id == u64::MAX
                || !ids.insert(entry.id)
                || entry.name.trim().is_empty()
                || entry.name.len() > 512
            {
                return Err("Некорректные имена или ID генераторов".into());
            }
            entry.graph.validate()?;
            let reserved = entry
                .graph
                .owned
                .values()
                .chain(entry.graph.reserved.values())
                .copied()
                .collect::<BTreeSet<_>>();
            if reserved.iter().any(|id| !objects.insert(*id)) {
                return Err("Один элемент принадлежит нескольким генераторам".into());
            }
        }
        if self.active != 0 && !ids.contains(&self.active) {
            return Err("Не найден активный генератор".into());
        }
        Ok(())
    }
}
impl State {
    pub(crate) fn collection(&self) -> Collection {
        let mut entries = self.stored.clone();
        // Preserve legacy in-memory callers which edit the graph before opening its window.
        let active = if self.active_id == 0 && self.data != Data::default() {
            1
        } else {
            self.active_id
        };
        if active != 0 {
            entries.push(Named {
                id: active,
                name: if self.name.trim().is_empty() {
                    format!("Генератор {active}")
                } else {
                    self.name.trim().to_owned()
                },
                graph: self.data.clone(),
            });
        }
        for e in &mut entries {
            let _ = e.graph.upgrade_parameter_ports();
        }
        entries.sort_by_key(|e| e.id);
        Collection { active, entries }
    }
    pub(crate) fn restore_collection(
        collection: Option<Collection>,
        legacy: Data,
        contours: &[Contour],
    ) -> Self {
        let mut c = collection.unwrap_or_else(|| Collection {
            active: 1,
            entries: vec![Named {
                id: 1,
                name: "Генератор 1".into(),
                graph: legacy,
            }],
        });
        let ids = contours.iter().map(|c| c.id).collect::<BTreeSet<_>>();
        for e in &mut c.entries {
            let _ = e.graph.upgrade_parameter_ports();
            e.graph.owned.retain(|_, id| ids.contains(id));
            e.graph.normalize_binding();
        }
        let active = c
            .entries
            .iter()
            .position(|e| e.id == c.active)
            .or_else(|| (!c.entries.is_empty()).then_some(0));
        let mut state = State::default();
        if let Some(i) = active {
            let e = c.entries.remove(i);
            state.active_id = e.id;
            state.name = e.name;
            state.data = e.graph;
        }
        state.stored = c.entries;
        state.remember_applied();
        state
    }
    pub(crate) fn ensure_active(&mut self) {
        if self.active_id == 0 {
            self.active_id = 1;
            self.name = "Генератор 1".into();
        }
    }
    pub(crate) fn add_named(&mut self) -> Result<u64, String> {
        if self.stored.len() + usize::from(self.active_id != 0) >= 64 {
            return Err("В проекте уже 64 генератора".into());
        }
        let id = self
            .stored
            .iter()
            .map(|e| e.id)
            .chain(std::iter::once(self.active_id))
            .max()
            .unwrap_or(0)
            + 1;
        self.stored.push(Named {
            id,
            name: format!("Генератор {id}"),
            graph: Data::default(),
        });
        self.activate(id)?;
        Ok(id)
    }
    pub(crate) fn activate(&mut self, id: u64) -> Result<(), String> {
        if id == self.active_id {
            self.open = true;
            return Ok(());
        }
        if id != self.active_id {
            let i = self
                .stored
                .iter()
                .position(|e| e.id == id)
                .ok_or("Не найден генератор")?;
            let e = self.stored.remove(i);
            if self.active_id != 0 {
                self.stored.push(Named {
                    id: self.active_id,
                    name: if self.name.trim().is_empty() {
                        format!("Генератор {}", self.active_id)
                    } else {
                        self.name.trim().to_owned()
                    },
                    graph: self.data.clone(),
                });
            }
            let stored = std::mem::take(&mut self.stored);
            *self = State {
                data: e.graph,
                active_id: e.id,
                name: e.name,
                stored,
                ..Default::default()
            };
        }
        self.remember_applied();
        self.open = true;
        Ok(())
    }
}
impl App {
    pub(crate) fn generators_tree(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Генераторы")
            .id_salt("project_generators")
            .show(ui, |ui| {
                if ui.button("+ Добавить генератор").clicked() {
                    if let Err(e) = self.update_live_generator() {
                        self.status = e;
                        return;
                    }
                    self.push_generator_undo();
                    match self.generator.add_named() {
                        Ok(_) => {
                            self.generator.editor.model_undo = true;
                            self.cancel();
                        }
                        Err(e) => self.status = e,
                    }
                }
                let mut entries = self
                    .generator
                    .stored
                    .iter()
                    .map(|e| (e.id, e.name.clone()))
                    .collect::<Vec<_>>();
                if self.generator.active_id != 0 {
                    entries.push((
                        self.generator.active_id,
                        if self.generator.name.trim().is_empty() {
                            format!("Генератор {}", self.generator.active_id)
                        } else {
                            self.generator.name.clone()
                        },
                    ));
                }
                entries.sort_by_key(|e| e.0);
                for (id, name) in entries {
                    let response = ui.selectable_label(
                        self.generator.open && self.generator.active_id == id,
                        &name,
                    );
                    if response.double_clicked() {
                        if let Err(e) = self.update_live_generator() {
                            self.status = e;
                            return;
                        }
                        let _ = self.generator.activate(id);
                        self.cancel();
                    }
                    response.context_menu(|ui| {
                        if ui.button("Редактировать").clicked() {
                            if let Err(e) = self.update_live_generator() {
                                self.status = e;
                                return;
                            }
                            let _ = self.generator.activate(id);
                            self.cancel();
                            ui.close_menu();
                        }
                    });
                }
                if self.generator.active_id == 0 {
                    ui.small("Добавьте генератор для построения графа.");
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn compact(data: &mut Data, x: f64) {
        let grid = data
            .nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::Grid)
            .unwrap();
        grid.nx = 1;
        grid.ny = 1;
        grid.origin[0] = x;
        let levels = data
            .nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::Levels)
            .unwrap();
        levels.above = 1;
        levels.below = 0;
    }
    #[test]
    fn independent_generators_persist_reapply_and_undo_without_cross_ownership() {
        let mut app = App::new_project();
        app.generator.add_named().unwrap();
        compact(&mut app.generator.data, 0.);
        app.generator.name = "Корпус A".into();
        app.apply_generator().unwrap();
        let first = app.generator.data.owned.clone();
        let first_contours = app.contours.clone();
        let second = app.generator.add_named().unwrap();
        compact(&mut app.generator.data, 20000.);
        app.generator.name = "Корпус B".into();
        app.apply_generator().unwrap();
        let second_ids = app.generator.data.owned.clone();
        let all = app.contours.clone();
        assert!(first_contours.iter().all(|c| app.contours.contains(c)));
        app.generator.activate(1).unwrap();
        assert_eq!(app.generator.data.owned, first);
        app.apply_generator().unwrap();
        assert_eq!(app.contours.len(), all.len());
        assert!(second_ids
            .values()
            .all(|id| app.contours.iter().any(|c| c.id == *id)));
        app.generator.activate(second).unwrap();
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::Grid)
            .unwrap()
            .dx = 7000.;
        app.apply_generator().unwrap();
        assert!(app.undo_contour_edit());
        assert_eq!(app.generator.data.owned, second_ids);
        assert_eq!(app.generator.collection().entries.len(), 2);
        let bytes = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::new_project();
        restored
            .apply_project(
                serde_json::from_slice(&bytes).unwrap(),
                "generators.slab.zip".into(),
            )
            .unwrap();
        assert_eq!(restored.generator.collection(), app.generator.collection());
        restored.generator.activate(1).unwrap();
        assert_eq!(restored.generator.data.owned, first);
        restored.generator.activate(second).unwrap();
        restored.apply_generator().unwrap();
        assert_eq!(restored.contours.len(), all.len());
    }
    #[test]
    fn legacy_graph_migrates_and_duplicate_ownership_is_rejected() {
        let mut legacy = Data::default();
        let state = State::restore_collection(None, legacy.clone(), &[]);
        assert_eq!(state.collection().entries.len(), 1);
        legacy.upgrade_parameter_ports().unwrap();
        assert_eq!(state.data, legacy);
        let mut state = State::default();
        assert!(state.collection().entries.is_empty());
        state.add_named().unwrap();
        state.data.owned.insert("x".into(), 123);
        state.add_named().unwrap();
        assert_eq!(state.stored[0].graph.owned["x"], 123);
        state.data.owned.insert("y".into(), 123);
        assert!(state.collection().validate().is_err());
    }
}
