import sys, os
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
OUT=sys.argv[1]
Y='#FCEE0A'; INK='#0D0D12'; PAPER='#F2F2F2'; CY='#00F0FF'
# Mark on a 32-unit grid. Stroke = 4 units.
SHEET='M0 0H24L32 8V32H0Z'
def xpoly(xl,xr,top,bot,w):
    cx=(xl+xr)/2; cy=(top+bot)/2
    t=(cx-xl-w)/(xr-xl-w); ty=top+t*(bot-top)
    rx=xl+w+0.5*(xr-xl-w)
    pts=[(xl,top),(xl+w,top),(cx,ty),(xr-w,top),(xr,top),(rx,cy),(xr,bot),(xr-w,bot),(cx,2*cy-ty),(xl+w,bot),(xl,bot),(2*cx-rx,cy)]
    return 'M'+'L'.join(f'{round(a,3):g} {round(b,3):g}' for a,b in pts)+'Z'
def glyphs(s=3.6):
    top,bot=6,26
    ex0,ex1=5,13.5
    mid=(top+bot)/2
    r=lambda v: f'{round(v,3):g}'
    e=f'M{r(ex0)} {r(top)}H{r(ex1)}V{r(top+s)}H{r(ex0)}Z M{r(ex0)} {r(mid-s/2)}H{r(ex1-2.5)}V{r(mid+s/2)}H{r(ex0)}Z M{r(ex0)} {r(bot-s)}H{r(ex1)}V{r(bot)}H{r(ex0)}Z'
    return e+' '+xpoly(15.5,27,top,bot,s*1.08)
SMALL_SHEET='M0 0H26L32 6V32H0Z'
def small_glyphs():
    e='M4 6H14V10H4Z M4 14H12V18H4Z M4 22H14V26H4Z'
    return e+' '+xpoly(16,28,6,26,4.6)
def mark_small(sheet,ink):
    if ink is None:
        return f'<path fill="{sheet}" fill-rule="evenodd" d="{SMALL_SHEET} {small_glyphs()}"/>'
    return f'<path fill="{sheet}" d="{SMALL_SHEET}"/><path fill="{ink}" d="{small_glyphs()}"/>'
def svg(body,vb='0 0 32 32',w=512,h=None,title='NotepadEX'):
    h=h or w
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vb}" width="{w}" height="{h}" role="img" aria-label="{title}"><title>{title}</title>{body}</svg>\n'
def mark(sheet,ink,s=3.6):
    if ink is None: # knocked out
        return f'<path fill="{sheet}" fill-rule="evenodd" d="{SHEET} {glyphs(s)}"/>'
    return f'<path fill="{sheet}" d="{SHEET}"/><path fill="{ink}" d="{glyphs(s)}"/>'
def w(name,s):
    open(os.path.join(OUT,name),'w').write(s)
w('mark.svg',svg(mark(Y,INK)))
w('mark-ink.svg',svg(mark(INK,None)))
w('mark-paper.svg',svg(mark(PAPER,None)))
w('mark-small.svg',svg(mark_small(Y,INK),w=64))
w('mark-small-ink.svg',svg(mark_small(INK,None),w=64))
w('mark-small-paper.svg',svg(mark_small(PAPER,None),w=64))
# app icon for masked platforms: Void tile, sheet inset
w('app-icon.svg',svg(f'<rect width="48" height="48" fill="{INK}"/><g transform="translate(8 8)">{mark(Y,INK)}</g>',vb='0 0 48 48'))
# wordmark: "Notepad" outlined from JetBrains Mono ExtraBold + mark as the EX
f=TTFont('/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-ExtraBold.ttf')
gs=f.getGlyphSet(); cmap=f.getBestCmap(); upm=f['head'].unitsPerEm
cap=f['OS/2'].sCapHeight
def text_path(t,size_cap,x0,baseline,track=0):
    sc=size_cap/cap; d=[]; x=x0
    for ch in t:
        g=gs[cmap[ord(ch)]]; p=SVGPathPen(gs)
        g.draw(TransformPen(p,(sc,0,0,-sc,x,baseline)))
        d.append(p.getCommands()); x+=g.width*sc+track
    return ' '.join(d),x
def lockup(word,sheet,ink):
    # cap height 20 units, baseline y=26 so caps align with the E and X
    d,x=text_path('Notepad',20,0,26,track=-0.6)
    gap=3
    W=x+gap+32
    body=f'<path fill="{word}" d="{d}"/><g transform="translate({x+gap:.2f} 0)">{mark(sheet,ink)}</g>'
    return svg(body,vb=f'0 0 {W:.2f} 32',w=round(W*8),h=256)
w('lockup-on-dark.svg',lockup(PAPER,Y,INK))
w('lockup-on-light.svg',lockup(INK,Y,INK))
w('lockup-ink.svg',lockup(INK,INK,None))
w('lockup-paper.svg',lockup(PAPER,PAPER,None))

