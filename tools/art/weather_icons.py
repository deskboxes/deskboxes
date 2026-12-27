"""The weather card's own forecast icons (weather_set.py draws them): glass clouds, big drops, a chunky moon.

Drawn here from circles and curves in a square of 64; nothing is traced or taken from another app."""
import itertools,subprocess,tempfile
from pathlib import Path
from PIL import Image

CHROME=r'C:\Program Files\Google\Chrome\Application\chrome.exe'
def rad(i,cx,cy,r,*st): return f'<radialGradient id="{i}" cx="{cx}" cy="{cy}" r="{r}">'+''.join(f'<stop offset="{o}" stop-color="{c}"/>' for o,c in st)+'</radialGradient>'
def lin(i,x1,y1,x2,y2,*st,user=False): return f'<linearGradient id="{i}" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}"'+(' gradientUnits="userSpaceOnUse"' if user else '')+'>'+''.join(f'<stop offset="{o}" stop-color="{c}"'+(f' stop-opacity="{a}"' if a<1 else '')+'/>' for o,c,a in [(*s,1)[:3] for s in st])+'</linearGradient>'
# Light in the middle, its body, toward the edge, the edge, the thin line around.
TONES=dict(b=('#E4EFFC','#C6D9F1','#9FBEEE','#6793E0','#9DC0F3'),g=('#7E9AB4','#6B89A6','#8AA5BE','#B4C8DA','#C6D6E4'),f=('#C9CED6','#B4BBC6','#A2ABBA','#8D99AD','#C3CAD6'))
DEFS=lin('su',.12,0,.88,1,(0,'#F6C431'),(.5,'#F79A1E'),(1,'#F0650F'))+lin('mo',.3,0,.6,1,(0,'#DDA548'),(.42,'#F3B62B'),(1,'#F0700F'))+lin('dr',.2,0,.7,1,(0,'#69B4FF'),(.55,'#2B86FF'),(1,'#0A62F5'))+lin('bo',.6,0,.4,1,(0,'#FFC928'),(.5,'#F79A17'),(1,'#E8640C'))+lin('fl',0,-9,0,9,(0,'#1F78F0'),(1,'#38A0F0'),user=True)+rad('pe',.35,.3,.8,(0,'#E4F1FF'),(.5,'#6DB2FF'),(1,'#1F78F5'))
DEFS+=lin('wi',6,0,58,0,(0,'#7E9BD0'),(1,'#B9CFF2'),user=True)+lin('ba',0,0,1,0,(0,'#8EA3C8'),(1,'#C3D0E4'))+lin('du',0,0,1,0,(0,'#D08F38'),(1,'#EFCB88'))
for k,(hot,body_,near,edge,_) in TONES.items():
    DEFS+=rad('c'+k,.5,.86,.88,(0,body_),(.52,body_),(.78,near),(1,edge))                       # the crown
    DEFS+=rad('l'+k,.80,.86,.98,(0,body_),(.56,body_),(.80,near),(1,edge))+f'<radialGradient id="h{k}"><stop offset="0" stop-color="{hot}"/><stop offset=".35" stop-color="{hot}" stop-opacity=".75"/><stop offset="1" stop-color="{hot}" stop-opacity="0"/></radialGradient>'             # the shoulder left, where the light is
    DEFS+=rad('r'+k,.20,.90,.98,(0,body_),(.55,body_),(.80,near),(1,edge))
    DEFS+=lin('v'+k,0,38,0,48.6,(0,near,0),(.35,near,.12),(.72,near,.75),(1,edge,1),user=True)   # the underside
LOBES=((34.4,28,16),(16.6,36.8,11.8),(49.6,36.6,12))
SHAPE=''.join(f'<circle cx="{x}" cy="{y}" r="{r}"/>' for x,y,r in LOBES)+'<rect x="17.2" y="34" width="32" height="14.6"/>'
COUNT=itertools.count()
def cloud(x,y,k,t='b'):
    i=f'cloud{next(COUNT)}'; lobe=lambda n,f: '<circle cx="{}" cy="{}" r="{}" fill="url(#{})"/>'.format(*LOBES[n],f+t)
    return (f'<g transform="translate({x} {y}) scale({k})"><g stroke="{TONES[t][4]}" stroke-width=".55" fill="none">{SHAPE}</g><clipPath id="{i}">{SHAPE}</clipPath><g clip-path="url(#{i})"><rect x="3" y="9" width="60" height="42" fill="{TONES[t][1]}"/>'
            +lobe(0,'c')+lobe(2,'r')+lobe(1,'l')+f'<ellipse cx="19" cy="41.5" rx="17" ry="8.5" fill="url(#h{t})"/><rect x="3" y="37" width="60" height="13" fill="url(#v{t})"/></g></g>')
