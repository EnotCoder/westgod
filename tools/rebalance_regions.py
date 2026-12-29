#!/usr/bin/env python3
"""Repartition map regions so each country's region count follows its area.

Run after tools/prepare_data.py (or on an existing assets/europe.json):

    python3 tools/rebalance_regions.py assets/europe.json \
        assets/scenario_1939.json

The script keeps every region referenced by the 1939 scenario (historical
border transfers, capitals and sea links) intact. The rest of each country is
split into compact, roughly equal-area Voronoi cells, so a country's number of
regions is proportional to its territory instead of the number of its
administrative units.
"""

import argparse
import json
import math
import random
from collections import defaultdict

import shapely
from shapely.geometry import MultiPoint, Point, Polygon
from shapely.ops import unary_union, voronoi_diagram
from shapely.strtree import STRtree

# The map is partitioned into roughly this many regions in total. A country
# gets around `country_area / (total_map_area / TARGET_TOTAL_REGIONS)`
# regions, with smaller countries keeping at least one.
TARGET_TOTAL_REGIONS = 500

# Region names asserted by tests or used by scenario metadata. Keeping these
# original regions untouched preserves named historical locations and the
# 1939 scenario's capital/sea-link lookups.
EXTRA_PRESERVED_NAMES = {
    "Вена",
    "Кахетия",
    "Тегеран",
    "Багдад",
    "Герат",
    "Свердловская область",
}


def ring_area(ring):
    return abs(0.5 * sum(
        a[0] * b[1] - b[0] * a[1] for a, b in zip(ring, ring[1:] + ring[:1])
    ))


def region_area(reg):
    return sum(ring_area(r) for r in reg["polys"])


def ring_to_polygon(ring):
    if len(ring) < 4:
        return None
    p = Polygon(ring)
    if not p.is_valid:
        p = shapely.make_valid(p)
    if p.is_empty:
        return None
    if p.geom_type == "Polygon":
        return p
    parts = [g for g in getattr(p, "geoms", []) if g.geom_type == "Polygon" and not g.is_empty]
    return unary_union(parts) if parts else None


def region_geom(reg):
    parts = []
    for ring in reg["polys"]:
        g = ring_to_polygon(ring)
        if g is not None:
            parts.append(g)
    if not parts:
        return Polygon()
    return unary_union(parts)


def polygon_parts(geom):
    if geom is None or geom.is_empty:
        return []
    if geom.geom_type == "Polygon":
        return [geom]
    if geom.geom_type in ("MultiPolygon", "GeometryCollection"):
        out = []
        for g in geom.geoms:
            out.extend(polygon_parts(g))
        return out
    return []


def clean_geom(geom):
    if geom is None or geom.is_empty:
        return Polygon()
    if not geom.is_valid:
        geom = shapely.make_valid(geom)
    parts = [p for p in polygon_parts(geom) if p.area > 1e-12]
    if not parts:
        return Polygon()
    if len(parts) == 1:
        return parts[0]
    return unary_union(parts)


def sample_points(geom, count, rng):
    if count <= 0:
        return []
    minx, miny, maxx, maxy = geom.bounds
    pts = []
    attempts = 0
    max_attempts = max(10000, count * 2000)
    while len(pts) < count and attempts < max_attempts:
        attempts += 1
        p = Point(rng.uniform(minx, maxx), rng.uniform(miny, maxy))
        if geom.contains(p):
            pts.append(p)
    if len(pts) < count:
        # Fallback for very irregular shapes: scan a grid over the bbox.
        steps = max(2, int(math.sqrt(count * 4)))
        for gy in range(steps + 1):
            for gx in range(steps + 1):
                if len(pts) >= count:
                    break
                x = minx + (maxx - minx) * gx / steps
                y = miny + (maxy - miny) * gy / steps
                p = Point(x, y)
                if geom.contains(p):
                    pts.append(p)
    return pts


def make_cells(geom, k, seed):
    """Partition geom into k compact cells using Lloyd-relaxed Voronoi."""
    geom = clean_geom(geom)
    if k <= 0 or geom.is_empty:
        return []
    if k == 1:
        return [geom]

    rng = random.Random(seed)
    seeds = []
    first = sample_points(geom, 1, rng)
    if not first:
        return [geom]
    seeds.append(first[0])
    while len(seeds) < k:
        # Sample candidates and add the one farthest from existing seeds.
        candidates = sample_points(geom, max(8, k * 2), rng)
        if not candidates:
            break
        seeds.append(max(candidates, key=lambda p: min(p.distance(s) for s in seeds)))
    while len(seeds) < k:
        seeds.append(geom.representative_point())

    cells = []
    for _ in range(18):
        vor = voronoi_diagram(MultiPoint(seeds), envelope=geom.envelope, edges=False)
        cells = []
        for cell in vor.geoms:
            clipped = clean_geom(cell.intersection(geom))
            if not clipped.is_empty:
                cells.append(clipped)
        if len(cells) != k:
            cells.sort(key=lambda g: g.area, reverse=True)
            cells = cells[:k]
        if not cells:
            break
        new_seeds = []
        for cell in cells:
            center = cell.centroid
            if not cell.contains(center):
                center = cell.representative_point()
            new_seeds.append(center)
        seeds = new_seeds
    return cells


