from gen import *
R=math.radians(90); W=8; SS=4
N2=6000
import gen; gen.N=N2
p=pts(R,0,120.94,149.9,149.6,2*math.pi*4/56,1)
n=144; cols=12; rows=n//cols
# 1212: ход зашит в кадры (кадр i = момент i/(n-1)), играть ровно. Пол-линейный ease-out:
# старт бодро (x1.5), конец мягко, но не замирает (x0.5) — без «кусками» в конце.
ease=lambda t: 0.5*t+0.5*(1-(1-t)**2)
for name,col in (('home',(61,91,217,255)),('orch',(122,75,224,255))):
    sh=Image.new('RGBA',(300*cols,300*rows),(0,0,0,0))
    c=Image.new('RGBA',(300*SS,300*SS),(0,0,0,0)); d=ImageDraw.Draw(c); r=W*SS/2; j=0
    for i in range(n):
        upto=int(round(len(p)*ease(i/(n-1)))) if i else 1
        while j<upto:
            x,y=p[j][0]*SS,p[j][1]*SS; d.ellipse((x-r,y-r,x+r,y+r),fill=col); j+=1
        sh.paste(c.resize((300,300),Image.LANCZOS),((i%cols)*300,(i//cols)*300))
    sh.save(f'daisy-{name}.png',optimize=True)
a=frame(47); b=Image.open('daisy-home.png')
cmp=Image.new('RGBA',(1200,300),'white'); cmp.paste(a,(0,0),a)
for k,i in enumerate((20,60,n-1)):
    f=b.crop(((i%cols)*300,(i//cols)*300,(i%cols)*300+300,(i//cols)*300+300)); cmp.paste(f,(300*(k+1),0),f)
cmp.save('cmp.png')
