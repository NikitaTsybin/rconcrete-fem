import hashlib
import json
import math
import re
from contextlib import contextmanager
from functools import lru_cache
from traceback import extract_tb
from urllib.error import HTTPError, URLError
from urllib.parse import quote, urlsplit
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener

import clr

clr.AddReference("RevitAPI")
clr.AddReference("RevitServices")
from Autodesk.Revit import DB
from Autodesk.Revit.DB import ExtensibleStorage as ES
from Autodesk.Revit.DB.Structure import StructuralSections as SS
from RevitServices.Persistence import DocumentManager
from System import Array, Guid, Object, String
from System.Collections.Generic import List


SCHEMA_ID = Guid("c2ba3530-85fc-4c53-b7c8-7d3cb3308534")
GEOMETRY_TOLERANCE_MM = 0.01
LEVEL_TOLERANCE_MM = 0.5
MIN_FEM_FLOOR_SPACING_MM = 100.0
MAX_RESPONSE_BYTES = 32 * 1024 * 1024
LOOPBACK_HOSTS = ("localhost", "127.0.0.1", "::1")


class BridgeError(Exception):
    pass


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def open_session(site, code):
    site = str(site or "").strip().rstrip("/")
    code = str(code or "").strip()
    parsed = urlsplit(site)
    if (
        not parsed.hostname
        or parsed.username is not None
        or parsed.path
        or parsed.query
        or parsed.fragment
        or (
            parsed.scheme != "https"
            and not (parsed.scheme == "http" and parsed.hostname in LOOPBACK_HOSTS)
        )
    ):
        raise BridgeError("Укажите HTTPS-адрес сайта Rconcrete FEM, например https://fem.rconcrete.ru")
    if not re.fullmatch(r"[a-zA-Z0-9_-]{6,128}", code):
        raise BridgeError("Вставьте код обмена из открытой вкладки FEM.")
    origin = "{}://{}".format(parsed.scheme, parsed.netloc.lower())
    scope = hashlib.sha256((origin + "/" + code).encode("utf-8")).hexdigest()
    return origin + "/api/revit-bridge/sessions/" + quote(code, safe=""), scope


def request_json(url, payload=None):
    headers = {"Accept": "application/json", "Cache-Control": "no-store"}
    body = None
    if payload is not None:
        headers["Content-Type"] = "application/json"
        body = json.dumps(payload, ensure_ascii=False, allow_nan=False).encode("utf-8")
    handlers = [NoRedirect()]
    if urlsplit(url).hostname in LOOPBACK_HOSTS:
        handlers.append(ProxyHandler({}))
    try:
        with build_opener(*handlers).open(Request(url, body, headers), timeout=15) as response:
            raw = response.read(MAX_RESPONSE_BYTES + 1)
    except HTTPError as error:
        if error.code in (404, 410):
            message = "Код не найден или истёк. Проверьте адрес и открытую вкладку FEM."
        elif error.code == 409:
            message = "Версия обмена изменилась. Снова запустите граф."
        elif 300 <= error.code < 400:
            message = "Сервер перенаправляет запрос. Укажите конечный HTTPS-адрес."
        else:
            message = "Сервер обмена вернул HTTP {}.".format(error.code)
        raise BridgeError(message)
    except (URLError, TimeoutError, OSError) as error:
        # Do not show the request URL, which contains the exchange code.
        raise BridgeError("Сервер обмена недоступен. Проверьте адрес и подключение к сети.") from error
    if len(raw) > MAX_RESPONSE_BYTES:
        raise BridgeError("Ответ сервера превышает размер, поддерживаемый прототипом.")
    try:
        return json.loads(raw.decode("utf-8"))
    except (ValueError, UnicodeError) as error:
        raise BridgeError("Сервер вернул ответ без данных обмена FEM.") from error


