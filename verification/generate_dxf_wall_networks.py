"""CAD fixture for nested room boundaries and unequal wall thicknesses."""
import argparse
import json
from pathlib import Path
import math
import random
import ezdxf
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
from ezdxf.addons.drawing import Frontend, RenderContext
from ezdxf.addons.drawing.matplotlib import MatplotlibBackend
from ezdxf.addons.drawing.properties import LayoutProperties

parser=argparse.ArgumentParser()
parser.add_argument("--output",type=Path,default=Path(__file__).resolve().parents[1]/"target"/"dxf-wall-networks-qa")
parser.add_argument("--rotate",type=float,default=0.,help="Rotate all wall networks, in degrees")
parser.add_argument("--segments",action="store_true",help="Use shuffled/reversed LINE entities instead of closed polylines")
args=parser.parse_args()
out=args.output.resolve();out.mkdir(parents=True,exist_ok=True)
doc=ezdxf.new("R2013");doc.units=4;doc.header["$INSUNITS"]=4
msp=doc.modelspace();doc.styles.new("QA_TEXT",dxfattribs={"font":"DejaVuSans.ttf"})
doc.layers.new("QA_TEXT",dxfattribs={"color":7})

def text(value,xy,h=180):
    msp.add_text(value,dxfattribs={"insert":xy,"height":h,"layer":"QA_TEXT","style":"QA_TEXT"})
def rect(x0,y0,x1,y1):return [[x0,y0],[x1,y0],[x1,y1],[x0,y1]]
def world(points,offset,angle):
    s,c=math.sin(math.radians(angle)),math.cos(math.radians(angle))
    return [[offset[0]+4000+c*(x-4000)-s*(y-3000),offset[1]+3000+s*(x-4000)+c*(y-3000)] for x,y in points]

cases=[]
for index,(name,xs,ys,angle) in enumerate([
    ("Без перегородок",[],[],0),
    ("Одна перегородка",[(4000,150)],[],0),
    ("Две параллельные",[(2800,150),(5400,220)],[],0),
    ("Две пересекающиеся",[(4000,150)],[(3000,180)],0),
]):
    angle+=args.rotate
    tag=f"N{index+1:02}";layer=f"W_{tag}"
    doc.layers.new(layer,dxfattribs={"color":3,"true_color":0x007D4A})
    offset=[1000+(index%2)*13000,13500-(index//2)*11000]
    outer=world(rect(0,0,8000,6000),offset,angle)
    holes=[]
    xcells=[];start=400
    for pos,t in xs:xcells.append((start,pos));start=pos+t
    xcells.append((start,7750))
    ycells=[];start=200
    for pos,t in ys:ycells.append((start,pos));start=pos+t
    ycells.append((start,5700))
    for x0,x1 in xcells:
        for y0,y1 in ycells:holes.append(world(rect(x0,y0,x1,y1),offset,angle))
    if args.segments:
        segments=[(ring[i],ring[(i+1)%len(ring)]) for ring in [outer]+holes for i in range(len(ring))]
        random.Random(index).shuffle(segments)
        for i,(a,b) in enumerate(segments):
            msp.add_line(*( [b,a] if i%2 else [a,b] ),dxfattribs={"layer":layer})
    else:
        for i,ring in enumerate([outer]+holes):msp.add_lwpolyline(ring[::-1] if i%2 else ring,close=True,dxfattribs={"layer":layer})
    refs=[("Нижняя",200,[[200,100],[7875,100]]),("Правая",250,[[7875,100],[7875,5850]]),
          ("Верхняя",300,[[200,5850],[7875,5850]]),("Левая",400,[[200,100],[200,5850]])]
    refs += [(f"Вертикальная {i+1}",t,[[pos+t/2,100],[pos+t/2,5850]]) for i,(pos,t) in enumerate(xs)]
    refs += [(f"Горизонтальная {i+1}",t,[[200,pos+t/2],[7875,pos+t/2]]) for i,(pos,t) in enumerate(ys)]
    refdata=[dict(name=n,thickness=t,points=world(p,offset,angle)) for n,t,p in refs]
    text(f"{tag}. {name}",(offset[0],offset[1]+7800),270)
    text(f"Внутренних прямоугольников: {len(holes)}",(offset[0],offset[1]+7350),180)
    text("Снаружи: низ 200; справа 250; верх 300; слева 400 мм",(offset[0],offset[1]+6900),170)
    if xs or ys:text("Перегородки: "+"; ".join(f"{t} мм" for _,t in xs+ys),(offset[0],offset[1]+6500),170)
    cases.append(dict(id=tag,name=name,layer=layer,angle=angle,outer=outer,holes=holes,references=refdata,
                      expected_walls=4+len(xs)+len(ys),expected_thicknesses=sorted({r[1] for r in refs})))

text("DXF: замкнутая сеть стен с разными толщинами",(1000,23200),360)
text("Внешняя граница и внутренние границы помещений. Размеры в мм.",(1000,22600),210)
doc.saveas(out/"nested-wall-networks.dxf")
(out/"expected-networks.json").write_text(json.dumps(dict(cases=cases,units="mm"),ensure_ascii=False,indent=2),encoding="utf-8")
fig=plt.figure(figsize=(15,16),dpi=150,facecolor="white");ax=fig.add_axes([.02,.02,.96,.96])
read=ezdxf.readfile(out/"nested-wall-networks.dxf")
Frontend(RenderContext(read),MatplotlibBackend(ax,adjust_figure=False)).draw_layout(read.modelspace(),layout_properties=LayoutProperties("Model","#ffffff","#202830"))
ax.set_aspect("equal",adjustable="box");ax.set_xlim(0,24500);ax.set_ylim(0,24300);ax.axis("off")
fig.savefig(out/"networks-before-import.png",facecolor="white",dpi=150);plt.close(fig)
print(json.dumps({"cases":len(cases),"rings":sum(1+len(c['holes']) for c in cases),"expected_walls":sum(c['expected_walls'] for c in cases)},ensure_ascii=False))
