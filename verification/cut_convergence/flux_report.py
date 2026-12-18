"""Build a standalone Russian comparison from measured JSON and CSV data."""
import json, csv, zipfile
from pathlib import Path
from collections import Counter
from local_flux import Cell, mul
root=Path(__file__).resolve().parents[2]/'reports'/'pylon-convergence'
out=root/'comparison'

def read(name):
    with (out/name).open(encoding='utf-8-sig') as f:
        return list(csv.DictReader(f,delimiter=';'))

def num(v): return f"{float(v.replace(',','.')):.3f}".replace('.',',')

def view(folder,j,name):
    cells=[Cell(r) for r in json.loads((folder/f'cells-{j}.json').read_text())]
    cx,cy=3.5,5.5
    def pt(p):
        x,y=p
        return f'{1000*(x-cx):.2f},{1000*(cy-y):.2f}'
    edges={tuple(sorted((a,b))) for cell in cells for a,b in cell.sides
           if abs(cell.center[0]-cx)<1.45 and abs(cell.center[1]-cy)<1.65}
    lines=''.join('M'+pt(a)+'L'+pt(b) for a,b in sorted(edges))
    f=json.loads((folder/('400-'+('fitted' if j==0 else 'free')+'.json')).read_text(encoding='utf8'))
    paths=''
    hits=[]
    for r in f['results'][0]['rows']:
        if r['method']!='balanced' or r['id']==1052:continue
        active=[]
        for edge in r['edges']:
            a,b=[mul(.001,p) for p in edge['ends']]
            if edge['active']:active.append((a,b))
            dash='' if edge['active'] else 'stroke-dasharray="24 16"'
            paths+=f'<path d="M{pt(a)}L{pt(b)}" stroke="#b93820" stroke-width="11" {dash}/>'
        count=Counter(len(c.pts) for c in cells if any(c.clip(a,b) for a,b in active))
        hits.append(f"№{r['id']} · {count[4]} MITC4, {count[3]} MITC3")
    return f"""<div><b>{name}</b><svg viewBox="-970 -1210 1940 2420"><path d="{lines}" fill="none" stroke="#64798c" stroke-width="4"/><path d="M0 -500V500" stroke-width="23" stroke="#095fcc"/>{paths}</svg>{'<br>'.join(hits)}</div>"""

page="""<!DOCTYPE html><html lang="ru"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>MIT · Восстановление усилий</title>
<style>body{font:16px/1.55 system-ui;color:#142b45;background:#f0f4f8;margin:20px auto;max-width:1120px;padding:12px}section,header{padding:20px;border-radius:14px;background:white;margin:16px 0}header{background:#132e49;color:white}h1,h2,p{margin:6px 0 14px}h2{font-size:20px}.views{display:grid;grid-template-columns:repeat(3,1fr);gap:12px;text-align:center;font-size:14px}svg{display:block;background:#f3f7fa;margin:8px 0;width:100%}table{border-collapse:collapse;width:100%;white-space:nowrap;font-variant-numeric:tabular-nums}td,th{text-align:right;border-bottom:1px solid #d6e0e5;padding:7px}td:first-child,th:first-child{text-align:left}th{background:#e6eff8}tr.good{background:#d8f6ea}article{overflow:auto}small{color:#465d73}@media(max-width:670px){.views{grid-template-columns:1fr}body{padding:2px}section{padding:10px}}@media print{section{break-inside:avoid}}</style>
<header>RCONCRETE FEM · MITC3 / MITC4 · 16.12.2026<h1>Усилия у торцов пилона</h1>Плита 4 × 4 м, толщина 180 мм. Пилон 200 × 1000 мм, высота 3 м. Давление 10 кН/м² и сила 40 кН в точке (+800, +800) мм от центра.</header>
<section><h2>Как построена сетка при основном шаге 400 мм</h2><div class="views">"""
page+=view(root/'local',0,'Контуры участвуют')+view(root/'local',2,'Контуры не участвуют')+view(root/'short-zone',2,'Без контуров, у опоры 100 мм')
page+="""</div><p>Синим показана ось пилона, красным — две П-образные линии по 335 мм на сторону. Пунктир — отключённая сторона. Под рисунками указаны КЭ, из которых берутся усилия для активных сторон.</p></section>
<section><h2>Расхождение со штатным методом на сетке 50 мм</h2>
<p>Ориентир — результат с учётом контуров, 7882 узла. Проценты рассчитаны по норме пары F, Mx, My или шести сил сторон Fi. Точного решения открытого контура нет. Число узлов приведено для плиты вместе с пилоном.</p><article><table><tr><th>Сетка и метод</th><th>Узлы</th><th>F, %</th><th>Mx, %</th><th>My, %</th><th>Fi, %</th></tr>"""
rows=read('comparison.csv')
labels=[('baseline',400,'fitted','400 · с контурами, штатный'),('baseline',400,'free','400 · без контуров'),('compact',400,'free','400 · сгущение в плите'),('short',400,'free','400 · плита и пилон, отступ 400'),('zone',400,'free','400 · плита и пилон, отступ 600'),('baseline',200,'free','200 · без контуров'),('baseline',100,'free','100 · без контуров'),('baseline',50,'free','50 · без контуров')]
for series,h,grid,label in labels:
    selected={r['field']:r for r in rows if (r['model'],r['step'],r['mesh'],r['extension'],r['case'])==(series,str(h),grid,'fan','3')}
    css='good' if series=='short' else ''
    page+=f"""<tr class="{css}"><td>{label}</td><td>{selected['F']['nodes']}</td>"""+''.join('<td>'+num(selected[a]['vs_old50_pct'])+'</td>' for a in ('F','Mx','My','Fi'))+'</tr>'
