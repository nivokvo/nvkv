import math, numpy as np
from PIL import Image, ImageDraw
SHEET=str(__import__('pathlib').Path(__file__).resolve().parent / 'daisy-home.png')
im=Image.open(SHEET).convert('RGBA')
def frame(i): return im.crop(((i%8)*300,(i//8)*300,(i%8)*300+300,(i//8)*300+300))
N=2000
def pts(rot,mir,s,cx,cy,start,dirn):
    out=[]
    for i in range(N+1):
        f=start+dirn*2*math.pi*i/N
        r=0.2+0.8*abs(math.cos(3.5*f))**0.65*(1+0.1*math.sin(2*f))
        x,y=r*math.cos(f),r*math.sin(f)
        if mir: x=-x
        xr=x*math.cos(rot)-y*math.sin(rot); yr=x*math.sin(rot)+y*math.cos(rot)
        out.append((cx+xr*s,cy-yr*s))
    return out
def render(p,frac,w,col,SS=4):
    n=max(2,int(len(p)*frac))
    c=Image.new('RGBA',(300*SS,300*SS),(0,0,0,0)); d=ImageDraw.Draw(c)
    q=[(x*SS,y*SS) for x,y in p[:n]]
    if frac>0: d.line(q,fill=col,width=int(w*SS),joint='curve')
    for e in (q[0],q[-1]):
        r=w*SS/2; d.ellipse((e[0]-r,e[1]-r,e[0]+r,e[1]+r),fill=col)
    return c.resize((300,300),Image.LANCZOS)
def mask(img): return np.array(img.split()[3])>100
