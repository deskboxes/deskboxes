"""The weather card's own pictures: flat, soft backgrounds and icons, all computed here.

    python tools/art/weather_set.py

Writes res/weather/card and the table the app reads it by (widgets/weather/set.rs). Nothing is traced or
taken from another app. weather_art.py makes a folder in the same form that the app prefers when it is there."""
import json,math,random,re
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw
from scipy.ndimage import gaussian_filter as blur
import weather_icons

ROOT=Path(__file__).resolve().parents[2]
OUT=ROOT/'res/weather/card'
# How long everything that moves takes until it starts over (frames, 60 a second).
T=480
W,H=1006,504
Y,X=np.mgrid[0:H,0:W].astype(np.float32)
def c(h): return np.array([int(h[i:i+2],16) for i in (0,2,4)],np.float32)/255
def mix(a,b,t): return a+(b-a)*t
def smooth(a,b,v): t=np.clip((v-a)/(b-a),0,1); return t*t*(3-2*t)
def over(im,col,a): return im*(1-a[...,None])+np.asarray(col,np.float32)*a[...,None]
BOTH=['partly_cloudy','mostly_cloudy','cloudy','fog','haze','blowing_dust','light_rain','rain','heavy_rain','freezing_rain','rain_showers','light_snow','snow','heavy_snow','snow_showers','thunderstorms']
# The card's color in each weather (as art.rs `fill`): day dark, day light, night dark, night light.
FILL=dict(clear=('2C3A63','ACD1F2','18275F','B7C9F0'),cloud=('2C3A63','ACD1F2','242E50','AFBFDF'),fog=('3F4A64','BCCADC','36354C','BEC2DD'),rain=('505B7B','B8BFDD','2C385F','B7C4DA'),snow=('2C3A63','ACD1F2','2C385F','B7C4DA'),storm=('383C62','B4B7D5','292642','ACAFCD'),dust=('5B5148','E6D5B8','3B3638','CFC6BA'))
def pills(ps):
    """Pills and circles as one shape: (x, y, half length, radius)."""
    m=np.zeros((H,W),np.float32)
    for x,y,l,r in ps: m=np.maximum(m,np.clip(r-np.hypot(np.maximum(np.abs(X-x)-l,0),Y-y)+.5,0,1))
    return m
def lens(im,ls,col,a,s):
    m=np.zeros((H,W),np.float32)
    for x,y,rx,ry in ls: m=np.maximum(m,np.clip(1.25-np.sqrt(((X-x)/(rx*.92))**2+((Y-y)/(ry*1.45))**2)*1.25,0,1)**.8)
    return over(im,c(col),blur(m,s*1.5)*a*.92)
def soft(im,ps,col,a,s): return over(im,c(col),blur(pills(ps),s)*a)
def sun(im,light,x=738,y=94,r=47):
    a=blur(pills([(x,y,0,r)]),9); d=np.clip(np.hypot(X-x,Y-y)/(r*1.25),0,1)[...,None]
    im=over(im,c('FFD27A' if light else 'E9A14A'),blur(pills([(x,y,0,r*1.25)]),24)*(.55 if light else .26))
    return over(im,mix(c('FFB24D' if light else 'F6AE4E'),c('FFD166' if light else 'E8963A'),d),a*(.95 if light else .92))
def moon(im,light,x=742,y=92,r=43):
    m=np.clip(np.hypot(X-x+r*.52,Y-y+r*.40)-r*.88+.5,0,1)*pills([(x,y,0,r)]); col=c('FFFFFF' if light else 'D3DCEE')
    im=over(im,col,blur(m,17)*.42); return over(im,col,blur(m,3.4)*.9)
def stars(im,light,n):
    r=random.Random(23); pts=[(r.uniform(180,650),r.uniform(18,205),r.uniform(1.3,2.5),r.uniform(.3,.75)) for _ in range(n)]
    for x,y,s,a in pts: im=over(im,c('FFFFFF'),np.exp(-((X-x)**2+(Y-y)**2)/(s*s))*a)
    return im
# Clouds: heaps of circles on a pill, each our own.
HEAP=lambda x,y,k: [(x-36*k,y+4*k,46*k,28*k,.85),(x+16*k,y-15*k,52*k,42*k,1.)]
WISP=lambda x,y,k: [(x,y,118*k,19*k),(x+52*k,y-16*k,74*k,16*k)]
def blob(im,ls,col,a,_):
    """Round blurs that run into each other, no outline of a cloud."""
    for x,y,rx,ry,b in ls:
        d=np.sqrt(((X-x)/rx)**2+((Y-y)/ry)**2); q=np.clip((1.5-d)/1.25,0,1); im=over(im,c(col),q*q*(3-2*q)*a*b)
    return im