def fetch_model(session):
    response = request_json(session + "/model")
    if not isinstance(response, dict) or not isinstance(response.get("revision"), int):
        raise BridgeError("Сервер вернул снимок без версии обмена.")
    model = response.get("model")
    if not isinstance(model, dict) or model.get("version") != 1:
        raise BridgeError("Поддерживается формат обмена модели версии 1.")
    if not all(isinstance(model.get(key), list) for key in ("levels", "slabs", "walls", "holes")):
        raise BridgeError("В снимке FEM отсутствуют данные геометрии.")
    model["_members_supported"] = all(key in model for key in ("beams", "columns"))
    # These collections extend version 1; older published snapshots remain valid.
    for key in ("beams", "columns"):
        if not isinstance(model.setdefault(key, []), list):
            raise BridgeError("В снимке FEM некорректный список {}.".format(key))
    return response["revision"], model


def active_document():
    manager = DocumentManager.Instance
    doc = manager.CurrentDBDocument
    uidoc = manager.CurrentUIDocument
    if doc is None or uidoc is None or doc.IsFamilyDocument or doc.IsLinked:
        raise BridgeError("Откройте проект Revit и запустите граф из Dynamo для Revit.")
    return doc, uidoc


def mm(internal):
    return DB.UnitUtils.ConvertFromInternalUnits(internal, DB.UnitTypeId.Millimeters)


def internal(value):
    value = float(value)
    if not math.isfinite(value):
        raise BridgeError("Координата или размер не является конечным числом.")
    return DB.UnitUtils.ConvertToInternalUnits(value, DB.UnitTypeId.Millimeters)


def xy(point):
    return [round(mm(point.X), 6), round(mm(point.Y), 6)]


def xyz(point, z):
    return DB.XYZ(internal(point[0]), internal(point[1]), z)


def line_segments(points, z, minimum_length, closed):
    if len(points) < (3 if closed else 2):
        raise BridgeError("Недостаточно вершин.")
    starts = points if closed else points[:-1]
    ends = points[1:] + points[:1] if closed else points[1:]
    for start, end in zip(starts, ends):
        a, b = xyz(start, z), xyz(end, z)
        if a.DistanceTo(b) <= minimum_length:
            raise BridgeError("Есть ребро короче допустимой длины Revit.")
        yield DB.Line.CreateBound(a, b)


def polygon_area(points):
    x0, y0 = points[0]
    return 0.5 * sum(
        (a[0] - x0) * (b[1] - y0) - (a[1] - y0) * (b[0] - x0)
        for a, b in zip(points, points[1:] + points[:1])
    )


def near(a, b):
    return math.dist(a, b) <= GEOMETRY_TOLERANCE_MM


def same_outline(a, b):
    if len(a) != len(b) or not a:
        return False
    for index, point in enumerate(b):
        if near(a[0], point):
            for direction in (1, -1):
                if all(near(value, b[(index + direction * i) % len(b)]) for i, value in enumerate(a)):
                    return True
    return False


def read_curve_loop(curves):
    remaining = []
    for curve in curves:
        if not isinstance(curve, DB.Line) or not curve.IsBound:
            raise BridgeError("В границе есть криволинейные рёбра.")
        remaining.append((xy(curve.GetEndPoint(0)), xy(curve.GetEndPoint(1))))
    if len(remaining) < 3:
        raise BridgeError("Граница не образует многоугольник.")
    first, last = remaining.pop(0)
    points = [first, last]
    while remaining:
        for index, (start, end) in enumerate(remaining):
            if near(start, points[-1]) or near(end, points[-1]):
                points.append(end if near(start, points[-1]) else start)
                remaining.pop(index)
                break
        else:
            raise BridgeError("Рёбра границы не образуют замкнутую цепочку.")
    if not near(points[0], points[-1]):
        raise BridgeError("Граница разомкнута.")
    return points[:-1]


def contains(points, point):
    x, y = point
    crossings = 0
    for a, b in zip(points, points[1:] + points[:1]):
        if (a[1] > y) != (b[1] > y) and x < a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]):
            crossings += 1
    return crossings % 2 == 1


def require_param(element, key):
    parameter = element.get_Parameter(key)
    if parameter is None or not parameter.HasValue:
        raise BridgeError("Не удалось прочитать обязательный параметр Revit.")
    return parameter