def sun(x,y,r): return f'<circle cx="{x}" cy="{y}" r="{r}" fill="url(#su)"/>'
def moon(x,y,r,turn=0): # A chunky crescent open to the upper left, its tips round.
    return f'<g transform="translate({x} {y}) rotate({turn}) scale({r/10})"><path fill="url(#mo)" stroke="url(#mo)" stroke-width="1.1" stroke-linejoin="round" d="M2.6 -8.7 A9.2 9.2 0 1 1 -9 1.2 A8 8 0 0 0 2.6 -8.7 Z"/></g>'
def drop(x,y,k=1): return f'<path fill="url(#dr)" transform="translate({x} {y}) rotate(14) scale({k})" d="M0 -9.6 C.9 -9.6 1.5 -9 2.1 -8 C4.2 -4.6 6.2 -1.4 6.2 2.2 A6.2 6.2 0 0 1 -6.2 2.2 C-6.2 -1.4 -4.2 -4.6 -2.1 -8 C-1.5 -9 -.9 -9.6 0 -9.6 Z"/>'
def flake(x,y,k=1): return f'<g transform="translate({x} {y}) scale({k})" stroke="url(#fl)" stroke-width="2.05" stroke-linecap="round" stroke-linejoin="round" fill="none">'+''.join(f'<g transform="rotate({r})"><path d="M0.01 0 L-.01 -9.6 M-2.3 -8.7 L0 -6.5 L2.3 -8.7"/></g>' for r in range(0,360,60))+'</g>'
def pellet(x,y,k=1): return f'<circle cx="{x}" cy="{y}" r="{4.6*k}" fill="url(#pe)"/>'
def bolt(x,y,k=1): return f'<path fill="url(#bo)" stroke="url(#bo)" stroke-width="2" stroke-linejoin="round" transform="translate({x} {y}) scale({k})" d="M4.5 -15 L-9 3 L-1.6 3 L-5.5 16 L9.5 -3.6 L1.6 -3.6 L6.6 -15 Z"/>'
def bars(ys,f='ba',w=4.8): return ''.join(f'<rect x="{a}" y="{y-w/2}" width="{b-a}" height="{w}" rx="{w/2}" fill="url(#{f})"/>' for y,a,b in ys)
P=dict(d=drop,f=flake,p=pellet)
def falls(what,y,at=None,k=1.):
    n=len(what); at=at or {1:[34],2:[19,46] if 'f' in what else [22,43],3:[13,32,51] if 'f' in what else [15,33,50]}[n]; return ''.join(P[w](x,y-(5 if n==3 and i==1 else 0)+(1.5 if n==2 and i else 0),k*{1:1.32,2:1.14,3:1.}[n]*(1.02-.1*(n==3) if w=='f' else 1)) for i,(x,w) in enumerate(zip(at,what)))
def alone(what,t='b'): return cloud(-3.6,-9,1.08,t)+falls(what,49)
def body(day,x,y,r,turn=0): return sun(x,y,r) if day else moon(x-1,y,r*1.08,turn)
def small(day,what,t='b'): # showers: the sun or moon behind, a smaller cloud low in front
    return body(day,24,23.5,20.5)+cloud(4.6,2.4,.94,t)+falls(what,51.6,{1:[41],2:[25,50] if 'f' in what else [29,49]}[len(what)],.82)
def partly(day,k):
    if k==1: return body(day,30,30,25.5)+cloud(21.8,19,.66)
    if k==2: return body(day,40.5,24,21.5,-42)+cloud(-3.2,14.6,.92)
    return body(day,46,17.5,15,-48)+cloud(-3.8,8.8,1.08)
A={}
def put(names,s):
    for n in names.split(): A[n]=s
put('SunnyDayV3',sun(32,32,26)); put('ClearNightV3',moon(32,31,28))
for d,x,day in (('D','Day',True),('N','Night',False)):
    put({'D':'MostlySunnyDay Fair','N':'MostlyClearNight'}[d],partly(day,1)); put({'D':'D200PartlySunnyV2 PartlyCloudyDayV3','N':'PartlyCloudyNightV2'}[d],partly(day,2)); put(f'MostlyCloudy{x}V2 feed-MostlyCloudy{x}',partly(day,3))
    put(f'{d}210LightRainShowersV2 {d}310LightRainShowersV2 LightRainShower{x} feed-{d}310LightRainShowersV2',small(day,'d')); put(f'RainShowers{x}V2',small(day,'dd'))
    put(f'{d}211LightRainSnowShowersV2 {d}211LightRainSowShowersV2 {d}221RainSnowShowersV2 {d}311LightRainSnowShowersV2 {d}321RainSnowShowersV2 feed-{d}311LightRainSnowShowersV2',small(day,'df'))
    put(f'{d}212LightSnowShowersV2 LightSnowShowers{x}',small(day,'f')); put(f'SnowShowers{x}V2 {d}222SnowShowersV2 {d}322SnowShowersV2',small(day,'ff')); put(f'Hail{x}V2',small(day,'pp'))
    put(f'{d}240TstormsV2 {d}340TstormsV2',body(day,25,24,20)+cloud(4.6,2,.94,'g')+bolt(38,43.4,1.1))