# ---------- book figures ----------
HAZE='#A8A8B8'; DECK='#15151E'; LINE='#2B2B3B'; RED='#FF003C'
os.makedirs(os.path.join(OUT,'figures'),exist_ok=True)
fm=TTFont('/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Medium.ttf')
def text_path_f(font,t,size_cap,x0,baseline,track=0):
    g_s=font.getGlyphSet(); cm=font.getBestCmap(); sc=size_cap/font['OS/2'].sCapHeight; d=[]; x=x0
    for ch in t:
        g=g_s[cm[ord(ch)]]; p=SVGPathPen(g_s); g.draw(TransformPen(p,(sc,0,0,-sc,x,baseline))); d.append(p.getCommands()); x+=g.width*sc+track
    return ' '.join(d),x
def label(t,x,y,fill=HAZE,size=11,anchor='start',weight=500):
    return f'<text x="{x}" y="{y}" fill="{fill}" font-family="\'JetBrains Mono\',ui-monospace,Consolas,monospace" font-size="{size}" font-weight="{weight}" text-anchor="{anchor}">{t}</text>'
# banner 1200x360
d,x=text_path('Notepad',20,0,26,track=-0.6); W=x+3+32
tag,tx=text_path_f(fm,'The notepad, extended.',9,0,0)
sc=5.2; lx=96; ly=92
dots=''.join(f'<rect x="{840+i*24}" y="{48+j*24}" width="2" height="2" fill="{LINE}"/>' for i in range(13) for j in range(12))
banner=(f'<rect width="1200" height="360" fill="{INK}"/>{dots}'
 f'<path fill="{Y}" d="M1056 0H1200V144Z"/><path fill="{CY}" d="M1008 0H1032L1200 168V192Z"/>'
 f'<g transform="translate({lx} {ly}) scale({sc})"><path fill="{PAPER}" d="{d}"/><g transform="translate({x+3:.2f} 0)">{mark(Y,INK)}</g></g>'
 f'<g transform="translate({lx} 304) scale(1.9)"><path fill="{HAZE}" d="{tag}"/></g>')
w('figures/banner.svg',svg(banner,vb='0 0 1200 360',w=1200,h=360,title='NotepadEX. The notepad, extended.'))
# palette
sw=[('Signal Yellow','#FCEE0A',INK,'signal'),('Arc Cyan','#00F0FF',INK,'arc'),('Fault Red','#FF003C',INK,'fault'),('Void','#0D0D12',PAPER,'ground'),('Deck','#15151E',PAPER,'panel'),('Raise','#1F1F2B',PAPER,'raised'),('Line','#2B2B3B',PAPER,'line'),('Haze','#A8A8B8',INK,'muted'),('Paper','#F2F2F2',INK,'ink')]
b=f'<rect width="1200" height="420" fill="{INK}"/>'
# big blocks: yellow 480, cyan 240, red 120, then neutrals
xs=[(0,0,528,260),(528,0,288,260),(816,0,144,260)]
for (n,h,fg,tok),(x0,y0,ww,hh) in zip(sw[:3],xs):
    b+=f'<rect x="{x0+24}" y="{y0+24}" width="{ww-8}" height="{hh-24}" fill="{h}"/>'+label(n,x0+40,hh-44,fg,15,weight=800)+label(h,x0+40,hh-24,fg,12)
nx=984
b+=f'<rect x="{nx}" y="24" width="192" height="236" fill="{PAPER}"/>'+label('Paper',nx+16,216,INK,15,weight=800)+label('#F2F2F2',nx+16,236,INK,12)
for i,(n,h,fg,tok) in enumerate([sw[3],sw[4],sw[5],sw[6],sw[7]]):
    x0=24+i*230.4
    b+=f'<rect x="{x0}" y="284" width="222.4" height="112" fill="{h}" stroke="{LINE}" stroke-width="2"/>'+label(n,x0+16,352,fg,15,weight=800)+label(h,x0+16,372,fg,12)
w('figures/palette.svg',svg(b,vb='0 0 1200 420',w=1200,h=420,title='NotepadEX colour palette'))
# construction: mark at 12x on a grid
S=12; ox=60; oy=40
g=''.join(f'<path d="M{ox+i*S} {oy}V{oy+32*S}M{ox} {oy+i*S}H{ox+32*S}" stroke="{LINE}" stroke-width="{1.5 if i%4==0 else 0.5}"/>' for i in range(33))
c=(f'<rect width="900" height="470" fill="{INK}"/>{g}'
   f'<g transform="translate({ox} {oy}) scale({S})" opacity="0.92">{mark(Y,INK)}</g>'
   f'<path d="M{ox+24*S} {oy}L{ox+32*S} {oy+8*S}" stroke="{CY}" stroke-width="3"/>'
   +label('clip: 8u at 45°',ox+32*S+16,oy+4*S+4,CY,13)
   +f'<path d="M{ox+32*S+8} {oy+6*S}H{ox+32*S+40}M{ox+32*S+8} {oy+26*S}H{ox+32*S+40}" stroke="{CY}" stroke-width="1.5"/>'
   +label('cap height: 20u',ox+32*S+48,oy+16*S+4,CY,13)
   +label('bar weight: 3.6u',ox+32*S+48,oy+16*S+28,CY,13)
   +label('margin: 5u left, right; 6u top, bottom',ox+32*S+48,oy+16*S+52,CY,13)
   +label('sheet: 32u × 32u',ox+32*S+48,oy+16*S+76,CY,13)
   +label('middle bar: 2.5u short',ox+32*S+48,oy+16*S+100,CY,13)
   +label('1 square = 1u. Heavy lines every 4u.',ox,oy+32*S+28,HAZE,13))
