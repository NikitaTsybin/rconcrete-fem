"""Create or check a source-only Rconcrete FEM project using Python's stdlib.

Run without FEM, a browser, network access or third-party packages.
See docs/AGENT_MODEL_GUIDE.md before replacing the example geometry.
"""

from __future__ import annotations

import argparse
import copy
import json
import math
from pathlib import Path
import tempfile
import zipfile


if not __debug__:
    raise RuntimeError("Run this validation utility without python -O/PYTHONOPTIMIZE.")


FORMAT = "mini-fem-slab-project"
VERSION = 1
ROOT_FIELDS = {
    "format", "version", "building", "stiffnesses", "drawing", "underlays",
    "measurements", "layers", "contours", "materials", "cases", "combinations",
    "scales", "saved_scales", "settings", "lir_source",
}
KINDS = {
    "Slab", "Hole", "Support", "MeshRegion", "LoadPoint", "LoadLine",
    "LoadArea", "Auxiliary", "LoadHole", "Beam", "Triangulation", "Punching",
    "Column", "Restraint", "Foundation", "RigidLink", "PointRestraint", "WallOpening",
}
STRUCTURAL = {"Slab", "Support", "Beam", "Column"}
LOADS = {"LoadPoint", "LoadLine", "LoadArea", "LoadHole"}


def material(thickness_mm=200.0):
    """Rectangular section height / plate thickness in mm; density in tf/m3."""
    return {"e_mpa": 30000.0, "nu": 0.2, "thickness_mm": thickness_mm,
            "weight": {"value": 2.5, "units": "TonForce"}}


def placement(slab="Bottom"):
    return {"slab": {"anchor": slab, "offset_mm": 0.0},
            "bottom": {"anchor": "Bottom", "offset_mm": 0.0},
            "top": {"anchor": "Top", "offset_mm": 0.0}}


def contour(identifier, kind, points, *, name="", parent=None, at="Bottom",
            column_subdivide=False, mesh_size_mm=None):
    """Polygon vertices omit the closing vertex; lines are open.

    Columns use mandatory contact nodes only by default. Opt in to uniform FE
    subdivision with column_subdivide=True; mesh_size_mm=0 uses the project step.
    Plate/beam/rigid-link/load contacts remain nodes with either flag value.
    """
    assert type(column_subdivide) is bool and (kind == "Column" or not column_subdivide)
    position = placement(at)
    if kind == "Column":
        position["column_subdivide"] = column_subdivide
    if mesh_size_mm is None:
        mesh_size_mm = 800.0 if kind in STRUCTURAL and kind != "Column" else 0.0
    return {"id": identifier, "name": name, "kind": kind, "parent": parent,
            "points": [list(p) for p in points], "curves": [],
            "support_open": kind in {"Support", "Beam", "Auxiliary", "Restraint"},
            "load": None, "refinement": None, "placement": position,
            "mesh_size_mm": mesh_size_mm}


def load_data(case_id, value, *, direction="Z", moment=False, closed=True):
    return {"case_id": case_id, "magnitude": {"value": value, "units": "KiloNewton"},
            "direction": direction, "moment": moment, "closed": closed,
            "mesh_constraint": True, "additive": False}


def wall_opening(identifier, parent, points, *, bottom_mm=0.0, height_mm=2100.0, name=""):
    """Two XY stations on ONE straight parent wall edge, with a vertical void.

    bottom_mm is relative to the actual wall bottom, not the floor elevation.
    The full project's floor map must place this child on its parent's floor.
    """
    opening = contour(identifier, "WallOpening", points, parent=parent, name=name)
    opening["placement"].update(wall_opening_bottom_mm=bottom_mm,
                                wall_opening_height_mm=height_mm)
    return opening


def minimal_settings():
    """Required view fields plus explicit calculation choices; not FE results."""
    return {
        "element_type": "Mindlin", "mesh_size": 800.0,
        "mesh_options": {"backend": "Spade", "merge": True, "optimise": True},
        "support_height": {"beam_theory": "EulerBernoulli", "rigid_columns": False,
                           "automatic_building_bottom": True,
                           "building_bottom_mask": 63, "automatic_building_top": False,
                           "materials": {"2": material(200.0)},
                           "columns": {"4": {"material": material(300.0), "width_mm": 300.0},
                                       "5": {"material": material(300.0), "width_mm": 300.0}},
                           "beams": {"6": {"material": material(600.0), "width_mm": 300.0}}},
        "grid": {}, "camera": {"center": [3000.0, 2000.0], "zoom": 0.1, "angle": 0.0},
        "fit": True, "load_units": "KiloNewton", "gravity": 10.0,
        "new_load": {"value": 1.0, "units": "KiloNewton"},
        "active_load": 2, "active_combination": 1, "by_combinations": False,
        "variant": "Design", "result_field": 0,
        "contour_locks": [False, False, False], "loads_locked": False,
        "beams_locked": False, "show_loads": True, "show_load_values": False,
        "show_mesh": True, "show_support_nodes": True,
        "show_results": False, "show_result_values": False,
        "slab_color": [155, 155, 155], "slab_opacity": 0.6,
        "show_text": False, "contrast_text": False, "counters": [10, 3, 2, 1],
    }