def bolt(pts,fork,light=False):
    """A thin strike that gets thinner downward, one short fork, a violet glow around it."""
    k=8; w,h=96,150; m=Image.new('L',(w*k,h*k)); d=ImageDraw.Draw(m)
    def line(p,wide,thin):
        n=len(p)-1
        for i in range(n):
            (x,y),(u,v)=p[i],p[i+1]; a,b=wide+(thin-wide)*i/n,wide+(thin-wide)*(i+1)/n; l=np.hypot(u-x,v-y); nx,ny=(y-v)/l,(u-x)/l
            d.polygon([((x+nx*a/2)*k,(y+ny*a/2)*k),((u+nx*b/2)*k,(v+ny*b/2)*k),((u-nx*b/2)*k,(v-ny*b/2)*k),((x-nx*a/2)*k,(y-ny*a/2)*k)],fill=255); d.ellipse([(u-b/2)*k,(v-b/2)*k,(u+b/2)*k,(v+b/2)*k],fill=255)
    pts,fork=([(x,10+(y-10)*.7) for x,y in p] for p in (pts,fork)); line(pts,4.4,.7); line(fork,2.1,.5); core=np.asarray(m.resize((w,h),Image.LANCZOS),np.float32)/255
    near,far=blur(core,3.2)*(2.6 if light else 1.9),blur(core,10)*(3.4 if light else 2.4); al=np.clip(core+near*.5+far*.4,0,1)*smooth(3,20,np.mgrid[0:h,0:w][0])
    return np.dstack([mix(c('8A5BEE' if light else 'B79CFF'),c('FFFFFF'),np.clip(core*1.4+near*(.12 if light else .45),0,1)[...,None]),al])
def flash():
    y,x=np.mgrid[0:170,0:260].astype(np.float32); d=np.hypot((x-130)/130,(y-85)/85); q=np.clip(1-d,0,1); return np.dstack([np.broadcast_to(c('D9C8FF'),(170,260,3)),q*q*(3-2*q)*.8])
BOLTS=(([(56,10),(44,44),(55,50),(38,88),(48,93),(30,140)],[(38,88),(26,104),(29,109),(17,126)]),([(40,10),(50,40),(40,47),(56,84),(47,90),(62,138)],[(50,66),(66,80),(64,86),(78,100)]))
def fall(kinds,n,seed,fast,slant,top,sway=0,strength=100):
    """`n` things falling over and over, so that the end runs into the beginning."""
    r=random.Random(seed); out=[]; cols=list(range(n)); r.shuffle(cols)
    for i in range(n):
        k=r.choice(kinds); ln=T/max(1,round(T/(fast*r.uniform(.85,1.2)))); s=(i+r.random()*.6)/n*ln; x=60+(cols[i]+r.random())/n*960; a=strength*r.uniform(.65,1); ph=r.random()*6.28
        def at(u): return [x-slant*u+sway*math.sin(ph+u*6.28),top+u*(516-top)]
        t=s-ln
        while t<T:
            f,e=max(0,t),min(T,t+ln)
            if e>f:
                us=[(f-t)/ln+(e-f)/ln*j/(8 if sway else 1) for j in range(9 if sway else 2)]; way=[[round(t+u*ln,1),round(at(u)[0],1),round(at(u)[1],1)] for u in us]
                sh=[[t,0],[t+ln*.10,a],[t+ln*.8,a],[t+ln,0]]; out.append([k,round(f,1),round(e,1),way,[[round(p,1),round(q,1)] for p,q in sh]])
            t+=ln
    return out
def sprites():
    """What moves: drops of three lengths, flakes of three sizes, a pellet and dust (each for dark and light), lightning."""
    def drop(l,wd,peak):
        yy,xx=np.mgrid[0:l+8,0:int(l*.24)+10].astype(np.float32); t=np.clip((yy-4)/l,0,1); at=xx.shape[1]-5-t*l*.22
        a=np.exp(-((xx-at)/(wd*(.55+.45*t)))**2)*np.where((yy<4)|(yy>l+4),0,t**1.3)*peak; return np.dstack([np.broadcast_to(c('CFE4FF'),a.shape+(3,)),blur(a,.6)])
    def flake(r,col,peak,edge):
        n=int(r*2+10); yy,xx=np.mgrid[0:n,0:n].astype(np.float32); a=(1-smooth(r*(1-edge),r*(1+edge*.4),np.hypot(xx-n/2+.5,yy-n/2+.5)))*peak; return np.dstack([np.broadcast_to(c(col),a.shape+(3,)),a])
    out=[drop(34,1.3,.42),drop(54,1.6,.55),drop(78,2.1,.68),flake(3.2,'FFFFFF',.75,.6),flake(5.2,'FFFFFF',.9,.5),flake(9,'FFFFFF',.38,.8),flake(3,'E9F4FF',.95,.35),flake(3,'5C86B4',.95,.35),
         flake(2.4,'F2D6A4',.55,.7),flake(2.4,'8A6A3C',.45,.7),bolt(*BOLTS[0]),bolt(*BOLTS[1]),bolt(*BOLTS[0],True),bolt(*BOLTS[1],True),flash()]
    sheet=np.zeros((176,sum(s.shape[1]+4 for s in out)+4,4),np.float32); x=2; at=[]
    for s in out:
        h,w=s.shape[:2]; sheet[2:2+h,x:x+w]=s; at.append([x,2,w,h,-w/2,-h/2]); x+=w+4
    return Image.fromarray((np.clip(sheet,0,1)*255+.5).astype(np.uint8),'RGBA'),at
