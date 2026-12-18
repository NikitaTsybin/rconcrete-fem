"""Local reconstruction on convex linear Mindlin triangles and quads.

Coordinates in metres. The three fluxes are F and the two moments about
the origin. All inputs come from ONE FE solution per mesh and load.
"""
import math
from functools import cached_property

EPS = 1.e-9
ZERO = (0., 0., 0.)


def add(*vs):
    return tuple(map(sum, zip(*vs)))


def mul(s, v):
    return tuple(s*x for x in v)


def sub(a, b):
    return tuple(x-y for x, y in zip(a, b))


def det(a, b):
    return a[0]*b[1]-a[1]*b[0]


def lift(p, v):
    return v[0], v[1]-p[1]*v[0], v[2]+p[0]*v[0]


def angle(p, a, b):
    x, y = sub(a, p), sub(b, p)
    if min(math.hypot(*x), math.hypot(*y)) < EPS:
        return 0.
    return math.atan2(det(x, y), x[0]*y[0]+x[1]*y[1])


def edge(a, b, v, t):
    # Linear force and couple tractions consistent with the two recovered
    # end actions. Integrate their actual lever over [0,t].
    left, right = v
    direct = add(mul(t*(4-3*t), left), mul(t*(3*t-2), right))
    first = t*t*((2-2*t)*left[0]+(2*t-1)*right[0])
    return add(lift(a, direct), (0., -(b[1]-a[1])*first, (b[0]-a[0])*first))


