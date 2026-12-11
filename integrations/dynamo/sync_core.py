"""Pure reconciliation rules, shared by the live Dynamo graph and offline tests."""
import hashlib
import json
import math
import re
import copy
import os
from pathlib import Path

SYNC_KINDS = ("slabs", "walls", "holes", "beams", "columns")


def stable_scope(site, model):
    project = model.get("project_id", "")
    if not isinstance(project, str) or not re.fullmatch(r"[a-zA-Z0-9_-]{16,128}", project):
        raise BridgeError("Обновите FEM: для синхронизации нужен постоянный ID проекта. Сохраните проект перед обменом.")
    origin = str(site).strip().rstrip("/").lower()
    return hashlib.sha256((origin + "/project/" + project).encode("utf-8")).hexdigest()


def geometry_equal(kind, a, b):
    if a is None or b is None:
        return a is b
    keys = {
        "slabs": ("level_id", "z_mm", "thickness_mm", "points"),
        "walls": ("level_id", "bottom_z_mm", "top_z_mm", "thickness_mm", "points"),
        "holes": ("slab_id", "points"),
        "beams": ("level_id", "width_mm", "height_mm", "angle_rad", "points"),
        "columns": ("level_id", "width_mm", "height_mm", "angle_rad", "points"),
    }[kind]
    def close(x, y, tolerance=0.01):
        if isinstance(x, (list, tuple)) and isinstance(y, (list, tuple)):
            return len(x) == len(y) and all(close(u, v, tolerance) for u, v in zip(x, y))
        if isinstance(x, (int, float)) and isinstance(y, (int, float)):
            return abs(x-y) <= tolerance
        return x == y
    for key in keys:
        x, y = a.get(key), b.get(key)
        if key == "angle_rad":
            if x is None or y is None or abs(0.5 * math.atan2(math.sin(2*(x-y)), math.cos(2*(x-y)))) > 1e-6:
                return False
        elif key == "points" and kind in ("slabs", "holes"):
            if not x or not y or len(x) != len(y):
                return False
            if not any(close(x, seq[n:]+seq[:n]) for seq in (y, list(reversed(y))) for n in range(len(y))):
                return False
        elif not close(x, y):
            return False
    return True


def reconciliation(kind, baseline, local, remote):
    if geometry_equal(kind, local, remote):
        return "same"
    if baseline is None:
        # Reconnecting must never overwrite an offline edit without a baseline.
        return "local"
    if geometry_equal(kind, local, baseline):
        return "remote"
    if geometry_equal(kind, remote, baseline):
        return "local"
    return "conflict"


def profile_translation(before, after):
    if not before or len(before) != len(after):
        return None
    delta = [sum(p[i] for p in after) / len(after) - sum(p[i] for p in before) / len(before) for i in range(2)]
    moved = [[p[i] + delta[i] for i in range(2)] for p in before]
    if geometry_equal("holes", dict(slab_id="profile", points=moved), dict(slab_id="profile", points=after)):
        return delta
    return None


def models_equal(a, b):
    if a.get("project_id") != b.get("project_id") or a.get("document_id") != b.get("document_id"):
        return False
    for kind in SYNC_KINDS:
        left = {x["id"]: x for x in a.get(kind, [])}
        right = {x["id"]: x for x in b.get(kind, [])}
        if left.keys() != right.keys():
            return False
        if any(not geometry_equal(kind, x, right[id_]) or x.get("revit_id") != right[id_].get("revit_id")
               for id_, x in left.items()):
            return False
    return True


def registry_read(doc):
    schema = get_schema()
    if schema is None:
        return {}
    entity = doc.ProjectInformation.GetEntity(schema)
    if not entity.IsValid():
        return {}
    raw = link_storage_method("Get", 1).Invoke(entity, Array[Object]([schema.GetField("Link")]))
    value = json.loads(str(raw))
    return value.get("registries", {})


def registry_write(doc, scope, value):
    records = registry_read(doc)
    if records.get(scope) == value:
        return
    records[scope] = value
    schema = get_schema(create=True)
    entity = ES.Entity(schema)
    link_storage_method("Set", 2).Invoke(entity, Array[Object]([
        schema.GetField("Link"), json.dumps({"registries": records}, ensure_ascii=False)
    ]))
    doc.ProjectInformation.SetEntity(entity)