def scene(job):
    tod,light,name=job; day=tod=='d'; dk=not light; i=(0 if day else 2)+(1 if light else 0); L=lambda d,l: l if light else d
    kind={'sunny':'clear','clear':'clear','mostly_sunny':'clear','mostly_clear':'clear','partly_sunny':'clear','partly_cloudy':'cloud','mostly_cloudy':'cloud','cloudy':'cloud','fog':'fog','haze':'dust','blowing_dust':'dust','thunderstorms':'storm'}.get(name,'snow' if 'snow' in name else 'rain')
    fill=c(FILL[kind][i]); im=np.broadcast_to(fill,(H,W,3)).astype(np.float32).copy(); drops=[]
    body=(lambda im,**k: sun(im,light,**k)) if day else (lambda im,**k: moon(im,light,**k))
    CL=L('A3C4E8' if day else '7F95C6','FFFFFF' if day else 'DEE6FA'); LO=L(('8A98BC' if kind=='rain' else '7C93BA') if day else '64779F','F4F8FE' if day else 'E4E9FA')
    if not day and kind in('clear','cloud') and name!='cloudy': im=stars(im,light,16 if name in('clear','mostly_clear') else 9)
    if name in('sunny','clear'): im=body(im)
    elif name in('mostly_sunny','mostly_clear'): im=body(im,y=86,r=43) if day else body(im); im=lens(im,WISP(708,134,.95),CL,L(1.,1.),6)
    elif name in('partly_sunny','partly_cloudy'):
        k=1.04 if name=='partly_cloudy' else .86; im=body(im,x=766,y=78,r=42) if day else body(im,x=772,y=74,r=38); im=blob(im,HEAP(712 if day else 700,128,k),CL,L(.80,.95),8)
    elif name=='mostly_cloudy':
        im=body(im,x=784,y=66,r=38) if day else body(im,x=786,y=66,r=34); im=lens(im,WISP(290,52,1.5),LO,L(.8,1.),9); im=lens(im,WISP(500,104,1.1),LO,L(.8,1.),8); im=blob(im,HEAP(716,128,1.12),CL,L(.80,.95),8)
    elif name=='cloudy':
        im=lens(im,[(250,22,230,34),(400,66,150,22),(170,104,130,26)],LO,L(.72,1.),9); im=lens(im,[(630,26,210,30)],LO,L(.72,1.),9); im=lens(im,WISP(500,118,1.25),LO,L(.8,1.),9); im=blob(im,HEAP(736,122,1.25),CL,L(.66,.95),11)
    elif name=='fog':
        f=L('8C95A8' if day else '7D7E98','FFFFFF')
        for x,y,l,r,a in ((300,92,330,24,.5),(760,140,330,30,.75),(330,206,430,38,.85),(780,268,380,40,.8),(340,340,460,46,.85),(760,420,430,50,.8)): im=lens(im,[(x,y,l,r)],f,a*(1 if light else .66),10)
    elif name in('haze','blowing_dust'):
        f=L('B89C78' if day else '93857A','FFF6E2' if day else 'F0E9DE')
        if name=='haze': im=over(im,c(L('E8B878','FFDFA0') if day else L('CFC6BC','FAF5EC')),blur(pills([(738,94,0,44)]),13)*.75)
        for x,y,l,r,a in ((280,70,300,24,.5),(640,170,360,30,.7),(330,262,420,36,.75),(720,350,420,42,.75),(400,440,460,46,.75)): im=lens(im,[(x,y,l,r)],f,a*(1 if light else .66),10)
        if name=='blowing_dust': drops=fall([8 if dk else 9],36,3,170,900,40,sway=22,strength=80)
    else:
        if kind=='storm':
            A,B=L('9A93B8','F0E9FB'),L('6E6A92','DDD8F0'); im=soft(im,[(700,96,150,60)],L('8A5FC0','C9A0F2'),L(.42,.5),46)
            im=lens(im,[(270,24,260,40),(470,76,170,32)],B,L(.8,1.),10); im=blob(im,HEAP(640,100,1.25),B,L(.72,.9),13); im=blob(im,HEAP(748,122,1.2),A,L(.70,.95),10)
            drops=fall([0,1,1],22,15,50,110,96); hit=lambda k,x,y,at,a: drops.append([k,0,T,[[0,x,y]],[[0,0],[at,0],[at+4,a],[at+9,a*.25],[at+13,a],[at+24,a*.8],[at+44,0],[T,0]]])
            hit(14,480,84,70,75); hit(10 if dk else 12,486,138,70,100); hit(14,770,92,290,85); hit(11 if dk else 13,796,140,290,100)
        else:
            hv='heavy' in name; A=L('A9B7D2' if kind=='rain' and day else CL,'FFFFFF') if dk else 'FFFFFF'; B=LO
            if 'showers' in name: im=body(im,x=782,y=66,r=39) if day else body(im,x=784,y=66,r=35); im=blob(im,HEAP(714,126,1.08),A,L(.80,.95),8)
            else:
                im=lens(im,WISP(290,46,1.4),B,L(.8,1.),9); im=lens(im,WISP(490,98,1.1),B,L(.8,1.),9); im=blob(im,HEAP(732,122,1.25),A,L(.66 if not hv else .52,.95),11)
                if hv: im=blob(im,HEAP(600,112,1.0),B,L(.6,.85),14)
            n={'light_rain':16,'rain_showers':20,'rain':28,'heavy_rain':52,'freezing_rain':18,'light_snow':18,'snow':32,'snow_showers':26,'heavy_snow':58}[name]
            if kind=='snow': drops=fall([3,3,4],n,13,320,40,100,sway=16)
            else: drops=fall([1,2] if hv else [1,1,0],n,7,46,104,100)
            if name=='freezing_rain': drops+=fall([6 if dk else 7],14,10,70,60,100)
    key=('day' if day else 'night')+('light' if light else 'dark')
    return f'{key}/{name}',dict(fill='#'+FILL[kind][i],back=[0,0],**{'from':0,'to':T},drops=drops),(np.clip(im,0,1)*255+.5).astype(np.uint8)