page+="""</table></article><p>В трёх вариантах сгущения местный шаг 100 мм. У первого задана только область в плите с отступом 400 мм от оси и торцов. У двух остальных дополнительно задан шаг пилона 100 мм. У всех свободных сеток применено локальное восстановление с линейным продолжением от центра КЭ.</p></section>
<section><h2>Фактические усилия при сумме загружений</h2><article><table><tr><th>Сетка</th><th>Торец</th><th>F, кН</th><th>Mx, кН·м</th><th>My, кН·м</th><th>Слева, кН</th><th>Торец, кН</th><th>Справа, кН</th></tr>"""
for r in read('values.csv'):
    which={('baseline','50','fitted'):'50 с контурами',('baseline','400','free'):'400 без контуров',('short','400','free'):'400 / 100 без контуров'}.get((r['model'],r['step'],r['mesh']))
    if which and r['case']=='3' and r['extension']=='fan' and r['cut'] in ('1017','1018'):
        page+='<tr><td>'+which+'</td><td>'+r['cut']+'</td>'+''.join('<td>'+num(r[a])+'</td>' for a in ('F','Mx','My','F1','F2' if r['cut']=='1017' else 'F4','F3'))+'</tr>'
page+="""</table></article></section>
<section><h2>Что изменилось в восстановлении</h2>
<p>На одних и тех же решениях сравнивались три продолжения поля с рёбер внутрь КЭ. Для исходной свободной сетки 400 мм расхождения F / Fi составили 8,03 / 11,85 % для линейного, 7,64 / 13,33 % для интерполяции по границам в естественных координатах и 6,17 / 11,38 % для квадратичного затухания. В последнем случае Mx ухудшился с 5,69 до 10,05 %. Устойчивого преимущества замены интерполяции нет.</p>
<p>В выбранном опыте с отступом 400 мм локальное сгущение без привязки к контуру дало меньшие расхождения по всем четырём показателям по сравнению с исходным вариантом без сгущения. Это результат одной геометрии. Автоматическая настройка рабочего FEM не менялась.</p>
<p>При проверке замкнутого контура вокруг пилона и отдельного квадрата в пролёте максимальные отклонения сил от равновесия составили 4,24 × 10⁻⁹ и 6,45 × 10⁻¹¹ кН или меньше. Проверка в пролёте выполнена на исходных сетках.</p>
<small>В CSV fitted означает участие контура в сетке, free — его исключение. Методы fan, natural, quadratic перечислены выше по порядку. Нагрузки 1, 2, 3 — давление, сосредоточенная сила и их сумма. В values.csv сохранены также силы неактивных сторон. Для №1017 это F4, для №1018 — F2.</small></section></html>"""
(out/'index.html').write_text(page,encoding='utf8')
with zipfile.ZipFile(root/'short-zone'/'pylon.slab.zip') as f:
    model=json.loads(f.read('project.json'))
model['settings']['support_height']['independent_cuts']=True
with zipfile.ZipFile(out/'pylon-400-100.slab.zip','w',compression=zipfile.ZIP_DEFLATED) as f:
    f.writestr('project.json',json.dumps(model,ensure_ascii=False,allow_nan=False))
