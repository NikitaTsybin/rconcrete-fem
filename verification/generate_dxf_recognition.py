import json
import math
import random
from pathlib import Path

import ezdxf
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
from ezdxf.addons.drawing import Frontend, RenderContext
from ezdxf.addons.drawing.matplotlib import MatplotlibBackend
from ezdxf.addons.drawing.properties import LayoutProperties

import argparse
args = argparse.ArgumentParser(description="Generate the opt-in FEM DXF recognition fixture and its true DXF preview")
args.add_argument("--output", type=Path, default=Path(__file__).resolve().parents[1] / "target" / "dxf-recognition-qa")
OUT = args.parse_args().output.resolve()
OUT.mkdir(parents=True, exist_ok=True)
doc = ezdxf.new("R2013")
doc.units = 4
doc.header["$INSUNITS"] = 4
doc.header["$MEASUREMENT"] = 1
msp = doc.modelspace()
for name, color in [("C_POS", 5), ("W_POS", 3), ("C_NEG", 1), ("W_NEG", 1),
                    ("C_OPEN", 1), ("QA_LABELS", 7), ("QA_GUIDES", 8)]:
    doc.layers.new(name, dxfattribs={"color": color})
for layer, color in [("C_POS",0x1E5AA0),("W_POS",0x007D4A),("C_NEG",0xB92D2D),("W_NEG",0xB92D2D),("C_OPEN",0xB92D2D)]:
    doc.layers.get(layer).dxf.true_color=color
doc.styles.new("QA_TEXT", dxfattribs={"font": "DejaVuSans.ttf"})

def label(text, xy, height=190, color=7):
    attrs={"layer":"QA_LABELS", "style":"QA_TEXT", "height":height,"insert":xy,"color":color}
    if color in (1,3,5): attrs["true_color"]={1:0xB92D2D,3:0x007D4A,5:0x1E5AA0}[color]
    msp.add_text(text, dxfattribs=attrs)

def transform(points, center, angle):
    s, c = math.sin(math.radians(angle)), math.cos(math.radians(angle))
    return [[center[0]+c*x-s*y, center[1]+s*x+c*y] for x,y in points]

def rect(w,h):
    return [[-w/2,-h/2],[w/2,-h/2],[w/2,h/2],[-w/2,h/2]]

def draw(points, layer, mode, seed):
    if mode == "lines" or mode == "gap":
        edges = [(points[i], points[(i+1)%len(points)]) for i in range(len(points))]
        random.Random(seed).shuffle(edges)
        for i,(a,b) in enumerate(edges):
            if i%2: a,b = b,a
            if mode == "gap" and i == 0: a = [a[0]+0.2,a[1]]
            msp.add_line(a,b,dxfattribs={"layer":layer})
    elif mode == "polyline":
        msp.add_polyline2d(points, close=True, dxfattribs={"layer":layer})
    else:
        msp.add_lwpolyline(points, close=True, dxfattribs={"layer":layer})

columns=[]
configs=[(400,600,0,"lw"),(400,600,30,"lw"),(600,400,90,"lines"),
         (300,500,-27,"lines"),(300,500,137,"polyline"),(500,500,45,"lw"),
         (250,900,73,"lines"),(200,500,0,"extra"),(400,600,20,"block"),(400,600,-15,"gap")]
