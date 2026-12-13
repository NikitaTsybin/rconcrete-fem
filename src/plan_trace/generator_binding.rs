//! Persistent source-node ownership and coalesced updates of applied graphs.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Owner {
    pub generator: u64,
    pub node: u64,
}
#[derive(Default)]
pub(super) struct Binding {
    pub owners: BTreeMap<u64, Owner>,
    pub applied: Option<Data>,
    pub dirty: bool,
    pub changed_at: Option<Instant>,
}
pub(super) fn source_node(key: &str) -> Option<u64> {
    key.split(':').next()?.parse().ok()
}
impl Data {
    pub(super) fn graph_signature(&self) -> u64 {
        let mut graph = self.clone();
        let _ = graph.upgrade_parameter_ports();
        let mut nodes = graph.nodes;
        for node in &mut nodes {
            node.position = [0.; 2];
        }
        serde_json::to_vec(&(&nodes, &graph.edges))
            .unwrap_or_default()
            .iter()
            .fold(0xcbf29ce484222325_u64, |hash, byte| {
                (hash ^ *byte as u64).wrapping_mul(0x100000001b3)
            })
    }
    pub(super) fn normalize_binding(&mut self) {
        if !self.owned.is_empty() {
            self.applied = true;
        }
        self.reserved.extend(self.owned.clone());
        if self.applied && self.applied_revision == 0 {
            self.applied_revision = self.graph_signature();
        }
        if self.applied && self.applied_graph.is_none() {
            self.applied_graph = Some(editor::Snapshot::new(self));
        }
    }
    pub(super) fn validate_binding(&self) -> Result<(), String> {
        if let Some(baseline) = &self.applied_graph {
            let mut graph = self.clone();
            graph.applied_graph = None;
            baseline.restore_graph(&mut graph);
            graph.validate()?;
        }
        if self.reserved.len() > LIMIT * 4 {
            return Err("Слишком много сохранённых связей генератора".into());
        }
        let mut ids = BTreeMap::new();
        for (key, &id) in self.reserved.iter().chain(&self.owned) {
            if id == 0 || id == u64::MAX || ids.insert(id, key).is_some_and(|old| old != key) {
                return Err("Повторные или некорректные ID связей генератора".into());
            }
        }
        Ok(())
    }
}
impl State {
    pub(super) fn owner(&self, id: u64) -> Option<Owner> {
        self.binding.owners.get(&id).copied()
    }
    pub(crate) fn max_reserved_id(&self) -> u64 {
        self.data
            .reserved
            .values()
            .chain(self.data.owned.values())
            .chain(
                self.stored
                    .iter()
                    .flat_map(|e| e.graph.reserved.values().chain(e.graph.owned.values())),
            )
            .copied()
            .max()
            .unwrap_or(0)
    }
    pub(super) fn rebuild_owners(&mut self) {
        let mut owners = BTreeMap::new();
        let mut add = |generator: u64, graph: &Data| {
            for (key, &id) in &graph.owned {
                owners.insert(
                    id,
                    Owner {
                        generator,
                        node: source_node(key).unwrap_or(0),
                    },
                );
            }
        };
        if self.active_id != 0 {
            add(self.active_id, &self.data);
        }
        for e in &self.stored {
            add(e.id, &e.graph);
        }
        self.binding.owners = owners;
    }
    pub(super) fn remember_applied(&mut self) {
        self.data.normalize_binding();
        self.binding.applied = self.data.applied.then(|| {
            let mut graph = self.data.clone();
            if let Some(baseline) = &self.data.applied_graph {
                baseline.restore_graph(&mut graph);
            }
            graph
        });
        self.binding.dirty =
            self.data.applied && self.data.applied_revision != self.data.graph_signature();
        self.binding.changed_at = None;
        self.rebuild_owners();
    }
    pub(crate) fn undo_collection(&self) -> Collection {
        let mut collection = self.collection();
        if let Some(applied) = &self.binding.applied {
            if let Some(e) = collection
                .entries
                .iter_mut()
                .find(|e| e.id == self.active_id)
            {
                e.graph = applied.clone();
            }
        }
        collection
    }
    pub(super) fn set_node_enabled(&mut self, id: u64, enabled: bool) {
        if !self
            .data
            .node(id)
            .is_ok_and(|n| n.kind.element() && n.enabled != enabled)
        {
            return;
        }
        self.checkpoint();
        self.data
            .nodes
            .iter_mut()
            .find(|n| n.id == id)
            .unwrap()
            .enabled = enabled;
        self.changed();
    }
    fn live_needed(&self) -> bool {
        self.binding.dirty
            && self.data.applied
            && self.data.applied_revision != self.data.graph_signature()
    }
}
impl App {
    pub(crate) fn generator_readonly(&self, id: u64) -> bool {
        self.generator.owner(id).is_some() || self.spaces.readonly.contains(&id)
    }
    pub(crate) fn generator_source_description(&self, id: u64) -> Option<String> {
        if let Some([space, _]) = self
            .contours
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| c.placement.space_load)
        {
            return Some(format!(
                "Нагрузка пространства {space}. Измените её в типе пространства."
            ));
        }
        let source = self.generator.owner(id)?;
        let (name, graph) = if source.generator == self.generator.active_id {
            (self.generator.name.as_str(), &self.generator.data)
        } else {
            let e = self
                .generator
                .stored
                .iter()
                .find(|e| e.id == source.generator)?;
            (e.name.as_str(), &e.graph)
        };
        let label = graph
            .node(source.node)
            .map_or("Удалённый узел", |n| n.kind.label());
        Some(format!("{name} · узел {} «{label}»", source.node))
    }
    pub(crate) fn open_generator_source(&mut self, id: u64) {
        if let Some(source) = self.generator.owner(id) {
            if source.generator != self.generator.active_id {
                if let Err(e) = self.update_live_generator() {
                    self.status = e;
                    return;
                }
            }
            if self.generator.activate(source.generator).is_ok() {
                self.generator
                    .select_node(source.node, egui::Modifiers::NONE);
                self.generator
                    .editor
                    .reveal_node(&self.generator.data, source.node);
            }
        }
    }
    /// One transactional replacement after a graph edit; invalid graphs keep the last valid model.
    pub(crate) fn update_live_generator(&mut self) -> Result<bool, String> {
        if !self.generator.live_needed() {
            self.generator.binding.dirty = false;
            return Ok(false);
        }
        self.generator.binding.dirty = false;
        match self.apply_generator() {
            Ok(count) => {
                self.generator.editor.clear_history();
                self.generator.editor.model_undo = true;
                self.generator.message = format!("Модель обновлена: {count} элементов");
                Ok(true)
            }
            Err(e) => {
                self.generator.message = format!("Модель не обновлена: {e}");
                Err(e)
            }
        }
    }
    pub(crate) fn generator_live_tick(&mut self, ctx: &egui::Context) {
        if !self.generator.binding.dirty || !self.generator.data.applied {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        if self
            .generator
            .binding
            .changed_at
            .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
            || ctx.input(|i| i.pointer.any_down())
            || ctx.egui_wants_keyboard_input()
            || self.mesh_job.is_some()
            || self.analysis_job.is_some()
            || self.alternative_job.is_some()
        {
            return;
        }
        let _ = self.update_live_generator();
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
        grid.origin = [x, 0.7];
        let levels = data
            .nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::Levels)
            .unwrap();
        levels.above = 1;
        levels.below = 0;
    }
    fn fixture() -> App {
        let mut app = App::new_project();
        compact(&mut app.generator.data, 0.4);
        app.apply_generator().unwrap();
        app
    }
    fn columns(app: &App) -> BTreeSet<u64> {
        app.contours
            .iter()
            .filter(|c| c.kind == Kind::Column)
            .map(|c| c.id)
            .collect()
    }
    #[test]
    fn disabling_reenabling_and_roundtrip_keep_source_links_and_element_ids() {
        let mut app = fixture();
        let original = app.contours.clone();
        let ids = columns(&app);
        assert_eq!(ids.len(), 4);
        for &id in &ids {
            assert_eq!(
                app.generator.owner(id),
                Some(Owner {
                    generator: 1,
                    node: 4
                })
            );
        }
        app.generator.set_node_enabled(4, false);
        assert!(app.update_live_generator().unwrap());
        assert!(columns(&app).is_empty());
        assert_eq!(app.contours.len(), 2);
        assert!(app.undo_contour_edit());
        assert_eq!(app.contours, original);
        assert!(app.generator.data.node(4).unwrap().enabled);
        assert!(ids.iter().all(|id| app.generator_readonly(*id)));
        app.generator.set_node_enabled(4, false);
        assert!(app.update_live_generator().unwrap());
        assert!(columns(&app).is_empty());
        let bytes = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::new_project();
        restored
            .apply_project(
                serde_json::from_slice(&bytes).unwrap(),
                "generator-off.zip".into(),
            )
            .unwrap();
        assert!(restored.next_id > *ids.last().unwrap());
        assert!(columns(&restored).is_empty());
        restored.generator.set_node_enabled(4, true);
        restored.update_live_generator().unwrap();
        assert_eq!(columns(&restored), ids);
        assert!(restored
            .contours
            .iter()
            .all(|c| restored.generator_readonly(c.id)));
    }
    #[test]
    fn generated_objects_remain_selectable_but_direct_mutation_and_rounding_are_blocked() {
        let mut app = fixture();
        let id = *columns(&app).first().unwrap();
        app.select_only(Some(id));
        assert!(app.is_selected(id));
        assert!(!app.contour_editable(id));
        assert!(!app.contour_removable(id));
        assert!(app.movement_blocked(id));
        let before = app.contours.clone();
        app.remove();
        app.property_apply(
            &[object_properties::Item::Contour(id)],
            object_properties::Change::Name("manual".into()),
            egui::Id::unique("readonly-name"),
        );
        app.property_apply(
            &[object_properties::Item::Contour(id)],
            object_properties::Change::Offset(0, 123.),
            egui::Id::unique("readonly-z"),
        );
        assert_eq!(app.contours, before);
        app.select_only(None);
        assert_eq!(app.round_coordinates().unwrap(), 0);
        assert_eq!(app.contours, before);
        assert!(app
            .generator_source_description(id)
            .unwrap()
            .contains("узел 4"));
    }
    #[test]
    fn disconnected_and_empty_outputs_remove_only_their_own_objects() {
        let mut app = fixture();
        let ids = columns(&app);
        let first = app
            .generator
            .data
            .owned
            .values()
            .copied()
            .collect::<BTreeSet<_>>();
        app.generator.add_named().unwrap();
        compact(&mut app.generator.data, 20000.);
        app.apply_generator().unwrap();
        let second = app
            .generator
            .data
            .owned
            .values()
            .copied()
            .collect::<BTreeSet<_>>();
        assert!(first.iter().all(|id| app.generator_readonly(*id)));
        app.generator.activate(1).unwrap();
        app.generator
            .data
            .edges
            .retain(|e| !(e.from == 4 && e.to == 5));
        app.generator.changed();
        app.update_live_generator().unwrap();
        assert!(ids
            .iter()
            .all(|id| !app.contours.iter().any(|c| c.id == *id)));
        assert!(second
            .iter()
            .all(|id| app.contours.iter().any(|c| c.id == *id) && app.generator_readonly(*id)));
        app.generator.data.connect(4, 5, 0).unwrap();
        app.generator.changed();
        app.update_live_generator().unwrap();
        assert!(ids
            .iter()
            .all(|id| app.contours.iter().any(|c| c.id == *id)));
        app.generator.data.edges.retain(|e| e.to != 5);
        app.generator.changed();
        app.update_live_generator().unwrap();
        assert_eq!(
            app.contours.iter().map(|c| c.id).collect::<BTreeSet<_>>(),
            second
        );
        assert!(app.generator.data.owned.is_empty());
        assert!(app.undo_contour_edit());
        assert!(first
            .iter()
            .all(|id| app.contours.iter().any(|c| c.id == *id)));
    }
    #[test]
    fn invalid_changes_keep_last_valid_model_and_layout_does_not_regenerate() {
        let mut app = fixture();
        let before = app.contours.clone();
        let history = app.history.len();
        app.generator.data.nodes[0].position[0] += 80.;
        app.generator.changed();
        assert!(!app.update_live_generator().unwrap());
        assert_eq!(app.history.len(), history);
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.id == 4)
            .unwrap()
            .width = 0.;
        app.generator.changed();
        assert!(app.update_live_generator().is_err());
        assert_eq!(app.contours, before);
        assert_eq!(app.history.len(), history);
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.id == 4)
            .unwrap()
            .width = 500.;
        app.generator.changed();
        app.update_live_generator().unwrap();
        assert!(app.undo_contour_edit());
        assert_eq!(app.contours, before);
        assert_eq!(app.generator.data.node(4).unwrap().width, 400.);
    }
    #[test]
    fn pending_edit_survives_save_and_restores_correct_undo_baseline() {
        let mut app = fixture();
        let before = app.contours.clone();
        app.generator.set_node_enabled(4, false);
        let bytes = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::new_project();
        restored
            .apply_project(
                serde_json::from_slice(&bytes).unwrap(),
                "pending-generator.zip".into(),
            )
            .unwrap();
        assert!(restored.update_live_generator().unwrap());
        assert!(columns(&restored).is_empty());
        assert!(restored.undo_contour_edit());
        assert_eq!(restored.contours, before);
        assert!(restored.generator.data.node(4).unwrap().enabled);
        assert!(!restored.update_live_generator().unwrap());
    }
}
