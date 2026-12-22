use std::collections::BTreeMap;

use crate::data::{MapData, load_map, parse_hex, NEW_COLORS};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Info,
    War,
    Peace,
    Capture,
    NewCountry,
    Death,
}

pub struct GameEvent {
    pub day: u32,
    pub kind: EventKind,
    pub text: String,
}

#[derive(Clone)]
pub struct Country {
    pub name: String,
    pub color: [u8; 3],
    pub army: f64,
    pub capital: Option<usize>,
    pub alive: bool,
}

#[derive(Clone)]
pub struct Front {
    pub from: usize,
    pub target: usize,
    pub progress: f32,
}

pub struct War {
    pub a: usize,
    pub b: usize,
    /// `a` attacks `b`.
    pub front_a: Option<Front>,
    /// `b` attacks `a`.
    pub front_b: Option<Front>,
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    pub fn f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f32()
    }
}

pub struct Game {
    pub data: MapData,
    pub owner: Vec<Option<usize>>,
    pub owned: Vec<Vec<usize>>,
    pub countries: Vec<Country>,
    pub wars: BTreeMap<(usize, usize), War>,
    pub day: u32,
    pub events: Vec<GameEvent>,
    pub rng: Rng,
    pub next_country_num: u32,
    pub ai_wars: bool,
    pub map_version: u64,
    pub pending_captures: Vec<(usize, [u8; 3])>,
}

impl Game {
    pub fn new(seed: u64) -> Self {
        let data = load_map();
        let n = data.countries.len();
        let owner: Vec<Option<usize>> = data.regions.iter().map(|r| Some(r.country)).collect();
        let mut owned = vec![Vec::new(); n];
        for (rid, o) in owner.iter().enumerate() {
            if let Some(cid) = o {
                owned[*cid].push(rid);
            }
        }
        let mut countries: Vec<Country> = data
            .countries
            .iter()
            .enumerate()
            .map(|(cid, cd)| Country {
                name: cd.name.clone(),
                color: parse_hex(&cd.color),
                army: 0.0,
                capital: owned[cid]
                    .iter()
                    .copied()
                    .max_by_key(|&rid| data.regions[rid].value),
                alive: true,
            })
            .collect();
        let mut game = Game {
            data,
            owner,
            owned,
            countries: Vec::new(),
            wars: BTreeMap::new(),
            day: 0,
            events: Vec::new(),
            rng: Rng::new(seed),
            next_country_num: 1,
            ai_wars: false,
            map_version: 1,
            pending_captures: Vec::new(),
        };
        for cid in 0..n {
            let mx = game.max_army(cid);
            countries[cid].army = mx * 0.65;
        }
        game.countries = countries;
        game.log(
            EventKind::Info,
            "Мир сотворён. Вы — бог Европы: объявляйте войны, даруйте земли и создавайте государства."
                .to_string(),
        );
        game
    }

    pub fn reset(&mut self) {
        let ai = self.ai_wars;
        let seed = self.rng.next_u64();
        *self = Game::new(seed);
        self.ai_wars = ai;
    }

    pub fn log(&mut self, kind: EventKind, text: String) {
        self.events.push(GameEvent {
            day: self.day,
            kind,
            text,
        });
        if self.events.len() > 120 {
            self.events.drain(0..40);
        }
    }

    pub fn alive(&self, cid: usize) -> bool {
        self.countries
            .get(cid)
            .map_or(false, |c| c.alive && !self.owned[cid].is_empty())
    }

    pub fn region_count(&self, cid: usize) -> usize {
        self.owned.get(cid).map_or(0, |v| v.len())
    }

    pub fn total_value(&self, cid: usize) -> f64 {
        self.owned
            .get(cid)
            .map_or(0.0, |v| {
                v.iter()
                    .map(|&rid| self.data.regions[rid].value as f64)
                    .sum()
            })
    }

