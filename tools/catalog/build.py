"""Merges the three model sources into crates/web/assets/catalog.json.

1. indonesia.txt   curated, with engine size and type; always listed first
2. v1_models.json  worldwide names carried over from MotoTrack v1
3. wikidata.json   motorcycle models on Wikidata (CC0); refresh with --fetch

Output: [{"id","name","logo","models":[[name, cc, type], ...]}], where the
first `local` models of a brand are the curated ones.
"""
import json, re, sys, unicodedata, urllib.parse, urllib.request
from pathlib import Path

HERE = Path(__file__).parent
WEB = HERE.parent.parent / "crates/web/assets"
QUERY = """SELECT ?m ?mLabel ?brandLabel WHERE {
  { ?m wdt:P31 wd:Q23866334 } UNION { ?m wdt:P31 wd:Q34493 } UNION { ?m wdt:P31 wd:Q193234 }
  UNION { ?m wdt:P279 wd:Q34493 } UNION { ?m wdt:P279 wd:Q193234 }
  ?m wdt:P176 ?brand
  SERVICE wikibase:label { bd:serviceParam wikibase:language "en,id,de,fr,it,es". } }"""

# Wikidata manufacturer -> catalogue brand
ALIAS = {
    "Honda": "Honda", "Yamaha Motor Company": "Yamaha", "Suzuki Motor Corporation": "Suzuki",
    "Kawasaki Motors": "Kawasaki", "Kawasaki Heavy Industries": "Kawasaki", "Kawasaki": "Kawasaki",
    "Ducati": "Ducati", "BMW": "BMW", "BMW Motorrad": "BMW", "Moto Guzzi": "Moto Guzzi",
    "Triumph Motorcycles Ltd": "Triumph", "Triumph Engineering": "Triumph", "KTM": "KTM",
    "Birmingham Small Arms Company": "BSA", "BSA motorcycles": "BSA", "Garelli": "Garelli", "Aprilia": "Aprilia",
    "Bimota": "Bimota", "Kwang Yang Motor": "Kymco", "Montesa": "Montesa", "Piaggio": "Piaggio",
    "MV Agusta": "MV Agusta", "Gilera": "Gilera", "Jawa": "Jawa", "Harley-Davidson": "Harley-Davidson",
    "Benelli": "Benelli", "Peugeot Motocycles": "Peugeot", "Cagiva": "Cagiva",
    "Norton Motorcycle Company": "Norton", "Vespa": "Vespa", "Bultaco": "Bultaco", "SYM": "SYM",
    "Malaguti": "Malaguti", "NSU Motorenwerke": "NSU", "MZ Motorrad- und Zweiradwerk": "MZ",
    "Hero MotoCorp": "Hero", "TVS Motor Company": "TVS", "Horex": "Horex", "Laverda": "Laverda",
    "Indian Motorcycle": "Indian", "Bajaj Auto": "Bajaj", "Husqvarna Motorcycles": "Husqvarna",
    "Derbi": "Derbi", "Beta Motor": "Beta", "Royal Enfield": "Royal Enfield",
    "Royal Enfield India": "Royal Enfield", "Simson": "Simson", "Moto Morini": "Moto Morini",
    "Italjet": "Italjet", "KR Motors": "Hyosung", "VinFast": "VinFast", "Buell Motorcycle Company": "Buell",
    "Fantic Motor": "Fantic", "IMZ-Ural": "Ural", "Puch": "Puch", "Steyr-Daimler-Puch": "Puch",
    "Tomos": "Tomos", "Mondial": "FB Mondial", "Minsk motorcycle-bicycle factory": "Minsk",
    "Victory Motorcycles": "Victory", "Gas Gas": "GasGas", "Rieju": "Rieju", "Sherco": "Sherco",
    "Husaberg": "Husaberg", "Zero Motorcycles": "Zero", "CF MOTO": "CFMoto", "Modenas": "Modenas",
    "Lohia Machinery Limited": "LML", "AJP Motos": "AJP", "Keeway Motors": "Keeway",
    "Energica Motor Company": "Energica", "SWM Motorcycles": "SWM", "Zongshen": "Zongshen",
    "Lifan Group": "Lifan", "Innocenti": "Lambretta", "Ariel Motorcycles": "Ariel",
    "Ideal Jawa": "Yezdi", "PGO Scooters": "PGO", "Niu Technologies": "NIU",
}


