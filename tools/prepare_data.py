#!/usr/bin/env python3
"""Prepare the Europe and North Africa map for the game.

Reads Natural Earth 1:10m admin-1 states/provinces, dissolves them into
game regions ("oblasts"), projects them with a Lambert conformal conic
projection and writes a compact assets/europe.json used by the Rust binary.
Requires numpy and Shapely 2.1 or newer.

Usage:
    python3 tools/prepare_data.py /path/to/ne_10m_admin_1_states_provinces.geojson \
        /path/to/ne_50m_admin_0_countries.geojson assets/europe.json

Afterwards run tools/rebalance_regions.py assets/europe.json to repartition
regions so each country's region count depends on its territory area.
"""

import json
import math
import sys
from collections import defaultdict

import numpy as np
import shapely
from shapely.geometry import Polygon, box, shape, mapping
from shapely.ops import transform, unary_union
from shapely.strtree import STRtree

# ISO A3 codes of the countries shown on the map.
COUNTRIES = {
    "ALB": ("AL", "Албания"),
    "AND": ("AD", "Андорра"),
    "AUT": ("AT", "Австрия"),
    "BLR": ("BY", "Беларусь"),
    "BEL": ("BE", "Бельгия"),
    "BIH": ("BA", "Босния и Герцеговина"),
    "BGR": ("BG", "Болгария"),
    "HRV": ("HR", "Хорватия"),
    "CZE": ("CZ", "Чехия"),
    "DNK": ("DK", "Дания"),
    "EST": ("EE", "Эстония"),
    "FIN": ("FI", "Финляндия"),
    "FRA": ("FR", "Франция"),
    "DEU": ("DE", "Германия"),
    "GRC": ("GR", "Греция"),
    "HUN": ("HU", "Венгрия"),
    "ISL": ("IS", "Исландия"),
    "IRL": ("IE", "Ирландия"),
    "ITA": ("IT", "Италия"),
    "KOS": ("XK", "Косово"),
    "LVA": ("LV", "Латвия"),
    "LIE": ("LI", "Лихтенштейн"),
    "LTU": ("LT", "Литва"),
    "LUX": ("LU", "Люксембург"),
    "MLT": ("MT", "Мальта"),
    "MDA": ("MD", "Молдова"),
    "MCO": ("MC", "Монако"),
    "MNE": ("ME", "Черногория"),
    "NLD": ("NL", "Нидерланды"),
    "MKD": ("MK", "Северная Македония"),
    "NOR": ("NO", "Норвегия"),
    "POL": ("PL", "Польша"),
    "PRT": ("PT", "Португалия"),
    "ROU": ("RO", "Румыния"),
    "RUS": ("RU", "Россия"),
    "SMR": ("SM", "Сан-Марино"),
    "SRB": ("RS", "Сербия"),
    "SVK": ("SK", "Словакия"),
    "SVN": ("SI", "Словения"),
    "ESP": ("ES", "Испания"),
    "SWE": ("SE", "Швеция"),
    "CHE": ("CH", "Швейцария"),
    "TUR": ("TR", "Турция"),
    "UKR": ("UA", "Украина"),
    "GBR": ("GB", "Великобритания"),
    "CYP": ("CY", "Кипр"),
    "GEO": ("GE", "Грузия"),
    "ARM": ("AM", "Армения"),
    "AZE": ("AZ", "Азербайджан"),
    "KAZ": ("KZ", "Казахстан"),
    "UZB": ("UZ", "Узбекистан"),
    "TKM": ("TM", "Туркменистан"),
    "IRN": ("IR", "Иран"),
    "SYR": ("SY", "Сирия"),
    "LBN": ("LB", "Ливан"),
    "IRQ": ("IQ", "Ирак"),
    "AFG": ("AF", "Афганистан"),
    "MAR": ("MA", "Марокко"),
    "DZA": ("DZ", "Алжир"),
    "TUN": ("TN", "Тунис"),
    "LBY": ("LY", "Ливия"),
    "EGY": ("EG", "Египет"),
}

# Countries whose admin-1 units are too small/fragmented are grouped into
# their higher level statistical region (Natural Earth "region" field).
MERGE_BY_REGION = {"ITA", "GBR", "ESP", "LVA", "SVN", "MKD", "IRL", "KOS", "HUN", "AZE"}

# Microstates are never split into several regions: each is a single region.
SINGLE_REGION = {"AND", "LIE", "LUX", "MCO", "MLT", "SMR", "MDA"}

