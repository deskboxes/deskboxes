# A part of a picture of the desktop, as .png: look.py NAME [x y w h]
import os, sys
from PIL import Image
s = os.path.join(os.environ['TEMP'], 'deskboxes-spike')
n = sys.argv[1]
x, y, w, h = map(int, sys.argv[2:6]) if len(sys.argv) > 5 else (0, 0, 860, 660)
Image.open(f'{s}\\{n}.bmp').convert('RGB').crop((x, y, x + w, y + h)).save(f'{s}\\{n}.png')
