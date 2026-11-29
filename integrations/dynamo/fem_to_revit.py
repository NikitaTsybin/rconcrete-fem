@contextmanager
def transaction_scope(transaction, start_error):
    failure = None
    try:
        if transaction.Start() != DB.TransactionStatus.Started:
            raise BridgeError(start_error)
        yield transaction
    except Exception as error:
        failure = error
        raise
    finally:
        try:
            try:
                if transaction.GetStatus() == DB.TransactionStatus.Started:
                    transaction.RollBack()
            finally:
                transaction.Dispose()
        except Exception as cleanup_error:
            if failure is None:
                raise
            raise BridgeError("{}\nОшибка закрытия транзакции: {}".format(
                error_detail(failure), cleanup_error
            )) from failure


def run_transaction(doc, action):
    with transaction_scope(DB.Transaction(doc, "Rconcrete FEM"), "Не удалось начать транзакцию Revit.") as transaction:
        result = action()
        if transaction.Commit() != DB.TransactionStatus.Committed:
            raise BridgeError("Revit отклонил изменение.")
        return result


def find_level(doc, levels, record):
    desired_z = internal(record["z_mm"])
    for level in levels:
        if abs(mm(level.ProjectElevation - desired_z)) <= LEVEL_TOLERANCE_MM:
            return level
    names = {str(level.Name) for level in levels}
    base = str(record["name"]).translate(str.maketrans("", "", "\\:{}[]|;<>?~\r\n"))[:120].strip() or "Этаж"
    base = "FEM " + base
    name = base
    suffix = 2
    while name in names:
        name = "{} ({})".format(base, suffix)
        suffix += 1
    level = DB.Level.Create(doc, desired_z)
    level.Name = name
    return level


def type_for_width(doc, kind, thickness_mm):
    width = internal(thickness_mm)
    if width <= 0:
        raise BridgeError("Толщина должна быть больше нуля.")
    if kind == "slabs":
        options = [
            item for item in DB.FilteredElementCollector(doc).OfClass(clr.GetClrType(DB.FloorType))
            if not item.IsFoundationSlab and item.GetCompoundStructure() is not None
        ]
        base = doc.GetElement(DB.Floor.GetDefaultFloorType(doc, False))
    else:
        options = [
            item for item in DB.FilteredElementCollector(doc).OfClass(clr.GetClrType(DB.WallType))
            if item.Kind == DB.WallKind.Basic and item.GetCompoundStructure() is not None
        ]
        base = None
    name = "Rconcrete FEM {} {:.4f} mm".format(kind, thickness_mm)
    names = {str(require_param(item, DB.BuiltInParameter.SYMBOL_NAME_PARAM).AsString()): item for item in options}
    if name in names and abs(mm(names[name].GetCompoundStructure().GetWidth() - width)) <= GEOMETRY_TOLERANCE_MM:
        return names[name]
    if not options:
        raise BridgeError("В шаблоне Revit нет базового типа плиты или стены.")
    base = base if base in options else options[0]
    original = base.GetCompoundStructure()
    layers = list(original.GetLayers())
    structural_layer = next(
        (layer for layer in layers if layer.Function == DB.MaterialFunctionAssignment.Structure),
        layers[0] if layers else None,
    )
    material_id = structural_layer.MaterialId if structural_layer is not None else DB.ElementId.InvalidElementId
    candidate_name = name
    suffix = 2
    while candidate_name in names:
        candidate_name = "{} ({})".format(name, suffix)
        suffix += 1
    element_type = base.Duplicate(candidate_name)
    structure = DB.CompoundStructure.CreateSingleLayerCompoundStructure(
        DB.MaterialFunctionAssignment.Structure, width, material_id
    )
    if kind == "slabs":
        structure.EndCap = DB.EndCapCondition.NoEndCap
    structure.StructuralMaterialIndex = 0
    element_type.SetCompoundStructure(structure)
    return element_type


def create_floor(doc, level, record, short_curve):
    outline = DB.CurveLoop()
    for curve in line_segments(record["points"], 0.0, short_curve, closed=True):
        outline.Append(curve)
    profile = List[DB.CurveLoop]()
    profile.Add(outline)
    if not DB.BoundaryValidation.IsValidHorizontalBoundary(profile):
        raise BridgeError("Revit отклонил границу плиты.")
    floor_type = type_for_width(doc, "slabs", record["thickness_mm"])
    floor = DB.Floor.Create(doc, profile, floor_type.Id, level.Id, True, None, 0.0)
    top = internal(record["z_mm"] + record["thickness_mm"] / 2)
    set_param(floor, DB.BuiltInParameter.FLOOR_HEIGHTABOVELEVEL_PARAM, top - level.ProjectElevation)
    return floor


