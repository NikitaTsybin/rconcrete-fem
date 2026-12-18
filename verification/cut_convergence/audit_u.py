"""Audit existing results only. No FE runs and no changes to the solver."""
import csv
import json
import math
from pathlib import Path

root = Path(__file__).resolve().parents[2] / 'reports' / 'pylon-convergence'
cuts = (1017, 1018)
rows = []
summary = []


def close(x, y):
    assert abs(x - y) < 1e-6, (x, y)


def norm_error(values, base):
    return 100 * math.dist(values, base) / math.hypot(*base)


for h in (400, 200, 100, 50):
    old = {}
    for grid in ('fitted', 'free'):
        path = root / f'{h}-{grid}.json'
        points = json.loads(path.with_name('mesh-' + path.name).read_text())['points']
        for case in json.loads(path.read_text(encoding='utf8'))['results']:
            k = case['case']
            lookup = {(r['id'], r['method']): r for r in case['rows']}
            if grid == 'fitted':
                old[k] = {i: lookup[i, 'old'] for i in cuts}
            base = [old[k][i]['f'] for i in cuts]
            substitute = []
            for i in cuts:
                raw, balanced = (lookup[i, m] for m in ('direct', 'balanced'))
                ref = old[k][i]
                edges = raw['edges']
                inactive, = [e for e in edges if not e['active']]
                a, b = inactive['ends']
                x, y = 3500., a[1]
                assert a[1] == b[1] and min(a[0], b[0]) < x < max(a[0], b[0])
                dist = min(math.dist(pt, (x, y)) for pt in points if abs(pt[0]-x) < 1e-6)
                assert (dist < 1e-6) == (grid == 'fitted')
                lengths = [math.dist(*e['ends']) for e in edges]
                perimeter = sum(lengths)
                ratio = sum(l for e, l in zip(edges, lengths) if e['active']) / perimeter
                close(ratio, .75)
                residual = balanced['full'][0] - raw['full'][0]
                for e, eb, length in zip(edges, balanced['edges'], lengths):
                    close(eb['force'] - e['force'], residual * length / perimeter)
                close(balanced['f'], raw['f'] + ratio * residual)
                full_delta = balanced['full'][0] - ref['full'][0]
                closing_delta = balanced['edges'][inactive['index']]['force'] - ref['edges'][inactive['index']]['force']
                close(balanced['f'] - ref['f'], full_delta - closing_delta)
                # Sensitivity only: hold all direct edge integrals fixed and
                # substitute the legacy full-ring force on the IDENTICAL mesh.
                alt = None
                if grid == 'fitted':
                    alt = raw['f'] + ratio * (ref['full'][0] - raw['full'][0])
                    substitute.append(alt)
                rows.append([k, h, grid, i, dist, ref['f'], raw['f'], residual,
                             ratio*residual, balanced['f'], full_delta, closing_delta,
                             balanced['f']-ref['f'], alt])
            if h == 400 and grid == 'fitted':
                # Only four support nodes. Each end ring contains one end
                # strictly and has one interior support node on its closure.
                ys = sorted(pt[1] for pt in points if abs(pt[0]-3500.) < 1e-6
                            and 4999.99999 <= pt[1] <= 6000.00001)
                assert len(ys) == 4
                for u, v in zip(ys, [5000., 5267.5, 5732.5, 6000.]):
                    close(u, v)
                pressure = (0 if k == 2 else 10) * .335**2
                end_nodes = sum(lookup[i, 'balanced']['full'][0] + pressure for i in cuts)
                inner_nodes = case['applied'] - end_nodes
                sector_delta = sum(ref['full'][0] - lookup[i, 'balanced']['full'][0]
                                   for i, ref in old[k].items())
                close(sector_delta, inner_nodes / 2)
                print('400 mm, case', k, 'inner nodes, half, legacy minus balanced:',
                      inner_nodes, inner_nodes / 2, sector_delta)
            direct, adjusted = ([lookup[i, m]['f'] for i in cuts] for m in ('direct', 'balanced'))
            summary.append([k, h, grid, norm_error(direct, base), norm_error(adjusted, base),
                            norm_error(substitute, base) if substitute else None])

for name, header, data in [
    ('u_edges', ['Случай','Шаг, мм','Сетка','Контур','До узла оси, мм','Узлы F',
                 'Прямое F','Невязка 4 сторон','Поправка 3 сторон','Баланс F',
                 'Разность полных сумм с узлами','Разность замыканий с узлами',
                 'Разность активных с узлами','F при подстановке узловой полной суммы'], rows),
    ('u_norms', ['Случай','Шаг, мм','Сетка','Прямое к узлам, %','Баланс к узлам, %',
                 'Подстановка узловой полной суммы к узлам, %'], summary)
]:
    with (root / (name + '.csv')).open('w', encoding='utf-8-sig', newline='') as f:
        w = csv.writer(f, delimiter=';')
        w.writerow(header)
        for row in data:
            w.writerow([str(x).replace('.', ',') if isinstance(x, float) else x for x in row])
            if row[0] == 3 and (row[1] == 400 or name == 'u_norms'):
                print(*[round(x, 5) if isinstance(x, float) else x for x in row])