def main():
    for old in [*OUT.glob('*.*'),*OUT.glob('icons/*.png')]: old.unlink()
    (OUT/'icons').mkdir(parents=True,exist_ok=True)
    jobs=[(t,l,n) for l in (False,True) for t,own in (('d',['sunny','mostly_sunny','partly_sunny']),('n',['clear','mostly_clear'])) for n in own+BOTH]
    with ProcessPoolExecutor(6) as p: made=list(p.map(scene,jobs))
    # Weathers that differ only in what falls share a picture.
    files,seen={},{}
    for key,_,im in made:
        name=seen.setdefault(im.tobytes(),key.replace('/','-')+'.jpg')
        if not (OUT/name).exists(): Image.fromarray(im).save(OUT/name,quality=95,subsampling=0,optimize=True)
        files['scenes/'+key.replace('/','-')+'.png']=name
    sheet,at=sprites(); sheet.save(OUT/'sprites.png',optimize=True); files['sprites.png']='sprites.png'
    falls,name={},{}
    for key,v,_ in made:
        if v['drops']: text=json.dumps(v['drops']); v['drops']=name.setdefault(text,key.split('/')[1]+(str(len(name)) if key.split('/')[1] in falls else '')); falls.setdefault(v['drops'],json.loads(text))
    (OUT/'scenes.json').write_text(json.dumps(dict(sprites=at,falls=falls,scenes={k:v for k,v,_ in made}),separators=(',',':')),encoding='utf8')
    for name,where in weather_icons.draw(OUT/'icons').items(): files.update({f'icons/{w}.png':f'icons/{name}.png' for w in where})
    names=sorted(set(files.values())); var=lambda n: re.sub(r'[^A-Z0-9]','_',n.rsplit('.',1)[0].upper())
    rs=['//! The weather card\'s own pictures, made by tools/art/weather_set.py. Don\'t edit.','']
    rs+=[f'const {var(n)}: &[u8] = include_bytes!("../../../../../res/weather/card/{n}");' for n in names]
    rs+=['','/// What each is asked for by (as in a folder of weather_art.py) and its bytes.',f'pub const PICTURES: [(&str, &[u8]); {len(files)}] = [']+[f'    ("{k}", {var(v)}),' for k,v in sorted(files.items())]+['];','pub const SCENES: &[u8] = include_bytes!("../../../../../res/weather/card/scenes.json");','']
    (ROOT/'crates/desktop/src/widgets/weather/set.rs').write_text('\n'.join(rs),encoding='utf8',newline='\n')
    print(len(made),'backgrounds in',len(set(seen.values())),'pictures,',sum(f.stat().st_size for f in OUT.rglob('*') if f.is_file())//1024,'KB in all')


if __name__=='__main__':
    main()
