"""Downloads brand logos listed in logos.txt and normalises them to tiles.

Output: crates/web/assets/brands/<id>.webp, drawn on a white badge by the UI.
Run: python tools/catalog/fetch_logos.py [Brand ...]
"""
import io, re, sys, time, urllib.parse, urllib.request
from pathlib import Path
from PIL import Image, ImageChops

HERE = Path(__file__).parent
OUT = HERE.parent.parent / "crates/web/assets/brands"
W, H, PAD = 192, 120, 8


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


def normalise(raw):
    im = Image.open(io.BytesIO(raw)).convert("RGBA")
    flat = Image.new("RGBA", im.size, "white")
    flat.alpha_composite(im)
    flat = flat.convert("RGB")
    # Trim the margin, whatever colour the corner has.
    corner = flat.getpixel((0, 0))
    box = ImageChops.difference(flat, Image.new("RGB", flat.size, corner)).convert("L").point(lambda v: 255 * (v > 18)).getbbox()
    if not box:
        raise ValueError("blank image")
    if min(corner) > 235:
        flat = flat.crop(box)
    k = min((W - 2 * PAD) / flat.width, (H - 2 * PAD) / flat.height)
    size = max(1, round(flat.width * k)), max(1, round(flat.height * k))
    flat = flat.resize(size, Image.LANCZOS)
    tile = Image.new("RGB", (W, H), "white")
    tile.paste(flat, ((W - size[0]) // 2, (H - size[1]) // 2))
    return tile


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    only = set(sys.argv[1:])
    for line in (HERE / "logos.txt").read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        brand, src = line.split("|", 1)
        dst = OUT / f"{slug(brand)}.webp"
        if (only and brand not in only) or (not only and dst.exists()):
            continue
        try:
            if src.startswith("http"):
                url = "https://t1.gstatic.com/faviconV2?client=SOCIAL&type=FAVICON&fallback_opts=TYPE,SIZE,URL&size=256&url=" + src
            else:
                url = "https://commons.wikimedia.org/wiki/Special:FilePath/" + urllib.parse.quote(src) + "?width=500"
            raw = get(url)
            small = min(Image.open(io.BytesIO(raw)).size)
            normalise(raw).save(dst, quality=88, method=6)
            print(f"{'LOW ' if small < 48 else 'ok  '} {brand} ({small}px)")
        except Exception as e:
            print(f"FAIL {brand}: {e}")
        time.sleep(1.2)


main()
