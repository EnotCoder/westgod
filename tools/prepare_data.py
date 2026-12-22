#!/usr/bin/env python3
"""Prepare the Europe map for the game.

Reads Natural Earth 1:10m admin-1 states/provinces, dissolves them into
game regions ("oblasts"), projects them with a Lambert conformal conic
projection and writes a compact assets/europe.json used by the Rust binary.

Usage:
    python3 tools/prepare_data.py /path/to/ne_10m_admin_1_states_provinces.geojson \
        /path/to/ne_50m_admin_0_countries.geojson assets/europe.json
"""

import json
import math
import sys
from collections import defaultdict

import numpy as np
import shapely
from shapely.geometry import box, shape, mapping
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
    "VAT": ("VA", "Ватикан"),
    "CYP": ("CY", "Кипр"),
}

# Countries whose admin-1 units are too small/fragmented are grouped into
# their higher level statistical region (Natural Earth "region" field).
MERGE_BY_REGION = {"FRA", "ITA", "GBR", "ESP", "LVA", "SVN", "MLT", "MKD", "IRL", "KOS", "HUN"}

# Bounding box of the map (Europe, including European Russia and Turkey).
LON_MIN, LON_MAX = -25.5, 45.5
LAT_MIN, LAT_MAX = 33.3, 71.5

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

        if code in MERGE_BY_REGION:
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
        if code in MERGE_BY_REGION:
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

    # ---- Project polygons and simplify -----------------------------------
    # Project all raw points with LCC. Simplify in degrees first, so shapes
    # keep a consistent level of detail.
    simplified = []
    for k in region_keys:
        geom = dissolved[k]
        tol = 0.012
        s = keep_polygons(geom.simplify(tol, preserve_topology=True), 0.0008)
        if s is None or s.is_empty:
            s = keep_polygons(geom, 0.0)
        simplified.append(s)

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
        countries_out.append({
            "code": iso2,
            "name": name_ru,
            "name_en": c,
            "color": color_of[c],
            "label": [rnd(proj_xy[0]), rnd(proj_xy[1])],
        })

    for r in regions_out:
        r["country"] = code_to_id[r["code"]]
        del r["code"]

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

    def project_lines(geom, simplify_tol=0.012):
        lines = []
        for ln in lines_of(geom):
            if ln.length < 1e-4:
                continue
            s = ln.simplify(simplify_tol, preserve_topology=False)
            for part in lines_of(s):
                coords = list(part.coords)
                if len(coords) < 2:
                    continue
                pts = []
                for lon, lat in coords:
                    x, y = proj_fwd(lon, lat)
                    pts.append([rnd(x), rnd(y)])
                lines.append(pts)
        return lines

    all_land = unary_union([dissolved[k] for k in region_keys])
    coast_lines = project_lines(all_land.boundary, 0.01)

    borders = []
    for i, j in sorted(adjacent_pairs):
        if km_geoms[i].distance(km_geoms[j]) > 3.0:
            continue  # sea crossing only
        ga, gb = dissolved[region_keys[i]], dissolved[region_keys[j]]
        shared = ga.boundary.intersection(gb.boundary)
        if shared.is_empty:
            shared = ga.boundary.intersection(gb.buffer(0.004))
        lines = project_lines(shared, 0.012)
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
})


if __name__ == "__main__":
    main()
