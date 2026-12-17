"""Downloads brand logos listed in logos.txt and cuts them free of their
background.

Output: crates/web/assets/brands/<id>.webp, and dark/<id>.webp for dark
surfaces, where black parts would disappear.
Sources in logos.txt: a file name on Wikimedia Commons, a website (its icon),
or "file:" and the address of a picture. SVG needs playwright; CHROMIUM can
point at a browser.
Run: python tools/catalog/fetch_logos.py [--raw DIR] [Brand ...]
"""
import argparse, base64, io, os, re, time, urllib.parse, urllib.request
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw

HERE = Path(__file__).parent
OUT = HERE.parent.parent / "crates/web/assets/brands"
W, H = 192, 120
# Complete emblems: the white inside is paint, and they stay the same at night.
EMBLEMS = {"fb-mondial", "garelli", "harley-davidson", "haojue", "lambretta", "victory"}


def slug(s):
    return re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")


def get(url):
    for i in range(5):
        try:
            r = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0 (catalog builder)"})
            return urllib.request.urlopen(r, timeout=40).read()
        except Exception as e:
            err = e
            time.sleep(2 + 6 * i if "429" in str(e) else 1)
            if "404" in str(e):
                break
    raise err


def draw_svg(raw):
    """Vector logos are drawn by a browser, on nothing."""
    from playwright.sync_api import sync_playwright
    src = "data:image/svg+xml;base64," + base64.b64encode(raw).decode()
    with sync_playwright() as p:
        b = p.chromium.launch(executable_path=os.environ.get("CHROMIUM"))
        page = b.new_page(viewport={"width": 1000, "height": 700})
        page.set_content(f'<body style="margin:20px"><img src="{src}" style="width:960px;height:640px;object-fit:contain">')
        page.wait_for_timeout(300)
        png = page.screenshot(omit_background=True)
        b.close()
    return png


def cut(im, id):
    """RGBA with everything that is only background made transparent."""
    im = im.convert("RGBA")
    a = np.asarray(im).astype(float)
    seen = a[..., 3] > 120
    if (a[..., 3] < 20).mean() > .015:
        # Some icons come on a white plate with round corners: take it off.
        if seen.mean() < .9 or (a[seen][:, :3].min(-1) > 235).mean() < .6:
            return im
    im = Image.alpha_composite(Image.new("RGBA", im.size, "white"), im)
    a = np.asarray(im).astype(float)
    corners = a[[0, 0, -1, -1], [0, -1, 0, -1]]
    rgb = a[..., :3]
    if corners[:, :3].min() > 235:
        if id in EMBLEMS:
            # Only what is connected to the edge, drawn large for a smooth rim.
            big = im.resize((im.width * 4, im.height * 4), Image.LANCZOS).convert("RGB")
            for p in [(0, 0), (big.width - 1, 0), (0, big.height - 1), (big.width - 1, big.height - 1)]:
                ImageDraw.floodfill(big, p, (255, 0, 255), thresh=60)
            gone = (np.asarray(big) == [255, 0, 255]).all(-1)
            im.putalpha(Image.fromarray(255 - 255 * gone.astype("uint8")).resize(im.size, Image.BOX))
            return im
        # Colour to alpha: what is left when white paper is subtracted.
        alpha = 1 - rgb.min(-1) / 255
        alpha[alpha < .03] = 0
        safe = np.maximum(alpha, .01)[..., None]
        a[..., :3] = np.clip((rgb - 255 * (1 - safe)) / safe, 0, 255)
        a[..., 3] = alpha * 255
        return Image.fromarray(a.astype("uint8"))
    # An icon with its own coloured background stays a badge.
    m = Image.new("L", (im.width * 4, im.height * 4), 0)
    ImageDraw.Draw(m).rounded_rectangle((0, 0, m.width - 1, m.height - 1), m.width * .2, fill=255)
    im.putalpha(m.resize(im.size, Image.LANCZOS))
    return im


def tile(im):
    box = im.getchannel("A").point(lambda v: 255 * (v > 12)).getbbox()
    if not box:
        raise ValueError("blank image")
    im = im.crop(box)
    k = min(W / im.width, H / im.height)
    # Premultiplied, so edges do not pick up the colour of hidden pixels.
    im = im.convert("RGBa").resize((max(1, round(im.width * k)), max(1, round(im.height * k))), Image.LANCZOS).convert("RGBA")
    t = Image.new("RGBA", (W, H))
    t.paste(im, ((W - im.width) // 2, (H - im.height) // 2))
    return t


def day(im):
    """All-white logos are meant for dark pages: make them black."""
    a = np.asarray(im).copy()
    if (a[a[..., 3] > 120][:, :3].min(-1) > 225).mean() > .95:
        a[..., :3] = (21, 25, 28)
    return Image.fromarray(a)


def night(im, id):
    """Lifts parts that would vanish on a dark surface."""
    a = np.asarray(im).astype(float)
    rgb, alpha = a[..., :3], a[..., 3]
    seen = alpha > 120
    lum = rgb @ [.2126, .7152, .0722]
    spread = rgb.max(-1) - rgb.min(-1)
    y, x = np.where(seen)
    full = seen.sum() / ((np.ptp(y) + 1) * (np.ptp(x) + 1))
    white = (seen & (lum > 225)).sum() / seen.sum()
    dark = (seen & (lum < 75)).sum() / seen.sum()
    emblem = white > .12 or full > .75 or id in EMBLEMS
    if dark < .06 or emblem and id != "beta":
        return im
    grey = spread < 60
    flip = grey & (lum < 130)
    rgb[flip] = (240 - lum[flip] * .75)[:, None]
    deep = ~grey & (lum < np.where(rgb[..., 2] > rgb[..., 0], 110, 75))
    # Navy needs more light than red to stand out.
    blue = rgb[..., 2] > rgb[..., 0]
    k = ((np.where(blue, 135, 95) - lum)[deep] / 230)[:, None]
    rgb[deep] += (255 - rgb[deep]) * k
    return Image.fromarray(np.dstack([np.clip(rgb, 0, 255), alpha]).astype("uint8"))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--raw", type=Path, help="keep downloads here and reuse them")
    p.add_argument("brands", nargs="*")
    o = p.parse_args()
    (OUT / "dark").mkdir(parents=True, exist_ok=True)
    if o.raw:
        o.raw.mkdir(parents=True, exist_ok=True)
    for line in (HERE / "logos.txt").read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        brand, src = line.split("|", 1)
        id = slug(brand)
        if o.brands and brand not in o.brands:
            continue
        try:
            kept = o.raw and o.raw / id
            if kept and kept.exists():
                raw = kept.read_bytes()
            else:
                if src.startswith("file:"):
                    url = src[5:]
                elif src.startswith("http"):
                    url = "https://t1.gstatic.com/faviconV2?client=SOCIAL&type=FAVICON&fallback_opts=TYPE,SIZE,URL&size=256&url=" + src
                else:
                    url = "https://commons.wikimedia.org/wiki/Special:FilePath/" + urllib.parse.quote(src) + "?width=500"
                raw = get(url)
                if b"<svg" in raw[:2000]:
                    raw = draw_svg(raw)
                if kept:
                    kept.write_bytes(raw)
                time.sleep(1.2)
            t = tile(cut(Image.open(io.BytesIO(raw)), id))
            day(t).save(OUT / f"{id}.webp", quality=90, method=6)
            night(t, id).save(OUT / "dark" / f"{id}.webp", quality=90, method=6)
            print("ok  ", brand)
        except Exception as e:
            print(f"FAIL {brand}: {e}")


main()
