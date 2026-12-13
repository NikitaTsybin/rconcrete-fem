"""Independent continuum references for the December 2026 limit studies.

Only Python's math library. This module never imports production FEM or results.
Lengths m, E kN/m2, density tonne/m3; exported displacements are mm.
"""
import math


def _levy_center_and_energy(t, q, terms=2048):
    a = b = 6.
    e, nu, kappa = 30e6, .2, 5/6
    d = e*t**3/(12*(1-nu*nu))
    s = kappa*e/(2*(1+nu))*t
    # Exact odd Dirichlet beta(3), beta(5); the remaining centre sums decay
    # exponentially. This is independent of the double Navier summation.
    bend_correction = shear_correction = 0.
    ub = us = 0.
    for j in range(terms):
        m = 2*j+1
        alpha = m*math.pi/a
        u = alpha*b/2
        sech = 2*math.exp(-u)/(1+math.exp(-2*u))
        tangent = math.tanh(u)
        sign = 1 if j % 2 == 0 else -1
        bend_correction += sign*sech*(1+u*tangent/2)/m**5
        shear_correction += sign*sech/m**3
        ib = b/2*(3-tangent*tangent)-3*tangent/alpha
        ish = b-2*tangent/alpha
        ub += 4*q*q*a/(d*math.pi**2)*ib/(m*m*alpha**4)
        us += 4*q*q*a/(s*math.pi**2)*ish/(m*m*alpha**2)
    wb = 4*q*a**4/(d*math.pi**5)*(5*math.pi**5/1536-bend_correction)
    ws = 4*q*a*a/(s*math.pi**3)*(math.pi**3/32-shear_correction)
    return {"bending_mm": wb*1000, "shear_mm": ws*1000,
            "mindlin_mm": (wb+ws)*1000, "bending_energy_knm": ub,
            "shear_energy_knm": us, "D_kn_m": d, "S_kn_m": s}


def _navier_square(t, q, terms):
    a = 6.
    d = 30e6*t**3/(12*(1-.2**2))
    s = (5/6)*30e6/(2*(1+.2))*t
    wb = ws = ub = us = 0.
    for i in range(terms):
        m = 2*i+1
        for j in range(terms):
            n = 2*j+1
            k2 = math.pi**2*(m*m+n*n)/(a*a)
            p = 16*q/(math.pi**2*m*n)
            bend, shear = p/(d*k2*k2), p/(s*k2)
            sign = 1 if (i+j) % 2 == 0 else -1
            wb += sign*bend
            ws += sign*shear
            ub += a*a/8*p*bend
            us += a*a/8*p*shear
    return {"odd_terms_per_axis": terms, "bending_mm": wb*1000,
            "shear_mm": ws*1000, "mindlin_mm": (wb+ws)*1000,
            "bending_energy_knm": ub, "shear_energy_knm": us}


def plates_thin():
    data = {"length_mm": 6000., "e_mpa": 30000., "nu": .2,
            "kappa": 5/6, "mesh_divisions": [4, 8, 16, 32],
            "pressure_law": "q=(h/600mm)^3 kN/m2", "cases": []}
    literal = [0.009784007529, 0.009363904000, 0.009359702965]
    for thickness, target in zip([600., 60., 6.], literal):
        q = (thickness/600)**3
        ref = _levy_center_and_energy(thickness/1000, q)
        # Supplied decimal answers came from a finite double series; the
        # independent exponentially convergent sum resolves its ~4e-12mm tail.
        if abs(ref["mindlin_mm"]-target) > 5e-12:
            raise AssertionError("Independent Levy solution contradicts supplied reference")
        data["cases"].append({"thickness_mm": thickness, "pressure_kn_m2": q,
                              "total_load_kn": 36*q, "provided_mindlin_mm": target,
                              "difference_to_provided_mm": ref["mindlin_mm"]-target, **ref})
    ref = data["cases"][0]
    convergence = []
    for terms in [3, 7, 15, 31, 63, 127, 255]:
        value = _navier_square(.6, 1., terms)
        value["bending_error_mm"] = abs(value["bending_mm"]-ref["bending_mm"])
        value["shear_error_mm"] = abs(value["shear_mm"]-ref["shear_mm"])
        convergence.append(value)
    if max(convergence[-1]["bending_error_mm"], convergence[-1]["shear_error_mm"]) > 1e-11:
        raise AssertionError("Navier truncation has not converged to independent Levy solution")
    for component in ("bending_energy_knm", "shear_energy_knm"):
        if abs(convergence[-1][component]/ref[component]-1) > 1e-8:
            raise AssertionError("Navier energy has not converged to independent Levy solution")
    data["navier_convergence"] = convergence
    data["levy_odd_terms"] = 2048
    data["kirchhoff_mm"] = ref["bending_mm"]
    data["physical_w_over_K"] = [c["mindlin_mm"]/data["kirchhoff_mm"] for c in data["cases"]]
    data["analytic_w_over_K_thickness_change"] = abs(data["physical_w_over_K"][-1]/data["physical_w_over_K"][0]-1)
    return data


