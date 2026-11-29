"""Straight physical framing/columns; Revit API lengths are internal feet."""


def is_member(element, kind):
    if not isinstance(element, DB.FamilyInstance):
        return False
    structural = DB.Structure.StructuralType
    return element.StructuralType in (
        (structural.Beam, structural.Brace) if kind == "beams" else (structural.Column,)
    )


def rectangular_section(doc, element):
    section = SS.StructuralSectionUtils.GetStructuralSection(doc, element.Id)
    if section is None:
        raise BridgeError("У семейства не задано структурное сечение Revit.")
    try:
        # I/T/HSS sections also derive from StructuralSectionRectangular. Their
        # bounding rectangle is not a solid rectangular FEM cross-section.
        if section.GetType().Name not in (
            "StructuralSectionConcreteRectangle", "StructuralSectionRectangularBar",
            "StructuralSectionRectangleParameterized",
        ):
            raise BridgeError("Поддерживается сплошное прямоугольное сечение; профиль {} не передаётся.".format(
                section.GetType().Name
            ))
        dimensions = [mm(section.Width), mm(section.Height)]
        if not all(math.isfinite(v) and 1.0 <= v <= 100000.0 for v in dimensions):
            raise BridgeError("Недопустимые размеры прямоугольного сечения.")
        return dimensions
    finally:
        section.Dispose()


def dimension_parameters(symbol, axis):
    names = ("b", "B", "Width", "Ширина") if axis == 0 else ("h", "H", "Height", "Высота")
    builtins = (
        ("FAMILY_WIDTH_PARAM", "STRUCTURAL_SECTION_COMMON_WIDTH") if axis == 0 else
        ("FAMILY_HEIGHT_PARAM", "STRUCTURAL_SECTION_COMMON_HEIGHT")
    )
    parameters = [symbol.get_Parameter(getattr(DB.BuiltInParameter, name)) for name in builtins]
    parameters.extend(symbol.LookupParameter(name) for name in names)
    return [p for p in parameters if p is not None and p.StorageType == DB.StorageType.Double and not p.IsReadOnly]


def member_symbol(doc, kind, record):
    category = DB.BuiltInCategory.OST_StructuralFraming if kind == "beams" else DB.BuiltInCategory.OST_StructuralColumns
    symbols = list(DB.FilteredElementCollector(doc).OfClass(clr.GetClrType(DB.FamilySymbol)).OfCategory(category))
    dimensions = [float(record["width_mm"]), float(record["height_mm"])]
    if not all(math.isfinite(v) and 1.0 <= v <= 100000.0 for v in dimensions):
        raise BridgeError("Размеры сечения должны быть от 1 до 100000 мм.")
    options = []
    for symbol in symbols:
        try:
            current = rectangular_section(doc, symbol)
            if near(current, dimensions):
                return symbol
            if all(dimension_parameters(symbol, axis) for axis in (0, 1)):
                options.append(symbol)
        except BridgeError:
            pass
    if not options:
        raise BridgeError("Загрузите параметрическое семейство прямоугольных {} с размерами b/h (или Ширина/Высота).".format(
            "балок" if kind == "beams" else "несущих колонн"
        ))
    # Only duplicate a family known to have a solid rectangular section.
    base = options[0]
    name = "Rconcrete FEM {} {:.4f} x {:.4f} mm".format(kind, *dimensions)
    names = {str(require_param(item, DB.BuiltInParameter.SYMBOL_NAME_PARAM).AsString()) for item in symbols}
    candidate, number = name, 2
    while candidate in names:
        candidate = "{} ({})".format(name, number)
        number += 1
    symbol = base.Duplicate(candidate)
    for axis, value in enumerate(dimensions):
        if not any(parameter.Set(internal(value)) for parameter in dimension_parameters(symbol, axis)):
            raise BridgeError("Семейство не позволяет изменить размер сечения.")
    doc.Regenerate()
    if not near(rectangular_section(doc, symbol), dimensions):
        raise BridgeError("После изменения b/h семейство не дало заданное сечение.")
    return symbol