# Capital cities (Russian name, longitude, latitude).
CAPITALS = {
    "AL": ("Тирана", 19.8187, 41.3275),
    "AD": ("Андорра-ла-Велья", 1.5218, 42.5063),
    "AT": ("Вена", 16.3738, 48.2082),
    "BY": ("Минск", 27.5615, 53.9006),
    "BE": ("Брюссель", 4.3517, 50.8503),
    "BA": ("Сараево", 18.4131, 43.8563),
    "BG": ("София", 23.3219, 42.6977),
    "HR": ("Загреб", 15.9819, 45.8150),
    "CZ": ("Прага", 14.4378, 50.0755),
    "DK": ("Копенгаген", 12.5683, 55.6761),
    "EE": ("Таллин", 24.7536, 59.4370),
    "FI": ("Хельсинки", 24.9384, 60.1699),
    "FR": ("Париж", 2.3522, 48.8566),
    "DE": ("Берлин", 13.4050, 52.5200),
    "GR": ("Афины", 23.7275, 37.9838),
    "HU": ("Будапешт", 19.0402, 47.4979),
    "IS": ("Рейкьявик", -21.9426, 64.1466),
    "IE": ("Дублин", -6.2603, 53.3498),
    "IT": ("Рим", 12.4964, 41.9028),
    "XK": ("Приштина", 21.1655, 42.6629),
    "LV": ("Рига", 24.1052, 56.9496),
    "LI": ("Вадуц", 9.5209, 47.1410),
    "LT": ("Вильнюс", 25.2797, 54.6872),
    "LU": ("Люксембург", 6.1319, 49.6116),
    "MT": ("Валлетта", 14.5146, 35.8989),
    "MD": ("Кишинёв", 28.8638, 47.0105),
    "MC": ("Монако", 7.4246, 43.7384),
    "ME": ("Подгорица", 19.2594, 42.4304),
    "NL": ("Амстердам", 4.9041, 52.3676),
    "MK": ("Скопье", 21.4314, 41.9973),
    "NO": ("Осло", 10.7522, 59.9139),
    "PL": ("Варшава", 21.0122, 52.2297),
    "PT": ("Лиссабон", -9.1393, 38.7223),
    "RO": ("Бухарест", 26.1025, 44.4268),
    "RU": ("Москва", 37.6173, 55.7558),
    "SM": ("Сан-Марино", 12.4578, 43.9424),
    "RS": ("Белград", 20.4573, 44.7872),
    "SK": ("Братислава", 17.1077, 48.1486),
    "SI": ("Любляна", 14.5058, 46.0569),
    "ES": ("Мадрид", -3.7038, 40.4168),
    "SE": ("Стокгольм", 18.0686, 59.3293),
    "CH": ("Берн", 7.4474, 46.9480),
    "TR": ("Анкара", 32.8597, 39.9334),
    "UA": ("Киев", 30.5234, 50.4501),
    "GB": ("Лондон", -0.1276, 51.5072),
    "CY": ("Никосия", 33.3823, 35.1856),
    "GE": ("Тбилиси", 44.8271, 41.7151),
    "AM": ("Ереван", 44.5152, 40.1872),
    "AZ": ("Баку", 49.8671, 40.4093),
    "KZ": ("Астана", 71.4304, 51.1282),
    "UZ": ("Ташкент", 69.2401, 41.2995),
    "TM": ("Ашхабад", 58.3794, 37.9490),
    "IR": ("Тегеран", 51.3890, 35.6892),
    "SY": ("Дамаск", 36.2919, 33.5138),
    "LB": ("Бейрут", 35.5018, 33.8938),
    "IQ": ("Багдад", 44.3661, 33.3152),
    "AF": ("Кабул", 69.1700, 34.5300),
    "MA": ("Рабат", -6.8498, 34.0209),
    "DZ": ("Алжир", 3.0588, 36.7538),
    "TN": ("Тунис", 10.1815, 36.8065),
    "LY": ("Триполи", 13.1913, 32.8872),
    "EG": ("Каир", 31.2357, 30.0444),
}

# Bounding box of the map (Europe, North Africa, the Caucasus, the Middle East
# and western Central Asia).
LON_MIN, LON_MAX = -25.5, 66.0
LAT_MIN, LAT_MAX = 26.0, 71.5

# Lambert conformal conic projection parameters.
LAT1, LAT2, LAT0, LON0 = 40.0, 65.0, 52.0, 12.0
RAD = math.pi / 180.0

# Nice, distinct map colors.
PALETTE = [
    "#e4572e", "#4c9f70", "#f2c14e", "#3d7ea6", "#9c4f96", "#d1495b",
    "#2a9d8f", "#e9963a", "#6a4c93", "#7fb069", "#c8553d", "#5b8e7d",
    "#bc4b51", "#4f6d7a", "#f4a259", "#8a5a44", "#c1666b", "#3a86ff",
    "#ffbe0b", "#8338ec", "#52b788", "#fb5607", "#0096c7", "#d62828",
    "#6d597a", "#b56576", "#457b9d", "#ffb703", "#2d6a4f", "#8d3b72",
]

