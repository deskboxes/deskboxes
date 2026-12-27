"""Makes a folder of weather backgrounds and icons for the Weather widget (widgets/weather/art.rs).

    python tools/art/weather_art.py <folder with assets/ and data/> [<where to>]

Reads Lottie backgrounds (assets/lottie/<day or night><dark or light>/*.json), SVG icons (assets/icons,
assets/forecast) and their colors (data/conditions.csv). Headless Chrome draws every icon, drop and
flake once; how each one moves is written down as straight lines between points in time.

Goes to %APPDATA%\\Deskboxes\\weather-art. Artwork that is not ours never goes into git or an installer."""
import csv, json, math, os, subprocess, sys, tempfile
from base64 import b64decode
from pathlib import Path
from PIL import Image

CHROME = r"C:\Program Files\Google\Chrome\Application\chrome.exe"
FROM = Path(sys.argv[1]).resolve()
TO = Path(sys.argv[2]) if len(sys.argv) > 2 else Path(os.environ["APPDATA"]) / "Deskboxes/weather-art"


def shoot(html, w, h, tmp):
    page, shot = tmp / "page.html", tmp / "shot.png"
    page.write_text(html, encoding="utf8")
    shot.unlink(missing_ok=True)
    subprocess.run([CHROME, "--headless=new", "--disable-gpu", "--default-background-color=00000000", "--hide-scrollbars", "--allow-file-access-from-files",
                    "--virtual-time-budget=8000", f"--user-data-dir={tmp / 'chrome'}", f"--window-size={w},{h}", f"--screenshot={shot}", page.as_uri()], check=True, capture_output=True)
    return Image.open(shot).convert("RGBA")


def value(prop, t):
    """A property at frame `t` (a curved path is walked by its length)."""
    k = prop["k"]
    if not prop.get("a"):
        return k if isinstance(k, list) else [k]
    if t <= k[0]["t"]:
        return k[0]["s"]
    for a, b in zip(k, k[1:]):
        if t < b["t"]:
            e, u, v = (t - a["t"]) / (b["t"] - a["t"]), a["s"], b.get("s") or a.get("e")
            to, ti = a.get("to"), a.get("ti")
            if to and (any(to) or any(ti)):
                at = lambda q: [(1 - q) ** 3 * u[i] + 3 * (1 - q) ** 2 * q * (u[i] + to[i]) + 3 * (1 - q) * q * q * (v[i] + ti[i]) + q ** 3 * v[i] for i in range(2)]
                p = [at(i / 60) for i in range(61)]
                run = [0.0]
                for x, y in zip(p, p[1:]):
                    run.append(run[-1] + math.dist(x, y))
                want = e * run[-1]
                i = max(1, next((i for i, r in enumerate(run) if r >= want), 60))
                f = (want - run[i - 1]) / max(run[i] - run[i - 1], 1e-9)
                return [p[i - 1][j] + (p[i][j] - p[i - 1][j]) * f for j in range(2)]
            return [x + (y - x) * e for x, y in zip(u, v)]
    return k[-1].get("s") or k[-2].get("e") or k[-2]["s"]


def lines(f, t0, t1):
    """`f` over time as few points with straight lines between them."""
    pts = [(t, f(t)) for t in range(math.floor(t0), math.ceil(t1) + 1)]
    out, i = [pts[0]], 0
    while i < len(pts) - 1:
        j = i + 1
        while j + 1 < len(pts):
            (a, u), (b, v) = pts[i], pts[j + 1]
            if any(abs(x - (p + (q - p) * (t - a) / (b - a))) > 0.4 for t, w in pts[i + 1:j + 1] for x, p, q in zip(w, u, v)):
                break
            j += 1
        out.append(pts[j])
        i = j
    return [[t, *(round(x, 1) for x in v)] for t, v in out]


def bare(o):
    if isinstance(o, dict):
        return {k: bare(v) for k, v in o.items() if k not in ("nm", "mn", "ix", "cix", "np", "ind")}
    return [bare(x) for x in o] if isinstance(o, list) else o