def geom_to_polys(geom):
    rings = []
    parts = polygon_parts(geom)
    parts.sort(key=lambda p: (-p.area, p.representative_point().x, p.representative_point().y))
    for poly in parts:
        if poly.area < 1e-11:
            continue
        ring = [[round(float(x), 5), round(float(y), 5)] for x, y in poly.exterior.coords]
        cleaned = []
        for pt in ring:
            if not cleaned or pt != cleaned[-1]:
                cleaned.append(pt)
        if len(cleaned) >= 4 and cleaned[0] == cleaned[-1]:
            rings.append(cleaned)
    return rings


def bbox_of_polys(polys):
    minx = miny = 1e9
    maxx = maxy = -1e9
    for ring in polys:
        for x, y in ring:
            minx = min(minx, x)
            maxx = max(maxx, x)
            miny = min(miny, y)
            maxy = max(maxy, y)
    return [round(minx, 5), round(miny, 5), round(maxx, 5), round(maxy, 5)]


def label_of_polys(polys):
    best = None
    best_area = -1.0
    for ring in polys:
        p = Polygon(ring)
        a = abs(p.area)
        if a > best_area:
            best_area = a
            best = p
    pt = best.representative_point()
    return [round(float(pt.x), 5), round(float(pt.y), 5)]


def value_from_area(area):
    # Same value curve as tools/prepare_data.py. Map units are normalized to
    # height 1; `area * 25_000_000` approximates km^2 on this map.
    km2 = area * 25_000_000.0
    return int(min(9, max(1, round(1 + 2 * math.log(1 + km2 / 20000.0)))))


def collect_lines(geom):
    if geom is None or geom.is_empty:
        return []
    if geom.geom_type == "LineString":
        return [geom]
    if geom.geom_type in ("MultiLineString", "GeometryCollection"):
        out = []
        for g in geom.geoms:
            out.extend(collect_lines(g))
        return out
    return []


def shared_border_lines(ga, gb):
    tol = 1.5e-5
    shared = ga.boundary.intersection(gb.boundary.buffer(tol))
    lines_out = []
    for ln in collect_lines(shared):
        if ln.length < 1e-4:
            continue
        coords = [[round(float(x), 5), round(float(y), 5)] for x, y in ln.coords]
        cleaned = []
        for pt in coords:
            if not cleaned or pt != cleaned[-1]:
                cleaned.append(pt)
        if len(cleaned) >= 2:
            lines_out.append(cleaned)
    return lines_out