def set_param(element, key, value):
    parameter = element.get_Parameter(key)
    if parameter is not None and parameter.HasValue:
        if parameter.StorageType == DB.StorageType.Integer and parameter.AsInteger() == value:
            return
        if parameter.StorageType == DB.StorageType.Double and abs(parameter.AsDouble() - value) < 1e-9:
            return
        if parameter.StorageType == DB.StorageType.ElementId and parameter.AsElementId().Equals(value):
            return
    if parameter is None or parameter.IsReadOnly or not parameter.Set(value):
        raise BridgeError("Не удалось изменить параметр Revit: {}.".format(key))


def collect(doc, element_type):
    return DB.FilteredElementCollector(doc).OfClass(clr.GetClrType(element_type)).WhereElementIsNotElementType()


def get_schema(create=False):
    schema = ES.Schema.Lookup(SCHEMA_ID)
    if schema is not None or not create:
        return schema
    builder = ES.SchemaBuilder(SCHEMA_ID)
    builder.SetSchemaName("RconcreteFemBridge")
    builder.SetReadAccessLevel(ES.AccessLevel.Public)
    builder.SetWriteAccessLevel(ES.AccessLevel.Public)
    builder.AddSimpleField("Link", clr.GetClrType(String))
    return builder.Finish()


@lru_cache(maxsize=2)
def link_storage_method(name, arity):
    # Bind the exact Revit overload before invoking it through Python.NET.
    field_type = clr.GetClrType(ES.Field)
    for method in clr.GetClrType(ES.Entity).GetMethods():
        if method.Name == name and method.IsGenericMethodDefinition:
            parameters = method.GetParameters()
            if len(parameters) == arity and parameters[0].ParameterType == field_type:
                # The legacy Python.NET binder expects each params item separately.
                return method.MakeGenericMethod(clr.GetClrType(String))
    raise BridgeError("Не найдена операция Revit для поля Link: {}.".format(name))


def mark(element, schema, scope, kind, model_id, level=None, level_id=None):
    link = {
        "scope": scope, "kind": kind, "id": model_id, "uid": str(element.UniqueId),
        "level_uid": str(level.UniqueId) if level is not None else None,
        "level_id": level_id,
    }
    entity = ES.Entity(schema)
    link_storage_method("Set", 2).Invoke(entity, Array[Object]([schema.GetField("Link"), json.dumps(link)]))
    element.SetEntity(entity)


def read_mark(element, schema, scope, kind):
    if schema is None:
        return None
    entity = element.GetEntity(schema)
    if not entity.IsValid():
        return None
    value = link_storage_method("Get", 1).Invoke(entity, Array[Object]([schema.GetField("Link")]))
    link = json.loads(str(value))
    if link.get("uid") == str(element.UniqueId) and link.get("scope") == scope and link.get("kind") == kind:
        return link
    return None


def scoped_elements(doc, element_type, schema, scope, kind):
    if schema is None:
        return {}
    stored = collect(doc, element_type).WherePasses(ES.ExtensibleStorageFilter(SCHEMA_ID))
    return {
        link["id"]: (element, link)
        for element in stored
        for link in [read_mark(element, schema, scope, kind)]
        if link is not None
    }


def by_model_id(doc, records, marked, element_type):
    linked = {}
    for record in records:
        model_id = record["id"]
        if model_id in marked:
            linked[model_id] = marked[model_id]
            continue
        uid = record.get("revit_id")
        element = doc.GetElement(str(uid)) if uid and "#" not in uid else None
        if isinstance(element, element_type):
            linked[model_id] = (element, None)
    return linked


def error_detail(error):
    frames = extract_tb(error.__traceback__)
    if not frames:
        return str(error)
    frame = frames[-1]
    detail = getattr(error, "InnerException", None)
    return "{} (строка {}) — {}".format(frame.name, frame.lineno, detail if detail is not None else error)


def show_error(error):
    return "Ошибка обмена FEM ↔ Revit\n{}".format(error_detail(error))


def report(summary, warnings):
    if not warnings:
        return summary
    lines = ["", "Замечания ({})".format(len(warnings))] + warnings[:30]
    if len(warnings) > 30:
        lines.append("Ещё замечаний: {}".format(len(warnings) - 30))
    return summary + "\n".join(lines)
