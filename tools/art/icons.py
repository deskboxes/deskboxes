"""Deskboxes' colorful feature icons (Settings' navigation and the Welcome tour): flat shapes with
soft top-left to bottom-right gradients, as Windows' Fluent color icons are drawn. Our own
drawings, one 48 x 48 SVG per feature, written to res/settings/icons/NAME.svg.
Icons with a PNG master in chatgpt/ are kept as-is.
python tools/art/icons.py"""
import os

A = os.path.dirname(os.path.abspath(__file__))
O = os.path.normpath(os.path.join(A, '..', '..', 'res', 'settings', 'icons'))

# Gradients: (light, dark), top-left to bottom-right.
BLUE = ('#5FC8FF', '#1B6FD8')
TEAL = ('#53E0D2', '#0A8C93')
GREEN = ('#8BE28B', '#2B9A4A')
ORANGE = ('#FFC266', '#F0761E')
RED = ('#FF9AA8', '#D9334F')
PURPLE = ('#C6A8FF', '#7146E0')
YELLOW = ('#FFE680', '#F5B21B')
SLATE = ('#C9D3DD', '#6E8091')
PINK = ('#FFA8E0', '#D63AA0')
WHITE = '#FFFFFF'


def svg(name, body, grads):
    defs = ''.join(
        f'<linearGradient id="{name}{i}" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{a}"/>'
        f'<stop offset="1" stop-color="{b}"/></linearGradient>' for i, (a, b) in enumerate(grads))
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48" width="48" height="48"><defs>{defs}</defs>{body}</svg>\n'


def g(name, i):
    return f'url(#{name}{i})'


def hole(n, cx, cy, r):
    """A clip (url(#NAMEh)) that leaves a gap of radius r around a badge at (cx, cy), as Fluent
    icons cut their badges out of what is behind them (the circle wound the other way)."""
    return (f'<defs><clipPath id="{n}h"><path d="M-10 -10H58V58H-10z'
            f'M{cx - r} {cy}a{r} {r} 0 1 0 {2 * r} 0a{r} {r} 0 1 0 {-2 * r} 0z"/></clipPath></defs>')


def rhole(n, x, y, w, h):
    """As hole, for a square badge: a gap shaped as the rectangle x, y, w, h."""
    return (f'<defs><clipPath id="{n}h"><path d="M-10 -10H58V58H-10z'
            f'M{x} {y}V{y + h}H{x + w}V{y}z"/></clipPath></defs>')


ICONS = {}


def icon(grads):
    def wrap(f):
        ICONS[f.__name__] = (f, grads)
        return f
    return wrap


@icon([BLUE, ('#2A86E8', '#124FA8')])
def boxes(n):
    # A box: its title, and four icons in it.
    tiles = ''.join(f'<rect x="{x}" y="{y}" width="9" height="9" rx="2.5" fill="{WHITE}" fill-opacity="0.92"/>' for x in (12, 27) for y in (20, 32))
    return (f'<rect x="4" y="6" width="40" height="38" rx="7" fill="{g(n, 0)}"/>'
            f'<path d="M11 6h26a7 7 0 0 1 7 7v1H4v-1a7 7 0 0 1 7-7z" fill="{g(n, 1)}"/>'
            f'<rect x="15" y="9" width="18" height="2.5" rx="1.25" fill="{WHITE}" fill-opacity="0.85"/>' + tiles)


@icon([('#C9B6FF', '#9474F0'), ('#9C7CF5', '#5530C4')])
def tabs(n):
    # A box with two tabs side by side: the one shown joined to the box, the other apart.
    return (f'<rect x="25" y="7" width="18" height="12" rx="4" fill="{g(n, 0)}"/>'
            f'<path d="M9 4h9a4 4 0 0 1 4 4v10h17a5 5 0 0 1 5 5v16a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5V9a5 5 0 0 1 5-5z" fill="{g(n, 1)}"/>'
            f'<rect x="10" y="27" width="28" height="6" rx="3" fill="{WHITE}" fill-opacity="0.9"/>')