# Manual label anchors (lon, lat) for countries where automatic placement
# would end up in a weird spot after clipping Russia/Turkey.
LABEL_OVERRIDE = {
    "RUS": (37.6, 55.6),
    "TUR": (32.85, 39.5),
    "NOR": (8.5, 61.3),
    "ISL": (-18.6, 64.9),
    "PRT": (-8.2, 39.6),
    "ESP": (-3.7, 40.2),
    "FRA": (2.4, 46.6),
    "GBR": (-1.6, 52.6),
    "ITA": (12.5, 42.8),
    "GRC": (22.2, 39.3),
    "SWE": (15.5, 62.0),
    "FIN": (26.0, 62.5),
    "UKR": (31.2, 49.2),
    "KAZ": (61.0, 49.5),
    "UZB": (61.0, 42.5),
    "TKM": (58.7, 39.4),
    "IRN": (54.5, 34.8),
    "SYR": (38.8, 35.2),
    "LBN": (35.9, 34.0),
    "IRQ": (43.5, 34.8),
    "AFG": (62.0, 35.0),
    "MAR": (-7.0, 32.0),
    "DZA": (2.5, 31.5),
    "TUN": (9.5, 34.0),
    "LBY": (18.0, 29.5),
    "EGY": (29.0, 30.5),
}


def project_raw(lon, lat):
    """Lambert conformal conic projection, result in arbitrary planar units."""
    p1, p2, p0 = LAT1 * RAD, LAT2 * RAD, LAT0 * RAD
    n = math.log(math.cos(p1) / math.cos(p2)) / math.log(
        math.tan(math.pi / 4 + p2 / 2) / math.tan(math.pi / 4 + p1 / 2)
    )
    f = math.cos(p1) * math.tan(math.pi / 4 + p1 / 2) ** n / n
    rho = f / math.tan(math.pi / 4 + lat * RAD / 2) ** n
    rho0 = f / math.tan(math.pi / 4 + p0 / 2) ** n
    x = rho * math.sin(n * (lon - LON0) * RAD)
    y = rho0 - rho * math.cos(n * (lon - LON0) * RAD)
    # Flip y so it points down (screen-like).
    return x, -y


def to_shape(geom):
    if geom is None:
        return None
    if not geom.is_valid:
        geom = shapely.make_valid(geom)
    return geom


def keep_polygons(geom, min_area_deg2=0.0):
    """Keep only Polygon parts of a geometry (drop lines/points)."""
    geom = to_shape(geom)
    if geom is None or geom.is_empty:
        return None
    polys = []
    if geom.geom_type == "Polygon":
        polys = [geom]
    elif geom.geom_type == "MultiPolygon":
        polys = list(geom.geoms)
    elif geom.geom_type == "GeometryCollection":
        for g in geom.geoms:
            if g.geom_type == "Polygon":
                polys.append(g)
            elif g.geom_type == "MultiPolygon":
                polys.extend(g.geoms)
    polys = [p for p in polys if p.area > min_area_deg2]
    if not polys:
        return None
    if len(polys) == 1:
        return polys[0]
    return unary_union(polys)


def area_km2(geom):
    """Approximate area in square kilometres."""
    def f(lon, lat, z=None):
        return lon * 111.32 * math.cos(lat * RAD), lat * 111.32
    a = transform(f, geom).area
    return abs(a)


def rnd(v):
    return round(float(v), 5)