def dot3(a, b):
    return sum(x * y for x, y in zip(a, b))


def cross3(a, b):
    return [a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0]]


def member_basis(points):
    direction = [b-a for a, b in zip(*points)]
    length = math.sqrt(dot3(direction, direction))
    if not math.isfinite(length) or length < GEOMETRY_TOLERANCE_MM:
        raise BridgeError("Нулевая длина стержня.")
    x = [v / length for v in direction]
    reference = [0., 0., 1.] if abs(x[2]) < 0.95 else [0., 1., 0.]
    y = cross3(reference, x)
    scale = math.sqrt(dot3(y, y))
    y = [v / scale for v in y]
    return x, y, cross3(x, y)


def section_angle(points, normal):
    _, y, z = member_basis(points)
    return math.atan2(-dot3(normal, y), dot3(normal, z))


def angle_difference(a, b):
    # A solid rectangle is unchanged by a half-turn.
    return 0.5 * math.atan2(math.sin(2*(a-b)), math.cos(2*(a-b)))


def member_geometry(doc, element, previous=None):
    # Python.NET 2.5 requires the explicit out placeholder; both 2.5 and 3.x
    # return (status, data). Compare the enum itself: 2.5 exposes it as an int.
    status, data = SS.StructuralSectionUtils.GetStructuralElementDefinitionData(doc, element.Id, None)
    if status != SS.StructuralSectionErrorCode.Success or data is None:
        raise BridgeError("Revit не предоставил ось и ориентацию структурного элемента: {}.".format(status))
    try:
        curve = data.CenterCurve
        if not isinstance(curve, DB.Line) or not curve.IsBound:
            raise BridgeError("Поддерживается только прямая ось балки или колонны.")
        points = [[round(mm(v), 6) for v in (p.X, p.Y, p.Z)] for p in (curve.GetEndPoint(0), curve.GetEndPoint(1))]
        if previous is not None and all(near(a, b) for a, b in zip(previous["points"], points[::-1])):
            points.reverse()
        if previous is not None and all(near(a, b) for a, b in zip(previous["points"], points)):
            points = previous["points"]
        normal = data.Normal
        angle = section_angle(points, [normal.X, normal.Y, normal.Z])
        if previous is not None and abs(angle_difference(angle, previous["angle_rad"])) < 1e-8:
            angle = previous["angle_rad"]
        return points, angle
    finally:
        data.Dispose()


def optional_set(element, name, value):
    key = getattr(DB.BuiltInParameter, name, None)
    if key is not None and element.get_Parameter(key) is not None:
        set_param(element, key, value)


def verify_member(doc, element, record):
    points, angle = member_geometry(doc, element, record)
    if not all(near(a, b) for a, b in zip(points, record["points"])):
        raise BridgeError("Ось созданного элемента отличается от FEM. Проверьте центр семейства и привязку сечения.")
    if abs(angle_difference(angle, record["angle_rad"])) > 1e-6:
        raise BridgeError("Поворот созданного сечения отличается от FEM.")
    return element


def create_beam(doc, level, record, short_curve):
    symbol = member_symbol(doc, "beams", record)
    if not symbol.IsActive:
        symbol.Activate()
        doc.Regenerate()
    a, b = [DB.XYZ(*(internal(v) for v in p)) for p in record["points"]]
    if a.DistanceTo(b) <= short_curve:
        raise BridgeError("Балка короче допуска Revit.")
    curve = DB.Line.CreateBound(a, b)
    beam = doc.Create.NewFamilyInstance(curve, symbol, level, DB.Structure.StructuralType.Beam)
    DB.Structure.StructuralFramingUtils.DisallowJoinAtEnd(beam, 0)
    DB.Structure.StructuralFramingUtils.DisallowJoinAtEnd(beam, 1)
    optional_set(beam, "YZ_JUSTIFICATION", 0)
    optional_set(beam, "Y_JUSTIFICATION", 1)
    optional_set(beam, "Z_JUSTIFICATION", 1)
    optional_set(beam, "Y_OFFSET_VALUE", 0.0)
    optional_set(beam, "Z_OFFSET_VALUE", 0.0)
    beam.Location.Curve = curve
    doc.Regenerate()
    _, current_angle = member_geometry(doc, beam, record)
    delta = angle_difference(record["angle_rad"], current_angle)
    if abs(delta) > 1e-8:
        rotation = require_param(beam, DB.BuiltInParameter.STRUCTURAL_BEND_DIR_ANGLE)
        initial = rotation.AsDouble()
        set_param(beam, DB.BuiltInParameter.STRUCTURAL_BEND_DIR_ANGLE, initial + delta)
        doc.Regenerate()
        _, angle = member_geometry(doc, beam, record)
        if abs(angle_difference(angle, record["angle_rad"])) > 1e-6:
            set_param(beam, DB.BuiltInParameter.STRUCTURAL_BEND_DIR_ANGLE, initial - delta)
            doc.Regenerate()
    return verify_member(doc, beam, record)