@icon([TEAL, ('#7FE3D9', '#25A69D')])
def rollup(n):
    # A box rolling up into its title.
    return (f'<rect x="8" y="20" width="32" height="24" rx="6" fill="{g(n, 1)}"/>'
            f'<rect x="4" y="4" width="40" height="14" rx="6" fill="{g(n, 0)}"/>'
            f'<path d="M15 38l9-9 9 9" fill="none" stroke="{WHITE}" stroke-width="5.5" stroke-linecap="round" stroke-linejoin="round"/>')


@icon([BLUE, YELLOW])
def rules(n):
    # Things put into their box on their own: a tray, and a bolt over it.
    return (f'<path d="M4 25h11a3 3 0 0 1 3 3 3 3 0 0 0 3 3h6a3 3 0 0 0 3-3 3 3 0 0 1 3-3h11v13a6 6 0 0 1-6 6H10a6 6 0 0 1-6-6z" fill="{g(n, 0)}"/>'
            f'<path d="M27 3L14 20h9l-3 12 14-18h-9z" fill="{g(n, 1)}"/>')


@icon([GREEN, ('#5CCB72', '#1F7F3B')])
def az(n):
    return (f'<rect x="3" y="3" width="42" height="42" rx="9" fill="{g(n, 0)}"/>'
            f'<path d="M8 36l7.5-23 7.5 23M11 28h9" fill="none" stroke="{WHITE}" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/>'
            f'<path d="M27 14h12L27 35h12" fill="none" stroke="{WHITE}" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/>')


@icon([('#8FD3FF', '#6A5CE8'), GREEN, YELLOW])
def blend(n):
    # An icon fading into the wallpaper.
    fade = (f'<defs><linearGradient id="{n}f" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{WHITE}" stop-opacity="0.95"/>'
            f'<stop offset="1" stop-color="{WHITE}" stop-opacity="0.12"/></linearGradient></defs>')
    return (fade + f'<rect x="4" y="6" width="40" height="36" rx="7" fill="{g(n, 0)}"/>'
            f'<circle cx="35" cy="15" r="4" fill="{g(n, 2)}"/>'
            f'<path d="M4 33c7-7 13-8 19-4s12 2 21-4v10a7 7 0 0 1-7 7H11a7 7 0 0 1-7-7z" fill="{g(n, 1)}"/>'
            f'<rect x="11" y="13" width="17" height="17" rx="4.5" fill="url(#{n}f)"/>')


@icon([YELLOW, ('#FFD45C', '#E89A0C'), BLUE])
def folder(n):
    # A folder shown as a box.
    return (f'<path d="M3 11a5 5 0 0 1 5-5h9l5 5h17a5 5 0 0 1 5 5v2H3z" fill="{g(n, 1)}"/>'
            f'<rect x="3" y="14" width="42" height="28" rx="5" fill="{g(n, 0)}"/>'
            f'<rect x="22" y="22" width="23" height="23" rx="5.5" fill="{g(n, 2)}"/>'
            f'<path d="M27.5 22h12a5.5 5.5 0 0 1 5.5 5.5V30H22v-2.5a5.5 5.5 0 0 1 5.5-5.5z" fill="#1B5FC0"/>')


@icon([SLATE, BLUE])
def above(n):
    # A box in front of a window.
    return (f'<rect x="3" y="4" width="32" height="27" rx="5" fill="{g(n, 0)}"/>'
            f'<path d="M8 4h22a5 5 0 0 1 5 5v3H3V9a5 5 0 0 1 5-5z" fill="#5D6E80"/>'
            f'<rect x="15" y="17" width="30" height="27" rx="6" fill="{g(n, 1)}"/>'
            f'<path d="M30 24l-7 7M30 24l7 7M30 24v13" fill="none" stroke="{WHITE}" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>')


@icon([PURPLE, ('#6E4BD8', '#3F2296')])
def hide(n):
    # An eye, struck through.
    return (f'<path d="M2 24c5-9.5 12.5-15 22-15s17 5.5 22 15c-5 9.5-12.5 15-22 15S7 33.5 2 24z" fill="{g(n, 0)}"/>'
            f'<circle cx="24" cy="24" r="7.5" fill="{WHITE}"/>'
            f'<path d="M8 41L40 7" stroke="{g(n, 1)}" stroke-width="6" stroke-linecap="round"/>')