def rebalance(data, scenario, target_total=TARGET_TOTAL_REGIONS):
    old_regions = data["regions"]
    countries = data["countries"]

    protected = set(EXTRA_PRESERVED_NAMES)
    for m in scenario.get("overrides", {}).values():
        protected.update(m.keys())
    for pair in scenario.get("extra_sea_links", []):
        protected.update(pair)
    for c in scenario.get("countries", []):
        if c.get("capital_region"):
            protected.add(c["capital_region"])

    old_geoms = [region_geom(r) for r in old_regions]
    old_areas = [region_area(r) for r in old_regions]
    unit = sum(old_areas) / target_total

    by_country = defaultdict(list)
    for rid, reg in enumerate(old_regions):
        by_country[reg["country"]].append(rid)

    new_regions = []
    for cid, _ in enumerate(countries):
        rids = by_country[cid]
        country_area = sum(old_areas[r] for r in rids)
        protected_ids = [r for r in rids if old_regions[r]["name"] in protected]
        free_ids = [r for r in rids if old_regions[r]["name"] not in protected]
        protected_area = sum(old_areas[r] for r in protected_ids)
        free_area = max(0.0, country_area - protected_area)

        # Number of new regions depends on territory area; protected regions
        # stay as fixed historical anchors and the rest is sized by area too.
        if free_ids:
            free_k = max(1, round(free_area / unit))
        else:
            free_k = 0
        if not protected_ids:
            free_k = max(1, round(country_area / unit))

        country_new = [dict(old_regions[rid]) for rid in protected_ids]

        if free_ids and free_k > 0:
            free_geom = clean_geom(unary_union([old_geoms[r] for r in free_ids]))
            cells = make_cells(free_geom, free_k, seed=cid * 1009 + 1939)
            free_names = [old_regions[r]["name"] for r in free_ids]
            cells_info = []
            for cell in cells:
                polys = geom_to_polys(cell)
                if not polys:
                    continue
                cell_geom = unary_union([Polygon(r) for r in polys])
                overlaps = [cell_geom.intersection(old_geoms[r]).area for r in free_ids]
                best = max(range(len(free_ids)), key=lambda i: overlaps[i]) if overlaps else 0
                cells_info.append((cell_geom, polys, free_names[best], cell_geom.area))

            cells_info.sort(key=lambda t: (label_of_polys(t[1])[0], label_of_polys(t[1])[1]))
            used = {r["name"] for r in country_new}
            by_base = defaultdict(list)
            for idx, info in enumerate(cells_info):
                by_base[info[2]].append(idx)
            names = {}
            for base, idxs in by_base.items():
                idxs.sort(key=lambda i: -cells_info[i][3])
                names[idxs[0]] = base
                for n, idx in enumerate(idxs[1:], start=2):
                    names[idx] = f"{base} ({n})"
            for idx, (_cell_geom, polys, _base, _area) in enumerate(cells_info):
                name = names[idx]
                if name in protected:
                    name = f"{name} — карта"
                base_name = name
                suffix = 1
                while name in used:
                    suffix += 1
                    name = f"{base_name} ({suffix})"
                used.add(name)
                country_new.append({
                    "name": name,
                    "value": value_from_area(sum(ring_area(r) for r in polys)),
                    "label": label_of_polys(polys),
                    "bbox": bbox_of_polys(polys),
                    "polys": polys,
                    "country": cid,
                })
        new_regions.extend(country_new)

    new_data = dict(data)
    new_data["regions"] = new_regions

    # Rebuild geometries from the final rounded rings for adjacency/borders.
    geoms = [unary_union([Polygon(r) for r in reg["polys"]]) for reg in new_regions]
    n = len(geoms)
    tree = STRtree(geoms)
    adj_sets = [set() for _ in range(n)]
    # <= 0.03 world units ~ 110 km sea crossing on this projection.
    for i, g in enumerate(geoms):
        for j in tree.query(g, predicate="dwithin", distance=0.03):
            j = int(j)
            if j <= i:
                continue
            adj_sets[i].add(j)
            adj_sets[j].add(i)
    # Isolated islands get linked to the nearest region, preferring their own
    # country, so every region has at least one neighbour.
    for i in range(n):
        if adj_sets[i]:
            continue
        cid = new_regions[i]["country"]
        same = [j for j in range(n) if j != i and new_regions[j]["country"] == cid]
        pool = same or [j for j in range(n) if j != i]
        if pool:
            j = min(pool, key=lambda k: geoms[i].distance(geoms[k]))
            adj_sets[i].add(j)
            adj_sets[j].add(i)
    adj = [sorted(s) for s in adj_sets]

    borders = []
    for i in range(n):
        for j in sorted(adj_sets[i]):
            if j <= i:
                continue
            ga, gb = geoms[i], geoms[j]
            if ga.distance(gb) > 0.004:
                continue
            lines = shared_border_lines(ga, gb)
            if lines:
                borders.append({"a": i, "b": j, "lines": lines})

    new_data["adj"] = adj
    new_data["borders"] = borders
    return new_data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("map", nargs="?", default="assets/europe.json")
    parser.add_argument("scenario", nargs="?", default="assets/scenario_1939.json")
    parser.add_argument("-o", "--output", default=None)
    args = parser.parse_args()
    output = args.output or args.map

    with open(args.map, encoding="utf-8") as f:
        data = json.load(f)
    with open(args.scenario, encoding="utf-8") as f:
        scenario = json.load(f)
    new_data = rebalance(data, scenario)
    with open(output, "w", encoding="utf-8") as f:
        json.dump(new_data, f, ensure_ascii=False, separators=(",", ":"))

    counts = defaultdict(int)
    for r in new_data["regions"]:
        counts[new_data["countries"][r["country"]]["code"]] += 1
    print(
        f"Wrote {output}: {len(new_data['regions'])} regions, "
        f"{len(new_data['borders'])} borders"
    )
    for c in new_data["countries"]:
        print(f"{c['code']:>3} {counts[c['code']]:>4}  {c['name']}")


if __name__ == "__main__":
    main()
