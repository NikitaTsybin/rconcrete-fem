def candidates(doc, records, selected, schema, scope, kind, element_type):
    known = by_model_id(
        doc, records, scoped_elements(doc, element_type, schema, scope, kind), element_type
    )
    by_uid = {
        str(element.UniqueId): (model_id, element, link)
        for model_id, (element, link) in known.items()
    }
    for element in selected:
        if isinstance(element, element_type):
            uid = str(element.UniqueId)
            by_uid.setdefault(uid, ("revit:" + uid, element, None))
    return list(by_uid.values())


class Levels:
    def __init__(self, reference, linked):
        self.reference = {level["id"]: level for level in reference}
        self.ids = {
            link["level_uid"]: link["level_id"]
            for _, _, link in linked
            if link is not None and link.get("level_id") in self.reference and link.get("level_uid")
        }
        self.new = {}

    def id_for(self, level):
        if not isinstance(level, DB.Level):
            raise BridgeError("У элемента нет уровня Revit.")
        uid = str(level.UniqueId)
        if uid in self.ids:
            return self.ids[uid]
        z = round(mm(level.ProjectElevation), 6)
        match = next(
            (item["id"] for item in self.reference.values() if abs(item["z_mm"] - z) <= LEVEL_TOLERANCE_MM),
            None,
        )
        if match is None:
            for item in list(self.reference.values()) + list(self.new.values()):
                if abs(item["z_mm"] - z) < MIN_FEM_FLOOR_SPACING_MM - 1e-6:
                    raise BridgeError("Новый уровень Revit ближе 100 мм к другому этажу FEM.")
            match = "revit:" + uid
            self.new[match] = {"id": match, "name": str(level.Name), "z_mm": z, "top_mm": z + 3000.0}
        self.ids[uid] = match
        return match

    def payload(self, used_ids):
        result = []
        all_levels = sorted(
            list(self.reference.values()) + [self.new[id_] for id_ in used_ids if id_ in self.new],
            key=lambda item: item["z_mm"],
        )
        for index, item in enumerate(all_levels):
            if item["id"] in used_ids:
                if item["id"] in self.new and index + 1 < len(all_levels):
                    item = dict(item, top_mm=all_levels[index + 1]["z_mm"])
                result.append(item)
        return result


def floor_outline(doc, floor):
    # Shape-edited and sloped floors cannot be represented by a single XY polygon.
    editor = floor.GetSlabShapeEditor()
    if editor is not None and editor.IsEnabled:
        raise BridgeError("Форма плиты изменена инструментом редактирования подэлементов.")
    faces = DB.HostObjectUtils.GetTopFaces(floor)
    elevations = []
    for reference in faces:
        face = floor.GetGeometryObjectFromReference(reference)
        if not isinstance(face, DB.PlanarFace) or abs(abs(face.FaceNormal.Z) - 1.0) > 1e-7:
            raise BridgeError("Плита не горизонтальная.")
        elevations.append(face.Origin.Z)
    if not elevations or mm(max(elevations) - min(elevations)) > GEOMETRY_TOLERANCE_MM:
        raise BridgeError("У плиты нет единой верхней отметки.")
    sketch = doc.GetElement(floor.SketchId)
    if sketch is None:
        raise BridgeError("Эскиз плиты недоступен.")
    profiles = [(index, read_curve_loop(curves)) for index, curves in enumerate(sketch.Profile)]
    if not profiles:
        raise BridgeError("Эскиз плиты пуст.")
    outside_index, outline = max(profiles, key=lambda item: abs(polygon_area(item[1])))
    holes = [(index, points) for index, points in profiles if index != outside_index]
    if any(not all(contains(outline, point) for point in points) for _, points in holes):
        raise BridgeError("Эскиз содержит несколько отдельных внешних границ.")
    return outline, holes, elevations[0]