def create_wall(doc, level, record, short_curve):
    if len(record["points"]) != 2:
        raise BridgeError("Для прямой стены нужны две точки оси.")
    bottom = internal(record["bottom_z_mm"])
    height = internal(record["top_z_mm"] - record["bottom_z_mm"])
    if height <= 0:
        raise BridgeError("Высота стены должна быть больше нуля.")
    curve = next(line_segments(record["points"], level.ProjectElevation, short_curve, closed=False))
    wall_type = type_for_width(doc, "walls", record["thickness_mm"])
    wall = DB.Wall.Create(doc, curve, wall_type.Id, level.Id, height, bottom - level.ProjectElevation, False, True)
    set_param(wall, DB.BuiltInParameter.WALL_KEY_REF_PARAM, 0)
    # Exact FEM endpoints should remain stable even at wall joins.
    DB.WallUtils.DisallowWallJoinAtEnd(wall, 0)
    DB.WallUtils.DisallowWallJoinAtEnd(wall, 1)
    return wall


def create_opening(doc, floor, record, short_curve):
    z = floor.get_BoundingBox(None).Max.Z
    profile = DB.CurveArray()
    for curve in line_segments(record["points"], z, short_curve, closed=True):
        profile.Append(curve)
    return doc.Create.NewOpening(floor, profile, False)


def create_and_mark(schema, scope, kind, record, level, create):
    element = create()
    mark(element, schema, scope, kind, record["id"], level, record.get("level_id"))
    return element


def receive(site, code):
    session, scope = open_session(site, code)
    revision, model = fetch_model(session)
    if model.get("project_id"):
        scope = stable_scope(site, model)
    doc, _ = active_document()
    if model.get("document_id") not in (None, "", str(doc.ProjectInformation.UniqueId)):
        raise BridgeError("Этот проект FEM связан с другим документом Revit. Создание копий остановлено.")
    if doc.IsReadOnly or doc.IsModifiable:
        raise BridgeError("Завершите редактирование элемента в Revit и повторите запуск.")
    schema = get_schema(create=True)
    types = {"slabs": DB.Floor, "walls": DB.Wall, "holes": DB.Opening,
             "beams": DB.FamilyInstance, "columns": DB.FamilyInstance}
    linked = {
        kind: by_model_id(doc, model[kind], scoped_elements(doc, element_type, schema, scope, kind), element_type)
        for kind, element_type in types.items()
    }
    for kind in ("beams", "columns"):
        linked[kind] = {id_: item for id_, item in linked[kind].items() if is_member(item[0], kind)}
    for kind in types:
        for record in model[kind]:
            uid = record.get("revit_id") or ""
            if uid and "#loop:" not in uid and record["id"] not in linked[kind]:
                raise BridgeError("Связанный элемент {} отсутствует в Revit. Повторное создание остановлено.".format(record["id"]))
    levels = list(collect(doc, DB.Level))
    level_map = {}
    short_curve = doc.Application.ShortCurveTolerance
    warnings = list(model.get("warnings", []))
    created = dict.fromkeys(types, 0)
    existing = 0
    with transaction_scope(
        DB.TransactionGroup(doc, "Обмен Rconcrete FEM"),
        "Не удалось начать запись модели в Revit.",
    ) as group:
        for record in model["levels"]:
            try:
                level = run_transaction(doc, lambda: find_level(doc, levels, record))
                level_map[record["id"]] = level
                if level not in levels:
                    levels.append(level)
            except Exception as error:
                warnings.append("Этаж {}: {}".format(record["id"], error_detail(error)))
        for kind, creator in (("slabs", create_floor), ("walls", create_wall),
                              ("columns", create_column), ("beams", create_beam), ("holes", create_opening)):
            for record in model[kind]:
                model_id = record["id"]
                if model_id in linked[kind]:
                    existing += 1
                    continue
                if kind == "holes":
                    uid = record.get("revit_id", "")
                    host_uid, separator, _ = uid.partition("#loop:")
                    if separator and isinstance(doc.GetElement(host_uid), DB.Floor):
                        existing += 1
                        continue
                try:
                    level = level_map[record["level_id"]] if kind != "holes" else None
                    host = level if level is not None else linked["slabs"][record["slab_id"]][0]
                    if kind == "holes" and record.get("revit_id", "").startswith(str(host.UniqueId) + "#loop:"):
                        # This opening is already in its native host's floor sketch.
                        existing += 1
                        continue
                    element = run_transaction(doc, lambda: create_and_mark(
                        schema, scope, kind, record, level,
                        lambda: creator(doc, host, record, short_curve),
                    ))
                    linked[kind][model_id] = (element, None)
                    created[kind] += 1
                except KeyError:
                    warnings.append("{} {}: не найден этаж или родительская плита.".format(kind, model_id))
                except Exception as error:
                    warnings.append("{} {}: {}".format(kind, model_id, error_detail(error)))
        if group.Assimilate() != DB.TransactionStatus.Committed:
            raise BridgeError("Revit отклонил создание модели.")
    return report(
        "FEM → Revit, версия {}\nСоздано плит: {} · стен: {} · отверстий: {}\n"
        "Создано балок: {} · колонн: {}\nЭтажей сопоставлено: {} · уже связаны: {}\n".format(
            revision, created["slabs"], created["walls"], created["holes"],
            created["beams"], created["columns"], len(level_map), existing
        ),
        warnings,
    )
