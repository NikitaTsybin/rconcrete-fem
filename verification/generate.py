"""Independent closed-form oracles and source-only models; Python stdlib only.

No FEM results are read here. Run --check to detect stale committed artifacts.
"""
import argparse
import copy
import importlib.util
import json
import math
from pathlib import Path
import zipfile
from functools import lru_cache
from analytical_limits import plates_thin, timoshenko_beam6, models_20261207

ROOT = Path(__file__).resolve().parents[1]
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("model_writer", ROOT / "scripts/create_fem_model.py")
writer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(writer)


def navier_field(x, y, terms=301):
    """Uniform q=1 kPa, a=b=6m, nu=.2; exact hard-SS M/Q independent of t.

    M=-D*[w_xx+nu*w_yy, w_yy+nu*w_xx, (1-nu)*w_xy],
    Q=div(M). The same M/Q solve Kirchhoff and hard-SS Mindlin equations.
    """
    waves = [(m*math.pi/6, math.sin(m*math.pi*x/6), math.cos(m*math.pi*x/6),
              math.sin(m*math.pi*y/6), math.cos(m*math.pi*y/6), m)
             for m in range(1, 2*terms, 2)]
    result = [0.]*5
    for alpha, sx, cx, _, _, m in waves:
        for beta, _, _, sy, cy, n in waves:
            k2 = alpha*alpha+beta*beta
            q = 16/(math.pi**2*m*n)
            result[0] += q*(alpha*alpha+.2*beta*beta)/k2**2*sx*sy
            result[1] += q*(beta*beta+.2*alpha*alpha)/k2**2*sx*sy
            result[2] -= q*.8*alpha*beta/k2**2*cx*cy
    # Sum the second Fourier index analytically for Q. Direct double sums of
    # third derivatives converge too slowly to serve as a tight shear oracle.
    # sum_odd sin(n theta)/(n(n^2+m^2)) = pi/(4m^2)*(1-cosh(m(theta-pi/2))/cosh(m*pi/2)).
    # The constant cosine sum is pi^2/8-pi*theta/4; remaining terms are exponential.
    for axis, (u, v) in enumerate(((x, y), (y, x)), 3):
        correction = 0.
        for m in range(1, 2*terms, 2):
            z = m*math.pi
            ratio = (math.exp(-z*v/6)+math.exp(-z*(1-v/6)))/(1+math.exp(-z))
            correction += math.cos(z*u/6)*ratio/(m*m)
        result[axis] = 3-u-24/math.pi**2*correction
    return result