@icon([TEAL, GREEN])
def saved(n):
    # A layout kept: its boxes, and a check.
    return (hole(n, 34, 34, 13.5) + f'<g clip-path="url(#{n}h)"><rect x="3" y="4" width="38" height="34" rx="6" fill="{g(n, 0)}"/>'
            f'<rect x="9" y="10" width="12" height="22" rx="2.5" fill="{WHITE}" fill-opacity="0.92"/><rect x="24" y="10" width="11" height="10" rx="2.5" fill="{WHITE}" fill-opacity="0.7"/></g>'
            f'<circle cx="34" cy="34" r="11" fill="{g(n, 1)}"/>'
            f'<path d="M28.5 34.5l4 4 7-7.5" fill="none" stroke="{WHITE}" stroke-width="4" stroke-linecap="round" stroke-linejoin="round"/>')


@icon([('#BFE4FF', '#7AB2F2'), BLUE])
def pages(n):
    # Desktop pages side by side, and which one is shown.
    return (f'<rect x="15" y="3" width="29" height="34" rx="6" fill="{g(n, 0)}"/>'
            f'<rect x="4" y="9" width="29" height="36" rx="6" fill="{g(n, 1)}"/>'
            f'<circle cx="14" cy="36" r="3.2" fill="{WHITE}"/><circle cx="23" cy="36" r="3.2" fill="{WHITE}" fill-opacity="0.45"/>')


@icon([BLUE, ('#A9B8C8', '#56687C')])
def search(n):
    return (f'<path d="M29 29l12 12" stroke="{g(n, 1)}" stroke-width="7" stroke-linecap="round"/>'
            f'<circle cx="20" cy="20" r="15" fill="{g(n, 0)}"/>'
            f'<circle cx="20" cy="20" r="9.5" fill="{WHITE}" fill-opacity="0.9"/>'
            f'<path d="M15 17a6 6 0 0 1 5-4" fill="none" stroke="{BLUE[0]}" stroke-width="2.5" stroke-linecap="round"/>')


@icon([SLATE, ORANGE])
def locks(n):
    return (f'<path d="M14 21v-6a10 10 0 0 1 20 0v6" fill="none" stroke="{g(n, 0)}" stroke-width="5"/>'
            f'<rect x="7" y="20" width="34" height="24" rx="6" fill="{g(n, 1)}"/>'
            f'<circle cx="24" cy="30" r="3.5" fill="{WHITE}"/><rect x="22.5" y="31" width="3" height="7" rx="1.5" fill="{WHITE}"/>')


@icon([GREEN])
def privacy(n):
    return (f'<path d="M24 3l17 6v13c0 11-7 19-17 23C14 41 7 33 7 22V9z" fill="{g(n, 0)}"/>'
            f'<rect x="14" y="18" width="20" height="4" rx="2" fill="{WHITE}" fill-opacity="0.95"/>'
            f'<rect x="14" y="26" width="13" height="4" rx="2" fill="{WHITE}" fill-opacity="0.7"/>')


@icon([('#FFFFFF', '#D9CFF5'), PINK])
def look(n):
    # A box whose title bar is given a style.
    return (f'<rect x="3.75" y="5.75" width="40.5" height="36.5" rx="6.5" fill="{g(n, 0)}" stroke="#A99AD8" stroke-width="1.5"/>'
            f'<path d="M10 5h28a7 7 0 0 1 7 7v7H3v-7a7 7 0 0 1 7-7z" fill="{g(n, 1)}"/>'
            f'<rect x="10" y="26" width="11" height="11" rx="2.5" fill="#B9A8E6"/><rect x="25" y="26" width="11" height="11" rx="2.5" fill="#B9A8E6"/>')