def read_floor(doc, floor, model_id, levels):
    outline, holes, top = floor_outline(doc, floor)
    structure = floor.FloorType.GetCompoundStructure()
    if structure is None or structure.GetWidth() <= 0:
        raise BridgeError("Не удалось получить толщину плиты.")
    width = structure.GetWidth()
    level = doc.GetElement(floor.LevelId)
    return {
        "id": model_id, "revit_id": str(floor.UniqueId),
        "level_id": levels.id_for(level), "z_mm": round(mm(top - width / 2), 6),
        "thickness_mm": round(mm(width), 6), "points": outline,
    }, holes


def read_wall(doc, wall, model_id, levels):
    if (
        wall.WallType.Kind != DB.WallKind.Basic
        or wall.CrossSection != DB.WallCrossSection.Vertical
        or wall.SketchId != DB.ElementId.InvalidElementId
    ):
        raise BridgeError("Поддерживаются только базовые вертикальные стены без изменённого профиля.")
    param = DB.BuiltInParameter
    if (
        require_param(wall, param.WALL_TOP_IS_ATTACHED).AsInteger()
        or require_param(wall, param.WALL_BOTTOM_IS_ATTACHED).AsInteger()
    ):
        raise BridgeError("Стена прикреплена к геометрии сверху или снизу.")
    curve = wall.Location.Curve if isinstance(wall.Location, DB.LocationCurve) else None
    if not isinstance(curve, DB.Line) or not curve.IsBound:
        raise BridgeError("Ось стены должна быть отрезком.")
    if require_param(wall, param.WALL_KEY_REF_PARAM).AsInteger() != 0:
        raise BridgeError("Для стены установите привязку «Осевая линия стены».")
    level = doc.GetElement(require_param(wall, param.WALL_BASE_CONSTRAINT).AsElementId())
    if not isinstance(level, DB.Level):
        raise BridgeError("У стены отсутствует базовый уровень.")
    bottom = level.ProjectElevation + require_param(wall, param.WALL_BASE_OFFSET).AsDouble()
    top_level_id = require_param(wall, param.WALL_HEIGHT_TYPE).AsElementId()
    top_level = doc.GetElement(top_level_id) if top_level_id != DB.ElementId.InvalidElementId else None
    if isinstance(top_level, DB.Level):
        top = top_level.ProjectElevation + require_param(wall, param.WALL_TOP_OFFSET).AsDouble()
    else:
        top = bottom + require_param(wall, param.WALL_USER_HEIGHT_PARAM).AsDouble()
    if top <= bottom or wall.Width <= 0:
        raise BridgeError("Некорректная высота или толщина.")
    return {
        "id": model_id, "revit_id": str(wall.UniqueId), "level_id": levels.id_for(level),
        "bottom_z_mm": round(mm(bottom), 6), "top_z_mm": round(mm(top), 6),
        "thickness_mm": round(mm(wall.Width), 6),
        "points": [xy(curve.GetEndPoint(index)) for index in (0, 1)],
    }


def read_opening(opening, model_id, floor_ids):
    host = opening.Host
    floor_id = floor_ids.get(str(host.UniqueId)) if isinstance(host, DB.Floor) else None
    if floor_id is None:
        raise BridgeError("В обмене отсутствует родительская плита. При необходимости выделите и её.")
    if opening.IsRectBoundary:
        a, b = [xy(point) for point in opening.BoundaryRect]
        points = [a, [b[0], a[1]], b, [a[0], b[1]]]
    else:
        points = read_curve_loop(opening.BoundaryCurves)
    return {"id": model_id, "revit_id": str(opening.UniqueId), "slab_id": floor_id, "points": points}