def slug(s):
    return re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")


def key(s):
    s = unicodedata.normalize("NFKD", s).encode("ascii", "ignore").decode().lower()
    return re.sub(r"[^a-z0-9+]", "", s)


def guess_cc(name):
    """Engine size when the name plainly carries one, else unknown."""
    n = [int(x) for x in re.findall(r"(?<![\d.])(\d{2,4})(?!\d)", name)]
    n = [x for x in n if 49 <= x <= 2500 and not 1900 <= x <= 2035]
    return n[0] if len(n) == 1 else None


def fetch():
    url = "https://query.wikidata.org/sparql?" + urllib.parse.urlencode({"query": QUERY, "format": "json"})
    r = urllib.request.Request(url, headers={"User-Agent": "moto-catalog-builder/1.0"})
    convert(json.load(urllib.request.urlopen(r, timeout=120)))


def convert(raw):
    rows = sorted({(b["brandLabel"]["value"], b["mLabel"]["value"]) for b in raw["results"]["bindings"] if "brandLabel" in b})
    rows = [r for r in rows if r[0] in ALIAS]
    (HERE / "wikidata.json").write_text(json.dumps(rows, ensure_ascii=False, indent=0), encoding="utf-8", newline="\n")


def tidy(brand, name):
    name = re.sub(r"\s*\(.*?\)", "", name).strip()
    for p in (brand, brand + " Motor", "Piaggio Vespa", "Piaggio", "Derbi" if brand == "Derbi" else brand):
        if name.lower().startswith(p.lower() + " "):
            name = name[len(p) + 1:].strip()
    return name


JUNK = re.compile(r"^Q\d+$|motorcycle|motorrad|family|series|prototype|engine|racing team|racer team|scooter$", re.I)


def main():
    if "--fetch" in sys.argv:
        fetch()
    brands, order, cur = {}, [], None

    def add(brand, name, cc, kind):
        if brand not in brands:
            brands[brand] = {}
            order.append(brand)
        k = key(name)
        if k and k not in brands[brand]:
            brands[brand][k] = [name, cc, kind]

    for line in (HERE / "indonesia.txt").read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("@"):
            cur = line[1:]
            continue
        for item in line.split(";"):
            name, cc, kind = item.strip().split("|")
            add(cur, name, int(cc), kind)
    local = {b: len(m) for b, m in brands.items()}

    extra = []
    for b, v in json.loads((HERE / "v1_models.json").read_text(encoding="utf-8")).items():
        extra += [(b, n) for n in v["names"]]
    extra += [(ALIAS[b], n) for b, n in json.loads((HERE / "wikidata.json").read_text(encoding="utf-8"))]
    known = {key(b): b for b in order}
    for b, n in sorted(extra, key=lambda x: (x[0], x[1].lower())):
        b = known.get(key(b)) or known.get(key(b.replace("Motorrad", ""))) or b
        n = tidy(b, n)
        if not n or len(n) > 40 or JUNK.search(n) or any(ord(c) > 0x2E80 for c in n):
            continue
        add(b, n, guess_cc(n), None)

    out = []
    for b in order:
        out.append({
            "id": slug(b), "name": b, "logo": (WEB / f"brands/{slug(b)}.webp").exists(),
            "local": local.get(b, 0), "models": list(brands[b].values()),
        })
    WEB.mkdir(parents=True, exist_ok=True)
    (WEB / "catalog.json").write_text(json.dumps(out, ensure_ascii=False, separators=(",", ":")), encoding="utf-8", newline="\n")
    n = sum(len(b["models"]) for b in out)
    print(f"{len(out)} brands, {n} models, {sum(local.values())} curated, without logo: {[b['name'] for b in out if not b['logo']]}")
    print(", ".join(f"{b['name']} {len(b['models'])}" for b in out))


if __name__ == "__main__":
    main()