@lru_cache(maxsize=1)
def oracles():
    e, nu, length, b, h = 30e6, .2, 3., .2, .4
    area, iy, iz, g = b*h, b*h**3/12, h*b**3/12, e/(2*(1+nu))
    wide, narrow = max(b, h), min(b, h)
    # Saint-Venant's convergent rectangular torsion series, independent of kernel.
    j = wide*narrow**3/3 * (1 - 192*narrow/(math.pi**5*wide) * sum(
        math.tanh(n*math.pi*wide/(2*narrow))/n**5 for n in range(1, 2048, 2)))
    cantilever = {}
    for theory in ["EulerBernoulli", "Timoshenko"]:
        shear = 0 if theory == "EulerBernoulli" else length/((5/6)*g*area)
        cantilever[theory] = [
            [120*length/(e*area)*1000, 0, 0, 0, 0, 0],
            [0, 7*(length**3/(3*e*iz)+shear)*1000, 0, 0, 0, 7*length**2/(2*e*iz)],
            [0, 0, -10*(length**3/(3*e*iy)+shear)*1000, 0, 10*length**2/(2*e*iy), 0],
            [0, 0, 0, 5*length/(g*j), 0, 0],
            [0, 0, -3*length**2/(2*e*iy)*1000, 0, 3*length/(e*iy), 0],
            [0, 2*length**2/(2*e*iz)*1000, 0, 0, 0, 2*length/(e*iz)],
        ]
    # Navier series, hard simply supported square. Translational inertia only.
    plates = {}
    a, p, rho = 6., 1., 2.5
    for theory, t in [("Kirchhoff", .2), ("Mindlin", .6)]:
        d = e*t**3/(12*(1-nu**2))
        s = (5/6)*g*t
        w = 0.
        for m in range(1, 602, 2):
            for n in range(1, 602, 2):
                k2 = math.pi**2*(m*m+n*n)/a**2
                q = 16*p/(math.pi**2*m*n) * (-1)**((m+n-2)//2)
                w += q*(1/(d*k2*k2)+(1/(s*k2) if theory == "Mindlin" else 0))
        k2 = 2*math.pi**2/a**2
        omega2 = d*k2*k2/(rho*t)
        if theory == "Mindlin":
            omega2 /= 1+d*k2/s
        plates[theory] = {"thickness_mm": t*1000, "center_w_mm": w*1000,
                          "reaction_kn": p*a*a, "mass_t": rho*t*a*a,
                          "f1_hz": math.sqrt(omega2)/(2*math.pi)}
    e, length, area, iy = 9e6, 6., .2, 1*.2**3/12
    ei, mass = e*iy, 2.5*area
    ncr = math.pi**2*ei/length**2
    nonlinear = []
    for ratio in [0., .25, .5, .85]:
        n, q = ratio*ncr, .1
        if n == 0:
            w = q*length**3/(48*ei)
        else:
            k = math.sqrt(n/ei)
            w = q/(2*n*k)*(math.tan(k*length/2)-k*length/2)
        nonlinear.append({"ratio": ratio, "compression_kn": n, "point_kn": q, "w_mm": w*1000})
    d = 30e6*.2**3/(12*(1-.2**2))
    patches = []
    for name, curvature in [("kx", [.0004, 0., 0.]), ("ky", [0., .00025, 0.]),
                            ("twist", [0., 0., .0003])]:
        kx, ky, kxy = curvature
        patches.append({"name": name, "curvature_per_m": curvature,
                        "moments_knm_m": [-d*(kx+.2*ky), -d*(ky+.2*kx), -d*.8/2*kxy]})
    field_checks = []
    for xy in [(1.5, 2.25), (2.25, 1.5), (3., 3.)]:
        fine = navier_field(*xy)
        coarse = navier_field(*xy, terms=151)
        field_checks.append({"xy_m": xy, "mx_my_mxy_qx_qy": fine,
                             "truncation_151_301_abs": max(abs(a-b) for a,b in zip(fine, coarse))})
    thin = []
    for t in [.6, .06, .006]:
        pressure = (t/.2)**3
        bending = plates["Kirchhoff"]["center_w_mm"]
        shear600 = plates["Mindlin"]["center_w_mm"] - bending/27
        thin.append({"thickness_mm": t*1000, "pressure_kn_m2": pressure,
                     "center_w_mm": bending+shear600*(.6/t)*pressure})
    # Timoshenko, with separately declared translational and rotary inertia.
    te, tnu, tl, tb, th, trho = 30e6, .2, 3., .2, .6, 2.5
    ta, ti = tb*th, tb*th**3/12
    tei, ts = te*ti, (5/6)*te/(2*(1+tnu))*ta
    tk = math.pi/tl
    tm, tj = trho*ta, trho*ti
    omega_no_j = tei*tk**4/(tm*(1+tei*tk*tk/ts))
    # det(K-mode - omega^2 M-mode)=0; stable expression for lower branch.
    bb = tj*ts*tk*tk+tm*(ts+tei*tk*tk)
    cc = ts*tei*tk**4
    omega_with_j = 2*cc/(bb+math.sqrt(bb*bb-4*tm*tj*cc))
    timo = {"length_mm": tl*1000, "width_mm": tb*1000, "height_mm": th*1000,
            "e_mpa": te/1000, "nu": tnu, "mass_t": tm*tl,
            "shear_rigidity_kn": ts, "ei_kn_m2": tei,
            "center_w_mm": 10*(tl**3/(48*tei)+tl/(4*ts))*1000,
            "f_no_rotary_hz": math.sqrt(omega_no_j)/(2*math.pi),
            "f_with_rotary_hz": math.sqrt(omega_with_j)/(2*math.pi),
            "critical_kn": tei*tk*tk/(1+tei*tk*tk/ts), "reference_compression_kn": 1000.}
    return {"schema": 1, "units": "mm, kN, kN*m, rad, tonne, Hz",
            "cantilever": cantilever, "torsion_j_m4": j, "plates": plates,
            "cantilever_root_forces": [[120, 0, 0, 0, 0, 0], [0, 0, 0, 21, 7, 0],
                                       [0, 0, -30, 0, 0, -10], [0, 5, 0, 0, 0, 0],
                                       [0, 0, -3, 0, 0, 0], [0, 0, 0, 2, 0, 0]],
            "membrane": {"tip_u_mm": 100*2/(30e6*.2)*1000,
                         "top_v_mm": -.2*100/(30e6*.2)*1000, "nx_kn_m": 100.},
            "beam6": {"center_w_mm": 10*length**3/(48*ei)*1000,
                      "f1_hz": math.pi/(2*length**2)*math.sqrt(ei/mass),
                      "mass_t": mass*length, "euler_kn": ncr,
                      "buckling_factor": ncr/100}, "p_delta": nonlinear,
            "shell_patches": patches, "navier_fields": field_checks, "thin_plates": thin,
            "timoshenko_spectrum": timo,
            "cubic_recovery": {"coefficient_per_m2": .0001,
                               "qx_kn_m": 0., "qy_kn_m": -2*d*.0001},
            "plates_thin": plates_thin(), "timoshenko_beam6": timoshenko_beam6()}


def model(name, contours, material, beam=False, theory="EulerBernoulli", shell="Kirchhoff"):
    project = writer.make_project()
    project.update(contours=contours, materials={} if beam else {"1": material},
                   cases=[{"id": i, "name": f"Case {i}", "kind": "Temporary", "gamma_f": 1., "gamma_l": 1.}
                          for i in sorted({c["load"]["case_id"] for c in contours if c["load"]})],
                   combinations=[])
    project["building"] = {"enabled": True, "floors": [{"id": 1, "name": name, "elevation_mm": 0., "height_mm": 3000.}],
                           "active": 1, "contour_floors": {str(c["id"]): 1 for c in contours}}
    settings = writer.minimal_settings()
    settings.update(element_type=shell, mesh_size=250., active_load=1, active_combination=0, counters=[100, 10, 10, 1])
    settings["support_height"] = {"enabled": False, "automatic_building_bottom": False,
                                  "automatic_building_top": False, "beam_theory": theory,
                                  "materials": {}, "columns": {}, "beams": {"1": {"material": material, "width_mm": 200.}} if beam else {}}
    project["settings"] = settings
    family = "Beam" if beam else "Slab"
    entry = {"name": name, "family": family, "material": material}
    if beam:
        entry["width_mm"] = 200.
    project["stiffnesses"] = {"entries": {"1": entry, "2": {"name": "Unused standard plate", "family": "Slab", "material": material}}, "next_id": 3, "assignments": {"1": 1},
                              "elastic": {"1": {"name": f"E{material['e_mpa']:g} nu{material['nu']:g}", "primary": {"e_mpa": material["e_mpa"], "nu": material["nu"], "rho": material["weight"]},
                                               "alternative": {"e_mpa": material["e_mpa"], "nu": material["nu"], "rho": material["weight"]}}},
                              "contour_materials": {"1": 1}}
    return project


def c(identifier, kind, pts, mask=None, load=None):
    result = writer.contour(identifier, kind, pts, mesh_size_mm=250.)
    if mask is not None:
        result["restraint_mask"] = mask
    if load:
        case, value, direction, moment = load
        result["load"] = writer.load_data(case, value, direction=direction, moment=moment, closed=kind == "LoadArea")
    return result


def bending_model(theory):
    """Exact constant curvature through continuum boundary work, not FE K*u."""
    outline = [[0, 0], [2000, 0], [2000, 1000], [0, 1000]]
    objects = [c(1, "Slab", outline), c(2, "PointRestraint", [[0, 0]], 31),
               c(3, "PointRestraint", [[0, 1000]], 1)]
    # Four subdivisions per boundary side, consistent edge traction nodal weights.
    boundary = []
    for a, b in zip(outline, outline[1:]+outline[:1]):
        boundary += [[a[0]+(b[0]-a[0])*i/4, a[1]+(b[1]-a[1])*i/4] for i in range(4)]
    for case, patch in enumerate(oracles()["shell_patches"], 1):
        mx, my, mxy = patch["moments_knm_m"]
        actions = [[0., 0., 0.] for _ in boundary]  # global Fz(up), Mx, My
        for i, p in enumerate(boundary):
            j = (i+1) % len(boundary)
            q = boundary[j]
            dx, dy = (q[0]-p[0])/1000, (q[1]-p[1])/1000
            length = math.hypot(dx, dy)
            tx, ty = dx/length, dy/length
            nx, ny = ty, -tx
            mnn = mx*nx*nx+my*ny*ny+2*mxy*nx*ny
            mnt = (mx*nx+mxy*ny)*tx+(mxy*nx+my*ny)*ty
            couple = (mnn*ny, -mnn*nx) if theory == "Kirchhoff" else (mxy*nx+my*ny, -mx*nx-mxy*ny)
            for k in (i, j):
                actions[k][1] += couple[0]*length/2
                actions[k][2] += couple[1]*length/2
            if theory == "Kirchhoff":
                actions[i][0] -= mnt
                actions[j][0] += mnt
        for point, action in zip(boundary, actions):
            for component, value in enumerate(action):
                if abs(value) > 1e-13:
                    objects.append(c(10+len(objects), "LoadPoint", [point],
                                     load=(case, -value if component == 0 else value,
                                           ["Z", "X", "Y"][component], component != 0)))
    mat = writer.material(200.)
    mat["weight"] = {"value": 25., "units": "KiloNewton"}
    project = model("Constant curvature "+theory, objects, mat, shell=theory)
    project["settings"]["counters"][0] = max(o["id"] for o in objects)+1
    return project


def models():
    mat = writer.material(400.)
    mat["weight"] = {"value": 25., "units": "KiloNewton"}
    loads = [(120., "X", False), (7., "Y", False), (10., "Z", False),
             (5., "X", True), (3., "Y", True), (2., "Z", True)]
    beam = [c(1, "Beam", [[0, 0], [3000, 0]]), c(2, "PointRestraint", [[0, 0]], 63)]
    beam += [c(10+i, "LoadPoint", [[3000, 0]], load=(i+1, *load)) for i, load in enumerate(loads)]
    for theory in ["EulerBernoulli", "Timoshenko"]:
        yield "cantilever_"+theory, model("Cantilever", beam, mat, True, theory)
    outline = [[0, 0], [6000, 0], [6000, 6000], [0, 6000]]
    plate = [c(1, "Slab", outline), c(2, "Restraint", [[0, 0], [0, 6000]], 12),
             c(3, "Restraint", [[6000, 0], [6000, 6000]], 12),
             c(4, "Restraint", [[0, 0], [6000, 0]], 20), c(5, "Restraint", [[0, 6000], [6000, 6000]], 20),
             c(6, "PointRestraint", [[0, 0]], 3), c(7, "PointRestraint", [[0, 6000]], 1),
             c(8, "LoadArea", outline, load=(1, 1., "Z", False))]
    for theory, thickness in [("Kirchhoff", 200.), ("Mindlin", 600.)]:
        pm = copy.deepcopy(mat)
        pm["thickness_mm"] = thickness
        yield "navier_"+theory, model("Navier square", plate, pm, shell=theory)
    membrane = [c(1, "Slab", [[0, 0], [2000, 0], [2000, 1000], [0, 1000]]),
                c(2, "Restraint", [[0, 0], [0, 1000]], 13), c(3, "Restraint", [[2000, 0], [2000, 1000]], 12),
                c(4, "Restraint", [[0, 0], [2000, 0]], 20), c(5, "Restraint", [[0, 1000], [2000, 1000]], 20),
                c(6, "PointRestraint", [[0, 0]], 2), c(9, "LoadLine", [[2000, 0], [2000, 1000]], load=(1, 100., "X", False))]
    mm = copy.deepcopy(mat)
    mm["thickness_mm"] = 200.
    # This retains a 250mm integration setting; a regular 125mm FE boundary is
    # the deliberately failing regression described in README, not a new oracle.
    yield "membrane_line_traction", model("Membrane traction", membrane, mm)
    bm = copy.deepcopy(mm)
    bm.update(e_mpa=9000., nu=0.)
    beam6 = [c(1, "Beam", [[0, 0], [6000, 0]]), c(2, "Restraint", [[0, 0], [6000, 0]], 10),
             c(3, "PointRestraint", [[0, 0]], 5), c(4, "PointRestraint", [[6000, 0]], 4),
             c(10, "LoadPoint", [[3000, 0]], load=(1, 10., "Z", False)),
             c(11, "LoadPoint", [[6000, 0]], load=(2, -100., "X", False))]
    bp = model("Beam 6m", beam6, bm, True)
    bp["stiffnesses"]["entries"]["1"]["width_mm"] = 1000.
    bp["settings"]["support_height"]["beams"]["1"]["width_mm"] = 1000.
    bp["cases"].append({"id": 3, "name": "Mass: self weight", "kind": "SelfWeight", "gamma_f": 1., "gamma_l": 1.})
    yield "beam6_statics_mass_euler", bp
    col = c(1, "Column", [[0, 0]])
    col.update(calculate_effective_length=True, mesh_size_mm=200.)
    col["placement"]["column_subdivide"] = True
    top = c(3, "PointRestraint", [[0, 0]], 3)
    top["placement"]["slab"]["offset_mm"] = 3000.
    force = c(4, "LoadPoint", [[0, 0]], load=(1, 10., "Z", False))
    force["placement"]["slab"]["offset_mm"] = 3000.
    cp = model("Whole pin-pin column", [col, c(2, "PointRestraint", [[0, 0]], 39), top, force], mat, True)
    cp["stiffnesses"]["entries"]["1"]["family"] = "Column"
    cp["settings"]["support_height"]["columns"] = cp["settings"]["support_height"].pop("beams")
    cp["settings"]["calculate_effective_lengths"] = True
    yield "column_whole_length", cp
    strip = [c(1, "Slab", [[0, 0], [6000, 0], [6000, 1000], [0, 1000]]),
             c(2, "Restraint", [[0, 0], [0, 1000]], 13), c(3, "Restraint", [[6000, 0], [6000, 1000]], 12),
             c(4, "Restraint", [[0, 0], [6000, 0]], 2),
             c(10, "LoadLine", [[3000, 0], [3000, 1000]], load=(1, .1, "Z", False)),
             c(11, "LoadLine", [[6000, 0], [6000, 1000]], load=(1, -.5*oracles()["beam6"]["euler_kn"], "X", False))]
    sp = model("Cylindrical DKQ P-delta", strip, bm)
    sp["contours"][0]["mesh_size_mm"] = 125.
    sp["settings"]["mesh_size"] = 125.
    sp["combinations"] = [{"id": 1, "name": "P+N", "coefficients": {"1": 1.}}]
    sp["settings"]["nonlinear_options"] = {"enabled": True, "combination": 1, "variant": "Design"}
    sp["settings"]["active_combination"] = 1
    yield "strip_p_delta_half_euler", sp
    for theory in ("Kirchhoff", "Mindlin"):
        yield "bending_patch_"+theory, bending_model(theory)
    for quads in (False, True):
        tp = model("Thin MITC4" if quads else "Thin MITC3", copy.deepcopy(plate), copy.deepcopy(bm), shell="Mindlin")
        # Uniform pressure scales with t^3: finite, small displacement as t/a -> 0.
        t = 6.
        for entry in tp["stiffnesses"]["entries"].values():
            entry["material"]["thickness_mm"] = t
            entry["material"]["e_mpa"] = 30000.
            entry["material"]["nu"] = .2
        tp["stiffnesses"]["elastic"]["1"].update(name="E30000 nu0.2")
        for elastic in ("primary", "alternative"):
            tp["stiffnesses"]["elastic"]["1"][elastic].update(e_mpa=30000., nu=.2)
        tp["materials"]["1"].update(thickness_mm=t, e_mpa=30000., nu=.2)
        tp["contours"][-1]["load"]["magnitude"]["value"] = (t/200.)**3
        tp["settings"]["mesh_size"] = 187.5
        tp["contours"][0]["mesh_size_mm"] = 187.5
        tp["settings"]["mesh_options"]["merge"] = quads
        yield "thin_MITC4" if quads else "thin_MITC3", tp
    timo_geometry = copy.deepcopy(beam6)
    for obj in timo_geometry:
        for point in obj["points"]:
            point[0] /= 2
    timo_geometry[-1]["load"]["magnitude"]["value"] = -1000.
    tm = copy.deepcopy(mat)
    tm["thickness_mm"] = 600.
    tp = model("Timoshenko 3m", timo_geometry, tm, True, "Timoshenko")
    tp["cases"].append({"id": 3, "name": "Mass: self weight", "kind": "SelfWeight", "gamma_f": 1., "gamma_l": 1.})
    tp["settings"]["mesh_size"] = 100.
    tp["contours"][0]["mesh_size_mm"] = 100.
    yield "timoshenko_mass_euler", tp
    yield from models_20261207(writer, model, c)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    artifacts = {"oracles.json": json.dumps(oracles(), ensure_ascii=False, indent=2)+"\n"}
    for name, project in models():
        # Existing independent structural/schema validator, not the numerical solver.
        writer.validate_project(project)
        artifacts["models/"+name+".slab.zip"] = json.dumps(project, ensure_ascii=False, separators=(",", ":"))
    for name, data in artifacts.items():
        path = HERE / name
        actual = None
        if path.exists():
            if name.endswith(".zip"):
                with zipfile.ZipFile(path) as archive:
                    actual = archive.read("project.json").decode()
            else:
                actual = path.read_text(encoding="utf-8")
        if args.check:
            if actual != data:
                raise SystemExit("Stale reference artifact: "+name)
        elif actual == data:
            print("Unchanged "+name)
            continue
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            if name.endswith(".zip"):
                with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as archive:
                    info = zipfile.ZipInfo("project.json", (2026, 1, 1, 0, 0, 0))
                    info.compress_type = zipfile.ZIP_DEFLATED
                    archive.writestr(info, data.encode())
            else:
                path.write_text(data, encoding="utf-8", newline="\n")
        print(("Checked " if args.check else "Wrote ")+name)


if __name__ == "__main__":
    main()
