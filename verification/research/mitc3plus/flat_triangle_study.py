"""Independent flat-plate experiment. Requires NumPy and SciPy."""
import argparse
from functools import lru_cache
from itertools import permutations
import json
from pathlib import Path

import numpy as np
import scipy
from scipy.sparse import coo_matrix, diags
from scipy.sparse.linalg import spsolve


NATURAL_GRADIENTS = np.array([[-1., -1.], [1., 0.], [0., 1.]])
CENTERED_SHEAR_SECOND_MOMENT = np.array([[2., 1.], [1., 2.]]) / 36.
TYING_DISTANCE = 1e-4
E = 30_000_000.  # kN/m²
NU = 0.2
SPAN = 6.  # m


def curvature(gradients):
    rows = np.zeros((3, 3 * len(gradients)))
    for i, (dx, dy) in enumerate(gradients):
        rows[:, 3*i+1:3*i+3] = [[dx, 0], [0, dy], [dy, dx]]
    return rows


def classic_shear(jacobian):
    def gap(a, b, edge):
        row = np.zeros(9)
        row[3*a], row[3*b] = -1, 1
        row[3*a+1:3*a+3] = row[3*b+1:3*b+3] = -edge / 2
        return row
    ar, ass = jacobian.T
    r, s = gap(0, 1, ar), gap(0, 2, ass)
    twist = s - r - gap(1, 2, ass-ar)
    return np.stack((r + twist/3, s - twist/3)), twist


def enriched_shear(jacobian, distance):
    def raw(r, s):
        n = np.array([1-r-s, r, s])
        b = 27 * n.prod()
        result = np.zeros((2, 11))
        for i in range(3):
            result[:, 3*i] = NATURAL_GRADIENTS[i]
            result[:, 3*i+1:3*i+3] = -n[i] * jacobian.T
        result[:, 9:11] = -b * jacobian.T
        return result

    ar, ass = jacobian.T
    a, b, c = raw(1/6, 2/3), raw(2/3, 1/6), raw(1/6, 1/6)
    constant = np.stack((2*b[0]-b[1]+c.sum(axis=0),
                         2*a[1]-a[0]+c.sum(axis=0))) / 3.
    twist = np.zeros(11)
    twist[1:3], twist[4:6], twist[7:9] = ar-ass, ass, -ar
    twist *= 3 * distance
    upper, lower = 1/3 + distance, 1/3 - 2*distance
    d, e, f = raw(upper, lower), raw(lower, upper), raw(upper, upper)
    np.testing.assert_allclose(twist, (f[0]-d[0])-(f[1]-e[1]), atol=1e-13)
    return constant, twist


@lru_cache(maxsize=128)
def element(geometry, thickness, method, distance=TYING_DISTANCE):
    jacobian = np.array(geometry).reshape(2, 2)
    inverse = np.linalg.inv(jacobian)
    area = abs(np.linalg.det(jacobian)) / 2
    gradients = NATURAL_GRADIENTS @ inverse
    d = E * thickness**3 / (12*(1-NU**2)) * np.array(
        [[1., NU, 0.], [NU, 1., 0.], [0., 0., (1-NU)/2]])
    s = 5/6 * E / (2*(1+NU)) * thickness
    bending = curvature(gradients)
    kb = area * bending.T @ d @ bending
    if method == "MITC3":
        constant, twist = classic_shear(jacobian)
    else:
        constant, twist = enriched_shear(jacobian, distance)
    if method == "MITC3+":
        full_kb = np.zeros((11, 11))
        full_kb[:9, :9] = kb
        for x, y in gradients:
            operator = np.array([[x, 0], [0, y], [y, x]])
            full_kb[9:, 9:] += area * (81/20) * operator.T @ d @ operator
        kb = full_kb
    elif method == "MITC3i":
        constant, twist = constant[:, :9], twist[:9]
    h = s * (inverse @ inverse.T)
    ks = area * (constant.T @ h @ constant
                 + np.trace(h @ CENTERED_SHEAR_SECOND_MOMENT) * np.outer(twist, twist))
    if method == "MITC3+":
        k = kb + ks
        reconstruct = np.vstack((np.eye(9), -np.linalg.solve(k[9:, 9:], k[9:, :9])))
        kb, ks = reconstruct.T @ kb @ reconstruct, reconstruct.T @ ks @ reconstruct
    return kb, ks, area


