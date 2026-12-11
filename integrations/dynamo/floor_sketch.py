"""Edit a horizontal floor's outer sketch without replacing its Revit identity."""


def floor_parameters(doc, floor, record, level):
    floor.ChangeTypeId(type_for_width(doc, "slabs", record["thickness_mm"]).Id)
    set_param(floor, DB.BuiltInParameter.LEVEL_PARAM, level.Id)
    set_param(floor, DB.BuiltInParameter.FLOOR_HEIGHTABOVELEVEL_PARAM,
              internal(record["z_mm"] + record["thickness_mm"] / 2) - level.ProjectElevation)


def translated_profile(before, after):
    return profile_translation(before["points"], after["points"]) is not None


def align_profile(before, after):
    best, score = (0, 1), float("inf")
    for direction in (1, -1):
        for offset in range(len(after)):
            distance = 0.
            source = before if len(before) == len(after) else before[:1]
            for i, point in enumerate(source):
                distance += math.dist(point, after[(offset + direction * i) % len(after)]) ** 2
                if distance >= score:
                    break
            if distance < score:
                best, score = (offset, direction), distance
    offset, direction = best
    return [after[(offset + direction * i) % len(after)] for i in range(len(after))]


def ordered_profile_curves(curves, polygon):
    remaining = list(curves)
    result = []
    for a, b in zip(polygon, polygon[1:] + polygon[:1]):
        for i, curve in enumerate(remaining):
            start, end = xy(curve.GetEndPoint(0)), xy(curve.GetEndPoint(1))
            reverse = near(start, b) and near(end, a)
            if (near(start, a) and near(end, b)) or reverse:
                result.append((remaining.pop(i), reverse))
                break
        else:
            raise BridgeError("Не удалось сопоставить рёбра эскиза плиты.")
    return result


def floor_failure_preprocessor():
    policy = sketch_failure_type(clr.GetClrType(DB.IFailuresPreprocessor), clr.GetClrType(DB.FailuresAccessor),
        DB.FailureSeverity.Warning.GetHashCode(), DB.FailureProcessingResult.Continue.GetHashCode(),
        DB.FailureProcessingResult.ProceedWithRollBack.GetHashCode())
    return create_clr_instance(policy)


def update_floor_profile(doc, floor, before, after, level, short_curve):
    if floor.Pinned:
        raise BridgeError("Плита Revit закреплена: {}.".format(floor.Id))
    sketch = doc.GetElement(floor.SketchId)
    if sketch is None:
        raise BridgeError("Эскиз плиты Revit недоступен.")
    profiles = list(sketch.Profile)
    polygons = [read_curve_loop(curves) for curves in profiles]
    if not polygons:
        raise BridgeError("Эскиз плиты пуст.")
    outside = max(range(len(polygons)), key=lambda i: abs(polygon_area(polygons[i])))
    holes = {i: points for i, points in enumerate(polygons) if i != outside}
    points = align_profile(polygons[outside], after["points"])
    if holes and len(points) != len(polygons[outside]):
        raise BridgeError("У плиты с отверстиями эскиза пока можно перемещать вершины без изменения их количества. Отдельные объекты отверстий не ограничивают число вершин плиты.")
    if any(not all(contains(points, point) for point in hole) for hole in holes.values()):
        raise BridgeError("Новая граница плиты не содержит существующее отверстие эскиза.")
    plane = sketch.SketchPlane.GetPlane()
    if abs(abs(plane.Normal.Z) - 1.0) > 1e-7:
        raise BridgeError("Редактирование наклонной плиты не поддерживается.")
    curves = list(line_segments(points, plane.Origin.Z, short_curve, True))
    boundary = List[DB.CurveLoop]()
    for i, old in enumerate(profiles):
        loop = DB.CurveLoop()
        for curve in curves if i == outside else old:
            loop.Append(curve)
        boundary.Add(loop)
    if not DB.BoundaryValidation.IsValidHorizontalBoundary(boundary):
        raise BridgeError("Revit отклонил новый контур плиты: проверьте замыкание и пересечения.")
    edit = DB.SketchEditScope(doc, "Rconcrete FEM: граница плиты")
    try:
        if not edit.IsPermitted or not edit.IsSketchEditingSupported(sketch.Id):
            raise BridgeError("Revit сейчас не разрешает редактировать эскиз плиты.")
        edit.Start(sketch.Id)
        def replace():
            old_curves = list(profiles[outside])
            if len(old_curves) == len(curves):
                ordered = ordered_profile_curves(old_curves, polygons[outside])
                for (old, reverse), new in zip(ordered, curves):
                    curve_element = doc.GetElement(old.Reference.ElementId)
                    if curve_element is None or curve_element.Pinned:
                        raise BridgeError("Грань эскиза плиты недоступна или закреплена.")
                    curve_element.GeometryCurve = new.CreateReversed() if reverse else new
            else:
                for id_ in [old.Reference.ElementId for old in old_curves]:
                    removed = doc.Delete(id_)
                    if any(id_ == floor.Id for id_ in removed):
                        raise BridgeError("Revit попытался удалить плиту при изменении эскиза; операция отменена.")
                for curve in curves:
                    doc.Create.NewModelCurve(curve, sketch.SketchPlane)
        run_transaction(doc, replace)
        edit.Commit(floor_failure_preprocessor())
    finally:
        try:
            if edit.IsActive:
                edit.Cancel()
        finally:
            edit.Dispose()
    actual, actual_holes, _ = floor_outline(doc, floor)
    if not same_outline(actual, after["points"]):
        raise BridgeError("Revit не принял новый контур плиты; изменения отменены.")
    actual_holes = dict(actual_holes)
    if actual_holes.keys() != holes.keys() or any(not same_outline(points, actual_holes[i]) for i, points in holes.items()):
        raise BridgeError("При изменении эскиза изменилась привязка отверстий; операция отменена.")
    run_transaction(doc, lambda: floor_parameters(doc, floor, after, level))


def update_live_record(doc, element, kind, before, after, level, short_curve):
    if kind == "slabs" and not translated_profile(before, after):
        # SketchEditScope must start outside a Transaction. The caller's outer
        # TransactionGroup still rolls back the entire revision on any failure.
        update_floor_profile(doc, element, before, after, level, short_curve)
    else:
        run_transaction(doc, lambda: update_live_element(doc, element, kind, before, after, level, short_curve))