def create_column(doc, level, record, short_curve):
    a, b = record["points"]
    if not near(a[:2], b[:2]) or b[2] <= a[2] or internal(b[2]-a[2]) <= short_curve:
        raise BridgeError("Колонна должна иметь вертикальную ось и положительную высоту.")
    symbol = member_symbol(doc, "columns", record)
    if not symbol.IsActive:
        symbol.Activate()
        doc.Regenerate()
    bottom = DB.XYZ(*(internal(v) for v in a))
    column = doc.Create.NewFamilyInstance(bottom, symbol, level, DB.Structure.StructuralType.Column)
    available = list(collect(doc, DB.Level))
    top = min(available, key=lambda item: abs(mm(item.ProjectElevation)-b[2]))
    param = DB.BuiltInParameter
    set_param(column, param.FAMILY_BASE_LEVEL_PARAM, level.Id)
    set_param(column, param.FAMILY_TOP_LEVEL_PARAM, top.Id)
    set_param(column, param.FAMILY_BASE_LEVEL_OFFSET_PARAM, internal(a[2])-level.ProjectElevation)
    set_param(column, param.FAMILY_TOP_LEVEL_OFFSET_PARAM, internal(b[2])-top.ProjectElevation)
    doc.Regenerate()
    points, current_angle = member_geometry(doc, column, record)
    delta = angle_difference(record["angle_rad"], current_angle)
    if abs(delta) > 1e-8:
        axis = DB.Line.CreateBound(bottom, bottom + DB.XYZ.BasisZ)
        DB.ElementTransformUtils.RotateElement(doc, column.Id, axis, delta)
        doc.Regenerate()
    return verify_member(doc, column, record)


def read_member(doc, element, model_id, levels, kind, previous=None):
    if not is_member(element, kind):
        raise BridgeError("Категория связанного элемента Revit изменилась.")
    points, angle = member_geometry(doc, element, previous)
    if kind == "columns":
        if points[0][2] > points[1][2]:
            points.reverse()
            # Read Normal again against the canonical bottom-to-top axis.
            points, angle = member_geometry(doc, element, dict(points=points, angle_rad=angle))
        if not near(points[0][:2], points[1][:2]) or points[1][2] <= points[0][2]:
            raise BridgeError("Наклонные колонны пока не передаются; используйте прямую наклонную балку FEM.")
        key = DB.BuiltInParameter.FAMILY_BASE_LEVEL_PARAM
    else:
        key = DB.BuiltInParameter.INSTANCE_REFERENCE_LEVEL_PARAM
    parameter = element.get_Parameter(key)
    level = doc.GetElement(parameter.AsElementId()) if parameter is not None else doc.GetElement(element.LevelId)
    width, height = rectangular_section(doc, element)
    return {
        "id": model_id, "revit_id": str(element.UniqueId), "level_id": levels.id_for(level),
        "points": points, "width_mm": round(width, 6), "height_mm": round(height, 6),
        "angle_rad": angle,
        "section_name": str(require_param(element.Symbol, DB.BuiltInParameter.SYMBOL_NAME_PARAM).AsString()),
        "material_name": previous.get("material_name", "") if previous else "",
    }
