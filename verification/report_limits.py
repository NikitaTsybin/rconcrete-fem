"""Render recorded limit-study facts; never feeds results into analytic oracles."""
import argparse
import csv
import html
import json
from pathlib import Path


LITERAL_K_METRICS = {
    "literal_K_ratio_thickness_change", "thickness_change_w_over_K_literal"
}


def _table(columns, rows):
    def cell(value):
        if isinstance(value, float):
            value = f"{value:.9g}"
        return html.escape(str(value))
    return "<table><thead><tr>"+"".join(f"<th>{cell(c)}</th>" for c in columns)+"</tr></thead><tbody>"+"".join(
        "<tr>"+"".join(f"<td>{cell(v)}</td>" for v in row)+"</tr>" for row in rows)+"</tbody></table>"


def plate_report(report, output):
    data = [r for r in report.get("diagnostics", []) if r.get("study") == "plates_thin"]
    rows = [r for r in report["rows"] if r["case"].startswith("plates_thin/")]
    failures = [r for r in rows if r["gate"] and not r["passed"]]
    literal_rows = [r for r in rows if r.get("metric") in LITERAL_K_METRICS]
    literal_failures = [r for r in literal_rows if not r["passed"]]
    numerical_failures = [r for r in failures if r.get("metric") not in LITERAL_K_METRICS]
    output.mkdir(parents=True, exist_ok=True)
    flat = []
    for r in data:
        m = r["matrix"]
        energy = m["bending_energy_knm"]+m["shear_energy_knm"]
        flat.append({"formulation": r["formulation"], "diagonal": r["diagonal"], "n": r["n"],
            "h_mm": r["thickness_mm"], "q_kn_m2": r["pressure_kn_m2"], "w_mm": r["actual_w_mm"],
            "reference_mm": r["reference_w_mm"], "relative_error": abs(r["w_over_theory"]-1),
            "w_over_theory": r["w_over_theory"], "w_over_K": r["w_over_K"],
            "linearity_relative": abs(r["double_load_w_mm"]/(2*r["actual_w_mm"])-1),
            "scaled_kappa_inf_estimate": m["scaled_kappa_inf_estimate"],
            "scaled_kappa_inf_exact_small": m["scaled_kappa_inf_exact_small"],
            "raw_kappa_inf_estimate": m["raw_kappa_inf_estimate"],
            "componentwise_backward_error": m["componentwise_backward_error"],
            "normwise_backward_error": m["normwise_backward_error"],
            "raw_componentwise_backward_error": m["raw_componentwise_backward_error"],
            "raw_scaled_relative_solution_difference": m["raw_scaled_relative_solution_difference"],
            "w_raw_mm": m["center_w_raw_mm"], "w_scaled_mm": m["center_w_scaled_mm"],
            "U_b_knm": m["bending_energy_knm"], "U_s_knm": m["shear_energy_knm"],
            "U_b_reference_knm": r["reference_bending_energy_knm"],
            "U_s_reference_knm": r["reference_shear_energy_knm"],
            "shear_energy_fraction": m["shear_energy_knm"]/energy,
            "work_relative_error": abs(energy/m["half_external_work_knm"]-1),
            "free_dofs": m["free_dofs"],
            "shear_nullity": (m.get("shear_kernel") or {}).get("shear_nullity"),
            "shear_rank": (m.get("shear_kernel") or {}).get("shear_rank")})
    if flat:
        with (output/"facts.csv").open("w", encoding="utf-8-sig", newline="") as stream:
            writer = csv.DictWriter(stream, fieldnames=list(flat[0]))
            writer.writeheader(); writer.writerows(flat)
    (output/"facts.json").write_text(json.dumps(flat, ensure_ascii=False, indent=2), encoding="utf-8")
    (output/"summary.json").write_text(json.dumps({
        "configurations": len(data), "metrics": len(rows),
        "gated": sum(r["gate"] for r in rows), "failures": len(failures),
        "numerical_failures": numerical_failures,
        "literal_normalization_comparisons": len(literal_rows),
        "literal_normalization_gated": sum(r["gate"] for r in literal_rows),
        "literal_normalization_failures": literal_failures,
        "note": "The accepted thickness criterion uses w/w_theory, including Mindlin shear for MIT. Literal w/K is retained as a diagnostic."
    }, ensure_ascii=False, indent=2), encoding="utf-8")
    main = [r for r in flat if r["diagonal"] in ("backslash", "quad")]
    summary = []
    for formulation in ("MITC3", "MITC4", "DKT"):
        for thickness in (600., 60., 6.):
            series = {r["n"]: r for r in main if r["formulation"] == formulation and r["h_mm"] == thickness}
            if series:
                fine = series.get(32, {})
                summary.append([formulation, thickness]+[series.get(n, {}).get("w_mm", "—") for n in (4, 8, 16, 32)]+
                               [fine.get("reference_mm", "—"), 100*fine.get("relative_error", 0)])
    columns = ["КЭ", "Диагональ", "h, мм", "n", "w/теория", "w/K", "κ∞ estimate scaled", "backward CW", "raw/scaled gap", "Us/U", "null S"]
    details = [[r["formulation"], r["diagonal"], r["h_mm"], r["n"], r["w_over_theory"], r["w_over_K"],
                r["scaled_kappa_inf_estimate"], r["componentwise_backward_error"], r["raw_scaled_relative_solution_difference"],
                r["shear_energy_fraction"], r["shear_nullity"]] for r in flat]
    failure_columns = ["Задача", "n", "Метрика", "Факт", "Ожидание", "Допуск abs", "Допуск rel"]

    def failure_table(group):
        return _table(failure_columns,
            [[r["case"], r["mesh"], r.get("metric", "error"), r.get("actual", r.get("error")),
              r.get("expected"), r.get("abs_tolerance"), r.get("rel_tolerance")] for r in group])

    legacy_label = ("Исторические проверки с допуском" if any(r["gate"] for r in literal_rows)
                    else "Диагностические сравнения")
    content = ["<h1>Тонкоплитный предел MITC3 / MITC4 / DKT</h1>",
        f"<p>Записано постановок: {len(data)}. Метрик: {len(rows)}, с допуском: {sum(r['gate'] for r in rows)}, FAIL: {len(failures)}.</p>",
        "<p>Нагрузки масштабированы по h³. w/теория использует Миндлина при соответствующей h для MIT и Кирхгофа для DKT. "
        "Отношение w/K и прежний порог 2% сохранены для сопоставления. В этом отношении видна физическая сдвиговая добавка.</p>",
        "<h2>Основные36 расчётов: центральный прогиб, мм</h2>",
        _table(["КЭ", "h, мм", "4×4", "8×8", "16×16", "32×32", "Теория", "Ошибка32, %"], summary),
        "<h2>Матрицы, энергии и альтернативные диагонали</h2>",
        "<p>κ∞ — Hager lower estimate исходной или диагонально масштабированной редуцированной матрицы. "
        "Это не сертифицированная верхняя граница forward error; точная κ∞ малой матрицы также есть в facts.csv. "
        "CW backward error и raw/scaled difference рассчитаны в исходных неизвестных. "
        "U=Ub+Us, кН·м. Ранг S вычислен только на отмеченных малых сетках; порог1e−10 от максимального собственного значения.</p>",
        _table(columns, details), f"<h2>Численные нарушения ({len(numerical_failures)})</h2>",
        failure_table(numerical_failures),
        f"<h2>{legacy_label} по w/K выше прежнего порога ({len(literal_failures)})</h2>",
        failure_table(literal_failures)]
    page = "<!doctype html><html lang='ru'><meta charset='utf-8'><title>Thin plate verification</title><style>body{font:15px system-ui;max-width:1600px;margin:24px auto;padding:0 16px;color:#192534}table{border-collapse:collapse;font-variant-numeric:tabular-nums;font-size:13px}th,td{border:1px solid #bbc5ce;padding:5px 9px;text-align:right}th{background:#e6edf4}td:first-child,th:first-child{text-align:left}tbody tr:nth-child(even){background:#f5f7fa}h2{margin-top:30px}</style>"+"".join(content)+"</html>"
    (output/"report.html").write_text(page, encoding="utf-8")
    print(output/"report.html")
    return flat