def make_project():
    """A 6x4 m floor at Z=3000 with one wall, two columns and an edge beam.

    Assumptions: E=30000 MPa, nu=.2, density=2.5 tf/m3, fixed structural bases.
    Load case 2 contains 2 kN/m2, 1 kN/m and 10 kN, all downward.
    These are demonstration inputs, not dimensions/loads inferred from drawings.
    """
    outline = [[0, 0], [6000, 0], [6000, 4000], [0, 4000]]
    slab = contour(1, "Slab", outline, name="Перекрытие 200", at="Top")
    wall = contour(2, "Support", [[0, 0], [0, 4000]], name="Стена 200")
    hole = contour(3, "Hole", [[2500, 1500], [3500, 1500], [3500, 2500], [2500, 2500]],
                   parent=1, name="Отверстие 1000 на 1000")
    columns = [contour(4, "Column", [[6000, 0]], name="Колонна 300 на 300"),
               contour(5, "Column", [[6000, 4000]], name="Колонна 300 на 300")]
    beam = contour(6, "Beam", [[0, 0], [6000, 0]], name="Балка 300 на 600", at="Top")
    area = contour(7, "LoadArea", outline, name="Площадная 2 кН на м2", at="Top")
    area["load"] = load_data(2, 2.0)
    point = contour(8, "LoadPoint", [[6000, 4000]], name="Сила 10 кН", at="Top")
    point["load"] = load_data(2, 10.0, closed=False)
    line = contour(9, "LoadLine", [[0, 0], [6000, 0]], name="Линейная 1 кН на м", at="Top")
    line["load"] = load_data(2, 1.0, closed=False)
    contours = [slab, wall, hole, *columns, beam, area, point, line]
    entries = {
        "1": {"name": "Пластина 200", "family": "Slab", "material": material(200.0)},
        "2": {"name": "Стена 200", "family": "Slab", "material": material(200.0)},
        "3": {"name": "Балка 300 на 600", "family": "Beam", "width_mm": 300.0,
              "material": material(600.0)},
        "4": {"name": "Колонна 300 на 300", "family": "Column", "width_mm": 300.0,
              "material": material(300.0)},
    }
    elastic = {"e_mpa": 30000.0, "nu": 0.2,
               "rho": {"value": 2.5, "units": "TonForce"}}
    scale = {"rows": [], "palette": 3, "active": None, "enabled": [True] * 8, "smooth": True}
    return {
        "format": FORMAT, "version": VERSION,
        "building": {"enabled": True,
                     "floors": [{"id": 1, "name": "Этаж 1", "elevation_mm": 0.0,
                                 "height_mm": 3000.0}], "active": 1,
                     "contour_floors": {str(c["id"]): 1 for c in contours}},
        "stiffnesses": {"entries": entries, "next_id": 5,
                        "assignments": {"1": 1, "2": 2, "4": 4, "5": 4, "6": 3},
                        "elastic": {"1": {"name": "Бетон E 30000", "primary": elastic,
                                          "alternative": copy.deepcopy(elastic)}},
                        "contour_materials": {str(i): 1 for i in [1, 2, 4, 5, 6]}},
        "drawing": None, "layers": {}, "contours": contours,
        "materials": {"1": material(200.0)},
        "cases": [{"id": 1, "name": "Собственный вес", "kind": "SelfWeight",
                   "gamma_f": 1.0, "gamma_l": 1.0},
                  {"id": 2, "name": "Приложенные силы", "kind": "Temporary",
                   "gamma_f": 1.0, "gamma_l": 0.35}],
        "combinations": [{"id": 1, "name": "Полное", "coefficients": {"1": 1.0, "2": 1.0}}],
        "scales": [copy.deepcopy(scale) for _ in range(6)], "settings": minimal_settings(),
    }


def make_wall_opening_project():
    """A separate ten-object example; keep make_project's nine-object demo intact."""
    project = make_project()
    opening = wall_opening(10, 2, [[0, 1000], [0, 2000]], bottom_mm=900.0,
                           height_mm=1200.0, name="Окно 1000 на 1200")
    project["contours"].append(opening)
    owners = project["building"]["contour_floors"]
    owners["10"] = owners[str(opening["parent"])]
    project["settings"]["counters"][0] = 11
    return project