put('CloudyV3 feed-AAehyQC',cloud(-3.6,-.6,1.08)); put('LightRainV3 feed-LightRainV3 LightRainV2',alone('d')); put('HeavyDrizzle',alone('dd')); put('ModerateRainV2',alone('ddd'))
put('LightSnowV2',alone('f')); put('Snow N422SnowV2',alone('ff')); put('HeavySnowV2',alone('fff')); put('RainSnowV2 RainSnowShowersNightV2',alone('df')); put('FreezingRainV2',alone('dp')); put('IcePelletsV2 IcePellets',alone('pp')); put('BlowingHailV2',alone('ppp','g'))
put('Thunderstorm ThunderstormsV2',cloud(-3.6,-9,1.08,'g')+bolt(33,42.6,1.2)); put('FogV2',cloud(-3.6,-10.4,1.07,'f')+bars(((48.4,5,42),(57.4,16,58))))
put('Haze HazySmokeV2',sun(32,24,18)+bars(((47,8,46),(56.4,18,57)),'du')); put('Hazy-Night HazeSmokeNightV2_106',moon(32,22,19)+bars(((47,8,46),(56.4,18,57)))); put('Dust1',bars(((17,10,46),(27,20,58),(37,6,48),(47,16,54)),'du',5.4))
WIND='<g fill="none" stroke="url(#wi)" stroke-width="5.4" stroke-linecap="round"><path d="M7 28 H36 A8.2 8.2 0 1 0 28.6 16.4"/><path d="M13 38.5 H49 A7.4 7.4 0 1 1 42.6 49.4"/></g>'
put('WindyV2',WIND); put('BlowingSnowV2',WIND+flake(17,52,.86)+flake(52,20,.8))

# What we call each, by the first symbol it stands for (art.rs `icon_file` asks by symbol).
OWN=dict(SunnyDayV3='sun',ClearNightV3='moon',MostlySunnyDay='sun-little-cloud',MostlyClearNight='moon-little-cloud',D200PartlySunnyV2='sun-cloud',PartlyCloudyNightV2='moon-cloud',MostlyCloudyDayV2='sun-much-cloud',MostlyCloudyNightV2='moon-much-cloud',
    D210LightRainShowersV2='drizzle-day',N210LightRainShowersV2='drizzle-night',RainShowersDayV2='rain-day',RainShowersNightV2='rain-night',D211LightRainSnowShowersV2='sleet-day',N211LightRainSnowShowersV2='sleet-night',D212LightSnowShowersV2='flurry-day',N212LightSnowShowersV2='flurry-night',
    SnowShowersDayV2='snow-day',SnowShowersNightV2='snow-night',HailDayV2='hail-day',HailNightV2='hail-night',D240TstormsV2='storm-day',N240TstormsV2='storm-night',CloudyV3='cloud',LightRainV3='drizzle',HeavyDrizzle='rain',ModerateRainV2='rain-heavy',LightSnowV2='flurry',Snow='snow',HeavySnowV2='snow-heavy',
    RainSnowV2='sleet',FreezingRainV2='freezing-rain',IcePelletsV2='pellets',BlowingHailV2='hail',Thunderstorm='storm',FogV2='fog',Haze='haze-day',Dust1='dust',WindyV2='wind',BlowingSnowV2='wind-snow')
OWN['Hazy-Night']='haze-night'


def draw(to):
    """Every icon once, 128 pixels large, by headless Chrome; which symbols each stands for."""
    kinds={}
    for symbol,svg in A.items(): kinds.setdefault(svg,[]).append(symbol)
    n=9; rows=-(-len(kinds)//n); page=f'<body style="margin:0"><svg width="0" height="0" style="position:absolute"><defs>{DEFS}</defs></svg>'
    for i,svg in enumerate(kinds): page+=f'<svg style="position:absolute;left:{i%n*256}px;top:{i//n*256}px" width="256" height="256" viewBox="0 0 64 64">{svg}</svg>'
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        t=Path(t); (t/'page.html').write_text(page,encoding='utf8')
        subprocess.run([CHROME,'--headless=new','--disable-gpu','--default-background-color=00000000','--hide-scrollbars',f'--user-data-dir={t/"chrome"}',f'--window-size={n*256},{rows*256}',f'--screenshot={t/"shot.png"}',(t/'page.html').as_uri()],check=True,capture_output=True)
        shot=Image.open(t/'shot.png').convert('RGBA'); shot.load()
    out={}
    for i,symbols in enumerate(kinds.values()):
        name=next(OWN[x] for x in symbols if x in OWN); assert name not in out,name
        shot.crop((i%n*256,i//n*256,i%n*256+256,i//n*256+256)).resize((128,128),Image.LANCZOS).save(to/f'{name}.png',optimize=True); out[name]=symbols
    return out