    pub fn max_army(&self, cid: usize) -> f64 {
        30.0 + self.total_value(cid) * 5.0
    }

    pub fn is_at_war(&self, a: usize, b: usize) -> bool {
        if a == b {
            return false;
        }
        self.wars.contains_key(&(a.min(b), a.max(b)))
    }

    pub fn declare_war(&mut self, a: usize, b: usize) -> bool {
        if a == b || !self.alive(a) || !self.alive(b) {
            return false;
        }
        let key = (a.min(b), a.max(b));
        if self.wars.contains_key(&key) {
            return false;
        }
        self.wars.insert(
            key,
            War {
                a: key.0,
                b: key.1,
                front_a: None,
                front_b: None,
            },
        );
        let (na, nb) = (
            self.countries[key.0].name.clone(),
            self.countries[key.1].name.clone(),
        );
        self.log(
            EventKind::War,
            format!("Война: {} против {}", na, nb),
        );
        true
    }

    pub fn make_peace(&mut self, a: usize, b: usize) -> bool {
        let key = (a.min(b), a.max(b));
        if self.wars.remove(&key).is_none() {
            return false;
        }
        let na = self.countries[key.0].name.clone();
        let nb = self.countries[key.1].name.clone();
        self.log(
            EventKind::Peace,
            format!("Мир: {} и {} сложили оружие", na, nb),
        );
        true
    }

    /// Low-level ownership change. Keeps `owner`, `owned` and capitals in sync.
    fn transfer_region_raw(&mut self, rid: usize, new_owner: Option<usize>) -> Option<usize> {
        let old = self.owner[rid];
        if old == new_owner {
            return old;
        }
        if let Some(o) = old {
            if let Some(pos) = self.owned[o].iter().position(|&x| x == rid) {
                self.owned[o].remove(pos);
            }
        }
        self.owner[rid] = new_owner;
        if let Some(n) = new_owner {
            self.owned[n].push(rid);
            if self.countries[n].capital.is_none() {
                self.countries[n].capital = Some(rid);
            }
        }
        if let Some(o) = old {
            if self.countries[o].capital == Some(rid) {
                self.countries[o].capital = self.owned[o]
                    .iter()
                    .copied()
                    .max_by_key(|&r| self.data.regions[r].value);
            }
        }
        self.map_version = self.map_version.wrapping_add(1);
        old
    }

    fn handle_loss(&mut self, old: usize) {
        if !self.owned[old].is_empty() {
            self.countries[old].alive = true;
            return;
        }
        if self.countries[old].alive {
            self.countries[old].alive = false;
            self.countries[old].army = 0.0;
            self.countries[old].capital = None;
            let name = self.countries[old].name.clone();
            self.log(
                EventKind::Death,
                format!("Государство {} исчезло с карты", name),
            );
            self.wars.retain(|&(a, b), _| a != old && b != old);
        }
    }

    fn revive_if_needed(&mut self, cid: usize) {
        if self.countries[cid].alive {
            return;
        }
        self.countries[cid].alive = true;
        if self.countries[cid].capital.is_none() {
            self.countries[cid].capital = self.owned[cid].first().copied();
        }
        let min_army = self.max_army(cid) * 0.4;
        if self.countries[cid].army < min_army {
            self.countries[cid].army = min_army;
        }
        let name = self.countries[cid].name.clone();
        self.log(
            EventKind::NewCountry,
            format!("Государство {} возрождено", name),
        );
    }

    /// God power: give a region to another country.
    pub fn assign_region(&mut self, rid: usize, target: usize) -> bool {
        if target >= self.countries.len() || self.owner[rid] == Some(target) {
            return false;
        }
        let old_name = self.owner[rid].map(|o| self.countries[o].name.clone());
        let region_name = self.data.regions[rid].name.clone();
        let target_name = self.countries[target].name.clone();
        let old = self.transfer_region_raw(rid, Some(target));
        if let Some(o) = old {
            self.handle_loss(o);
        }
        self.revive_if_needed(target);
        match old_name {
            Some(on) => self.log(
                EventKind::Info,
                format!("{} получает область {} (от {})", target_name, region_name, on),
            ),
            None => self.log(
                EventKind::Info,
                format!("{} получает область {}", target_name, region_name),
            ),
        }
        true
    }