def timoshenko_report(report, output):
    data = [r for r in report.get("diagnostics", []) if r.get("study") == "timoshenko_beam6"]
    rows = [r for r in report["rows"] if r["case"].startswith("timoshenko_beam6/")]
    failures = [r for r in rows if r["gate"] and not r["passed"]]
    output.mkdir(parents=True, exist_ok=True)
    flat, main = [], []
    for r in data:
        buckling = {m["harmonic"]: m for m in r["buckling"]}
        for m in r["modal"]:
            b = buckling.get(m["harmonic"], {})
            flat.append({"height_mm": r["height_mm"], "theory": r["theory"], "n": r["n"],
                "harmonic": m["harmonic"], "mass_t": r.get("mass_t"), "w_mm": r["actual_w_mm"],
                "reference_w_mm": r["reference_w_mm"], "modal_index": m["returned_index"],
                "w_abs_error_mm":abs(r["actual_w_mm"]-r["reference_w_mm"]),
                "w_relative_error":abs(r["actual_w_mm"]/r["reference_w_mm"]-1),
                "f_hz": m["hz"], "reference_hz": m["reference_hz"],
                "f_relative_error": abs(m["hz"]/m["reference_hz"]-1), "modal_MAC": m["MAC"],
                "f_discrete_relative_error": abs(m["hz"]/m["discrete_reference_hz"]-1),
                "full_rotary_reference_hz": m["reference_full_rotary_hz"],
                "buckling_index": b.get("returned_index"), "Ncr_kn": b.get("Ncr_kn"),
                "reference_Ncr_kn": b.get("reference_kn"),
                "Ncr_relative_error": abs(b["Ncr_kn"]/b["reference_kn"]-1) if b else None,
                "buckling_MAC": b.get("MAC"),
                "Ncr_discrete_relative_error": abs(b["Ncr_kn"]/b["discrete_reference_kn"]-1) if b else None,
                "Ncr_discrete_with_EB_G_kn": b.get("discrete_reference_EB_G_kn"),
                "unit_G_integral_relative_error": r["unit_G_integral_relative_error"]})
        first = next((m for m in r["modal"] if m["harmonic"] == 1), {})
        b = buckling.get(1, {})
        main.append([r["height_mm"], r["theory"], r["n"], r.get("mass_t"), r["actual_w_mm"],
                     first.get("hz"), 100*abs(first["hz"]/first["reference_hz"]-1) if first else None,
                     b.get("Ncr_kn"), 100*abs(b["Ncr_kn"]/b["reference_kn"]-1) if b else None])
    if flat:
        with (output/"facts.csv").open("w", encoding="utf-8-sig", newline="") as stream:
            writer = csv.DictWriter(stream, fieldnames=list(flat[0]))
            writer.writeheader(); writer.writerows(flat)
    (output/"facts.json").write_text(json.dumps(flat, ensure_ascii=False, indent=2), encoding="utf-8")
    errors = [r for r in rows if "error" in r]
    def status(prefixes):
        selected = [r for r in rows if r["gate"] and r.get("metric", "").startswith(prefixes)]
        if errors or any(not r["passed"] for r in selected):
            return "FAIL"
        return "PASS" if len(data) == 20 and selected else "INCOMPLETE"
    controls = []
    for thickness in (200.,1000.):
        tim = next((r for r in flat if r["height_mm"]==thickness and r["theory"]=="Timoshenko" and r["n"]==64 and r["harmonic"]==1),None)
        eb = next((r for r in flat if r["height_mm"]==thickness and r["theory"]=="EulerBernoulli" and r["n"]==64 and r["harmonic"]==1),None)
        if tim and eb:
            wrong_f = abs(eb["f_hz"]/tim["reference_hz"]-1)
            wrong_n = abs(eb["Ncr_kn"]/tim["reference_Ncr_kn"]-1)
            controls.append({"height_mm":thickness,"EB_substitution_f1_relative_error":wrong_f,
                "EB_substitution_Ncr_relative_error":wrong_n,"detects_EB_f1":wrong_f>0.0002,
                "detects_EB_Ncr":wrong_n>0.0005,
                "full_rotary_f1_difference":abs(tim["f_hz"]/tim["full_rotary_reference_hz"]-1),
                "EB_G_substitution_Ncr_relative_error":abs(tim["Ncr_discrete_with_EB_G_kn"]/tim["reference_Ncr_kn"]-1)})
    (output/"summary.json").write_text(json.dumps({"configurations":len(data), "metrics":len(rows),
        "gated":sum(r["gate"] for r in rows), "failures":failures,
        "statuses":{"statics":status(("center_w_mm","static_vertical_balance")),
                    "mass":status(("mass_t",)),"frequencies_translation_only":status(("f1","f2","f3")),
                    "buckling":status(("Ncr","unit_G")),"full_rotary_dynamics":"OPEN_NOT_IMPLEMENTED"},
        "negative_controls":controls,
        "full_rotary_dynamics":"not implemented; analytic reference only"},
        ensure_ascii=False, indent=2), encoding="utf-8")
    content = ["<h1>Статика, частоты и устойчивость балки Тимошенко 6 м</h1>",
        f"<p>Постановок {len(data)}, метрик {len(rows)}, с допуском {sum(r['gate'] for r in rows)}, FAIL {len(failures)}.</p>",
        "<p>Сравнение частот использует поступательные узловые массы и нулевую собственную вращательную инерцию. "
        "Полная динамика Тимошенко дана отдельно как открытая возможность. Индексы мод определены по MAC с sin(nπx/L), а не по месту в списке.</p>",
        _table(["h,мм","Теория","КЭ","Масса,т","w,мм","f1,Гц","Ошибкаf1,%","Ncr1,кН","ОшибкаNcr1,%"],main),
        "<h2>Три гармоники на всех сетках</h2>",
        _table(["h","Теория","КЭ","Гармоника","№моды","f,Гц","Ошибкаf,%","MACf","Ncr,кН","ОшибкаNcr,%","MACN","Ош.G"],
            [[r["height_mm"],r["theory"],r["n"],r["harmonic"],r["modal_index"],r["f_hz"],
              100*r["f_relative_error"],r["modal_MAC"],r["Ncr_kn"],
              100*r["Ncr_relative_error"] if r["Ncr_relative_error"] is not None else None,
              r["buckling_MAC"],r["unit_G_integral_relative_error"]] for r in flat]),
        "<h2>Непрошедшие критерии</h2>",_table(["Задача","n","Метрика","Факт","Ожидание"],
            [[r["case"],r["mesh"],r.get("metric","error"),r.get("actual",r.get("error")),r.get("expected")] for r in failures])]
    page="<!doctype html><html lang='ru'><meta charset='utf-8'><title>Timoshenko verification</title><style>body{font:15px system-ui;margin:24px;color:#192534}table{border-collapse:collapse;font-size:13px}th,td{border:1px solid #bbc5ce;padding:5px 9px;text-align:right}th{background:#e6edf4}tbody tr:nth-child(even){background:#f5f7fa}</style>"+"".join(content)+"</html>"
    (output/"report.html").write_text(page,encoding="utf-8")
    print(output/"report.html")
    return flat


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("report", type=Path)
    parser.add_argument("--out", type=Path)
    args = parser.parse_args()
    report = json.loads(args.report.read_text(encoding="utf-8"))
    output = args.out or args.report.parent
    found = False
    if any(r["case"].startswith("plates_thin/") for r in report["rows"]):
        plate_report(report, output)
        found = True
    if any(r["case"].startswith("timoshenko_beam6/") for r in report["rows"]):
        timoshenko_report(report, output if not found else output/"timoshenko-beam6")
        found = True
    if not found:
        raise SystemExit("This report contains no supported limit study")


if __name__ == "__main__":
    main()