def _unique(records, label):
    ids = [r["id"] for r in records]
    assert len(ids) == len(set(ids)), f"{label}: duplicate IDs"
    assert all(type(i) is int and 0 < i < 2**64 - 1 for i in ids), f"{label}: invalid IDs"
    return set(ids)


def _polygon_area(points):
    x0, y0 = points[0]
    p = [(x-x0, y-y0) for x, y in points]
    return abs(sum(a[0]*b[1]-b[0]*a[1] for a, b in zip(p, p[1:]+p[:1]))) / 2


def _wall_edges(wall):
    """Straight source edges only; do not turn an arc into its straight chord."""
    curves = wall["curves"]
    if not curves:
        points = wall["points"]
        edges = list(zip(points, points[1:]))
        if not wall["support_open"]:
            edges.append((points[-1], points[0]))
        return edges
    edges = [curve["Line"] for curve in curves if "Line" in curve]

    def endpoints(curve):
        if "Line" in curve:
            return curve["Line"]
        if "Arc" in curve:
            return curve["Arc"][0], curve["Arc"][2]
        if "Ellipse" in curve:
            return curve["Ellipse"][1], curve["Ellipse"][1]
        spline = curve["Spline"]
        return spline["controls"][0], spline["controls"][0 if spline["closed"] else -1]

    first, last = endpoints(curves[0])[0], endpoints(curves[-1])[1]
    if not wall["support_open"] and first != last:
        edges.append((last, first))
    return edges


def _validate_wall_opening(opening, wall, building):
    # Basic source checks only. The FEM code performs clipping, union of voids,
    # decomposition into physical wall patches and actual FE triangulation.
    eps = 1e-4  # mm: the same numerical coincidence scale as the FE weld
    assert building.get("enabled", False), "WallOpening mesh requires building mode"
    points = opening["points"]
    assert len(points) == 2 and not opening["curves"], "WallOpening needs two XY points and no curves"
    assert math.dist(points[0], points[1]) > eps, "WallOpening width must be positive"

    def on_edge(point, a, b):
        dx, dy = b[0]-a[0], b[1]-a[1]
        length = math.hypot(dx, dy)
        if length <= eps:
            return False
        px, py = point[0]-a[0], point[1]-a[1]
        station = (px*dx+py*dy)/length
        distance = abs(px*dy-py*dx)/length
        return -eps <= station <= length+eps and distance <= eps

    assert any(all(on_edge(p, a, b) for p in points) for a, b in _wall_edges(wall)), \
        "WallOpening points must lie on one straight source wall edge"
    position = opening.get("placement", {})
    bottom, height = position.get("wall_opening_bottom_mm", 0.0), position.get("wall_opening_height_mm", 2100.0)
    assert type(bottom) in {int, float} and abs(bottom) <= 1e6, "invalid wall opening bottom offset"
    assert type(height) in {int, float} and 0 < height <= 1e6, "wall opening height must be positive"
    floor_id = building["contour_floors"][str(wall["id"])]
    floor = next(f for f in building["floors"] if f["id"] == floor_id)
    lo = floor["elevation_mm"]
    hi = min((f["elevation_mm"] for f in building["floors"] if f["elevation_mm"] > lo),
             default=lo+floor["height_mm"])

    def level(ref):
        assert ref["anchor"] in {"Bottom", "Top"}
        return (lo if ref["anchor"] == "Bottom" else hi)+ref["offset_mm"]

    wall_position = wall.get("placement", placement())
    wall_lo, wall_hi = level(wall_position["bottom"]), level(wall_position["top"])
    assert wall_hi-wall_lo > eps, "invalid parent wall height"
    # A partial vertical overrun is legal and clips; a completely empty void is not.
    opening_lo = wall_lo+bottom
    assert min(wall_hi, opening_lo+height)-max(wall_lo, opening_lo) > eps, \
        "WallOpening lies completely outside parent wall height"