def main():
    src_admin1, src_admin0, out_path = sys.argv[1], sys.argv[2], sys.argv[3]

    raw = json.load(open(src_admin1, encoding="utf-8"))
    bbox_poly = box(LON_MIN, LAT_MIN, LON_MAX, LAT_MAX)

    # ---- Collect and clip admin-1 features -------------------------------
    groups = defaultdict(list)  # (adm0, group_key) -> list of (name_ru, geom)
    meta = {}  # (adm0, group_key) -> dict of fallback names / region names

    for feat in raw["features"]:
        p = feat["properties"]
        code = p.get("adm0_a3")
        if code not in COUNTRIES:
            continue
        if p.get("name") in ("Ceuta", "Melilla"):
            continue
        geom = shape(feat["geometry"])
        if code == "PRT" and geom.bounds[2] < -20.0:  # Azores
            continue
        if not geom.intersects(bbox_poly):
            continue
        geom = keep_polygons(geom.intersection(bbox_poly), 1e-7)
        if geom is None or geom.is_empty:
            continue

        if code in SINGLE_REGION:
            key = "__single__"
        elif code in MERGE_BY_REGION:
            key = p.get("region") or f"__none__{p.get('adm1_code') or p.get('name')}"
            if key == "Norte, Centro":  # Portugal quirk (not merged anyway)
                key = p.get("name")
        else:
            key = p.get("name")
        groups[(code, key)].append((p.get("name_ru") or p.get("name") or key, geom,
                                     p.get("name") or key, p.get("region")))
        meta.setdefault((code, key), {"regions": set(), "names": []})
        if p.get("region"):
            meta[(code, key)]["regions"].add(p.get("region"))
        meta[(code, key)]["names"].append(p.get("name_ru") or p.get("name") or key)

    # Dissolve each group.
    dissolved = {}
    for k, items in groups.items():
        geom = keep_polygons(unary_union([g for _, g, _, _ in items]), 0.0)
        if geom is None or geom.is_empty:
            continue
        dissolved[k] = geom

    # For merged countries: attach "__none__" fragments to the nearest real group.
    by_country = defaultdict(list)
    for (code, key) in dissolved:
        by_country[code].append(key)
    for code in list(by_country.keys()):
        if code not in MERGE_BY_REGION:
            continue
        real_keys = [k for k in by_country[code] if not str(k).startswith("__none__")]
        if not real_keys:
            continue
        for k in list(by_country[code]):
            if not str(k).startswith("__none__"):
                continue
            geom = dissolved[(code, k)]
            # Find real region with minimal distance (nearest neighbour).
            best = min(real_keys, key=lambda rk: dissolved[(code, rk)].distance(geom))
            dissolved[(code, best)] = keep_polygons(unary_union([dissolved[(code, best)], geom]), 0.0)
            meta[(code, best)]["names"].extend(meta[(code, k)]["names"])
            del dissolved[(code, k)]

    # Build region records (before simplification).
    region_keys = sorted(dissolved.keys(), key=lambda k: (k[0], str(k[1])))
    assertion_ids = set(by_country.keys())

    # Make sure every country has at least one region.
    present_countries = {c for c, _ in region_keys}
    missing = sorted(set(COUNTRIES) - present_countries)
    if missing:
        print("Countries without admin-1 regions:", missing)

    # Region names.
    names = {}
    for k in region_keys:
        code, key = k
        if code in SINGLE_REGION:
            name = COUNTRIES[code][1]
        elif code in MERGE_BY_REGION:
            if str(key).startswith("__none__"):
                name = meta[k]["names"][0]
            else:
                # Prefer a Russian region name if available in Natural Earth props?
                # The merged group gets the English statistical region name; translate
                # a few well-known ones via a lookup, otherwise use the local name.
                name = REGION_RU.get((code, key), str(key))
        else:
            name = meta[k]["names"][0]
        names[k] = name

    # ---- Adjacency (before simplification, with sea crossings) ----------
    # Project to approximate km grid for distance queries.
    def to_km(geom):
        def f(lon, lat, z=None):
            return lon * 111.32 * math.cos(51.0 * RAD), lat * 111.32
        return transform(f, geom)

    km_geoms = [to_km(dissolved[k]) for k in region_keys]
    tree = STRtree(km_geoms)
    adjacent_pairs = set()
    # land/very close <= 2 km, sea crossings <= 110 km
    for i, g in enumerate(km_geoms):
        idx = tree.query(g, predicate="dwithin", distance=110.0)
        for j in idx:
            j = int(j)
            if j <= i:
                continue
            adjacent_pairs.add((i, j))
    for i, code_key in enumerate(region_keys):
        if any(i in pair for pair in adjacent_pairs):
            continue
        code = code_key[0]
        same_country = [
            j for j, candidate in enumerate(region_keys)
            if j != i and candidate[0] == code
        ]
        if same_country:
            j = min(same_country, key=lambda candidate: km_geoms[i].distance(km_geoms[candidate]))
            adjacent_pairs.add((min(i, j), max(i, j)))

    # ---- Project polygons and simplify -----------------------------------
    # Simplify the region coverage as a whole so neighboring regions keep
    # identical shared edges instead of drifting apart.
    simplified = shapely.coverage_simplify(
        [dissolved[k] for k in region_keys],
        tolerance=0.012,
    )
    coverage = simplified
    simplified = []
    for key, geom in zip(region_keys, coverage):
        region = keep_polygons(geom, 0.0008)
        simplified.append(region if region is not None else dissolved[key])

    # Projection bounds over all geometry.
    xs, ys = [], []
    def gather(geom):
        if geom.geom_type == "Polygon":
            polys = [geom]
        else:
            polys = list(geom.geoms)
        for p in polys:
            for ring in [p.exterior, *p.interiors]:
                for lon, lat in ring.coords:
                    x, y = project_raw(lon, lat)
                    xs.append(x); ys.append(y)
    for g in simplified:
        gather(g)
    minx, maxx = min(xs), max(xs)
    miny, maxy = min(ys), max(ys)
    width, height = maxx - minx, maxy - miny
    scale = 1.0 / height
    aspect = width / height

    def proj_fwd(lon, lat):
        x, y = project_raw(lon, lat)
        return (x - minx) * scale, (y - miny) * scale

    def proj_geom(geom):
        # Vectorised version of project_raw() + normalisation for shapely.
        def f(coords):
            lon = coords[:, 0]
            lat = coords[:, 1]
            p1, p2, p0 = LAT1 * RAD, LAT2 * RAD, LAT0 * RAD
            n = math.log(math.cos(p1) / math.cos(p2)) / math.log(
                math.tan(math.pi / 4 + p2 / 2) / math.tan(math.pi / 4 + p1 / 2)
            )
            ff = math.cos(p1) * math.tan(math.pi / 4 + p1 / 2) ** n / n
            rho = ff / np.tan(math.pi / 4 + lat * RAD / 2) ** n
            rho0 = ff / math.tan(math.pi / 4 + p0 / 2) ** n
            x = rho * np.sin(n * (lon - LON0) * RAD)
            y = -(rho0 - rho * np.cos(n * (lon - LON0) * RAD))
            out = np.empty_like(coords)
            out[:, 0] = (x - minx) * scale
            out[:, 1] = (y - miny) * scale
            return out
        return shapely.transform(geom, f)

    regions_out = []
    country_geoms = defaultdict(list)

    for idx, k in enumerate(region_keys):
        code, key = k
        geom = proj_geom(simplified[idx])
        geom_deg = simplified[idx]
        # Polygons -> list of rings (outer only + holes kept as separate rings
        # is fine for filling; holes are rare and small).
        rings = []
        if geom.geom_type == "Polygon":
            polys = [geom]
        else:
            polys = list(geom.geoms)
        bbx0 = bby0 = 1e9
        bbx1 = bby1 = -1e9
        for poly in polys:
            if poly.area < 1e-13:
                continue
            ring = [(rnd(x), rnd(y)) for x, y in poly.exterior.coords]
            if len(ring) < 4:
                continue
            rings.append(ring)
            for x, y in ring:
                bbx0 = min(bbx0, x); bbx1 = max(bbx1, x)
                bby0 = min(bby0, y); bby1 = max(bby1, y)
        if not rings:
            continue
        # Label point: interior point of largest polygon.
        largest = max(polys, key=lambda p: p.area)
        lp = largest.representative_point()
        # Region value from area.
        akm = area_km2(geom_deg)
        value = int(min(9, max(1, round(1 + 2 * math.log(1 + akm / 20000.0)))))

        regions_out.append({
            "code": code,
            "name": names[k],
            "value": value,
            "label": [rnd(lp.x), rnd(lp.y)],
            "bbox": [rnd(bbx0), rnd(bby0), rnd(bbx1), rnd(bby1)],
            "polys": rings,
        })
        country_geoms[code].append(geom_deg)

    # Adjacency lists (indices correspond to regions_out order, which matches
    # region_keys order because no regions were dropped above in practice).
    assert len(regions_out) == len(region_keys), (len(regions_out), len(region_keys))
    adj = [[] for _ in regions_out]
    for i, j in sorted(adjacent_pairs):
        adj[i].append(j)
        adj[j].append(i)

    # ---- Countries -------------------------------------------------------
    codes_present = sorted({r["code"] for r in regions_out})
    code_to_id = {c: i for i, c in enumerate(codes_present)}

    # Country adjacency for coloring (land border only, dist <= 2km).
    country_border = defaultdict(set)
    km_arr = km_geoms
    for i, j in adjacent_pairs:
        ci, cj = region_keys[i][0], region_keys[j][0]
        if ci == cj:
            continue
        # Check if land border (distance small).
        if km_arr[i].distance(km_arr[j]) <= 3.0:
            country_border[ci].add(cj)
            country_border[cj].add(ci)

    # Greedy graph coloring with the palette.
    order = sorted(codes_present, key=lambda c: (-len(country_border[c]), c))
    color_of = {}
    usage = {col: 0 for col in PALETTE}
    for c in order:
        used = {color_of[n] for n in country_border[c] if n in color_of}
        # Prefer rarely used colors, also avoid similar hues to neighbors by
        # trying colors in a pseudo-random rotated order.
        candidates = sorted(PALETTE, key=lambda col: (usage[col], PALETTE.index(col)))
        for col in candidates:
            if col not in used:
                color_of[c] = col
                usage[col] += 1
                break
        if c not in color_of:
            color_of[c] = PALETTE[len(color_of) % len(PALETTE)]

    # Country label positions from admin-0 LABEL_X/LABEL_Y where possible.
    admin0 = json.load(open(src_admin0, encoding="utf-8"))
    label_xy = {}
    for feat in admin0["features"]:
        p = feat["properties"]
        code = p.get("ADM0_A3")
        if code in COUNTRIES:
            lx, ly = p.get("LABEL_X"), p.get("LABEL_Y")
            if lx is not None and ly is not None:
                label_xy[code] = (lx, ly)

    countries_out = []
    for c in codes_present:
        iso2, name_ru = COUNTRIES[c]
        if c in LABEL_OVERRIDE:
            lx, ly = LABEL_OVERRIDE[c]
        elif c in label_xy:
            lx, ly = label_xy[c]
        else:
            # Centroid of all regions (largest polygons).
            g = unary_union(country_geoms[c])
            pt = g.representative_point()
            lx, ly = pt.x, pt.y
            label_xy[c] = None
            proj_xy = proj_fwd(lx, ly)
        if c in LABEL_OVERRIDE or c in label_xy and label_xy[c] is not None:
            proj_xy = proj_fwd(lx, ly)
        cap_name, cap_lon, cap_lat = CAPITALS[iso2]
        cap_xy = proj_fwd(cap_lon, cap_lat)
        countries_out.append({
            "code": iso2,
            "name": name_ru,
            "name_en": c,
            "color": color_of[c],
            "label": [rnd(proj_xy[0]), rnd(proj_xy[1])],
            "capital_name": cap_name,
            "capital_label": [rnd(cap_xy[0]), rnd(cap_xy[1])],
        })

    for r in regions_out:
        r["country"] = code_to_id[r["code"]]
        del r["code"]

    # Make sure every capital marker sits inside its own country (some capitals
    # like Nicosia, Copenhagen and Valletta fall on coasts/buffer zones).
    def point_in_ring(ring, x, y):
        inside = False
        j = len(ring) - 1
        for i in range(len(ring)):
            xi, yi = ring[i]
            xj, yj = ring[j]
            if ((yi > y) != (yj > y)) and (
                x < (xj - xi) * (y - yi) / (yj - yi + 1e-12) + xi
            ):
                inside = not inside
            j = i
        return inside

    def region_at_projected(x, y):
        best = None
        for ri, r in enumerate(regions_out):
            b = r["bbox"]
            if x < b[0] or x > b[2] or y < b[1] or y > b[3]:
                continue
            if any(point_in_ring(p, x, y) for p in r["polys"]):
                area = (b[2] - b[0]) * (b[3] - b[1])
                if best is None or area < best[1]:
                    best = (ri, area)
        return best[0] if best else None

    for ci, co in enumerate(countries_out):
        cl = co["capital_label"]
        ri = region_at_projected(cl[0], cl[1])
        if ri is None or regions_out[ri]["country"] != ci:
            best = None
            for rj, r in enumerate(regions_out):
                if r["country"] != ci:
                    continue
                b = r["bbox"]
                dx = max(b[0] - cl[0], 0.0, cl[0] - b[2])
                dy = max(b[1] - cl[1], 0.0, cl[1] - b[3])
                dist = dx * dx + dy * dy
                if best is None or dist < best[0]:
                    best = (dist, rj)
            if best is not None:
                co["capital_label"] = list(regions_out[best[1]]["label"])

    # ---- Coastline and shared (land) borders -----------------------------
    def lines_of(geom):
        """Extract LineStrings from any geometry."""
        if geom is None or geom.is_empty:
            return []
        if geom.geom_type == "LineString":
            return [geom]
        if geom.geom_type in ("MultiLineString", "GeometryCollection"):
            out = []
            for g in geom.geoms:
                out.extend(lines_of(g))
            return out
        return []

    def filled_boundary(geom):
        """Boundary of the exterior rings actually written to the map data."""
        polys = [geom] if geom.geom_type == "Polygon" else list(geom.geoms)
        return unary_union([poly.exterior for poly in polys])

    def project_lines(geom):
        lines = []
        for ln in lines_of(geom):
            if ln.length < 1e-4:
                continue
            coords = list(ln.coords)
            if len(coords) < 2:
                continue
            pts = []
            for lon, lat in coords:
                x, y = proj_fwd(lon, lat)
                pts.append([rnd(x), rnd(y)])
            lines.append(pts)
        return lines

    all_land = unary_union([
        Polygon(poly.exterior.coords)
        for geom in simplified
        for poly in ([geom] if geom.geom_type == "Polygon" else geom.geoms)
    ])
    coast_lines = project_lines(all_land.boundary)

    borders = []
    for i, j in sorted(adjacent_pairs):
        if km_geoms[i].distance(km_geoms[j]) > 3.0:
            continue  # sea crossing only
        ga, gb = filled_boundary(simplified[i]), filled_boundary(simplified[j])
        shared = ga.intersection(gb)
        if shared.is_empty:
            shared = ga.intersection(gb.buffer(0.004))
        lines = project_lines(shared)
        if lines:
            borders.append({"a": i, "b": j, "lines": lines})

    out = {
        "aspect": round(aspect, 5),
        "regions": regions_out,
        "countries": countries_out,
        "adj": adj,
        "coast": coast_lines,
        "borders": borders,
    }
    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, separators=(",", ":"))
    print(f"Wrote {out_path}: {len(regions_out)} regions, {len(countries_out)} countries, "
          f"{len(coast_lines)} coast lines, {len(borders)} land borders, aspect={aspect:.3f}")
    # Stats
    from collections import Counter
    cnt = Counter(r["country"] for r in regions_out)
    print("Regions per country:", {countries_out[i]["code"]: n for i, n in sorted(cnt.items())})