def triangle_checks():
    def nullity(k):
        values = np.linalg.eigvalsh(k)
        threshold = 1e-11 * values[-1]
        assert values[0] >= -threshold
        return int((abs(values) < threshold).sum())

    xy = np.array([[0., 0.], [2., .2], [.3, 1.7]])
    origin = xy[0]
    geometry = tuple((xy[1:] - origin).T.flat)
    kb, ks, _ = element(geometry, .06, "MITC3+")
    k = kb + ks
    jacobian = np.asarray(geometry).reshape(2, 2)
    inverse = np.linalg.inv(jacobian)
    gradients = NATURAL_GRADIENTS @ inverse
    points, weights = np.polynomial.legendre.leggauss(4)
    points, weights = (1+points)/2, weights/2
    d = E * .06**3 / (12*(1-NU**2)) * np.array(
        [[1., NU, 0.], [NU, 1., 0.], [0., 0., (1-NU)/2]])
    shear_modulus = 5/6 * E / (2*(1+NU)) * .06
    constant, twist = enriched_shear(jacobian, TYING_DISTANCE)
    by_quadrature = np.zeros((11, 11))
    for r, weight_r in zip(points, weights):
        for t, weight_t in zip(points, weights):
            s = (1-r)*t
            gradient_bubble = 27 * np.array([r*s, (1-r-s)*s, (1-r-s)*r]) @ gradients
            full_bending = np.column_stack((
                curvature(gradients), curvature(gradient_bubble[None, :])[:, 1:]))
            assumed_shear = inverse.T @ (constant + np.outer([s-1/3, 1/3-r], twist))
            area_weight = abs(np.linalg.det(jacobian)) * (1-r) * weight_r * weight_t
            by_quadrature += area_weight * (
                full_bending.T @ d @ full_bending + shear_modulus * assumed_shear.T @ assumed_shear)
    block = by_quadrature[:9, 9:]
    condensed_quad = by_quadrature[:9, :9] - block @ np.linalg.solve(
        by_quadrature[9:, 9:], by_quadrature[9:, :9])
    integration_error = np.max(abs(condensed_quad - k)) / np.max(abs(k))
    assert integration_error < 1e-12
    rank_check = nullity(k)
    assert rank_check == 3
    zb, zs, _ = element(geometry, .06, "MITC3+", 0.)
    zero_distance_rank_check = nullity(zb + zs)
    assert zero_distance_rank_check == 4
    for shift in permutations(range(3)):
        nodes = xy[list(shift)]
        indices = (3*np.array(shift)[:, None] + np.arange(3)).ravel()
        pb, ps, _ = element(tuple((nodes[1:] - nodes[0]).T.flat), .06, "MITC3+")
        np.testing.assert_allclose(pb+ps, k[np.ix_(indices, indices)], rtol=1e-10, atol=1e-8)
    hessian = np.array([[1., .2], [.2, .5]])
    q = np.column_stack((.5*np.einsum("ij,ij->i", xy, xy@hessian), xy@hessian)).ravel()
    assert abs(q @ ks @ q) < 1e-10 * (q @ kb @ q)
    affine_w = np.column_stack((xy @ [.02, -.03], np.zeros_like(xy))).ravel()
    field = np.append(affine_w, [0., 0.])
    np.testing.assert_allclose(constant @ field, xy[1:] @ [.02, -.03], atol=1e-13)
    np.testing.assert_allclose(twist @ field, 0., atol=1e-13)
    rigid = np.column_stack((1. + xy @ [.3, -.2], np.tile([.3, -.2], (3, 1)))).ravel()
    np.testing.assert_allclose(k @ rigid, 0., atol=1e-8)
    assert abs(q @ k @ q - q @ kb @ q) < 1e-8
    return {"permutations": 6, "nullity_d_1e-4": rank_check, "nullity_d_0": zero_distance_rank_check,
            "pure_bending_patch": "PASS", "rigid_motion_patch": "PASS",
            "constant_assumed_shear_check": "PASS",
            "closed_form_vs_quadrature_relative_difference": float(integration_error)}


