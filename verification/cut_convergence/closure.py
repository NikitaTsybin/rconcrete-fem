"""Slide the disabled edge through a support node on the SAME 400 mm mesh."""
from local_flux import Cell, integrate, add, lift, mul
from pathlib import Path
import csv, json
root=Path(__file__).resolve().parents[2]/'reports'/'pylon-convergence'
rows=[]
for j,grid in enumerate(['fitted','free']):
    sets=[[Cell(r) for r in json.loads((root/'local'/f'cells-{2*j+k}.json').read_text())]
          for k in range(2)]
    ys={p[1] for cell in sets[0] for p in cell.pts if abs(p[0]-3.5)<1e-9 and 5.5<p[1]<5.99}
    y0=min(ys)
    for offset in (-1.,-.1,-.01,0.,.01,.1,1.):
        y=y0+offset*.001
        ring=[(3.3325,6.0675),(3.3325,y),(3.6675,y),(3.6675,6.0675)]
        f=[add(*pair) for pair in zip(*(integrate(s,ring) for s in sets))]
        h=6.0675-y
        center=(3.5,6.0675-h*h/(2*h+.335))
        active=lift(mul(-1,center),add(f[0],f[2],f[3]))
        rows.append([grid,y0,offset,*active,f[1][0],add(*f)[0]])
        print(grid,offset,*[round(v,6) for v in rows[-1][3:]])
with (root/'closure.csv').open('w',encoding='utf-8-sig',newline='') as f:
    w=csv.writer(f,delimiter=';')
    w.writerow(['grid','node_y_m','offset_mm','F','Mx','My','closing','full'])
    for row in rows:
        w.writerow([str(x).replace('.',',') for x in row])