    fn pick_new_color(&self, rid: usize) -> [u8; 3] {
        let mut forbidden: Vec<[u8; 3]> = Vec::new();
        for &nb in &self.data.adj[rid] {
            if let Some(o) = self.owner[nb] {
                if self.countries[o].alive {
                    forbidden.push(self.countries[o].color);
                }
            }
        }
        let start = (self.next_country_num as usize * 7) % NEW_COLORS.len();
        for k in 0..NEW_COLORS.len() {
            let col = parse_hex(NEW_COLORS[(start + k) % NEW_COLORS.len()]);
            if !forbidden.contains(&col) {
                return col;
            }
        }
        parse_hex(NEW_COLORS[start])
    }

    /// God power: turn a region into a brand new independent state.
    pub fn new_country_from_region(&mut self, rid: usize) -> Option<usize> {
        let cid = self.countries.len();
        let num = self.next_country_num;
        self.next_country_num += 1;
        let color = self.pick_new_color(rid);
        self.countries.push(Country {
            name: format!("Новая страна {}", num),
            color,
            army: 0.0,
            capital: Some(rid),
            alive: true,
        });
        self.owned.push(Vec::new());
        let old = self.transfer_region_raw(rid, Some(cid));
        self.countries[cid].army = self.max_army(cid) * 0.55;
        if let Some(o) = old {
            self.handle_loss(o);
        }
        let name = self.countries[cid].name.clone();
        let region_name = self.data.regions[rid].name.clone();
        self.log(
            EventKind::NewCountry,
            format!("Провозглашено новое государство: {} (область {})", name, region_name),
        );
        Some(cid)
    }

    pub fn grant_army(&mut self, cid: usize, delta: f64) {
        if let Some(c) = self.countries.get_mut(cid) {
            if c.alive {
                c.army = (c.army + delta).max(0.0);
            }
        }
    }

    pub fn rename_country(&mut self, cid: usize, new_name: &str) -> bool {
        let new_name = new_name.trim();
        if new_name.is_empty() || cid >= self.countries.len() {
            return false;
        }
        if self.countries[cid].name == new_name {
            return false;
        }
        let old = std::mem::replace(&mut self.countries[cid].name, new_name.to_string());
        self.log(
            EventKind::Info,
            format!("{} теперь называется {}", old, new_name),
        );
        true
    }