def timoshenko_beam6():
    e, nu, density, length, width, kappa = 9e6, 0., 2.5, 6., 1., 5/6
    out = {"length_mm": 6000., "width_mm": 1000., "e_mpa": 9000., "nu": nu,
           "density_t_m3": density, "kappa": kappa, "point_kn": 10.,
           "compression_kn": 100., "mesh_divisions": [4, 8, 16, 32, 64], "cases": []}
    for height in [.2, 1.]:
        area, inertia = width*height, width*height**3/12
        ei = e*inertia
        shear = kappa*e/(2*(1+nu))*area
        mu, rotary = density*area, density*inertia
        harmonics = []
        for harmonic in [1, 2, 3]:
            k = harmonic*math.pi/length
            euler = ei*k*k
            omega_eb2 = ei*k**4/mu
            omega_r02 = omega_eb2/(1+ei*k*k/shear)
            aa = mu*rotary
            bb = rotary*shear*k*k+mu*(shear+ei*k*k)
            cc = shear*ei*k**4
            omega_full2 = 2*cc/(bb+math.sqrt(bb*bb-4*aa*cc))
            harmonics.append({"n": harmonic,
                "f_eb_hz": math.sqrt(omega_eb2)/(2*math.pi),
                "f_tim_no_rotary_hz": math.sqrt(omega_r02)/(2*math.pi),
                "f_tim_full_hz": math.sqrt(omega_full2)/(2*math.pi),
                "ncr_eb_kn": euler, "ncr_tim_kn": euler/(1+euler/shear)})
        discrete = []
        for divisions in out["mesh_divisions"]:
            dx = length/divisions
            for theory in ("EulerBernoulli", "Timoshenko"):
                phi = 12*ei/(shear*dx*dx) if theory == "Timoshenko" else 0.
                gradient = beam_shape_gradients(dx, phi)
                local_g = [[dx*sum(gradient[i][p]*gradient[j][r]/(p+r+1)
                            for p in range(3) for r in range(3))
                            for j in range(4)] for i in range(4)]
                eb_g = beam_geometric_integrals(dx, 0.)
                modes = []
                for harmonic in (1, 2, 3):
                    alpha = harmonic*math.pi/divisions
                    delta = 2*math.sin(alpha/2)**2
                    cos, sin = math.cos(alpha), math.sin(alpha)
                    c = ei/(1+phi)
                    ka, kb = 24*c/dx**3*delta, -12*c/dx**2*sin
                    kc = 2*c/dx*(6-(2-phi)*delta)
                    determinant = 48*c*c/dx**4*(1+phi)*delta*delta
                    omega2 = 24*ei/(mu*dx**4)*delta**2/(6-(2-phi)*delta)
                    def critical(g):
                        ga = g[0][0]+g[2][2]+2*g[0][2]*cos
                        gb = -2*g[0][3]*sin
                        gc = g[1][1]+g[3][3]+2*g[1][3]*cos
                        aa = ga*gc-gb*gb
                        bb = ka*gc+kc*ga-2*kb*gb
                        cc = determinant
                        return 2*cc/(bb+math.sqrt(bb*bb-4*aa*cc))
                    modes.append({"n": harmonic, "f_hz": math.sqrt(omega2)/(2*math.pi),
                                  "ncr_kn": critical(local_g), "ncr_with_eb_G_kn": critical(eb_g)})
                discrete.append({"mesh": divisions, "theory": theory, "phi": phi,
                                 "geometric_unit_compression": local_g, "harmonics": modes})
        out["cases"].append({"height_mm": height*1000, "mass_t": mu*length,
            "rhoA_t_m": mu, "rhoI_t_m": rotary, "ei_kn_m2": ei, "shear_kn": shear,
            "w_eb_mm": 10*length**3/(48*ei)*1000,
            "w_tim_mm": 10*(length**3/(48*ei)+length/(4*shear))*1000,
            "initial_max_factor": 40. if height == .2 else 3000., "harmonics": harmonics,
            "discrete_diagnostics": discrete})
    return out