w('figures/construction.svg',svg(c,vb='0 0 900 470',w=900,h=470,title='Construction of the NotepadEX mark on a 32 unit grid'))
# clear space
cs=(f'<rect width="900" height="300" fill="{INK}"/>'
    f'<rect x="60" y="50" width="200" height="200" fill="none" stroke="{CY}" stroke-dasharray="4 4"/>'
    f'<g transform="translate(110 100) scale(3.125)">{mark(Y,INK)}</g>'+label('4u',76,154,CY,12)+label('mark: 4u on every side',60,278,HAZE,13))
d2,x2=text_path('Notepad',20,0,26,track=-0.6); W2=x2+35
cs+=(f'<rect x="380" y="70" width="{W2*2.4+96:.0f}" height="{32*2.4+96:.0f}" fill="none" stroke="{CY}" stroke-dasharray="4 4"/>'
     f'<g transform="translate(428 118) scale(2.4)"><path fill="{PAPER}" d="{d2}"/><g transform="translate({x2+3:.2f} 0)">{mark(Y,INK)}</g></g>'
     +label('lockup: 8u on every side',380,278,HAZE,13))
w('figures/clear-space.svg',svg(cs,vb='0 0 900 300',w=900,h=300,title='Clear space around the mark and the lockup'))
# sizes
sz=f'<rect width="900" height="200" fill="{INK}"/>'; x0=60
for px,small in [(128,0),(64,0),(48,0),(32,0),(24,1),(16,1)]:
    m=mark_small(Y,INK) if small else mark(Y,INK)
    sz+=f'<g transform="translate({x0} {150-px}) scale({px/32})">{m}</g>'+label(f'{px}'+(' small cut' if small else ''),x0,176,HAZE,12)
    x0+=px+(70 if small else 48)
w('figures/sizes.svg',svg(sz,vb='0 0 900 200',w=900,h=200,title='The mark from 128 px to 16 px'))
# misuse
mi=f'<rect width="900" height="230" fill="{INK}"/>'
def cross(x,y): return f'<path d="M{x} {y}l14 14m0 -14l-14 14" stroke="{RED}" stroke-width="3"/>'
items=[('Do not stretch it.',f'<g transform="translate(0 16) scale(1.5 1)">{mark(Y,INK)}</g>'),
       ('Do not recolour the sheet.',f'<g transform="translate(8 16)">{mark("#8CC63F",INK)}</g>'),
       ('Do not rotate or slant it.',f'<g transform="translate(26 12) rotate(18 16 16)">{mark(Y,INK)}</g>'),
       ('Do not round the corners.',f'<g transform="translate(8 16)"><rect width="32" height="32" rx="8" fill="{Y}"/><path fill="{INK}" d="{glyphs()}"/></g>')]
for i,(t,g_) in enumerate(items):
    x0=40+i*212
    mi+=f'<rect x="{x0}" y="30" width="196" height="140" fill="{DECK}"/><g transform="translate({x0+26} {30+6}) scale(2.9)">{g_}</g>'+cross(x0+172,40)+label(t,x0,196,HAZE,12)
w('figures/misuse.svg',svg(mi,vb='0 0 900 230',w=900,h=230,title='Four ways not to use the mark'))
# lockup previews on their grounds
def on(bg,inner,Wd,Hd=32,pad=12): return f'<rect width="{Wd+2*pad}" height="{Hd+2*pad}" fill="{bg}"/><g transform="translate({pad} {pad})">{inner}</g>'
def lk(word,sheet,ink): return f'<path fill="{word}" d="{d2}"/><g transform="translate({x2+3:.2f} 0)">{mark(sheet,ink)}</g>'
cells=[(INK,lk(PAPER,Y,INK),'Primary, on dark'),(PAPER,lk(INK,Y,INK),'Primary, on light'),(Y,lk(INK,INK,None),'Ink, on Signal Yellow'),(DECK,lk(PAPER,PAPER,None),'Paper, one colour')]
cw=W2+24; lv=f'<rect width="900" height="410" fill="{INK}"/>'
for i,(bg,inner,t) in enumerate(cells):
    x0=40+(i%2)*430; y0=20+(i//2)*190; s_=2.6
    lv+=f'<g transform="translate({x0} {y0}) scale({s_})">{on(bg,inner,W2)}</g><rect x="{x0}" y="{y0}" width="{cw*s_:.1f}" height="{56*s_:.1f}" fill="none" stroke="{LINE}"/>'+label(t,x0,y0+56*s_+18,HAZE,12)
w('figures/lockups.svg',svg(lv,vb='0 0 900 410',w=900,h=410,title='Lockup colourways'))