    fn front_candidates(&self, att: usize, def: usize) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for &rid in &self.owned[def] {
            for &nb in &self.data.adj[rid] {
                if self.owner[nb] == Some(att) {
                    out.push((nb, rid));
                }
            }
        }
        out
    }

    fn attack_step(&mut self, war: &mut War, att: usize, def: usize, is_a: bool) {
        if !self.countries[att].alive || !self.countries[def].alive {
            return;
        }
        let side = if is_a {
            &mut war.front_a
        } else {
            &mut war.front_b
        };
        let mut front = match side.take() {
            Some(f) => Some(f),
            None => None,
        };
        // Validate the existing front.
        if let Some(f) = front.as_mut() {
            if self.owner[f.target] == Some(def) {
                if let Some(&nf) = self.data.adj[f.target]
                    .iter()
                    .find(|&&nb| self.owner[nb] == Some(att))
                {
                    f.from = nf;
                } else {
                    front = None;
                }
            } else {
                front = None;
            }
        }
        if front.is_none() {
            let cands = self.front_candidates(att, def);
            if cands.is_empty() {
                *side = None;
                return;
            }
            let idx = (self.rng.next_u64() as usize) % cands.len();
            let (from, target) = cands[idx];
            front = Some(Front {
                from,
                target,
                progress: 0.0,
            });
        }
        let mut front = front.unwrap();

        let att_army = self.countries[att].army;
        if att_army <= 0.5 {
            *side = Some(front);
            return;
        }
        // The current war was temporarily removed from the map by `tick_day`,
        // so add 1 to the number of conflicts each country is fighting.
        let wars_att = self
            .wars
            .keys()
            .filter(|(x, y)| *x == att || *y == att)
            .count() as f64
            + 1.0;
        let wars_def = self
            .wars
            .keys()
            .filter(|(x, y)| *x == def || *y == def)
            .count() as f64
            + 1.0;
        let def_army = self.countries[def].army;
        let r1 = self.rng.range(0.85, 1.15) as f64;
        let r2 = self.rng.range(0.85, 1.15) as f64;
        let target_bonus = self.data.regions[front.target].value as f64 * 2.0;
        let eff_att = att_army / wars_att.sqrt() * r1;
        let eff_def = (def_army / wars_def.sqrt() * 1.15 + target_bonus) * r2 + 2.0;
        let ratio = eff_att / (eff_att + eff_def);

        let inc = ((ratio - 0.22).max(0.012)) * 0.62;
        front.progress += inc as f32;

        // Attrition: the weaker side bleeds more.
        let base = eff_att.min(eff_def) * 0.035 * self.rng.range(0.7, 1.3) as f64;
        self.countries[att].army = (att_army - base * (1.25 - ratio)).max(0.0);
        self.countries[def].army = (def_army - base * (0.75 + ratio)).max(0.0);

        if front.progress >= 1.0 {
            let target = front.target;
            if self.owner[target] == Some(def) {
                let att_name = self.countries[att].name.clone();
                let def_name = self.countries[def].name.clone();
                let region_name = self.data.regions[target].name.clone();
                let col = self.countries[att].color;
                self.transfer_region_raw(target, Some(att));
                self.log(
                    EventKind::Capture,
                    format!("{} захватывает область {} у {}", att_name, region_name, def_name),
                );
                self.pending_captures.push((target, col));
                self.handle_loss(def);
            }
            *side = None;
        } else {
            *side = Some(front);
        }
    }

    /// Advance the simulation by one day.
    pub fn tick_day(&mut self) {
        self.day += 1;
        let n = self.countries.len();
        // Economy: armies grow from the value of owned regions.
        for cid in 0..n {
            if !self.countries[cid].alive {
                continue;
            }
            let tv = self.total_value(cid);
            let max = 30.0 + tv * 5.0;
            self.countries[cid].army = (self.countries[cid].army + 1.0 + tv * 0.35).min(max);
        }

        // Optional chaotic AI: occasionally start a war between neighbours.
        if self.ai_wars && self.wars.len() < 14 && self.rng.f32() < 0.02 {
            let mut candidates: Vec<(usize, usize)> = Vec::new();
            for (rid, o) in self.owner.iter().enumerate() {
                let Some(a) = *o else { continue };
                if !self.countries[a].alive {
                    continue;
                }
                for &nb in &self.data.adj[rid] {
                    if let Some(b) = self.owner[nb] {
                        if a < b
                            && self.countries[b].alive
                            && !self.wars.contains_key(&(a, b))
                        {
                            candidates.push((a, b));
                        }
                    }
                }
            }
            if !candidates.is_empty() {
                let idx = (self.rng.next_u64() as usize) % candidates.len();
                let (a, b) = candidates[idx];
                self.declare_war(a, b);
            }
        }

        // Battles.
        let keys: Vec<(usize, usize)> = self.wars.keys().copied().collect();
        for key in keys {
            if !self.wars.contains_key(&key) {
                continue;
            }
            let a = key.0;
            let b = key.1;
            if !self.countries[a].alive || !self.countries[b].alive {
                self.wars.remove(&key);
                continue;
            }
            let mut war = self.wars.remove(&key).unwrap();
            self.attack_step(&mut war, a, b, true);
            if self.countries[a].alive && self.countries[b].alive {
                self.attack_step(&mut war, b, a, false);
            }
            if self.countries[a].alive && self.countries[b].alive {
                self.wars.insert(key, war);
            }
        }
        self.wars
            .retain(|&(a, b), _| self.countries[a].alive && self.countries[b].alive);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_pair_sharing_border(g: &Game) -> (usize, usize, usize) {
        for (rid, o) in g.owner.iter().enumerate() {
            if let Some(a) = *o {
                for &nb in &g.data.adj[rid] {
                    if let Some(b) = g.owner[nb] {
                        if a != b {
                            return (a, b, rid);
                        }
                    }
                }
            }
        }
        panic!("no border pair found");
    }

    #[test]
    fn map_loads_with_regions_and_adjacency() {
        let g = Game::new(42);
        assert_eq!(g.data.regions.len(), 759);
        assert_eq!(g.data.countries.len(), 47);
        assert!(g.data.adj.iter().all(|a| !a.is_empty()));
        assert!(g.countries.iter().all(|c| c.alive));
    }

    #[test]
    fn assign_region_moves_land_and_updates_capitals() {
        let mut g = Game::new(42);
        let (a, b, rid) = find_pair_sharing_border(&g);
        let before_b = g.region_count(b);
        assert!(g.assign_region(rid, b));
        assert_eq!(g.owner[rid], Some(b));
        assert_eq!(g.region_count(b), before_b + 1);
        // Give away every remaining region of `a`; country should die.
        let rest: Vec<usize> = g.owned[a].clone();
        let target = if b == a { 0 } else { b };
        for r in rest {
            g.assign_region(r, target);
        }
        assert!(!g.alive(a));
        assert!(g.wars.keys().all(|&(x, y)| x != a && y != a));
        // Revive it by giving one region back.
        let donor_region = g.owned[target][0];
        assert!(g.assign_region(donor_region, a));
        assert!(g.alive(a));
        assert_eq!(g.owned[a].len(), 1);
    }

    #[test]
    fn new_country_from_region_works() {
        let mut g = Game::new(7);
        let before = g.countries.len();
        let rid = g.owned[0][0];
        let cid = g.new_country_from_region(rid).unwrap();
        assert_eq!(g.countries.len(), before + 1);
        assert_eq!(g.owner[rid], Some(cid));
        assert_eq!(g.owned[cid], vec![rid]);
        assert!(g.countries[cid].alive);
    }

    #[test]
    fn war_leads_to_captures_and_elimination() {
        let mut g = Game::new(12345);
        let (a, b, _) = find_pair_sharing_border(&g);
        assert!(g.declare_war(a, b));
        assert!(!g.declare_war(a, b));
        let v0 = g.map_version;
        for _ in 0..400 {
            g.tick_day();
        }
        assert!(g.map_version > v0, "war produced no captures");
        assert!(!g.pending_captures.is_empty());
        // Peace ends the war.
        assert!(g.make_peace(a, b) || !g.alive(a) || !g.alive(b));
    }

    #[test]
    fn two_sided_war_produces_captures() {
        let mut g = Game::new(999);
        let de = g.data.countries.iter().position(|c| c.code == "DE").unwrap();
        let fr = g.data.countries.iter().position(|c| c.code == "FR").unwrap();
        g.declare_war(de, fr);
        let mut changed = false;
        for _ in 0..300 {
            g.tick_day();
            if g.owner.iter().enumerate().any(|(rid, o)| {
                let init = g.data.regions[rid].country;
                *o != Some(init)
            }) {
                changed = true;
                break;
            }
        }
        assert!(changed, "DE-FR war should change borders");
    }
}
