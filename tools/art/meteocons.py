"""Weather condition icons (res/weather/icons): Meteocons, "fill" style (MIT, Bas Milius).

1. Get the package without running anything from it:
     npm pack @meteocons/svg-static --ignore-scripts   (then untar it)
2. python tools/art/meteocons.py <package>/fill
   Headless Chrome draws the SVGs at 512 px on a transparent page; each is cut out with the
   same margin (their art leaves about a tenth empty on each side, so they stay in proportion
   to each other) and saved at 256 px.
"""

import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image

OUT = Path(__file__).resolve().parent.parent.parent / 'res/weather/icons'
CHROME = r'C:\Program Files\Google\Chrome\Application\chrome.exe'
# Our name -> Meteocons' name, in weather.rs `Icon` order.
MAP = [('clear-day', 'clear-day'), ('clear-night', 'clear-night'), ('mostly-day', 'mostly-clear-day'),
       ('partly-day', 'partly-cloudy-day'), ('partly-night', 'partly-cloudy-night'), ('cloudy', 'cloudy'),
       ('fog', 'fog'), ('showers-day', 'partly-cloudy-day-rain'), ('rain', 'rain'), ('snow', 'snow'),
       ('storm', 'thunderstorms-rain')]
CELL, MARGIN = 512, 52


def main(fill):
    fill = Path(fill).resolve()
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        cells = ''.join(
            f'<img src="{(fill / (src + ".svg")).as_uri()}" style="position:absolute;'
            f'left:{(i % 4) * CELL}px;top:{(i // 4) * CELL}px;width:{CELL}px;height:{CELL}px">'
            for i, (_, src) in enumerate(MAP))
        (tmp / 'grid.html').write_text(f'<html><body style="margin:0;background:transparent">{cells}</body></html>')
        shot = tmp / 'grid.png'
        subprocess.run([CHROME, '--headless=new', '--disable-gpu', '--default-background-color=00000000',
                        '--hide-scrollbars', f'--window-size={4 * CELL},{3 * CELL}', f'--screenshot={shot}',
                        (tmp / 'grid.html').as_uri()], check=True)
        grid = Image.open(shot).convert('RGBA')
        for i, (name, _) in enumerate(MAP):
            x, y = (i % 4) * CELL, (i // 4) * CELL
            cell = grid.crop((x + MARGIN, y + MARGIN, x + CELL - MARGIN, y + CELL - MARGIN))
            cell.resize((256, 256), Image.LANCZOS).save(OUT / f'{name}.png')
            print(name)


if __name__ == '__main__':
    main(sys.argv[1])