def square(n, topology, distorted):
    xy = np.array([(SPAN*i/n, SPAN*j/n) for j in range(n+1) for i in range(n+1)])
    dofs = np.ones((len(xy), 3), dtype=bool)
    for j in range(n+1):
        for i in range(n+1):
            node = j*(n+1) + i
            if i in (0, n):
                dofs[node, [0, 2]] = False
            if j in (0, n):
                dofs[node, [0, 1]] = False
            if distorted and i not in (0, n) and j not in (0, n) and (i, j) != (n//2, n//2):
                xy[node] += (SPAN/n) * .18 * np.sin([2.7*i+.4*j, .6*i+2.3*j])
    triangles = []
    for j in range(n):
        for i in range(n):
            a = j*(n+1) + i
            b, c, d = a+1, a+n+2, a+n+1
            triangles.extend(((a, b, d), (b, c, d)) if topology == "slash"
                             else ((a, b, c), (a, c, d)))
    return xy, np.asarray(triangles), dofs.ravel()


def solve(n, topology, distorted, method, case, distance=TYING_DISTANCE):
    xy, triangles, free = square(n, topology, distorted)
    dofs = (3*triangles[:, :, None] + np.arange(3)).reshape(-1, 9)
    geometries = (xy[triangles[:, 1:]] - xy[triangles[:, :1]]).transpose(0, 2, 1)
    thickness = case["thickness_mm"] / 1000
    matrices = [element(tuple(geometry.flat), thickness, method, distance)
                for geometry in geometries]
    bend, shear, area = map(np.asarray, zip(*matrices))
    shape = (len(free), len(free))
    rows, cols = dofs.repeat(9, axis=1).ravel(), np.tile(dofs, (1, 9)).ravel()
    k = coo_matrix(((bend+shear).ravel(), (rows, cols)), shape=shape).tocsc()
    f = np.zeros(len(free))
    np.add.at(f, dofs[:, ::3].ravel(),
              np.repeat(area * case["pressure_kn_m2"]/3, 3))
    reduced = k[free, :][:, free]
    scaling = diags(1/np.sqrt(reduced.diagonal()))
    u = np.zeros(len(free))
    u[free] = scaling @ spsolve(scaling @ reduced @ scaling, scaling @ f[free])
    w = 1000 * u[3*((n//2)*(n+1)+n//2)]
    energies = [float(.5*np.einsum("ci,cij,cj->", u[dofs], part, u[dofs]))
                for part in [bend, shear]]
    reaction = (k @ u - f)[::3][~free[::3]].sum()
    return {"method": method, "diagonal": topology, "distorted": distorted, "n": n,
            "thickness_mm": case["thickness_mm"], "w_mm": float(w),
            "relative_error": float(abs(w/case["mindlin_mm"]-1)),
            "normalized_w": float(w/case["mindlin_mm"]),
            "shear_energy_fraction": energies[1]/sum(energies),
            "relative_vertical_balance": float(abs(reaction + f.sum()) / f.sum())}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("oracles", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--reference-report", type=Path, help="Compare the plain MITC3 control with the clean FEM replay")
    args = parser.parse_args()
    data = json.loads(args.oracles.read_text(encoding="utf-8"))
    checks = triangle_checks()
    records = [solve(n, diagonal, distorted, method, case)
               for method in ("MITC3", "MITC3i", "MITC3+")
               for diagonal in ("backslash", "slash")
               for distorted, meshes in ((False, (4, 8, 16, 32)), (True, (16, 32)))
               for n in meshes for case in data["plates_thin"]["cases"]]
    report = {"source": "independent flat-plate study; not the FEM engine",
              "numpy": np.__version__, "scipy": scipy.__version__,
              "single_triangle_checks": checks, "results": records}
    sensitivity = []
    for distance in (1e-5, TYING_DISTANCE, 1e-3):
        normalized = [solve(4, "backslash", False, "MITC3+", case, distance)["normalized_w"]
                      for case in data["plates_thin"]["cases"]]
        sensitivity.append({"d": distance, "normalized_w": normalized,
                            "thickness_change": max(abs(w/normalized[0]-1) for w in normalized)})
    report["coarse_tying_distance_sensitivity"] = sensitivity
    if args.reference_report:
        fem = json.loads(args.reference_report.read_text(encoding="utf-8"))
        key = lambda row: (row["diagonal"], row["n"], row["thickness_mm"])
        baseline = {key(row): row["actual_w_mm"] for row in fem["diagnostics"]
                    if row["formulation"] == "MITC3"}
        controls = [abs(row["w_mm"]/baseline[key(row)]-1) for row in records
                    if row["method"] == "MITC3" and not row["distorted"]]
        assert max(controls) < 1e-7, "The flat-plate control differs from the clean native replay"
        report["plain_MITC3_cross_check"] = {
            "configurations": len(controls), "max_relative_w_difference": max(controls)}
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
