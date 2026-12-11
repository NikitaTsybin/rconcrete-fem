"""Explicit master-model policy. Geometry is transferred in one direction only."""


def sync_direction(revit_primary):
    if isinstance(revit_primary, str):
        value = revit_primary.strip().lower()
        if value in ("revit2fem", "fem2revit"):
            return value
        raise BridgeError("Направление должно быть FEM2Revit или Revit2FEM.")
    return "revit2fem" if revit_primary else "fem2revit"


def binding_label(kind, id_):
    return "{} FEM {}".format({"slabs":"Плита","walls":"Стена","holes":"Отверстие","beams":"Балка","columns":"Колонна"}[kind], id_)


def sync_notice(message, checkpoint):
    notices = (checkpoint or {}).get("notices", [])
    return message + ("\n" + "\n".join(notices[:20]) if notices else "")


def any_mark(element, schema):
    if schema is None:
        return None
    entity = element.GetEntity(schema)
    if not entity.IsValid():
        return None
    raw = link_storage_method("Get", 1).Invoke(entity, Array[Object]([schema.GetField("Link")]))
    value = json.loads(str(raw))
    return value if value.get("uid") == str(element.UniqueId) else None


def delete_linked_revit(doc, element, schema, scope, planned_uids):
    """Runs inside a transaction; reject cascades into unrelated physical objects."""
    mark = any_mark(element, schema)
    if mark and mark.get("scope") != scope:
        raise BridgeError("Удаление остановлено: объект Revit связан с другим проектом FEM.")
    if element.Pinned:
        raise BridgeError("Удаление остановлено: объект Revit {} закреплён.".format(element.Id))
    children, todo = {element.Id:element}, [element]
    while todo:
        parent = todo.pop()
        for id_ in parent.GetDependentElements(None):
            if id_ not in children:
                child = doc.GetElement(id_)
                if child is not None:
                    children[id_] = child
                    todo.append(child)
        if len(children) > 50_000:
            raise BridgeError("Слишком много зависимостей удаляемого объекта Revit.")
    protected = {id_ for id_, child in children.items()
        if isinstance(child, (DB.HostObject, DB.FamilyInstance, DB.Opening)) and str(child.UniqueId) not in planned_uids}
    removed = list(doc.Delete(element.Id))
    if any(id_ in protected or id_ not in children for id_ in removed):
        raise BridgeError("Удаление затрагивает посторонний объект Revit; операция отменена.")


def fem_binding_ack(model, checkpoint, document_id):
    ack = copy.deepcopy(model)
    ack["document_id"] = document_id
    sync = ack.setdefault("sync", {})
    sync["direction"] = "fem2revit"
    sync["deleted"] = []
    for kind in SYNC_KINDS:
        for record in ack[kind]:
            uid = checkpoint.get("known", {}).get(kind, {}).get(record["id"])
            if uid:
                record["revit_id"] = uid
    return ack


def native_exists(doc, kind, uid):
    if kind == "holes" and "#loop:" in uid:
        return sketch_hole_record(doc, {"revit_id":uid}) is not None
    return doc.GetElement(uid) is not None


def collect_revit_master(doc, uidoc, model, site, checkpoint):
    if model.get("sync", {}).get("version", 0) < 1:
        raise BridgeError("Для Revit2FEM и переноса удалений обновите веб-версию FEM.")
    if model.get("document_id") not in (None, "", str(doc.ProjectInformation.UniqueId)):
        raise BridgeError("Этот FEM связан с другим документом Revit.")
    scope = stable_scope(site, model)
    schema = get_schema(create=True)
    types = {"slabs":DB.Floor,"walls":DB.Wall,"holes":DB.Opening,"beams":DB.FamilyInstance,"columns":DB.FamilyInstance}
    notices, deleted, extras = [], [], []
    for kind in SYNC_KINDS:
        for record in model[kind]:
            uid = record.get("revit_id")
            if uid and not native_exists(doc, kind, uid):
                deleted.append(dict(kind=kind,id=record["id"],revit_id=uid))
        for element in collect(doc, types[kind]):
            if kind in ("beams", "columns") and not is_member(element, kind):
                continue
            link = any_mark(element, schema)
            if link and link.get("scope") != scope:
                continue
            extras.append(element)
    local, warnings = collect_revit_model(doc, uidoc, model, scope, extras, False)
    notices.extend(warnings)
    result = copy.deepcopy(model)
    removed = {(x["kind"],x["id"]) for x in deleted}
    for kind in SYNC_KINDS:
        records = {r["id"]:r for r in result[kind] if (kind,r["id"]) not in removed}
        for record in local[kind]:
            records[record["id"]] = record
        result[kind] = list(records.values())
    levels = {r["id"]:r for r in result["levels"]}
    levels.update((r["id"],r) for r in local["levels"])
    result["levels"] = list(levels.values())
    result["document_id"] = str(doc.ProjectInformation.UniqueId)
    result["sync"]["direction"] = "revit2fem"
    result["sync"]["deleted"] = deleted
    checkpoint["notices"] = notices
    return result


def bind_revit_master(doc, model, site, checkpoint):
    """Acknowledge IDs assigned by FEM; never move or create master geometry."""
    schema = get_schema(create=True)
    scope = stable_scope(site, model)
    kinds = {"slabs":DB.Floor,"walls":DB.Wall,"holes":DB.Opening,"beams":DB.FamilyInstance,"columns":DB.FamilyInstance}
    updates = []
    for kind in SYNC_KINDS:
        for record in model[kind]:
            uid = record.get("revit_id")
            if not uid or "#loop:" in uid:
                continue
            element = doc.GetElement(uid)
            if not isinstance(element, kinds[kind]):
                continue
            link = any_mark(element, schema)
            if link and link.get("scope") != scope:
                raise BridgeError("Объект Revit связан с другим проектом FEM.")
            if link is None or link.get("id") != record["id"] or link.get("baseline") != record:
                updates.append((kind,record,element))
    if updates:
        def mark_all():
            for kind,record,element in updates:
                level = doc.GetElement(element.LevelId) if hasattr(element, "LevelId") else None
                live_mark(element,schema,scope,kind,record,level if isinstance(level, DB.Level) else None)
        run_transaction(doc, mark_all)
    for kind in SYNC_KINDS:
        for record in model[kind]:
            if record.get("revit_id"):
                checkpoint.setdefault("known", {}).setdefault(kind, {})[record["id"]] = record["revit_id"]