class Cell:
    def __init__(self, record, extension='fan'):
        if extension not in ('fan', 'natural', 'quadratic'):
            raise ValueError(extension)
        self.extension = extension
        pts, actions, edges, _ = record
        p = [tuple(v/1000 for v in pt) for pt in pts]
        act = {tuple(v/1000 for v in pt): vec for pt, vec in actions}
        assert len(act) == len(p) and len(p) in (3, 4)
        if det(sub(p[1],p[0]), sub(p[-1],p[0])) < 0:
            p = [p[0], *p[:0:-1]]
            edges = [pair[::-1] for pair in edges[::-1]]
        self.pts = p
        self.sides = list(zip(p, p[1:]+p[:1]))
        self.edges = edges
        self.act = act
        self.center = mul(1/len(p),add(*p))
        self.box = [(min(x),max(x)) for x in zip(*p)]

    def clip(self, a, b):
        if any(max(u,v)<lo-EPS or min(u,v)>hi+EPS for (lo,hi),u,v in zip(self.box,a,b)):
            return None
        lo, hi = 0., 1.
        for x, y in self.sides:
            e = sub(y,x)
            u,v = det(e,sub(a,x)),det(e,sub(b,x))
            if max(u,v) < -1.e-12:
                return None
            if abs(u-v) < 1.e-12:
                # A CCW cut on a shared edge takes the interior trace.
                if abs(u)<1.e-12 and det(sub(b,a),sub(self.center,a))<0:
                    return None
            elif u<v:
                lo=max(lo,-u/(v-u))
            else:
                hi=min(hi,u/(u-v))
        return (lo,hi) if hi-lo>1.e-8 else None

    @cached_property
    def field(self):
        # Sum of the cell actions is the resultant of its external load.
        # Only uniform pressure or no load on the cells traversed here.
        area2 = [det(sub(a,self.center),sub(b,self.center)) for a,b in self.sides]
        assert min(area2)>0
        area=sum(area2)/2
        ext=add(*(lift(p,self.act[p]) for p in self.pts))
        centroid=mul(1/(6*area),add(*(mul(s,add(a,b,self.center))
                                    for (a,b),s in zip(self.sides,area2))))
        assert math.dist(ext,lift(centroid,(ext[0],0.,0.)))<1.e-6, (ext,centroid)
        q=ext[0]/area
        assert min(abs(q),abs(q+10))<1.e-4, q
        rays=[]
        for i,p in enumerate(self.pts):
            # Sector contribution of a support node, including nodal couples.
            v=sub(add(self.edges[i-1][1],self.edges[i][0]),self.act[p])
            theta=angle(p,self.sides[i][1],self.pts[i-1])
            if math.hypot(*v)>1.e-11:
                rays.append((p,mul(1/theta,lift(p,v))))

        def source(a,b):
            # Oriented pressure on triangle (center,a,b), plus radial fluxes.
            area=det(sub(a,self.center),sub(b,self.center))/2
            g=mul(1/3,add(self.center,a,b))
            total=lift(g,(q*area,0.,0.))
            for p,v in rays:
                total=add(total,mul(angle(p,a,b),v))
            return total

        # Integrate the residual tangential derivative of a stream function.
        phi=[ZERO]
        for (a,b),v in zip(self.sides,self.edges):
            phi.append(add(phi[-1],sub(edge(a,b,v,1.),source(a,b))))
        assert math.hypot(*phi[-1])<1.e-6,phi[-1]
        mid=mul(1/len(self.pts),add(*phi[:-1]))

        def trace(i,t):
            a,b=self.sides[i]
            y=add(a,mul(t,sub(b,a)))
            return add(phi[i],sub(edge(a,b,self.edges[i],t),source(a,y)))

        def natural_potential(x):
            # Transfinite interpolation. Preserve the trace on each edge.
            p=self.pts
            a,b=sub(p[1],p[0]),sub(p[-1],p[0])
            r=sub(x,p[0])
            u,v=det(r,b)/det(a,b),det(a,r)/det(a,b)
            if len(p)==4:
                warp=sub(sub(p[2],p[1]),b)
                for _ in range(10):
                    e=sub(r,add(mul(u,a),mul(v,b),mul(u*v,warp)))
                    if math.hypot(*e)<1.e-13:
                        break
                    du,dv=add(a,mul(v,warp)),add(b,mul(u,warp))
                    u+=det(e,dv)/det(du,dv)
                    v+=det(du,e)/det(du,dv)
                else:
                    raise ValueError('Inverse bilinear map failed')
                assert -EPS<=u<=1+EPS and -EPS<=v<=1+EPS
                # Coons patch in the natural square.
                linear=add(mul((1-u)*(1-v),phi[0]),mul(u*(1-v),phi[1]),
                           mul(u*v,phi[2]),mul((1-u)*v,phi[3]))
                return sub(add(mul(1-v,trace(0,u)),mul(u,trace(1,v)),
                               mul(v,trace(2,1-u)),mul(1-u,trace(3,1-v))),linear)
            weights=[1-u-v,u,v]
            assert min(weights)>=-EPS
            value=add(*(mul(w,f) for w,f in zip(weights,phi)))
            for i in range(3):
                left,right=weights[i],weights[(i+1)%3]
                s=left+right
                if s>EPS:
                    linear=add(mul(left/s,phi[i]),mul(right/s,phi[i+1]))
                    value=add(value,mul(s*s,sub(trace(i,right/s),linear)))
            return value

        def potential(x):
            if self.extension=='natural':
                return natural_potential(x)
            for i,(a,b) in enumerate(self.sides):
                scale=area2[i]
                u=det(sub(x,self.center),sub(b,self.center))/scale
                v=det(sub(a,self.center),sub(x,self.center))/scale
                if min(u,v)<-EPS:
                    continue
                s=u+v
                if s<EPS:
                    return mid
                t=max(0.,min(1.,v/s))
                value=trace(i,t)
                if self.extension=='quadratic':
                    # Keep the affine part exact and fade out only the
                    # non-linear edge residual quadratically towards O.
                    linear=add(mul(1-t,phi[i]),mul(t,phi[i+1]))
                    value=add(linear,mul(s,sub(value,linear)))
                return add(mul(s,value),mul(1-s,mid))
            raise ValueError((self.pts,x))
        return lambda a,b: add(source(a,b),sub(potential(b),potential(a)))


def integrate(cells,ring):
    sides=[]
    for a,b in zip(ring,ring[1:]+ring[:1]):
        pieces=[]
        for cell in cells:
            part=cell.clip(a,b)
            if part:
                pieces.append((*part,cell))
        last=0.
        total=ZERO
        for lo,hi,cell in sorted(pieces,key=lambda v:v[0]):
            assert abs(lo-last)<EPS,(a,b,last,lo)
            x,y=[add(a,mul(t,sub(b,a))) for t in (lo,hi)]
            total=add(total,cell.field(x,y))
            last=hi
        assert abs(last-1)<EPS
        sides.append(total)
    return sides