def validate_project(project):
    """Offline structural checks, not a replacement for meshing/stability analysis.

    In particular this does not prove polygon nonintersection, correct physical
    restraint, concrete design or absence of duplicated structural stiffness.
    """
    # JSON rejects nonfinite numbers, including values in optional nested data.
    json.dumps(project, allow_nan=False)
    assert not (set(project)-ROOT_FIELDS), "unknown project root fields"
    assert project["format"] == FORMAT and project["version"] == VERSION
    assert {"drawing", "layers", "contours", "materials", "cases", "combinations",
            "scales", "settings"} <= project.keys(), "missing required root fields"
    objects = project["contours"]
    assert len(objects) <= 100000 and 1 <= len(project["cases"]) <= 4096
    ids = _unique(objects, "contours")
    by_id = {c["id"]: c for c in objects}
    cases = _unique(project["cases"], "cases")
    _unique(project["combinations"], "combinations")
    building = project["building"]
    floors = _unique(building["floors"], "floors")
    assert building["active"] in floors
    elevations = sorted(f["elevation_mm"] for f in building["floors"])
    assert all(b-a >= 100 for a, b in zip(elevations, elevations[1:]))
    assert all(100 <= f["height_mm"] <= 1e6 for f in building["floors"])
    owners = building["contour_floors"]
    assert set(map(int, owners)) == ids, "assign a floor to every contour, including children/loads"
    assert all(v in floors for v in owners.values())
    for c in objects:
        kind, points, parent = c["kind"], c["points"], c.get("parent")
        assert kind in KINDS, f"unsupported Kind {kind!r}"
        assert {"id", "kind", "points", "curves", "support_open", "load", "refinement"} <= c.keys()
        analytic = bool(c["curves"])
        assert (analytic or len(points) >= 1) and len(points) <= 4096
        assert all(len(p) == 2 and all(isinstance(v, (int, float)) for v in p) for p in points)
        if parent is not None:
            assert parent in ids and parent != c["id"]
            assert owners[str(parent)] == owners[str(c["id"])], "parent/child floors differ"
        if kind in {"Hole", "MeshRegion"}:
            assert parent is not None and by_id[parent]["kind"] == "Slab"
        elif kind == "WallOpening":
            assert parent is not None and by_id[parent]["kind"] == "Support", \
                "WallOpening parent must be a Support wall"
            _validate_wall_opening(c, by_id[parent], building)
        elif kind == "LoadHole":
            assert parent is not None and by_id[parent]["kind"] == "LoadArea"
        elif kind != "Punching":
            assert parent is None, f"{kind} does not use parent"
        load = c["load"]
        assert (kind in LOADS) == (load is not None)
        assert (kind in {"MeshRegion", "Punching"}) == (c["refinement"] is not None)
        if load:
            assert load["case_id"] in cases
            assert load["magnitude"]["units"] in {"TonForce", "KiloNewton"}
            direction = load.get("direction", "Z")
            assert direction in {"X", "Y", "Z", "NormalXoy"}
            assert direction != "NormalXoy" or (kind == "LoadLine" and not load.get("moment"))
            assert not load.get("moment") or kind == "LoadPoint"
            if kind == "LoadHole":
                assert load["case_id"] == by_id[parent]["load"]["case_id"]
        if kind in {"Column", "PointRestraint", "LoadPoint"}:
            assert len(points) == 1
        elif not analytic:
            assert len(points) >= 2
        closed = kind in {"Slab", "Hole", "MeshRegion", "LoadArea", "LoadHole", "Foundation", "Punching"}
        if closed and not c["curves"]:
            assert len(points) >= 3 and points[0] != points[-1]
            assert _polygon_area(points) > 1e-6, f"degenerate polygon {c['id']}"
        position = c.get("placement", {})
        subdivide = position.get("column_subdivide", False)
        assert type(subdivide) is bool, "column_subdivide must be a boolean"
        assert kind == "Column" or not subdivide, "column_subdivide applies only to Column"
        size = c.get("mesh_size_mm", 0.0)
        assert type(size) in {int, float} and (size == 0 or 100 <= size <= 1e6)
        zs = position.get("beam_z_mm")
        if zs is not None:
            assert kind == "Beam" and len(zs) == len(points) and not c["curves"]
        for i, (a, b) in enumerate(zip(points, points[1:])):
            dz = 0 if zs is None else zs[i+1]-zs[i]
            assert math.sqrt((a[0]-b[0])**2+(a[1]-b[1])**2+dz**2) >= 1e-6
        mask = c.get("restraint_mask", 4)
        assert type(mask) is int and 0 <= mask <= 63
    library = project["stiffnesses"]
    entries = library["entries"]
    assert {"1", "2"} <= entries.keys()
    assert library["next_id"] > max(map(int, entries))
    assignments = library["assignments"]
    required = {str(c["id"]) for c in objects if c["kind"] in STRUCTURAL}
    assert assignments.keys() == required, "assign a section to each structural object"
    assert all(str(v) in entries for v in assignments.values())
    for entry in entries.values():
        m = entry["material"]
        assert m["e_mpa"] > 0 and m["thickness_mm"] > 0 and -1 < m["nu"] < .5
        assert entry["family"] not in {"Beam", "Column"} or 1 <= entry["width_mm"] <= 10000
    for c, material_id in library.get("contour_materials", {}).items():
        assert c in assignments and str(material_id) in library.get("elastic", {})
    for combination in project["combinations"]:
        assert set(map(int, combination["coefficients"])) <= cases
    s = project["settings"]
    required_settings = set(minimal_settings())-{"support_height", "mesh_options"}
    assert required_settings <= s.keys(), "missing required settings fields"
    assert s["element_type"] in {"Mindlin", "Dkt", "Kirchhoff", "MindlinCr"}
    assert s["mesh_size"] >= 100 and s["gravity"] > 0
    assert s["load_units"] in {"TonForce", "KiloNewton"}
    assert len(s["counters"]) == 4
    assert s["counters"][0] > max(ids, default=0)
    assert 6 <= len(project["scales"]) <= 36
    return {"objects": len(objects), "floors": len(floors), "cases": len(cases)}