@icon([ORANGE])
def colors(n):
    return (f'<path d="M24 4C12 4 4 12 4 23s8 20 18 20c4 0 5-3 3-6-2-3 0-6 4-6h6c5 0 9-4 9-9C44 12 35 4 24 4z" fill="{g(n, 0)}"/>'
            f'<circle cx="14" cy="22" r="3.6" fill="#E0475E"/><circle cx="19" cy="13" r="3.6" fill="#FFE066"/>'
            f'<circle cx="29" cy="12" r="3.6" fill="#4FC3F7"/><circle cx="36" cy="20" r="3.6" fill="#7BE08A"/>')


@icon([SLATE])
def icons(n):
    # A desktop icon in one color: its picture and its name under it.
    tint = (f'<defs><linearGradient id="{n}t" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#FFB86B"/>'
            f'<stop offset="0.5" stop-color="#F45BA6"/><stop offset="1" stop-color="#7B4BE6"/></linearGradient></defs>')
    return (tint + f'<rect x="9" y="4" width="30" height="30" rx="8" fill="url(#{n}t)"/>'
            f'<path d="M17 13h9l5 5v9a2 2 0 0 1-2 2H17a2 2 0 0 1-2-2V15a2 2 0 0 1 2-2z" fill="{WHITE}" fill-opacity="0.95"/>'
            f'<path d="M26 13v3a2 2 0 0 0 2 2h3z" fill="{WHITE}" fill-opacity="0.6"/>'
            f'<rect x="8" y="38" width="32" height="5" rx="2.5" fill="{g(n, 0)}"/>')


@icon([('#D6EBFF', '#A9D0F7'), BLUE])
def select(n):
    # An icon picked out, and the pointer on it.
    return (f'<rect x="4" y="4" width="30" height="30" rx="7" fill="{g(n, 0)}" stroke="{BLUE[1]}" stroke-width="3"/>'
            f'<rect x="11" y="11" width="16" height="16" rx="4" fill="{g(n, 1)}"/>'
            f'<path d="M26 23v21l5.5-5 3.6 7.6 4.4-2-3.6-7.5 7.5-.5z" fill="{WHITE}" stroke="#1F2A36" stroke-width="2.4" stroke-linejoin="round"/>')


@icon([('#FFFFFF', '#D3DCE7'), BLUE])
def menus(n):
    # A right-click menu, a row of it pointed at.
    return (f'<rect x="5.75" y="3.75" width="36.5" height="40.5" rx="6.5" fill="{g(n, 0)}" stroke="#9AA9BA" stroke-width="1.5"/>'
            f'<rect x="11" y="9" width="22" height="5" rx="2.5" fill="#7D8EA2"/>'
            f'<rect x="8" y="18" width="32" height="12" rx="4" fill="{g(n, 1)}"/>'
            f'<rect x="13" y="21.5" width="18" height="5" rx="2.5" fill="{WHITE}"/>'
            f'<rect x="11" y="34" width="26" height="5" rx="2.5" fill="#7D8EA2"/>')


@icon([('#FAFDFF', '#BACFFF'), ('#37D6FF', '#174BEA'), ('#BC67FF', '#5C20DC')])
def window(n):
    # A window with two color sliders. Keep the thumbs distinct at navigation size.
    return (f'<rect x="2" y="5" width="44" height="38" rx="7" fill="{g(n, 0)}" stroke="#7196D2" stroke-width="1"/>'
            f'<path d="M9 5h30a7 7 0 0 1 7 7v3H2v-3a7 7 0 0 1 7-7z" fill="{g(n, 1)}"/>'
            f'<rect x="7" y="8.5" width="12" height="3" rx="1.5" fill="{WHITE}"/>'
            f'<path d="M10 23H38M10 34H38" stroke="#748CC1" stroke-width="3.5" stroke-linecap="round"/>'
            f'<circle cx="18" cy="23" r="5" fill="{g(n, 1)}"/>'
            f'<circle cx="31" cy="34" r="5" fill="{g(n, 2)}"/>')