def collect_revit_model(doc, uidoc, model, scope, extra=(), include_selection=True):
    selected = ([doc.GetElement(id_) for id_ in uidoc.Selection.GetElementIds()] if include_selection else []) + list(extra)
    schema = get_schema()
    slabs = candidates(doc, model["slabs"], selected, schema, scope, "slabs", DB.Floor)
    walls = candidates(doc, model["walls"], selected, schema, scope, "walls", DB.Wall)
    openings = candidates(doc, model["holes"], selected, schema, scope, "holes", DB.Opening)
    members = {kind: candidates(doc, model[kind], [e for e in selected if is_member(e, kind)],
                              schema, scope, kind, DB.FamilyInstance) for kind in ("beams", "columns")}
    levels = Levels(model["levels"], slabs + walls + members["beams"] + members["columns"])
    changes = {"version": 1, "slabs": [], "walls": [], "holes": [], "beams": [], "columns": []}
    floor_ids = {}
    warnings = []
    prior_holes = {item["revit_id"]: item for item in model["holes"] if item.get("revit_id")}
    for model_id, element, _ in slabs:
        try:
            slab, sketch_holes = read_floor(doc, element, model_id, levels)
            changes["slabs"].append(slab)
            floor_ids[slab["revit_id"]] = model_id
            for index, points in sketch_holes:
                # A sketch loop has no independent Revit element. Use the owning
                # floor and native profile order for repeat imports.
                uid = "{}#loop:{}".format(slab["revit_id"], index)
                previous = prior_holes.get(uid)
                changes["holes"].append({
                    "id": previous["id"] if previous else "revit:" + uid,
                    "revit_id": uid, "slab_id": model_id, "points": points,
                })
        except Exception as error:
            warnings.append("Плита {}: {}".format(element.Id, error))
    for model_id, element, _ in walls:
        try:
            changes["walls"].append(read_wall(doc, element, model_id, levels))
        except Exception as error:
            warnings.append("Стена {}: {}".format(element.Id, error))
    for model_id, element, _ in openings:
        try:
            changes["holes"].append(read_opening(element, model_id, floor_ids))
        except Exception as error:
            warnings.append("Отверстие {}: {}".format(element.Id, error))
    for kind in ("beams", "columns"):
        previous = {item["id"]: item for item in model[kind]}
        for model_id, element, _ in members[kind]:
            try:
                changes[kind].append(read_member(doc, element, model_id, levels, kind, previous.get(model_id)))
            except Exception as error:
                warnings.append("{} FEM {} / Revit {}: {}".format(
                    "Балка" if kind == "beams" else "Колонна", model_id, element.Id, error_detail(error)))
    for kind in ("slabs", "walls", "holes"):
        before = {item["id"]: item["points"] for item in model[kind]}
        for item in changes[kind]:
            original = before.get(item["id"])
            if original is not None and same_outline(original, item["points"]):
                item["points"] = original
    used_ids = {item["level_id"] for kind in ("slabs", "walls", "beams", "columns") for item in changes[kind]}
    changes["levels"] = levels.payload(used_ids)
    changes["project_id"] = model.get("project_id", "")
    changes["document_id"] = str(doc.ProjectInformation.UniqueId)
    return changes, warnings


def send(site, code):
    session, scope = open_session(site, code)
    revision, model = fetch_model(session)
    if model.get("project_id"):
        scope = stable_scope(site, model)
    doc, uidoc = active_document()
    changes, warnings = collect_revit_model(doc, uidoc, model, scope)
    if (changes["beams"] or changes["columns"]) and not model.get("_members_supported", True):
        raise BridgeError("Открытая вкладка FEM использует старую версию обмена без балок и колонн. "
                          "Сохраните проект, обновите FEM и начните обмен с новым кодом.")
    if not any(changes[kind] for kind in ("slabs", "walls", "holes", "beams", "columns")):
        return report(
            "Поддерживаемых элементов для отправки нет. Сначала получите FEM → Revit"
            " или выделите новые плиты, стены, отверстия, балки и колонны в Revit.\n", warnings
        )
    response = request_json(session + "/changes", {"revision": revision, "model": changes})
    if not isinstance(response, dict) or not response.get("change_id"):
        raise BridgeError("Сервер не подтвердил получение изменений.")
    return report(
        "Revit → FEM\nПередано плит: {} · стен: {} · отверстий: {}\n"
        "Передано балок: {} · колонн: {}\n"
        "Та же вкладка FEM применит изменения автоматически и покажет статус.\n".format(
            len(changes["slabs"]), len(changes["walls"]), len(changes["holes"]),
            len(changes["beams"]), len(changes["columns"])
        ),
        warnings,
    )