REGION_RU = {
    ("FRA", "Bretagne"): "Бретань",
    ("FRA", "Normandie"): "Нормандия",
    ("FRA", "Hauts-de-France"): "О-де-Франс",
    ("FRA", "Grand Est"): "Гранд-Эст",
    ("FRA", "Pays de la Loire"): "Пеи-де-ла-Луар",
    ("FRA", "Centre-Val de Loire"): "Центр — Долина Луары",
    ("FRA", "Bourgogne-Franche-Comté"): "Бургундия — Франш-Конте",
    ("FRA", "Nouvelle-Aquitaine"): "Новая Аквитания",
    ("FRA", "Occitanie"): "Окситания",
    ("FRA", "Auvergne-Rhône-Alpes"): "Овернь — Рона — Альпы",
    ("FRA", "Provence-Alpes-Côte-d'Azur"): "Прованс — Альпы — Лазурный Берег",
    ("FRA", "Corse"): "Корсика",
    ("FRA", "Île-de-France"): "Иль-де-Франс",
    ("ITA", "Valle d'Aosta"): "Валле-д’Аоста",
    ("ITA", "Piemonte"): "Пьемонт",
    ("ITA", "Lombardia"): "Ломбардия",
    ("ITA", "Trentino-Alto Adige"): "Трентино — Альто-Адидже",
    ("ITA", "Veneto"): "Венето",
    ("ITA", "Friuli-Venezia Giulia"): "Фриули — Венеция-Джулия",
    ("ITA", "Liguria"): "Лигурия",
    ("ITA", "Emilia-Romagna"): "Эмилия-Романья",
    ("ITA", "Toscana"): "Тоскана",
    ("ITA", "Umbria"): "Умбрия",
    ("ITA", "Marche"): "Марке",
    ("ITA", "Lazio"): "Лацио",
    ("ITA", "Abruzzo"): "Абруццо",
    ("ITA", "Molise"): "Молизе",
    ("ITA", "Campania"): "Кампания",
    ("ITA", "Puglia"): "Апулия",
    ("ITA", "Basilicata"): "Базиликата",
    ("ITA", "Calabria"): "Калабрия",
    ("ITA", "Sicilia"): "Сицилия",
    ("ITA", "Sardegna"): "Сардиния",
    ("ESP", "Galicia"): "Галисия",
    ("ESP", "Asturias"): "Астурия",
    ("ESP", "Cantabria"): "Кантабрия",
    ("ESP", "País Vasco"): "Страна Басков",
    ("ESP", "Foral de Navarra"): "Наварра",
    ("ESP", "La Rioja"): "Ла-Риоха",
    ("ESP", "Aragón"): "Арагон",
    ("ESP", "Cataluña"): "Каталония",
    ("ESP", "Castilla y León"): "Кастилия-Леон",
    ("ESP", "Castilla-La Mancha"): "Кастилия-Ла-Манча",
    ("ESP", "Madrid"): "Мадрид",
    ("ESP", "Extremadura"): "Эстремадура",
    ("ESP", "Valencia"): "Валенсия",
    ("ESP", "Illes Balears"): "Балеарские острова",
    ("ESP", "Andalucía"): "Андалусия",
    ("ESP", "Murcia"): "Мурсия",
    ("GBR", "North East"): "Северо-Восточная Англия",
    ("GBR", "North West"): "Северо-Западная Англия",
    ("GBR", "Yorkshire and The Humber"): "Йоркшир и Хамбер",
    ("GBR", "East Midlands"): "Ист-Мидлендс",
    ("GBR", "West Midlands"): "Уэст-Мидлендс",
    ("GBR", "East of England"): "Восточная Англия",
    ("GBR", "London"): "Лондон",
    ("GBR", "South East"): "Юго-Восточная Англия",
    ("GBR", "South West"): "Юго-Западная Англия",
    ("GBR", "Wales"): "Уэльс",
    ("GBR", "Scotland"): "Шотландия",
    ("GBR", "Northern Ireland"): "Северная Ирландия",
    ("GBR", "West Wales and the Valleys"): "Западный Уэльс и Валлис",
    ("GBR", "East Wales"): "Восточный Уэльс",
    ("GBR", "Southern Scotland"): "Южная Шотландия",
    ("GBR", "Eastern Scotland"): "Восточная Шотландия",
    ("GBR", "Western Scotland"): "Западная Шотландия",
    ("GBR", "North Eastern Scotland"): "Северо-Восточная Шотландия",
    ("GBR", "Highlands and Islands"): "Хайленд и Острова",
    ("HUN", "Central Hungary"): "Центральная Венгрия",
    ("HUN", "Central Transdanubia"): "Центральная Трансданубия",
    ("HUN", "Western Transdanubia"): "Западная Трансданубия",
    ("HUN", "Southern Transdanubia"): "Южная Трансданубия",
    ("HUN", "Northern Hungary"): "Северная Венгрия",
    ("HUN", "Northern Great Plain"): "Северная Великая равнина",
    ("HUN", "Southern Great Plain"): "Южная Великая равнина",
    ("LVA", "Riga"): "Рига",
    ("LVA", "Vidzeme"): "Видземе",
    ("LVA", "Latgale"): "Латгале",
    ("LVA", "Zemgale"): "Земгале",
    ("LVA", "Kurzeme"): "Курземе",
    ("SVN", "Pomurska"): "Помурска",
    ("SVN", "Podravska"): "Подравска",
    ("SVN", "Koroška"): "Корошка",
    ("SVN", "Savinjska"): "Савиньска",
    ("SVN", "Zasavska"): "Засавска",
    ("SVN", "Spodnjeposavska"): "Споднепосавска",
    ("SVN", "Jugovzhodna Slovenija"): "Юго-Восточная Словения",
    ("SVN", "Osrednjeslovenska"): "Центральная Словения",
    ("SVN", "Gorenjska"): "Гореньска",
    ("SVN", "Primorsko-notranjska"): "Приморско-Нотраньска",
    ("SVN", "Goriška"): "Горишка",
    ("SVN", "Obalno-kraška"): "Обално-Крашка",
    ("IRL", "Border"): "Приграничный регион",
    ("IRL", "Dublin"): "Дублин",
    ("IRL", "Mid-East"): "Средний Восток",
    ("IRL", "Midlands"): "Мидлендс",
    ("IRL", "Mid-West"): "Средний Запад",
    ("IRL", "South-East"): "Юго-Восток",
    ("IRL", "South-West"): "Юго-Запад",
    ("IRL", "West"): "Запад",
    ("MLT", "Malta Xlokk"): "Мальта-Xлокк",
    ("MLT", "Malta Majjistral"): "Мальта-Маджистраль",
    ("MLT", "Gozo"): "Гозо",
    ("KOS", "Pristina"): "Приштина",
    ("KOS", "Peć"): "Печ",
    ("KOS", "Prizren"): "Призрен",
    ("KOS", "Đakovica"): "Джаковица",
    ("KOS", "Gnjilane"): "Гнилане",
    ("KOS", "Uroševac"): "Урошевац",
    ("KOS", "Kosovska Mitrovica"): "Косовска-Митровица",
    ("MKD", "Skopje"): "Скопье",
    ("MKD", "Polog"): "Полог",
    ("MKD", "Southwestern"): "Юго-Западный регион",
    ("MKD", "Southeastern"): "Юго-Восточный регион",
    ("MKD", "Vardar"): "Вардарский регион",
    ("MKD", "Pelagonia"): "Пелагонийский регион",
    ("MKD", "Northeastern"): "Северо-Восточный регион",
    ("MKD", "Eastern"): "Восточный регион",
    ("MKD", "Greater Skopje"): "Большое Скопье",
}