@icon([YELLOW, ORANGE])
def touches(n):
    star = lambda cx, cy, r: (f'M{cx} {cy - r}C{cx + r * .18} {cy - r * .18} {cx + r * .18} {cy - r * .18} {cx + r} {cy}'
                              f'C{cx + r * .18} {cy + r * .18} {cx + r * .18} {cy + r * .18} {cx} {cy + r}'
                              f'C{cx - r * .18} {cy + r * .18} {cx - r * .18} {cy + r * .18} {cx - r} {cy}'
                              f'C{cx - r * .18} {cy - r * .18} {cx - r * .18} {cy - r * .18} {cx} {cy - r}z')
    return (f'<path d="{star(20, 26, 17)}" fill="{g(n, 0)}"/><path d="{star(37, 11, 8)}" fill="{g(n, 1)}"/>'
            f'<path d="{star(38, 36, 5)}" fill="{g(n, 0)}"/>')


@icon([PURPLE, YELLOW, BLUE])
def widgets(n):
    # A clock, the weather and a note: three widgets.
    return (f'<rect x="3" y="3" width="24" height="24" rx="7" fill="{g(n, 0)}"/>'
            f'<path d="M15 9v7l5 3" fill="none" stroke="{WHITE}" stroke-width="4.5" stroke-linecap="round" stroke-linejoin="round"/>'
            f'<rect x="30" y="3" width="15" height="24" rx="6" fill="{g(n, 1)}"/>'
            f'<rect x="3" y="30" width="42" height="15" rx="6" fill="{g(n, 2)}"/>')








@icon([('#6FD0FF', '#6A4FE0')])
def sidebar(n):
    # The widget sidebar: a tall strip, its widgets stacked in it.
    return (f'<rect x="11" y="2" width="26" height="44" rx="8" fill="{g(n, 0)}"/>'
            f'<rect x="16" y="8" width="16" height="15" rx="4" fill="{WHITE}"/>'
            f'<rect x="16" y="26" width="16" height="15" rx="4" fill="{WHITE}" fill-opacity="0.85"/>')


@icon([BLUE, YELLOW, PINK])
def lookgroup(n):
    # Color swatches fanned out.
    card = lambda i, a: (f'<g transform="rotate({a} 13 39)"><rect x="6" y="5" width="14" height="38" rx="4.5" fill="{g(n, i)}"/>'
                         f'<circle cx="13" cy="37" r="2.2" fill="{WHITE}" fill-opacity="0.9"/></g>')
    return card(0, 0) + card(1, 28) + card(2, 56)


@icon([ORANGE, ('#FFD08A', '#F59A3A')])
def organize(n):
    # Everything in its place: a set of drawers.
    return (f'<rect x="4" y="3" width="40" height="42" rx="7" fill="{g(n, 0)}"/>'
            f'<rect x="8" y="7" width="32" height="15" rx="4" fill="{g(n, 1)}"/>'
            f'<rect x="8" y="26" width="32" height="15" rx="4" fill="{g(n, 1)}"/>'
            f'<rect x="17" y="12.5" width="14" height="4.5" rx="2.25" fill="#B3530F"/>'
            f'<rect x="17" y="31.5" width="14" height="4.5" rx="2.25" fill="#B3530F"/>')


@icon([('#6FD0FF', '#6A4FE0'), SLATE])
def desktop(n):
    # The desktop: a screen and its stand.
    return (f'<path d="M19 36h10l2 6h-14z" fill="{g(n, 1)}"/>'
            f'<rect x="13" y="40" width="22" height="5" rx="2.5" fill="{g(n, 1)}"/>'
            f'<rect x="2" y="5" width="44" height="31" rx="6" fill="#3A4656"/>'
            f'<rect x="5" y="8" width="38" height="25" rx="3.5" fill="{g(n, 0)}"/>'
            f'<rect x="9" y="12" width="12" height="9" rx="2" fill="{WHITE}" fill-opacity="0.9"/>')

os.makedirs(O, exist_ok=True)
for name, (f, grads) in ICONS.items():
    if os.path.isfile(os.path.join(A, 'chatgpt', name + '.png')):
        continue
    with open(os.path.join(O, name + '.svg'), 'w', encoding='utf-8', newline='\n') as fh:
        fh.write(svg(name, f(name), grads))
print(len(ICONS), 'icons in', O)