label("ТЕСТ DXF: распознавание сечений колонн и толщин стен", (500,37000),420)
label("Единицы: мм. Синие — колонны, зелёные — стены, красные — контроль отказа.",(500,36200),220)
label("КОЛОННЫ / C_POS",(500,34900),320,5)
for i,(w,h,angle,mode) in enumerate(configs):
    center=[3000+(i%5)*6000,32000-(i//5)*5500]
    points=transform(rect(w,h),center,angle)
    if mode=="extra":
        extra=[]
        for a,b in zip(points,points[1:]+points[:1]):
            extra.extend([a,[(a[0]+b[0])/2,(a[1]+b[1])/2]])
        draw(extra,"C_POS","lw",i)
    elif mode=="block":
        block=doc.blocks.new("COLUMN_400_600")
        block.add_lwpolyline(rect(w,h),close=True,dxfattribs={"layer":"0"})
        msp.add_blockref(block.name,center,dxfattribs={"layer":"C_POS","rotation":angle})
    else: draw(points,"C_POS",mode,i)
    tag=f"C{i+1:02}"
    desc={"lw":"LWPOLYLINE","lines":"4 LINE, перемешаны","polyline":"POLYLINE","extra":"8 вершин, 4 промежуточные","block":"INSERT / блок","gap":"4 LINE, зазор 0,2 мм"}[mode]
    label(f"{tag}  {w} x {h};  {angle}°",(center[0]-2500,center[1]+1700),220,5)
    label(desc,(center[0]-2500,center[1]+1300),180)
    # Crosshairs are annotation, excluded by the geometry layer filters.
    for dx,dy in [(150,0),(0,150)]:
        msp.add_line((center[0]-dx,center[1]-dy),(center[0]+dx,center[1]+dy),dxfattribs={"layer":"QA_GUIDES"})
    columns.append(dict(id=tag,center=center,width=min(w,h),depth=max(w,h),angle=angle,mode=mode,outline=points))

def wall_outline(shape, w, h, t):
    if shape=="R": points=[[0,0],[w,0],[w,t],[0,t]]
    elif shape=="L": points=[[0,0],[w,0],[w,t],[t,t],[t,h],[0,h]]
    else: points=[[0,0],[w,0],[w,h],[w-t,h],[w-t,t],[t,t],[t,h],[0,h]]
    xs,ys=zip(*points)
    cx,cy=(min(xs)+max(xs))/2,(min(ys)+max(ys))/2
    return [[x-cx,y-cy] for x,y in points]

walls=[]
configs=[("R",4000,3000,200,0,"lw"),("R",4000,3000,200,30,"lines"),
         ("R",5000,3000,250,73,"polyline"),("L",4000,3000,200,0,"lw"),
         ("U",4000,3000,200,45,"lw"),("L",4000,3000,300,-20,"lines"),
         ("U",4000,3000,300,-15,"lines"),("R",5000,3000,199.7,8,"lw")]
label("СТЕНЫ / W_POS — распознавание толщины включено",(500,22900),320,3)
for i,(shape,w,h,t,angle,mode) in enumerate(configs):
    center=[4000+(i%4)*8000,19200-(i//4)*7300]
    points=transform(wall_outline(shape,w,h,t),center,angle)
    draw(points,"W_POS",mode,100+i)
    tag=f"W{i+1:02}"
    desc={"R":"прямая","L":"Г-образная","U":"П-образная"}[shape]
    label(f"{tag} {desc}; t={t:g}; {angle}°",(center[0]-3500,center[1]+3200),220,3)
    label({"lw":"LWPOLYLINE","lines":f"{len(points)} LINE, перемешаны","polyline":"POLYLINE"}[mode],(center[0]-3500,center[1]+2800),180)
    walls.append(dict(id=tag,center=center,thickness=round(t),source_thickness=t,shape=shape,angle=angle,mode=mode,outline=points))

label("КОНТРОЛЬНЫЕ СЛУЧАИ — отдельные слои, в основной генератор не входят",(500,6100),290,1)
bad_col=[[1000,3400],[1700,3400],[1500,4300],[1100,4300]]
draw(bad_col,"C_NEG","lw",1)
label("N01 трапеция / C_NEG",(500,5200),220,1)
label("Не должна превращаться в прямоугольную колонну",(500,4800),170)
bad_wall=[[11000,2000],[15000,2000],[15000,2200],[11300,2200],[11300,4300],[11000,4300]]
draw(bad_wall,"W_NEG","lw",2)
label("N02 переменная толщина / W_NEG",(10500,5200),210,1)
label("200 / 300 мм — ожидается отказ",(10500,4800),170)
open_points=[[23800,3300],[24400,3300],[24400,4300],[23800,4300]]
for a,b in zip(open_points,open_points[1:]):
    msp.add_line(a,b,dxfattribs={"layer":"C_OPEN"})
label("N03 3 LINE / C_OPEN",(22500,5200),220,1)
label("Разомкнутый габарит — не колонна",(22500,4800),170)
label("Масштаб геометрии единый, 1:1. Подписи и отметки центров лежат на служебных слоях.",(500,1200),210)
label("Основные фильтры генератора: C_POS → Колонны; W_POS → Стены.",(500,600),210)

dxf=OUT/"wall-column-recognition.dxf"
doc.saveas(dxf)
manifest=dict(columns=columns,walls=walls,negative_layers=["C_NEG","W_NEG","C_OPEN"],units="mm")
(OUT/"expected.json").write_text(json.dumps(manifest,ensure_ascii=False,indent=2),encoding="utf-8")

# Render the saved DXF itself, with its actual text/entities and INSERT transform.
read=ezdxf.readfile(dxf)
fig=plt.figure(figsize=(16,19),dpi=160,facecolor="white")
ax=fig.add_axes([0.015,0.015,0.97,0.97])
backend=MatplotlibBackend(ax,adjust_figure=False)
layout=LayoutProperties("Model",background_color="#ffffff",foreground_color="#202830")
Frontend(RenderContext(read),backend).draw_layout(read.modelspace(),layout_properties=layout,finalize=True)
ax.set_xlim(-400,32500);ax.set_ylim(0,38500);ax.set_aspect("equal");ax.axis("off")
fig.savefig(OUT/"dxf-before-import.png",dpi=160,facecolor="white")
plt.close(fig)
print(json.dumps(dict(dxf=str(dxf),columns=len(columns),wall_footprints=len(walls),negative=3,entities=len(msp)),ensure_ascii=False))