def moving(shapes):
    """The transform inside a layer that moves, if one does."""
    for s in shapes:
        if s["ty"] == "tr" and (s["p"].get("a") or s["o"].get("a")):
            return s
        if s["ty"] == "gr" and (got := moving(s["it"])):
            return got


def main():
    (TO / "scenes").mkdir(parents=True, exist_ok=True)
    (TO / "icons").mkdir(exist_ok=True)
    fills = {r["asset"].split("lottie/")[1][:-5]: r["fill"] for r in csv.DictReader(open(FROM / "data/conditions.csv", encoding="utf8")) if "lottie/" in r["asset"]}
    sprites, scenes = {}, {}
    for f in sorted((FROM / "assets/lottie").glob("*/*.json")):
        name = f"{f.parent.name}/{f.stem}"
        d = json.load(open(f, encoding="utf8"))
        by, drops, back = {l["ind"]: l for l in d["layers"]}, [], [0, 0]
        for l in reversed(d["layers"]):  # (the last one is at the back)
            ks = l["ks"]
            if l["ty"] == 2:
                (TO / "scenes" / (name.replace("/", "-") + ".png")).write_bytes(b64decode(d["assets"][0]["p"].split(",")[1]))
                back = [ks["p"]["k"][i] - ks["a"]["k"][i] for i in range(2)]
                continue
            l = json.loads(json.dumps(l))
            inner, turn = moving(l["shapes"]), l["ks"]["r"]["k"]
            ip, io = (dict(inner["p"]), dict(inner["o"])) if inner else (None, None)
            if inner:
                # (Drawn at the layer's own middle; how far from it goes into the way.)
                inner["p"], inner["o"] = {"a": 0, "k": ks["a"]["k"][:2]}, {"a": 0, "k": 100}
            up = by[l["parent"]]["ks"] if "parent" in l else None
            if up:
                turn += up["r"]["k"]
            key = json.dumps(bare([l["shapes"], ks["s"], turn, ks["a"], l.get("ef")]), sort_keys=True)
            sprites.setdefault(key, (len(sprites), l, turn))
            s, c, r = ks["s"]["k"], math.cos(math.radians(turn)), math.sin(math.radians(turn))

            def at(t):
                x, y = value(ks["p"], t)[:2]
                if up:
                    a, q = math.radians(up["r"]["k"]), up
                    dx, dy = x - q["a"]["k"][0], y - q["a"]["k"][1]
                    px, py = value(q["p"], t)[:2]
                    x, y = px + dx * math.cos(a) - dy * math.sin(a), py + dx * math.sin(a) + dy * math.cos(a)
                if ip:
                    gx, gy = ((v - ks["a"]["k"][i]) * s[i] / 100 for i, v in enumerate(value(ip, t)[:2]))
                    x, y = x + gx * c - gy * r, y + gx * r + gy * c
                return [x, y]

            t0, t1 = max(l["ip"], d["ip"]), min(l["op"], d["op"])
            if t1 <= t0:
                continue
            drops.append([sprites[key][0], round(t0), round(t1), lines(at, t0, t1), lines(lambda t: [value(ks["o"], t)[0] * (value(io, t)[0] / 100 if io else 1)], t0, t1)])
        scenes[name] = {"fill": fills.get(name, "#2C3A63"), "back": back, "from": round(d["ip"]), "to": round(d["op"]), "drops": drops}
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        tmp = Path(tmp)
        lottie = (FROM / "viewer/lottie.min.js").as_uri()
        todo, rects = sorted(sprites.values(), key=lambda x: x[0]), {}

        def draw(some, cell, cols):
            docs, soft = [], []
            for _, l, turn in some:
                l = {k: v for k, v in l.items() if k != "parent"} | {"ip": 0, "op": 100, "st": 0, "ind": 1}
                l["ks"] = l["ks"] | {"p": {"a": 0, "k": [cell / 2, cell / 2, 0]}, "o": {"a": 0, "k": 100}, "r": {"a": 0, "k": turn}}
                # (The player has no blur: the page does it, as strong as After Effects' is in SVG.)
                b = next((e["ef"][0]["v"]["k"] for e in l.pop("ef", None) or [] if e["ty"] in (5, 29)), 0)
                soft.append(round(b * 0.3 * l["ks"]["s"]["k"][0] / 100, 2))
                docs.append({"v": "5.12.1", "fr": 60, "ip": 0, "op": 100, "w": cell, "h": cell, "ddd": 0, "assets": [], "layers": [l]})
            rows = -(-len(some) // cols)
            html = f"<style>body{{margin:0;display:grid;grid-template-columns:repeat({cols},{cell}px)}}div{{width:{cell}px;height:{cell}px;overflow:hidden}}</style><body></body><script src='{lottie}'></script><script>const soft={soft};for(const [i,d] of {json.dumps(docs)}.entries()){{const e=document.body.appendChild(document.createElement('div'));if(soft[i])e.style.filter=`blur(${{soft[i]}}px)`;lottie.loadAnimation({{container:e,renderer:'svg',loop:false,autoplay:false,animationData:d}}).goToAndStop(0,true)}}</script>"
            sheet = shoot(html, cols * cell, rows * cell, tmp)
            for i, (n, *_) in enumerate(some):
                im = sheet.crop((i % cols * cell, i // cols * cell, (i % cols + 1) * cell, (i // cols + 1) * cell))
                box = im.getchannel("A").point(lambda a: 255 if a > 1 else 0).getbbox()
                if box and (box[0] == 0 or box[1] == 0 or box[2] == cell or box[3] == cell) and cell < 2400:
                    yield n, None
                else:
                    rects[n] = (im.crop(box), box[0] - cell / 2, box[1] - cell / 2) if box else None

        large = []
        for i in range(0, len(todo), 60):
            large += [n for n, _ in draw(todo[i:i + 60], 300, 10)]
        for n in large:
            list(draw([todo[n]], 2400, 1))
        # All on one sheet, tall ones first.
        order = sorted((n for n in rects if rects[n]), key=lambda n: -rects[n][0].height)
        wide = max(2048, max(rects[n][0].width for n in order) + 2)
        x = y = row = 0
        places, spots = {}, []
        for n in order:
            im, ox, oy = rects[n]
            if x + im.width + 1 > wide:
                x, y, row = 0, y + row, 0
            places[n], row = [x, y, im.width, im.height, round(ox, 1), round(oy, 1)], max(row, im.height + 1)
            spots.append((im, x, y))
            x += im.width + 1
        sheet = Image.new("RGBA", (wide, y + row))
        for im, x, y in spots:
            sheet.paste(im, (x, y))
        sheet.save(TO / "sprites.png", optimize=True)
        icons = sorted([*(FROM / "assets/icons").glob("*.svg"), *(FROM / "assets/forecast").glob("*.svg")], key=lambda p: (p.parent.name, p.name))
        imgs = "".join(f"<img src='{p.as_uri()}' style='width:128px;height:128px;object-fit:contain'>" for p in icons)
        sheet = shoot(f"<style>body{{margin:0;display:grid;grid-template-columns:repeat(10,128px);grid-auto-rows:128px}}</style>{imgs}", 1280, -(-len(icons) // 10) * 128, tmp)
        for i, p in enumerate(icons):
            sheet.crop((i % 10 * 128, i // 10 * 128, i % 10 * 128 + 128, i // 10 * 128 + 128)).save(TO / "icons" / ((("feed-" if p.parent.name == "forecast" else "") + p.stem) + ".png"), optimize=True)
    data = {"sprites": [places.get(i, [0, 0, 0, 0, 0, 0]) for i in range(len(sprites))], "scenes": scenes}
    (TO / "scenes.json").write_text(json.dumps(data, separators=(",", ":")))
    print(len(scenes), "backgrounds,", len(sprites), "drops and flakes (", len(large), "large ),", len(icons), "icons,", round(sum(f.stat().st_size for f in TO.rglob("*") if f.is_file()) / 1e6, 1), "MB in", TO)


if __name__ == "__main__":
    main()
