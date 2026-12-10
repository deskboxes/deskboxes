"""The colorful icons (res/settings/icons/NAME.svg, from icons.py) as 128 x 128 PNGs beside them, for
the Welcome hero: Composition's LoadedImageSurface reads bitmaps, not SVG. Drawn by headless Chrome.
Icons with a PNG master in chatgpt/ are built by chatgpt_icons.py.
python tools/art/icon_png.py   (after icons.py)"""
import os
import subprocess
import tempfile

A = os.path.dirname(os.path.abspath(__file__))
O = os.path.normpath(os.path.join(A, '..', '..', 'res', 'settings', 'icons'))
CHROME = r'C:\Program Files\Google\Chrome\Application\chrome.exe'
SIZE = 128

with tempfile.TemporaryDirectory() as tmp:
    for f in sorted(os.listdir(O)):
        if not f.endswith('.svg'):
            continue
        name = f[:-4]
        if os.path.isfile(os.path.join(A, 'chatgpt', name + '.png')):
            continue
        page = os.path.join(tmp, name + '.html')
        src = 'file:///' + os.path.join(O, f).replace('\\', '/')
        with open(page, 'w', encoding='utf-8') as h:
            h.write(f'<!doctype html><html><body style="margin:0;background:transparent">'
                    f'<img src="{src}" style="display:block;width:{SIZE}px;height:{SIZE}px"></body></html>')
        out = os.path.join(O, name + '.png')
        subprocess.run([CHROME, '--headless=new', '--disable-gpu', '--hide-scrollbars', '--allow-file-access-from-files',
                        '--force-device-scale-factor=1', '--default-background-color=00000000', f'--window-size={SIZE},{SIZE}',
                        f'--user-data-dir={os.path.join(tmp, "prof")}', f'--screenshot={out}', 'file:///' + page.replace('\\', '/')],
                       check=True, capture_output=True)
        print(name)