REGION_RU.update({
    ("ESP", "Islas Baleares"): "Балеарские острова",
    ("ESP", "Valenciana"): "Валенсия",
    ("GBR", "East"): "Восточный Уэльс",
    ("GBR", "Eastern"): "Восточная Шотландия",
    ("GBR", "Greater London"): "Большой Лондон",
    ("GBR", "North Eastern"): "Северо-Восточная Шотландия",
    ("GBR", "South Western"): "Юго-Западная Шотландия",
    ("GBR", "Yorkshire and the Humber"): "Йоркшир и Хамбер",
    ("HUN", "Great Southern Plain"): "Южная Великая равнина",
    ("ITA", "Apulia"): "Апулия",
    ("ITA", "Sicily"): "Сицилия",
    ("SVN", "Notranjsko-kraška"): "Нотраньско-Крашка",
    ("AZE", "Absheron Economic Region"): "Апшеронский экономический район",
    ("AZE", "Aran Economic Region"): "Аранский экономический район",
    ("AZE", "Daghlig Shirvan Economic Region"): "Горно-Ширванский экономический район",
    ("AZE", "Ganja-Gazakh Economic Region"): "Гянджа-Газахский экономический район",
    ("AZE", "Guba-Khachmaz Economic Region"): "Губа-Хачмазский экономический район",
    ("AZE", "Kalbajar-Lachin Economic Region"): "Кельбаджар-Лачинский экономический район",
    ("AZE", "Lankaran Economic Region"): "Ленкоранский экономический район",
    ("AZE", "Naxçıvan Autonomous Republic"): "Нахчыванская Автономная Республика",
    ("AZE", "Shaki-Zaqatala Economic Region"): "Шеки-Закатальский экономический район",
    ("AZE", "Yukhari Garabakh Economic Region"): "Верхне-Карабахский экономический район",
})


if __name__ == "__main__":
    main()