def write_project(project, path):
    summary = validate_project(project)
    data = json.dumps(project, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode("utf-8")
    assert len(data) <= 256*1024*1024, "project.json exceeds 256 MiB"
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    entry = zipfile.ZipInfo("project.json", (1980, 1, 1, 0, 0, 0))
    entry.compress_type = zipfile.ZIP_DEFLATED
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        archive.writestr(entry, data)
    return summary


def read_project(path):
    with zipfile.ZipFile(path) as archive:
        entry = archive.getinfo("project.json")
        assert entry.file_size <= 256*1024*1024
        return json.loads(archive.read(entry), parse_constant=lambda token: (_ for _ in ()).throw(ValueError(token)))


def self_test():
    """Check source-file round trip and the main wall-opening authoring mistakes."""
    source = make_wall_opening_project()
    with tempfile.TemporaryDirectory(prefix="fem-model-") as folder:
        path = Path(folder)/"wall-opening.slab.zip"
        write_project(source, path)
        assert read_project(path) == source, "ZIP round trip changed the source model"

    invalid = [
        ("slab parent", {"parent": 1}, {}),
        ("off wall axis", {"points": [[1, 1000], [0, 2000]]}, {}),
        ("past wall end", {"points": [[0, 1000], [0, 4500]]}, {}),
        ("zero height", {}, {"wall_opening_height_mm": 0}),
        ("above wall", {}, {"wall_opening_bottom_mm": 3000}),
    ]
    for label, fields, position in invalid:
        candidate = copy.deepcopy(source)
        opening = candidate["contours"][-1]
        opening.update(fields)
        opening["placement"].update(position)
        try:
            validate_project(candidate)
        except AssertionError:
            pass
        else:
            raise AssertionError(f"accepted invalid opening: {label}")

    for bottom, height in [(-500, 2500), (2500, 1200)]:
        candidate = copy.deepcopy(source)
        candidate["contours"][-1]["placement"].update(
            wall_opening_bottom_mm=bottom, wall_opening_height_mm=height)
        validate_project(candidate)  # Partial vertical overruns are legal.
    candidate = copy.deepcopy(source)
    for key in ("wall_opening_bottom_mm", "wall_opening_height_mm"):
        del candidate["contours"][-1]["placement"][key]
    validate_project(candidate)  # Missing fields use 0 / 2100 mm defaults.
    return {"round_trips": 1, "invalid_openings_rejected": len(invalid), "valid_height_cases": 3}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="destination ZIP; defaults to target/example name")
    parser.add_argument("--wall-opening-example", action="store_true", help="create the separate example with a wall window")
    parser.add_argument("--json", type=Path, help="also write readable source JSON here")
    parser.add_argument("--check", type=Path, help="check an existing ZIP instead of creating the example")
    parser.add_argument("--self-test", action="store_true", help="check ZIP round trip and wall-opening validation")
    args = parser.parse_args()
    if args.self_test:
        print(json.dumps(self_test()))
        return
    if args.check:
        print(json.dumps(validate_project(read_project(args.check)), ensure_ascii=False))
        return
    project = make_wall_opening_project() if args.wall_opening_example else make_project()
    output = args.output or Path("target/offline_agent_wall_opening.slab.zip" if args.wall_opening_example
                                else "target/offline_agent_example.slab.zip")
    summary = write_project(project, output)
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps(project, ensure_ascii=False, allow_nan=False, indent=2)+"\n", encoding="utf-8")
    print(f"{output.resolve()} {json.dumps(summary, ensure_ascii=False)}")


if __name__ == "__main__":
    main()