def beam_shape_gradients(dx, phi):
    """Derivative of unloaded static Timoshenko interpolation, positive theta=w'.

    Obtained from constant Q=S(w'-theta) and EI theta''=-Q, then enforcing
    w(0),theta(0),w(dx),theta(dx). Integral is polynomial, not FEM quadrature.
    """
    a = 1/(1+phi)
    return [[-phi*a/dx, -6*a/dx, 6*a/dx],
            [(1+phi/2)*a, -(4+phi)*a, 3*a],
            [phi*a/dx, 6*a/dx, -6*a/dx],
            [-phi*a/2, (phi-2)*a, 3*a]]


def beam_geometric_integrals(dx, phi):
    gradient = beam_shape_gradients(dx, phi)
    return [[dx*sum(gradient[i][p]*gradient[j][r]/(p+r+1)
                    for p in range(3) for r in range(3))
             for j in range(4)] for i in range(4)]


def models_20261207(writer, model, c):
    outline = [[0, 0], [6000, 0], [6000, 6000], [0, 6000]]
    for entry in plates_thin()["cases"]:
        t, q = entry["thickness_mm"], entry["pressure_kn_m2"]
        objects = [c(1, "Slab", outline), c(2, "Restraint", [[0, 0], [0, 6000]], 12),
                   c(3, "Restraint", [[6000, 0], [6000, 6000]], 12),
                   c(4, "Restraint", [[0, 0], [6000, 0]], 20),
                   c(5, "Restraint", [[0, 6000], [6000, 6000]], 20),
                   c(6, "PointRestraint", [[0, 0]], 3), c(7, "PointRestraint", [[0, 6000]], 1),
                   c(8, "LoadArea", outline, load=(1, q, "Z", False))]
        project = model(f"Thin plate {t:g} mm", objects, writer.material(t), shell="Mindlin")
        project["settings"]["mesh_size"] = 187.5
        project["contours"][0]["mesh_size_mm"] = 187.5
        project["settings"]["mesh_options"]["merge"] = False
        yield f"plates_thin_h{t:g}", project
    for entry in timoshenko_beam6()["cases"]:
        height = entry["height_mm"]
        objects = [c(1, "Beam", [[0, 0], [6000, 0]]),
                   c(2, "Restraint", [[0, 0], [6000, 0]], 10),
                   c(3, "PointRestraint", [[0, 0]], 5), c(4, "PointRestraint", [[6000, 0]], 4),
                   c(10, "LoadPoint", [[3000, 0]], load=(1, 10., "Z", False)),
                   c(11, "LoadPoint", [[6000, 0]], load=(2, -100., "X", False))]
        mat = writer.material(height)
        mat.update(e_mpa=9000., nu=0.)
        mat["weight"] = {"value": 25., "units": "KiloNewton"}
        project = model(f"Timoshenko6 h{height:g}", objects, mat, True, "Timoshenko")
        project["stiffnesses"]["entries"]["1"]["width_mm"] = 1000.
        project["settings"]["support_height"]["beams"]["1"]["width_mm"] = 1000.
        project["settings"]["mesh_size"] = 100.
        project["contours"][0]["mesh_size_mm"] = 100.
        project["cases"].append({"id": 3, "name": "Mass: self weight", "kind": "SelfWeight", "gamma_f": 1., "gamma_l": 1.})
        yield f"timoshenko_beam6_h{height:g}", project