def live_mark(element, schema, scope, kind, record, level=None):
    mark(element, schema, scope, kind, record["id"], level, record.get("level_id"))
    entity = element.GetEntity(schema)
    raw = link_storage_method("Get", 1).Invoke(entity, Array[Object]([schema.GetField("Link")]))
    link = json.loads(str(raw))
    link["baseline"] = record
    link_storage_method("Set", 2).Invoke(entity, Array[Object]([schema.GetField("Link"), json.dumps(link)]))
    element.SetEntity(entity)


def live_read(doc, element, kind, record, levels, floor_ids):
    if kind == "slabs":
        return read_floor(doc, element, record["id"], levels)[0]
    if kind == "walls":
        return read_wall(doc, element, record["id"], levels)
    if kind == "holes":
        return read_opening(element, record["id"], floor_ids)
    return read_member(doc, element, record["id"], levels, kind, record)


def sketch_hole_record(doc, record):
    uid = record.get("revit_id") or ""
    host_uid, separator, index = uid.partition("#loop:")
    if not separator:
        return None
    floor = doc.GetElement(host_uid)
    if not isinstance(floor, DB.Floor):
        return None
    _, holes, _ = floor_outline(doc, floor)
    points = next((points for i, points in holes if str(i) == index), None)
    return dict(record, points=points) if points is not None else None


def move_vector(a, b):
    return DB.XYZ(*(internal(y-x) for x, y in zip(a, b)))


def update_live_element(doc, element, kind, before, after, level, short_curve):
    if element.Pinned:
        raise BridgeError("Элемент Revit закреплён: {}.".format(element.Id))
    if kind == "walls":
        if element.SketchId != DB.ElementId.InvalidElementId:
            raise BridgeError("Стена с изменённым эскизом не поддерживается.")
        element.ChangeTypeId(type_for_width(doc, kind, after["thickness_mm"]).Id)
        param = DB.BuiltInParameter
        set_param(element, param.WALL_BASE_CONSTRAINT, level.Id)
        set_param(element, param.WALL_HEIGHT_TYPE, DB.ElementId.InvalidElementId)
        set_param(element, param.WALL_BASE_OFFSET, internal(after["bottom_z_mm"])-level.ProjectElevation)
        set_param(element, param.WALL_USER_HEIGHT_PARAM, internal(after["top_z_mm"]-after["bottom_z_mm"]))
        element.Location.Curve = next(line_segments(after["points"], level.ProjectElevation, short_curve, False))
    elif kind in ("slabs", "holes"):
        # Translation keeps native sketches, hosted objects and UniqueId intact.
        delta = profile_translation(before["points"], after["points"])
        if delta is None:
            raise BridgeError("Изменение формы отдельного отверстия FEM → Revit пока не поддержано; элемент сохранён.")
        translated = dict(before, points=[[p[i]+delta[i] for i in range(2)] for p in before["points"]])
        target = dict(after)
        if kind == "slabs":
            for key in ("level_id", "z_mm", "thickness_mm"):
                translated[key] = after[key]
        if not geometry_equal(kind, translated, target):
            raise BridgeError("Изменение формы существующей плиты/отверстия FEM → Revit пока не поддержано; элемент сохранён. Из Revit изменение эскиза передаётся.")
        DB.ElementTransformUtils.MoveElement(doc, element.Id, DB.XYZ(internal(delta[0]), internal(delta[1]), 0.))
        if kind == "slabs":
            element.ChangeTypeId(type_for_width(doc, kind, after["thickness_mm"]).Id)
            set_param(element, DB.BuiltInParameter.LEVEL_PARAM, level.Id)
            set_param(element, DB.BuiltInParameter.FLOOR_HEIGHTABOVELEVEL_PARAM,
                      internal(after["z_mm"]+after["thickness_mm"]/2)-level.ProjectElevation)
    else:
        symbol = member_symbol(doc, kind, after)
        if not symbol.IsActive:
            symbol.Activate()
        element.Symbol = symbol
        if kind == "beams":
            optional_set(element, "INSTANCE_REFERENCE_LEVEL_PARAM", level.Id)
            a, b = [DB.XYZ(*(internal(v) for v in p)) for p in after["points"]]
            element.Location.Curve = DB.Line.CreateBound(a, b)
        else:
            a, b = after["points"]
            DB.ElementTransformUtils.MoveElement(doc, element.Id, move_vector(before["points"][0], a))
            top = min(list(collect(doc, DB.Level)), key=lambda item: abs(mm(item.ProjectElevation)-b[2]))
            p = DB.BuiltInParameter
            set_param(element, p.FAMILY_BASE_LEVEL_PARAM, level.Id)
            set_param(element, p.FAMILY_TOP_LEVEL_PARAM, top.Id)
            set_param(element, p.FAMILY_BASE_LEVEL_OFFSET_PARAM, internal(a[2])-level.ProjectElevation)
            set_param(element, p.FAMILY_TOP_LEVEL_OFFSET_PARAM, internal(b[2])-top.ProjectElevation)
        doc.Regenerate()
        _, current_angle = member_geometry(doc, element, after)
        delta = angle_difference(after["angle_rad"], current_angle)
        if abs(delta) > 1e-8:
            if kind == "beams":
                p = DB.BuiltInParameter.STRUCTURAL_BEND_DIR_ANGLE
                old = require_param(element, p).AsDouble()
                set_param(element, p, old+delta)
                doc.Regenerate()
                _, angle = member_geometry(doc, element, after)
                if abs(angle_difference(angle, after["angle_rad"])) > 1e-6:
                    set_param(element, p, old-delta)
            else:
                a = DB.XYZ(*(internal(v) for v in after["points"][0]))
                DB.ElementTransformUtils.RotateElement(doc, element.Id, DB.Line.CreateBound(a, a+DB.XYZ.BasisZ), delta)
        doc.Regenerate()
        verify_member(doc, element, after)


def checkpoint_path(scope, document_id):
    name = hashlib.sha256((scope + "/" + document_id).encode("utf-8")).hexdigest() + ".json"
    directory = Path(os.environ.get("LOCALAPPDATA", str(Path.home()/"AppData/Local")))
    return directory/"Rconcrete/FEM/sync-state"/name


def load_checkpoint(scope, document_id):
    path = checkpoint_path(scope, document_id)
    if not path.exists():
        return {"document_id": document_id, "scope": scope, "known": {}, "records": {}}
    if path.stat().st_size > 32*1024*1024:
        raise BridgeError("Контрольный снимок обмена превышает допустимый размер.")
    value = json.loads(path.read_text(encoding="utf-8"))
    if value.get("scope") != scope or value.get("document_id") != document_id:
        raise BridgeError("Контрольный снимок относится к другой паре моделей.")
    return value


def save_checkpoint(value):
    path = checkpoint_path(value["scope"], value["document_id"])
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_suffix(".next")
    temp.write_text(json.dumps(value, ensure_ascii=False, allow_nan=False), encoding="utf-8")
    os.replace(temp, path)


def apply_live_model(doc, model, site, checkpoint=None, authority=None):
    scope = stable_scope(site, model)
    document_id = str(doc.ProjectInformation.UniqueId)
    if model.get("document_id") not in (None, "", document_id):
        raise BridgeError("Этот проект FEM связан с другим документом Revit. Синхронизация остановлена без создания копий.")
    schema = get_schema(create=True)
    types = {"slabs": DB.Floor, "walls": DB.Wall, "holes": DB.Opening,
             "beams": DB.FamilyInstance, "columns": DB.FamilyInstance}
    next_checkpoint = copy.deepcopy(checkpoint) if checkpoint is not None else {"records": {}, "known": {}}
    notices, deletions = [], []
    sync = model.get("sync", {})
    inventory = sync.get("source_ids") if authority == "fem2revit" and sync.get("version", 0) >= 1 else None
    if not isinstance(inventory, dict) or any(not isinstance(inventory.get(k), list) for k in SYNC_KINDS):
        inventory = None  # Incomplete snapshots never authorize deletions.
    linked = {kind: by_model_id(doc, model[kind], scoped_elements(doc, cls, schema, scope, kind), cls)
              for kind, cls in types.items()}
    for kind in ("beams", "columns"):
        linked[kind] = {id_: x for id_, x in linked[kind].items() if is_member(x[0], kind)}
    registry = registry_read(doc).get(scope, {kind: {} for kind in SYNC_KINDS})
    removed_floor_uids = set()
    if inventory is not None:
        prior_slabs = dict(next_checkpoint["known"].get("slabs", {}))
        prior_slabs.update(registry.get("slabs", {}))
        removed_floor_uids = {uid for id_, uid in prior_slabs.items()
                              if id_ not in inventory["slabs"] and id_ not in {r["id"] for r in model["slabs"]}}
    for kind in SYNC_KINDS:
        for id_, uid in next_checkpoint["known"].get(kind, {}).items():
            registry.setdefault(kind, {}).setdefault(id_, uid)
            if id_ not in linked[kind]:
                element = doc.GetElement(uid)
                if isinstance(element, types[kind]) and (kind not in ("beams", "columns") or is_member(element, kind)):
                    linked[kind][id_] = (element, read_mark(element, schema, scope, kind))
        remote_ids = {r["id"] for r in model[kind]}
        for id_, uid in list(registry.get(kind, {}).items()):
            if id_ not in remote_ids:
                existing = (sketch_hole_record(doc, {"revit_id": uid}) if "#loop:" in uid else doc.GetElement(uid))
                if existing is not None:
                    if authority != "fem2revit":
                        raise BridgeError("Обнаружено удаление FEM. В экспериментальном режиме удаления требуют ручного согласования; копии не создаются.")
                    if inventory is not None and id_ not in inventory.get(kind, []):
                        if "#loop:" in uid and uid.split("#loop:", 1)[0] not in removed_floor_uids:
                            raise BridgeError("Удаление отверстия эскиза {} требует удаления его границы в Revit.".format(id_))
                        deletions.append((kind,id_,uid))
                    else:
                        notices.append("{} отсутствует в передаваемой геометрии; копия Revit сохранена.{}".format(
                            binding_label(kind,id_), " Обновите веб для переноса удалений." if inventory is None else ""))
                    continue
                del registry[kind][id_]
                next_checkpoint["known"].get(kind, {}).pop(id_, None)
                next_checkpoint["records"].get(kind, {}).pop(id_, None)
        for r in model[kind]:
            if kind == "holes" and "#loop:" in (r.get("revit_id") or ""):
                if sketch_hole_record(doc, r) is None:
                    raise BridgeError("Связанное отверстие эскиза отсутствует. Автоматическое создание копии остановлено.")
                continue
            if r["id"] not in linked[kind] and (r.get("revit_id") or r["id"] in registry.get(kind, {})):
                if authority != "fem2revit":
                    raise BridgeError("Связанный элемент {} отсутствует в Revit. Автоматическое повторное создание остановлено: проверьте удаление/Undo.".format(r["id"]))
                if r.get("revit_id") and model.get("sync", {}).get("version",0)<1:
                    raise BridgeError("Обновите веб FEM для восстановления отсутствующих объектов Revit.")
        if authority == "fem2revit":
            for element, _ in linked[kind].values():
                owner = any_mark(element, schema)
                if owner and owner.get("scope") != scope:
                    raise BridgeError("Объект Revit связан с другим проектом FEM.")
    # Never guess ownership of old session-scoped elements just by matching numbers.
    if not any(linked.values()) and not registry_read(doc).get(scope):
        for kind, cls in types.items():
            for element in collect(doc, cls).WherePasses(ES.ExtensibleStorageFilter(SCHEMA_ID)):
                entity = element.GetEntity(schema)
                raw = link_storage_method("Get", 1).Invoke(entity, Array[Object]([schema.GetField("Link")]))
                link = json.loads(str(raw))
                if link.get("uid") == str(element.UniqueId) and link.get("scope") != scope:
                    raise BridgeError("В Revit есть элементы прежнего обмена/другого проекта. Связь неоднозначна: создание остановлено, чтобы не получить дубли.")
    levels = list(collect(doc, DB.Level))
    floor_ids = {str(x[0].UniqueId): id_ for id_, x in linked["slabs"].items()}
    reader_levels = Levels(model["levels"], [
        (id_, element, link)
        for items in linked.values() for id_, (element, link) in items.items()
    ])
    creators = dict(slabs=create_floor, walls=create_wall, holes=create_opening, beams=create_beam, columns=create_column)
    count = 0
    with transaction_scope(DB.TransactionGroup(doc, "Синхронизация Rconcrete FEM"), "Не удалось начать синхронизацию.") as group:
        planned_uids = {uid for _,_,uid in deletions}
        for kind,id_,uid in sorted(deletions,key=lambda x:(x[0]=="slabs",x[0],x[1])):
            element = doc.GetElement(uid)
            if element is not None:
                run_transaction(doc, lambda: delete_linked_revit(doc,element,schema,scope,planned_uids))
                count += 1
            registry.get(kind,{}).pop(id_,None)
            linked.get(kind,{}).pop(id_,None)
            next_checkpoint["known"].get(kind,{}).pop(id_,None)
            next_checkpoint["records"].get(kind,{}).pop(id_,None)
        level_map = {}
        for record in model["levels"]:
            level = next((x for x in levels if abs(mm(x.ProjectElevation)-record["z_mm"]) <= LEVEL_TOLERANCE_MM), None)
            if level is None:
                level = run_transaction(doc, lambda r=record: find_level(doc, levels, r))
                levels.append(level)
            level_map[record["id"]] = level
        for kind in SYNC_KINDS:
            for record in model[kind]:
                id_ = record["id"]
                level = level_map.get(record.get("level_id"))
                if kind == "holes" and "#loop:" in (record.get("revit_id") or ""):
                    local = sketch_hole_record(doc, record)
                    baseline = next_checkpoint["records"].get(kind, {}).get(id_)
                    action = ("same" if geometry_equal(kind,local,record) else "remote") if authority == "fem2revit" else reconciliation(kind, baseline, local, record)
                    if action in ("conflict", "remote"):
                        raise BridgeError("Изменение отверстия в эскизе FEM → Revit пока не поддержано. Правки сохранены, синхронизация остановлена.")
                    if action == "same":
                        next_checkpoint["records"].setdefault(kind, {})[id_] = copy.deepcopy(record)
                    registry.setdefault(kind, {})[id_] = record["revit_id"]
                    continue
                if id_ in linked[kind]:
                    element, link = linked[kind][id_]
                    local = live_read(doc, element, kind, record, reader_levels, floor_ids)
                    baseline = next_checkpoint["records"].get(kind, {}).get(id_, link.get("baseline") if link else None)
                    action = ("same" if geometry_equal(kind,local,record) else "remote") if authority == "fem2revit" else reconciliation(kind, baseline, local, record)
                    if action == "conflict":
                        raise BridgeError("Конфликт: {} {} изменён и в FEM, и в Revit. Ни одна сторона не перезаписана.".format(kind, id_))
                    if action == "remote":
                        update_live_record(doc, element, kind, local, record, level, doc.Application.ShortCurveTolerance)
                        count += 1
                    if action != "local" and (link is None or link.get("baseline") != record):
                        run_transaction(doc, lambda: live_mark(element, schema, scope, kind, record, level))
                    if action != "local":
                        next_checkpoint["records"].setdefault(kind, {})[id_] = copy.deepcopy(record)
                else:
                    host = linked["slabs"][record["slab_id"]][0] if kind == "holes" else level
                    def create():
                        element = creators[kind](doc, host, record, doc.Application.ShortCurveTolerance)
                        live_mark(element, schema, scope, kind, record, level)
                        return element
                    element = run_transaction(doc, create)
                    linked[kind][id_] = (element, {"baseline": record})
                    count += 1
                    next_checkpoint["records"].setdefault(kind, {})[id_] = copy.deepcopy(record)
                    if kind == "slabs":
                        floor_ids[str(element.UniqueId)] = id_
                registry.setdefault(kind, {})[id_] = str(element.UniqueId)
                next_checkpoint["known"].setdefault(kind, {})[id_] = str(element.UniqueId)
        run_transaction(doc, lambda: registry_write(doc, scope, registry)) if registry_read(doc).get(scope) != registry else None
        if group.Assimilate() != DB.TransactionStatus.Committed:
            raise BridgeError("Revit отклонил синхронизацию.")
    if checkpoint is not None:
        next_checkpoint["notices"] = notices + list(model.get("warnings", []))
        checkpoint.clear()
        checkpoint.update(next_checkpoint)
    return scope, count
