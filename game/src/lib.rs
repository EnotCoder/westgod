//! Simulation state, diplomacy, wars and armies.

pub mod ideology;
pub mod scenario;

pub use ideology::Ideology;
pub use scenario::Scenario;

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::TAU;

use engine::data::{MapData, NEW_COLORS, parse_hex, region_at};
use scenario::{ScenarioSetup, scenario_setup};

/// AI wars are intentionally rare: one may start roughly every 140 days, and
/// never more than a handful are active at once.
const MAX_AI_WARS: usize = 4;
const AI_WAR_CHANCE: f32 = 0.0077;
const AI_WAR_COOLDOWN: u32 = 45;
const AI_WAR_MIN_DAY: u32 = 25;

/// Daily chance for a country bordering uncharted lands to peacefully settle
/// one of them. Unknown lands never resist and cost no army to occupy.
const UNKNOWN_SETTLE_CHANCE: f32 = 0.015;

/// Governments are stable for a while after coming to power, then may change
/// on their own. Spontaneous shifts are as rare as AI wars: one global roll
/// per day, with the same chance and cooldown as starting a war. War and
/// severe losses make a crisis more likely for that particular country.
const IDEOLOGY_CHANGE_CHANCE: f32 = AI_WAR_CHANCE;
const IDEOLOGY_COOLDOWN: u32 = AI_WAR_COOLDOWN;
const IDEOLOGY_MIN_STABLE_DAYS: u32 = 60;
const IDEOLOGY_WAR_CHANCE_MULT: f32 = 2.5;
const IDEOLOGY_LOW_ARMY_MULT: f32 = 1.4;

/// Foot soldiers are drawn as small dots when the map is zoomed in.
/// Each active land front sends a small attacking squad from
/// its staging region toward an enemy region, where the regional garrison
/// defends until the last soldier falls and the region is occupied.
pub const SOLDIER_MIN_ZOOM: f32 = 2.0;
const ATTACKER_SQUAD_SIZE: usize = 7;
const SOLDIER_TRAVEL_DAYS: f32 = 5.0;
const SOLDIER_MIN_SPEED: f32 = 0.0045;
const SOLDIER_MAX_SPEED: f32 = 0.045;

/// A war can press several separate offensives at once, one per contested
/// target region, instead of funnelling every attack through one border front.
const MAX_FRONTS_PER_WAR: usize = 3;

/// Playable historical setup. Both scenarios share the same region geometry,
fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
            if leap { 29 } else { 28 }
        }
        _ => 30,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EventKind {
    Info,
    War,
    Peace,
    Capture,
    NewCountry,
    Death,
    Ideology,
}

pub struct GameEvent {
    pub day: u32,
    pub kind: EventKind,
    pub text: String,
}

#[derive(Clone)]
pub struct Country {
    pub code: String,
    pub name: String,
    pub color: [u8; 3],
    pub army: f64,
    pub capital: Option<usize>,
    pub capital_name: String,
    pub capital_pos: Option<[f32; 2]>,
    pub alive: bool,
    pub ideology: Ideology,
    pub ideology_since: u32,
}

impl engine::render::CountryColor for Country {
    fn color(&self) -> [u8; 3] {
        self.color
    }
}

/// Maximum level of regional fortifications or military base.
pub const REGION_MIL_MAX: f32 = 10.0;
/// Military development of a single region, independent of who owns it.
/// Both fields range from `0.0` (ruined / suppressed) to `REGION_MIL_MAX`
/// (fortress / major military hub).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegionMil {
    /// Fortifications and local garrison: defense and capture cost of the region.
    pub fort: f32,
    /// Barracks, depots and war industry: owner's army growth and army cap,
    /// plus offensive power projected out of this region.
    pub recruit: f32,
}

/// National force projection multiplier from the staging region's military
/// base. Exactly 1.0 at the baseline level of 2.0; ruined (0) bases can barely
/// stage a national offensive (0.3x), top bases project 3.8x.
fn staging_mult(recruit: f32) -> f64 {
    (0.3 + 0.35 * recruit as f64).clamp(0.3, 3.8)
}

/// National garrison readiness multiplier from the target's own fortifications.
/// Exactly 1.0 at fort 2.0; a border stripped of forts (0) has 0.3 readiness.
fn garrison_ready(fort: f32) -> f64 {
    (0.3 + 0.35 * fort as f64).clamp(0.3, 3.8)
}

/// Soft cap on how many national troops can be projected into one provincial
/// sector through infrastructure of quality `mult` (cap = 300 * mult).
/// Ordinary and small armies are barely touched at baseline (1.0), while a
/// giant's strategic pool cannot teleport hundreds of divisions into every
/// tiny border sector at once. Level 2.0 keeps `mult` = 1.0.
fn project_national(p: f64, mult: f64) -> f64 {
    let cap = 300.0 * mult;
    p * cap / (p + cap).max(1e-6)
}

/// Local assault troops supplied by the staging sector's military base and
/// fortifications. They fight in the sector and absorb casualties without
/// draining the national field army pool. Zero at/below baseline level 2.0.
fn local_assault_power(mil: RegionMil, naval: bool) -> f64 {
    let raw = (mil.recruit as f64 - 2.0) * 36.0 + (mil.fort as f64 - 2.0) * 10.0;
    raw.max(0.0) * if naval { 0.6 } else { 1.0 }
}

/// Local garrison troops manning the sector (own fortifications plus local
/// reserves sent from strongly fortified friendly neighbours). Zero at or
/// below baseline level 2.0.
fn local_defense_power(mil: RegionMil) -> f64 {
    ((mil.fort as f64 - 2.0) * 44.0 + (mil.recruit as f64 - 2.0) * 12.0).max(0.0)
}

fn base_region_mil_for(value: u32) -> RegionMil {
    let v = value as f32;
    RegionMil {
        fort: (1.35 + v * 0.34).clamp(0.0, REGION_MIL_MAX),
        recruit: (1.4 + v * 0.32).clamp(0.0, REGION_MIL_MAX),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FrontKind {
    Land,
    Naval,
}

/// One contested stretch of the border. Each war keeps several fronts so
/// offensives advance in parallel at different places instead of jumping
/// between random spots.
#[derive(Clone)]
pub struct Front {
    pub attacker: usize,
    pub defender: usize,
    pub from: usize,
    pub target: usize,
    pub progress: f32,
    pub kind: FrontKind,
    /// Consecutive days this particular offensive has failed to move.
    pub stall_days: u32,
}

pub use engine::render::FrontView;

#[derive(Clone)]
pub struct Ship {
    pub owner: usize,
    pub target: usize,
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub t: f32,
    pub dir: f32,
    pub speed: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SoldierSide {
    Attacker,
    Defender,
}

/// One dot on the map. Attackers run from their staging region into the
/// contested enemy region; defenders hold positions inside that region.
/// Old and new positions allow smooth per-frame interpolation between the
/// discrete simulation days without touching the game logic.
#[derive(Clone, Debug)]
pub struct Soldier {
    pub owner: usize,
    pub enemy: usize,
    pub war: (usize, usize),
    pub region: usize,
    pub from: usize,
    pub side: SoldierSide,
    pub slot: u8,
    pub pos: [f32; 2],
    pub prev_pos: [f32; 2],
    pub goal: [f32; 2],
    pub speed: f32,
    pub spawn_day: u32,
}

#[derive(Clone, Copy)]
struct ActiveFront {
    key: (usize, usize),
    attacker: usize,
    defender: usize,
    from: usize,
    target: usize,
}

#[derive(Clone)]
pub struct War {
    pub a: usize,
    pub b: usize,
    /// Active offensives, all advancing on the same day.
    pub fronts: Vec<Front>,
    pub start_day: u32,
    pub last_capture_day: u32,
    /// Last captured region. New fronts are chosen next to it so the war
    /// crawls along one section of the border.
    pub focus: Option<usize>,
    /// Consecutive days without any possible front (e.g. no shared border or
    /// sea route left); such a war is ended automatically.
    pub stalled_days: u32,
    /// Cumulative field-army losses of side `a` and side `b` in this war,
    /// driving war exhaustion and peace by attrition.
    pub losses_a: f64,
    pub losses_b: f64,
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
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

fn label_dist2(a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

fn hash01(seed: u32) -> f32 {
    (hash_u32(seed) >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// A deterministic, small offset from a region's label, kept inside the
/// region polygon so soldiers never spawn or fight in the sea.
fn region_offset(data: &MapData, rid: usize, seed: u32, scale: f32) -> [f32; 2] {
    let r = &data.regions[rid];
    let b = r.bbox;
    let w = (b[2] - b[0]).max(0.002);
    let h = (b[3] - b[1]).max(0.002);
    let angle = hash01(seed) * TAU;
    let radius = scale * (0.25 + 0.75 * hash01(seed ^ 0xA511_E9B3));
    let p = [
        r.label[0] + angle.cos() * w * radius,
        r.label[1] + angle.sin() * h * radius,
    ];
    if region_at(data, p[0], p[1]) == Some(rid) {
        p
    } else {
        r.label
    }
}

pub struct Game {
    pub scenario: Scenario,
    pub data: MapData,
    /// Владелец каждой области. `None` — неизвестная (ничья) земля: белая на
    /// карте, не принадлежит никому и захватывается без сопротивления.
    pub owner: Vec<Option<usize>>,
    pub owned: Vec<Vec<usize>>,
    /// Per-region fortifications and military base, indexed by region id.
    pub region_mil: Vec<RegionMil>,
    /// Initial regional military levels (used by the "Reset" god action).
    pub base_region_mil: Vec<RegionMil>,
    /// Overland connections used for supply reachability: `land_adj` plus
    /// adjacent land polygons separated only by tiny simplification gaps
    /// (enclave city capitals like Berlin or Minsk have an empty `land_adj`
    /// even though they sit inside their country).
    supply_adj: Vec<Vec<usize>>,
    pub countries: Vec<Country>,
    pub wars: BTreeMap<(usize, usize), War>,
    pub day: u32,
    pub events: Vec<GameEvent>,
    pub rng: Rng,
    pub next_country_num: u32,
    pub ai_wars: bool,
    /// Total geographic area of the whole map and the area of one average
    /// region, used to measure a country's territory by physical area rather
    /// than by how many administrative regions it happens to contain.
    pub map_area: f64,
    pub region_area_unit: f64,
    pub map_version: u64,
    /// Changes on every ownership change. In-progress fronts are repainted
    /// separately while a war is active.
    pub visual_version: u64,
    pub pending_captures: Vec<(usize, [u8; 3])>,
    /// Regions whose ownership changed since the last texture update.
    pub dirty_regions: Vec<usize>,
    pub ships: Vec<Ship>,
    pub soldiers: Vec<Soldier>,
    pub last_ai_war_day: u32,
    pub last_ideology_change_day: u32,
}

impl Game {
    #[allow(dead_code)]
    pub fn new(seed: u64) -> Self {
        Self::new_scenario(seed, Scenario::Modern2022)
    }

    pub fn new_scenario(seed: u64, scenario: Scenario) -> Self {
        let setup = scenario_setup(scenario);
        let ScenarioSetup {
            scenario,
            data,
            ideologies,
            initial_wars,
            unknown_regions,
        } = setup;
        let n = data.countries.len();
        let map_area: f64 = data.regions.iter().map(|r| r.area as f64).sum();
        let region_area_unit = if data.regions.is_empty() {
            0.0
        } else {
            map_area / data.regions.len() as f64
        };
        let unknown: BTreeSet<usize> = unknown_regions.into_iter().collect();
        let owner: Vec<Option<usize>> = data
            .regions
            .iter()
            .enumerate()
            .map(|(rid, r)| {
                if unknown.contains(&rid) {
                    None
                } else {
                    Some(r.country)
                }
            })
            .collect();
        let mut owned = vec![Vec::new(); n];
        for (rid, o) in owner.iter().enumerate() {
            if let Some(cid) = o {
                owned[*cid].push(rid);
            }
        }
        let countries: Vec<Country> = data
            .countries
            .iter()
            .enumerate()
            .map(|(cid, cd)| {
                let real_capital = cd
                    .capital_label
                    .and_then(|p| region_at(&data, p[0], p[1]))
                    .filter(|&rid| data.regions[rid].country == cid && owner[rid] == Some(cid));
                let capital = real_capital.or_else(|| {
                    owned[cid]
                        .iter()
                        .copied()
                        .max_by_key(|&rid| data.regions[rid].value)
                });
                let (capital_name, capital_pos) = if let Some(rid) = real_capital {
                    let name = if cd.capital_name.is_empty() {
                        data.regions[rid].name.clone()
                    } else {
                        cd.capital_name.clone()
                    };
                    (name, cd.capital_label.or(Some(data.regions[rid].label)))
                } else if let Some(rid) = capital {
                    let name = if cd.capital_name.is_empty() {
                        data.regions[rid].name.clone()
                    } else {
                        cd.capital_name.clone()
                    };
                    (name, Some(data.regions[rid].label))
                } else {
                    (String::new(), None)
                };
                Country {
                    code: cd.code.clone(),
                    name: cd.name.clone(),
                    color: parse_hex(&cd.color),
                    army: 0.0,
                    capital,
                    capital_name,
                    capital_pos,
                    alive: true,
                    ideology: ideologies[cid],
                    ideology_since: 0,
                }
            })
            .collect();
        let mut region_mil: Vec<RegionMil> = data
            .regions
            .iter()
            .map(|r| base_region_mil_for(r.value))
            .collect();
        for c in &countries {
            if let Some(cap) = c.capital {
                region_mil[cap].fort = (region_mil[cap].fort + 0.3).min(REGION_MIL_MAX);
            }
        }
        let base_region_mil = region_mil.clone();
        let mut supply_adj = data.land_adj.clone();
        for i in 0..data.regions.len() {
            for &j in &data.adj[i] {
                if data.land_adj[i].contains(&j) || data.sea_adj[i].contains(&j) {
                    continue;
                }
                if !supply_adj[i].contains(&j) {
                    supply_adj[i].push(j);
                }
            }
        }
        let mut game = Game {
            scenario,
            data,
            owner,
            owned,
            region_mil,
            base_region_mil,
            supply_adj,
            countries,
            wars: BTreeMap::new(),
            day: 0,
            events: Vec::new(),
            rng: Rng::new(seed),
            next_country_num: 1,
            ai_wars: false,
            map_area,
            region_area_unit,
            map_version: 1,
            visual_version: 1,
            pending_captures: Vec::new(),
            dirty_regions: Vec::new(),
            ships: Vec::new(),
            soldiers: Vec::new(),
            last_ai_war_day: 0,
            last_ideology_change_day: 0,
        };
        for cid in 0..n {
            let mx = game.max_army(cid);
            game.countries[cid].army = mx * 0.65;
        }

        let intro = match scenario {
            Scenario::Modern2022 => "Мир сотворён. Вы — West God: объявляйте войны, даруйте земли и создавайте государства.",
            Scenario::Europe1939 => "1 сентября 1939 года. Третий рейх напал на Польшу — Европа вступает в войну.",
            Scenario::Napoleonic1812 => "24 июня 1812 года. Великая армия Наполеона перешла Неман — началась война с Россией.",
            Scenario::Europe480 => "Рим пал. Варварские королевства делят его наследство.",
            Scenario::Europe862 => "Рюрик приходит в Ладогу, Каролингская империя распалась.",
            Scenario::Europe1380 => {
                "Мир на пороге Куликовской битвы. Орда, Литва и ордена ищут союзников."
            }
            Scenario::Europe1548 => "Эпоха Карла V и Ивана Грозного. Реформация расколола Европу.",
            Scenario::Europe1709 => "Накануне Полтавы. Карл XII стоит под Полтавой.",
        };
        game.log(EventKind::Info, intro.to_string());

        for (a, b) in initial_wars {
            if !game.declare_war(a, b) {
                let (na, nb) = (
                    game.countries[a].name.clone(),
                    game.countries[b].name.clone(),
                );
                game.log(
                    EventKind::Info,
                    format!("{} и {} не имеют общей границы или морского пути", na, nb),
                );
            }
        }
        // Show initial fronts and ships right away, even though the game
        // itself always opens paused.
        let keys: Vec<(usize, usize)> = game.wars.keys().copied().collect();
        for key in keys {
            if let Some(mut war) = game.wars.remove(&key) {
                game.fill_fronts(&mut war);
                game.wars.insert(key, war);
            }
        }
        game.update_ships();
        game.sync_soldiers();
        game
    }

    pub fn reset(&mut self) {
        let ai = self.ai_wars;
        let scenario = self.scenario;
        let seed = self.rng.next_u64();
        *self = Game::new_scenario(seed, scenario);
        self.ai_wars = ai;
    }

    /// Rebuild the world with another playable setup, keeping the AI-war
    /// setting chosen by the player.
    pub fn switch_scenario(&mut self, scenario: Scenario) {
        if self.scenario == scenario {
            return;
        }
        let ai = self.ai_wars;
        let seed = self.rng.next_u64();
        *self = Game::new_scenario(seed, scenario);
        self.ai_wars = ai;
    }

    /// Formatted current date for the scenario (e.g. «1 сентября 1939»).
    pub fn date_string(&self) -> String {
        let (mut year, mut month, mut day) = self.scenario.start_date();
        let mut rem = self.day;
        while rem > 0 {
            let to_next = days_in_month(year, month) - day + 1;
            if rem >= to_next {
                rem -= to_next;
                month += 1;
                if month > 12 {
                    month = 1;
                    year += 1;
                }
                day = 1;
            } else {
                day += rem;
                rem = 0;
            }
        }
        const MONTHS: [&str; 12] = [
            "января",
            "февраля",
            "марта",
            "апреля",
            "мая",
            "июня",
            "июля",
            "августа",
            "сентября",
            "октября",
            "ноября",
            "декабря",
        ];
        format!("{} {} {}", day, MONTHS[(month - 1) as usize], year)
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

    /// Geographic area of a country's currently owned regions, in map units.
    pub fn country_area(&self, cid: usize) -> f64 {
        self.owned.get(cid).map_or(0.0, |v| {
            v.iter()
                .map(|&rid| self.data.regions[rid].area as f64)
                .sum()
        })
    }

    /// Territory measured in "average region" area units. Unlike a plain
    /// region count this does not reward countries split into many small
    /// administrative units.
    pub fn territory_units(&self, cid: usize) -> f64 {
        if self.region_area_unit > 0.0 {
            self.country_area(cid) / self.region_area_unit
        } else {
            self.region_count(cid) as f64
        }
    }

    /// Share of the whole map's land area, in percent.
    pub fn country_area_share(&self, cid: usize) -> f64 {
        if self.map_area > 0.0 {
            self.country_area(cid) / self.map_area * 100.0
        } else {
            0.0
        }
    }

    pub fn total_value(&self, cid: usize) -> f64 {
        self.owned.get(cid).map_or(0.0, |v| {
            v.iter()
                .map(|&rid| self.data.regions[rid].value as f64)
                .sum()
        })
    }

    /// Military development of a region (fortifications and military base).
    pub fn region_mil(&self, rid: usize) -> RegionMil {
        self.region_mil
            .get(rid)
            .copied()
            .unwrap_or(RegionMil { fort: 0.0, recruit: 0.0 })
    }

    /// God power: raise or lower a region's fortifications and military base.
    pub fn adjust_region_mil(&mut self, rid: usize, d_fort: f32, d_recruit: f32) {
        let cur = self.region_mil(rid);
        self.set_region_mil(rid, cur.fort + d_fort, cur.recruit + d_recruit);
    }

    /// God power: set a region's fortifications and military base directly.
    pub fn set_region_mil(&mut self, rid: usize, fort: f32, recruit: f32) {
        let Some(slot) = self.region_mil.get_mut(rid) else {
            return;
        };
        let next = RegionMil {
            fort: fort.clamp(0.0, REGION_MIL_MAX),
            recruit: recruit.clamp(0.0, REGION_MIL_MAX),
        };
        if *slot != next {
            *slot = next;
            self.visual_version = self.visual_version.wrapping_add(1);
        }
    }

    /// Military levels used for local sector troops (`att_local` / `def_local`).
    /// Adjacent provinces owned by `cid` with well-developed fortifications or
    /// bases lend local militia and assault detachments to this sector (70% of
    /// their best neighbour level). Baseline neighbours (~2.0 or lower) give
    /// 0.7 * level < 2.0, which produces zero extra local troops — so a ruined
    /// province next to ordinary land gets no free garrison, while a bridgehead
    /// inside a heavily fortified belt is supported by that belt.
    fn supported_mil(&self, rid: usize, cid: usize) -> RegionMil {
        let own = self.region_mil[rid];
        let mut best_fort = 0.0f32;
        let mut best_recruit = 0.0f32;
        for &nb in &self.data.land_adj[rid] {
            if self.owner[nb] == Some(cid) {
                best_fort = best_fort.max(self.region_mil[nb].fort);
                best_recruit = best_recruit.max(self.region_mil[nb].recruit);
            }
        }
        RegionMil {
            fort: own.fort.max(best_fort * 0.7),
            recruit: own.recruit.max(best_recruit * 0.7),
        }
    }

    /// Restore a region's initial fortifications and military base.
    pub fn reset_region_mil(&mut self, rid: usize) {
        let base = self
            .base_region_mil
            .get(rid)
            .copied()
            .unwrap_or(RegionMil { fort: 0.0, recruit: 0.0 });
        self.set_region_mil(rid, base.fort, base.recruit);
    }

    /// Owned regions reachable overland from the country's capital.
    fn capital_reachable_land(&self, cid: usize) -> Vec<bool> {
        let n = self.data.regions.len();
        let mut seen = vec![false; n];
        let Some(cap) = self.countries.get(cid).and_then(|c| c.capital) else {
            return seen;
        };
        if cap >= n || self.owner[cap] != Some(cid) {
            return seen;
        }
        let mut stack = vec![cap];
        seen[cap] = true;
        while let Some(r) = stack.pop() {
            for &nb in &self.supply_adj[r] {
                if !seen[nb] && self.owner[nb] == Some(cid) {
                    seen[nb] = true;
                    stack.push(nb);
                }
            }
        }
        seen
    }

    fn has_land_supply(&self, rid: usize, cid: usize, reach: &[bool]) -> bool {
        // Pure islands without overland neighbours are supplied by sea.
        self.supply_adj.get(rid).map_or(true, |v| v.is_empty())
            || self.countries.get(cid).map_or(true, |c| c.capital.is_none())
            || reach.get(rid).copied().unwrap_or(false)
    }

    /// Whether an owned region has supply from its capital (not encircled on land).
    /// Unowned lands and sea-supplied islands are always supplied.
    pub fn region_supplied(&self, rid: usize) -> bool {
        let Some(cid) = self.owner.get(rid).copied().flatten() else {
            return true;
        };
        if self.supply_adj.get(rid).map_or(true, |v| v.is_empty()) {
            return true;
        }
        let reach = self.capital_reachable_land(cid);
        self.has_land_supply(rid, cid, &reach)
    }

    fn mobilization_mult_with_reach(&self, cid: usize, reach: &[bool]) -> f64 {
        let Some(owned) = self.owned.get(cid) else {
            return 1.0;
        };
        if owned.is_empty() {
            return 1.0;
        }
        let mut sum = 0.0f64;
        for &rid in owned {
            let r = self.region_mil[rid].recruit as f64;
            // Encircled regions cannot ship recruits and supplies home at full rate.
            let weight = if self.has_land_supply(rid, cid, reach) { 1.0 } else { 0.35 };
            sum += r * weight;
        }
        let avg = sum / owned.len() as f64;
        // Average base level ~2.0 gives multiplier 1.0; ruined land drops it to 0.5,
        // a fully militarized country raises it to 3.0.
        (0.5 + 0.25 * avg).clamp(0.5, 3.0)
    }

    /// Mobilization multiplier from regional military bases applied to both
    /// army growth and the standing army limit.
    pub fn mobilization_mult(&self, cid: usize) -> f64 {
        let reach = self.capital_reachable_land(cid);
        self.mobilization_mult_with_reach(cid, &reach)
    }

    /// Maximum standing army a country can support with its current lands.
    pub fn max_army(&self, cid: usize) -> f64 {
        let base = 20.0 + self.total_value(cid) * 3.5 + self.territory_units(cid) * 1.5;
        base * self.mobilization_mult(cid)
    }

    /// How many soldiers a country raises per day. Growth has diminishing
    /// returns with size so large empires cannot instantly replace losses.
    pub fn army_growth(&self, cid: usize) -> f64 {
        if !self.alive(cid) {
            return 0.0;
        }
        let tv = self.total_value(cid);
        let territory = self.territory_units(cid);
        (0.5 + tv.sqrt() * 0.30 + territory.sqrt() * 0.22)
            * self.mobilization_mult(cid)
            * self.countries[cid].ideology.army_growth_mult()
    }

    /// Linear size penalty (`sqrt(area)`) used by both capture cost and
    /// regional resistance.
    fn region_size(&self, rid: usize) -> f64 {
        let b = self.data.regions[rid].bbox;
        let w = (b[2] - b[0]).max(0.0) as f64;
        let h = (b[3] - b[1]).max(0.0) as f64;
        ((w * h).sqrt() * 32.0).min(10.0)
    }

    /// Army that must be spent to occupy a region. Valuable, large and heavily
    /// fortified regions cost more, amphibious landings are especially
    /// expensive, and encircled regions are easier to take.
    pub fn capture_cost(&self, rid: usize, naval: bool) -> f64 {
        if self.owner[rid].is_none() {
            return 0.0;
        }
        let r = &self.data.regions[rid];
        let m = self.region_mil(rid);
        let fort_mult = 0.65 + 0.175 * m.fort as f64; // 1.0 at fort = 2.0
        let mut cost = (5.0 + r.value as f64 * 3.2 + self.region_size(rid) * 1.1) * fort_mult;
        if !self.region_supplied(rid) {
            cost *= 0.8;
        }
        let cost = if naval { cost * 1.35 + 2.0 } else { cost };
        (cost * 10.0).round() / 10.0
    }

    /// Intrinsic resistance of a region: even a country with no field army
    /// left makes the attacker bleed while the region is being occupied.
    /// Unknown (unowned) lands do not resist at all and have zero defense.
    pub fn region_defense(&self, rid: usize) -> f64 {
        if self.owner[rid].is_none() {
            return 0.0;
        }
        let r = &self.data.regions[rid];
        let m = self.region_mil(rid);
        let base = 2.8 + r.value as f64 * 2.35 + self.region_size(rid) * 0.88;
        let fort_mult = 0.55 + 0.225 * m.fort as f64; // 1.0 at fort = 2.0
        let recruit_mult = 0.94 + 0.03 * m.recruit as f64; // 1.0 at recruit = 2.0
        let supply_mult = if self.region_supplied(rid) { 1.0 } else { 0.7 };
        base * fort_mult * recruit_mult * supply_mult
    }

    pub fn is_at_war(&self, a: usize, b: usize) -> bool {
        if a == b {
            return false;
        }
        self.wars.contains_key(&(a.min(b), a.max(b)))
    }

    fn country_at_war(&self, cid: usize) -> bool {
        self.wars.keys().any(|&(a, b)| a == cid || b == cid)
    }

    /// Borders that can actually be attacked: land neighbours first, then
    /// coastal regions with a clear sea route.
    fn front_candidates(&self, att: usize, def: usize, kind: FrontKind) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for &rid in &self.owned[def] {
            let nbs = match kind {
                FrontKind::Land => &self.data.land_adj[rid],
                FrontKind::Naval => &self.data.sea_adj[rid],
            };
            for &nb in nbs {
                if self.owner[nb] == Some(att) {
                    out.push((nb, rid));
                }
            }
        }
        out
    }

    pub fn has_contact(&self, a: usize, b: usize) -> bool {
        if a == b || !self.alive(a) || !self.alive(b) {
            return false;
        }
        [FrontKind::Land, FrontKind::Naval].iter().any(|&kind| {
            !self.front_candidates(a, b, kind).is_empty()
                || !self.front_candidates(b, a, kind).is_empty()
        })
    }

    pub fn declare_war(&mut self, a: usize, b: usize) -> bool {
        if a == b || !self.alive(a) || !self.alive(b) || !self.has_contact(a, b) {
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
                fronts: Vec::new(),
                start_day: self.day,
                last_capture_day: self.day,
                focus: None,
                stalled_days: 0,
                losses_a: 0.0,
                losses_b: 0.0,
            },
        );
        let (na, nb) = (
            self.countries[key.0].name.clone(),
            self.countries[key.1].name.clone(),
        );
        self.log(EventKind::War, format!("Война: {} против {}", na, nb));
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
        self.sync_soldiers();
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
                let name = self.data.regions[rid].name.clone();
                let label = self.data.regions[rid].label;
                self.countries[n].capital = Some(rid);
                self.countries[n].capital_name = name;
                self.countries[n].capital_pos = Some(label);
            }
        }
        if let Some(o) = old {
            if self.countries[o].capital == Some(rid) {
                let next = self.owned[o]
                    .iter()
                    .copied()
                    .max_by_key(|&r| self.data.regions[r].value);
                self.countries[o].capital = next;
                if let Some(r) = next {
                    let name = self.data.regions[r].name.clone();
                    let label = self.data.regions[r].label;
                    self.countries[o].capital_name = name;
                    self.countries[o].capital_pos = Some(label);
                } else {
                    self.countries[o].capital_name.clear();
                    self.countries[o].capital_pos = None;
                }
            }
        }
        self.map_version = self.map_version.wrapping_add(1);
        self.visual_version = self.visual_version.wrapping_add(1);
        self.dirty_regions.push(rid);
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
            self.countries[old].capital_name.clear();
            self.countries[old].capital_pos = None;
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
            let cap = self.owned[cid].first().copied();
            self.countries[cid].capital = cap;
            if let Some(rid) = cap {
                let name = self.data.regions[rid].name.clone();
                let label = self.data.regions[rid].label;
                self.countries[cid].capital_name = name;
                self.countries[cid].capital_pos = Some(label);
            }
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
                format!(
                    "{} получает область {} (от {})",
                    target_name, region_name, on
                ),
            ),
            None => self.log(
                EventKind::Info,
                format!("{} получает область {}", target_name, region_name),
            ),
        }
        self.sync_soldiers();
        true
    }

    /// Occupy an unowned (unknown) region without a war, without resistance and
    /// without spending any of the occupier's army.
    fn occupy_unknown_region(&mut self, cid: usize, rid: usize) -> bool {
        if cid >= self.countries.len()
            || !self.countries[cid].alive
            || rid >= self.owner.len()
            || self.owner[rid].is_some()
        {
            return false;
        }
        self.transfer_region_raw(rid, Some(cid));
        let col = self.countries[cid].color;
        self.pending_captures.push((rid, col));
        let cname = self.countries[cid].name.clone();
        let rname = self.data.regions[rid].name.clone();
        self.log(
            EventKind::Capture,
            format!("{cname} осваивает неизвестные земли: {rname} — без сопротивления"),
        );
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
        let capital_name = self.data.regions[rid].name.clone();
        let capital_pos = self.data.regions[rid].label;
        let inherited_ideology = self.owner[rid]
            .map(|o| self.countries[o].ideology)
            .unwrap_or_default();
        self.countries.push(Country {
            code: format!("NEW{num}"),
            name: format!("Новая страна {}", num),
            color,
            army: 0.0,
            capital: Some(rid),
            capital_name,
            capital_pos: Some(capital_pos),
            alive: true,
            ideology: inherited_ideology,
            ideology_since: self.day,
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
            format!(
                "Провозглашено новое государство: {} (область {})",
                name, region_name
            ),
        );
        self.sync_soldiers();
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

    /// God power: change a country's map color.
    pub fn set_country_color(&mut self, cid: usize, color: [u8; 3]) -> bool {
        let Some(c) = self.countries.get_mut(cid) else {
            return false;
        };
        if c.color == color {
            return false;
        }
        c.color = color;
        if let Some(owned) = self.owned.get(cid) {
            self.dirty_regions.extend(owned.iter().copied());
        }
        self.visual_version = self.visual_version.wrapping_add(1);
        true
    }

    /// God power: impose any ideology on a country. Resets its period of
    /// stability so the change is not immediately overturned.
    pub fn set_ideology(&mut self, cid: usize, ideology: Ideology) -> bool {
        let Some(c) = self.countries.get_mut(cid) else {
            return false;
        };
        if c.ideology == ideology {
            return false;
        }
        let old = c.ideology;
        c.ideology = ideology;
        c.ideology_since = self.day;
        let name = c.name.clone();
        self.log(
            EventKind::Ideology,
            format!("{}: {} → {}", name, old.label(), ideology.label()),
        );
        true
    }

    fn pick_new_ideology(&mut self, current: Ideology) -> Ideology {
        let options = current.transitions();
        let total: f32 = options.iter().map(|(_, w)| *w).sum();
        let mut roll = self.rng.f32() * total;
        for &(ideology, weight) in options {
            if roll < weight {
                return ideology;
            }
            roll -= weight;
        }
        options
            .last()
            .map(|(ideology, _)| *ideology)
            .unwrap_or_default()
    }

    /// Countries may change their ideology on their own after a period of
    /// stability; wars and heavy losses increase the chance.
    fn maybe_change_ideologies(&mut self) {
        if self.day.saturating_sub(self.last_ideology_change_day) < IDEOLOGY_COOLDOWN {
            return;
        }
        let n = self.countries.len();
        let mut candidates: Vec<(usize, f64)> = Vec::with_capacity(n);
        let mut total = 0.0_f64;
        for cid in 0..n {
            if !self.countries[cid].alive
                || self.day.saturating_sub(self.countries[cid].ideology_since)
                    < IDEOLOGY_MIN_STABLE_DAYS
            {
                continue;
            }
            let mut weight = 1.0_f64;
            if self.country_at_war(cid) {
                weight *= IDEOLOGY_WAR_CHANCE_MULT as f64;
            }
            let max = self.max_army(cid);
            if max > 0.0 && self.countries[cid].army < max * 0.3 {
                weight *= IDEOLOGY_LOW_ARMY_MULT as f64;
            }
            candidates.push((cid, weight));
            total += weight;
        }
        if candidates.is_empty() || self.rng.f32() >= IDEOLOGY_CHANGE_CHANCE {
            return;
        }

        let mut roll = self.rng.f32() as f64 * total;
        let mut chosen = candidates[candidates.len() - 1].0;
        for &(cid, weight) in &candidates {
            if roll < weight {
                chosen = cid;
                break;
            }
            roll -= weight;
        }
        let next = self.pick_new_ideology(self.countries[chosen].ideology);
        self.set_ideology(chosen, next);
        self.last_ideology_change_day = self.day;
    }

    /// Fill a war's available offensive slots. Different fronts always target
    /// different regions so captures can happen in several places at once.
    fn fill_fronts(&mut self, war: &mut War) {
        while war.fronts.len() < MAX_FRONTS_PER_WAR {
            let Some(front) = self.pick_front(war) else {
                break;
            };
            war.fronts.push(front);
        }
    }

    /// Pick the next stretch of border. Land offensives are preferred, but a
    /// coastal country can launch an amphibious operation from time to time.
    fn pick_front(&mut self, war: &War) -> Option<Front> {
        let untargeted = |rid: usize| war.fronts.iter().all(|f| f.target != rid);
        let land_a: Vec<(usize, usize)> = self
            .front_candidates(war.a, war.b, FrontKind::Land)
            .into_iter()
            .filter(|&(_, target)| untargeted(target))
            .collect();
        let land_b: Vec<(usize, usize)> = self
            .front_candidates(war.b, war.a, FrontKind::Land)
            .into_iter()
            .filter(|&(_, target)| untargeted(target))
            .collect();
        let sea_a: Vec<(usize, usize)> = self
            .front_candidates(war.a, war.b, FrontKind::Naval)
            .into_iter()
            .filter(|&(_, target)| untargeted(target))
            .collect();
        let sea_b: Vec<(usize, usize)> = self
            .front_candidates(war.b, war.a, FrontKind::Naval)
            .into_iter()
            .filter(|&(_, target)| untargeted(target))
            .collect();

        let land_available = !land_a.is_empty() || !land_b.is_empty();
        let sea_available = !sea_a.is_empty() || !sea_b.is_empty();
        if !land_available && !sea_available {
            return None;
        }
        let use_naval = sea_available && (!land_available || self.rng.f32() < 0.22);

        // Sector pull toward an offensive: strong staging bases and softly
        // fortified targets attract attacks; at baseline levels (~2.0) pull
        // is 1.0.
        let mil_at = |rid: usize| -> RegionMil { self.region_mil[rid] };
        let supported_at = |rid: usize, cid: usize| -> RegionMil {
            let own = self.region_mil[rid];
            let mut bf = 0.0f32;
            let mut br = 0.0f32;
            for &nb in &self.data.land_adj[rid] {
                if self.owner[nb] == Some(cid) {
                    bf = bf.max(self.region_mil[nb].fort);
                    br = br.max(self.region_mil[nb].recruit);
                }
            }
            RegionMil {
                fort: own.fort.max(bf * 0.7),
                recruit: own.recruit.max(br * 0.7),
            }
        };
        let pull = |from: usize, target: usize| -> f64 {
            let am = mil_at(from);
            let dm = mil_at(target);
            let stage = staging_mult(am.recruit);
            let soft = 1.0 / (0.4 + dm.fort as f64 * 0.3);
            stage * soft
        };
        // Initiative on the border is not decided by raw national manpower
        // alone: local assault troops and how softly the enemy side is
        // fortified also draw offensives. This lets a well-built small
        // country press a giant whose border provinces have been ruined.
        let kind_naval = use_naval;
        let (cands_a, cands_b) = if kind_naval { (sea_a, sea_b) } else { (land_a, land_b) };
        let initiative = |att: usize, cands: &[(usize, usize)]| -> f64 {
            if cands.is_empty() {
                return 0.0;
            }
            let mut sum = 0.0;
            for &(from, target) in cands {
                let am = mil_at(from);
                let sm = supported_at(from, att);
                let proj = staging_mult(am.recruit);
                sum += (self.countries[att].army * proj * 0.62
                    + local_assault_power(sm, kind_naval))
                    * pull(from, target)
                    * 0.25;
            }
            sum
        };
        let sa = (initiative(war.a, &cands_a) / cands_a.len().max(1) as f64)
            * self.rng.range(0.8, 1.2) as f64;
        let sb = (initiative(war.b, &cands_b) / cands_b.len().max(1) as f64)
            * self.rng.range(0.8, 1.2) as f64;
        let a_stronger = sa >= sb;
        let (attacker, defender, cands) = if a_stronger && !cands_a.is_empty() {
            (war.a, war.b, cands_a)
        } else if !cands_b.is_empty() {
            (war.b, war.a, cands_b)
        } else {
            (war.a, war.b, cands_a)
        };
        if cands.is_empty() {
            return None;
        }

        // Weighted roulette over border sectors: well-built staging bases and
        // poorly fortified targets get picked more often. After a capture the
        // front line near `war.focus` gets a moderate preference boost, but it
        // never overrides a ruined staging province in favour of another
        // attack launched from a 0-recruit wasteland.
        let weights: Vec<f64> = cands
            .iter()
            .map(|&(from, target)| {
                let base_w = pull(from, target);
                let focus_w = match war.focus {
                    Some(focus) => {
                        let fl = self.data.regions[focus].label;
                        let tl = self.data.regions[target].label;
                        let d2 = label_dist2(tl, fl) as f64;
                        1.0 + 1.5 / (1.0 + d2 / 0.02)
                    }
                    None => 1.0,
                };
                base_w * focus_w
            })
            .collect();
        let total: f64 = weights.iter().sum();
        let mut roll = self.rng.f32() as f64 * total.max(1e-6);
        let mut chosen = cands.len() - 1;
        for (i, &w) in weights.iter().enumerate() {
            if roll < w {
                chosen = i;
                break;
            }
            roll -= w;
        }
        let (from, target) = cands[chosen];
        Some(Front {
            attacker,
            defender,
            from,
            target,
            progress: 0.0,
            kind: if kind_naval { FrontKind::Naval } else { FrontKind::Land },
            stall_days: 0,
        })
    }

    /// Advance one front by a day. Returns true when the target was captured.
    /// `war_fronts` is the number of simultaneous fronts in this war (the war
    /// itself is temporarily absent from `self.wars` while it advances).
    fn resolve_front(&mut self, front: &mut Front, war: &mut War, war_fronts: usize) -> bool {
        let att = front.attacker;
        let def = front.defender;
        let target = front.target;
        if att >= self.countries.len() || def >= self.countries.len() {
            return false;
        }
        if !self.countries[att].alive || !self.countries[def].alive {
            return false;
        }
        let att_army = self.countries[att].army;
        if att_army <= 0.5 {
            front.progress = (front.progress - 0.02).max(0.0);
            return false;
        }

        // Troops are split between every active front the country is fighting
        // on. The current war was temporarily removed from the map, so its
        // fronts are added explicitly.
        let commitments = |cid: usize| -> f64 {
            let other_fronts: usize = self
                .wars
                .values()
                .flat_map(|w| w.fronts.iter())
                .filter(|f| f.attacker == cid || f.defender == cid)
                .count();
            (other_fronts + war_fronts).max(1) as f64
        };
        let wars_att = commitments(att);
        let wars_def = commitments(def);
        let def_army = self.countries[def].army;
        let naval = front.kind == FrontKind::Naval;

        // Regional resistance: valuable/large regions, capitals and the last
        // few regions of a cornered country defend much harder.
        let region_def = self.region_defense(target);
        let remaining = self.territory_units(def);
        let last_stand = if remaining <= 6.0 {
            (7.0 - remaining) * 0.07
        } else {
            0.0
        };
        let capital_bonus = if self.countries[def].capital == Some(target) {
            0.35
        } else {
            0.0
        };
        let defense_mult = 1.15 + last_stand + capital_bonus + region_def * 0.021;

        // Overextension and distance from the capital reduce attacker supply.
        let overextension =
            (1.0 - (self.territory_units(att) - 10.0).max(0.0) * 0.012).clamp(0.68, 1.0);
        let supply = match self.countries[att].capital_pos {
            Some(cp) => {
                let lp = self.data.regions[target].label;
                let dx = (lp[0] - cp[0]) as f64;
                let dy = (lp[1] - cp[1]) as f64;
                let dist = (dx * dx + dy * dy).sqrt();
                (1.0 - dist * 0.18).clamp(0.75, 1.0)
            }
            None => 1.0,
        };

        // Regional military development decides each contested sector.
        // Level 2.0 is the neutral baseline: at that level every multiplier
        // below is exactly 1.0 and both local extras are 0, so an untouched
        // country fights with the classic formula. Above 2.0 regional bases
        // and forts project local troops and amplify national projection;
        // ruined (0/0) provinces cripple staging and field no local troops.
        let own_att_mil = self.region_mil(front.from);
        let def_mil = self.region_mil(target);
        let stage = staging_mult(own_att_mil.recruit);
        let garrison = garrison_ready(def_mil.fort);
        let att_local = local_assault_power(self.supported_mil(front.from, att), naval);
        let def_local = local_defense_power(self.supported_mil(target, def));

        // Wide daily rolls keep outcomes uncertain: a weaker side can hold,
        // and even a strong offensive can stumble.
        let att_roll = self.rng.range(0.62, 1.38) as f64;
        let def_roll = self.rng.range(0.62, 1.48) as f64;
        let nat_att = project_national(att_army / wars_att.sqrt(), stage);
        let nat_def = project_national(def_army / wars_def.sqrt(), garrison);
        let eff_att = (nat_att + att_local)
            * overextension
            * supply
            * att_roll
            * if naval { 0.72 } else { 1.0 };
        let eff_def = (nat_def + def_local) * defense_mult * def_roll
            + region_def * 1.15
            + 1.8;
        let ratio = eff_att / (eff_att + eff_def);

        let mut delta = (ratio - 0.32) * 0.48 + 0.008;
        if naval {
            delta *= 0.62;
        }
        let shock = self.rng.f32();
        if shock < 0.09 {
            // Breakthrough day.
            delta *= 1.8;
        } else if shock < 0.22 {
            // Defender counterattack: the front can even be pushed back, but a
            // completed assault that is only awaiting occupation troops holds
            // the outskirts instead of oscillating back into open battle.
            delta *= 0.1;
            if front.progress < 0.96 {
                let push = self.rng.range(0.025, 0.10) * if naval { 0.6 } else { 1.0 };
                front.progress = (front.progress - push).max(0.0);
            }
        }
        if delta < 0.0 {
            delta *= 0.6;
        }
        front.progress = (front.progress + delta as f32).clamp(0.0, 1.0);

        // Attrition is borne by national troops actually deployed into this
        // border sector (capped by regional staging / fort capacity) and is
        // strongly reduced on a side that dominates the sector or fields many
        // local troops. Small countries therefore do not fall into a zero-army
        // spiral, and fortified local bases let them sustain offensives.
        let intensity = (region_def.max(0.0) / 10.0).sqrt().clamp(0.5, 1.6);
        let dep_att = project_national(att_army / wars_att, stage);
        let dep_def = project_national(def_army / wars_def, garrison);
        let shield_att = att_local / (att_local + 50.0);
        let shield_def = def_local / (def_local + 50.0);
        let att_rate = 0.012 + 0.065 * (1.0 - ratio).max(0.0).powi(3) * intensity;
        let def_rate = 0.010 + 0.065 * ratio.max(0.0).powi(3) * intensity;
        let att_loss = dep_att * att_rate * (1.0 - 0.65 * shield_att) * self.rng.range(0.75, 1.25) as f64;
        let def_loss =
            dep_def * def_rate * (1.0 - 0.65 * shield_def) * self.rng.range(0.75, 1.25) as f64 + 0.1;
        let new_att_army = (att_army - att_loss * if naval { 1.25 } else { 1.0 }).max(0.0);
        let new_def_army = (def_army - def_loss).max(0.0);
        let real_att_loss = att_army - new_att_army;
        let real_def_loss = def_army - new_def_army;
        self.countries[att].army = new_att_army;
        self.countries[def].army = new_def_army;
        if att == war.a {
            war.losses_a += real_att_loss;
            war.losses_b += real_def_loss;
        } else {
            war.losses_b += real_att_loss;
            war.losses_a += real_def_loss;
        }

        if front.progress < 1.0 {
            // Prolonged fighting grinds down the region's fortifications.
            let wear = 0.012 * (region_def.max(1.0) / 10.0).sqrt() as f32;
            let new_fort = (self.region_mil[target].fort - wear).max(0.0);
            if (new_fort - self.region_mil[target].fort).abs() > 1e-6 {
                self.region_mil[target].fort = new_fort;
                self.visual_version = self.visual_version.wrapping_add(1);
            }
            let keep = self.defender_keep_count(target, front.progress);
            self.cull_region_defenders(target, def, keep);
            return false;
        }

        if self.owner[target] != Some(def) {
            return false;
        }
        let cost = self.capture_cost(target, naval);
        if self.countries[att].army + 1e-9 < cost {
            // Not enough troops to garrison the region yet: hold the front
            // just short of completion while reinforcements arrive. One
            // stubborn defender of the region stays alive at this stage.
            front.progress = 0.98;
            let keep = self.defender_keep_count(target, front.progress);
            self.cull_region_defenders(target, def, keep);
            return false;
        }

        // The last regional defenders fall before the region changes hands.
        self.cull_region_defenders(target, def, 0);

        self.countries[att].army = (self.countries[att].army - cost).max(0.0);

        let att_name = self.countries[att].name.clone();
        let def_name = self.countries[def].name.clone();
        let region_name = self.data.regions[target].name.clone();
        let col = self.countries[att].color;
        self.transfer_region_raw(target, Some(att));
        // Storming a region ruins fortifications (-60%) and damages part of
        // its military base (-25%); peaceful transfers keep levels intact.
        let m = &mut self.region_mil[target];
        m.fort = ((m.fort * 0.4) * 10.0).round() / 10.0;
        m.recruit = ((m.recruit * 0.75) * 10.0).round() / 10.0;
        let text = if naval {
            format!(
                "Морской десант {} захватывает область {} у {} (−{:.0} армии)",
                att_name, region_name, def_name, cost
            )
        } else {
            format!(
                "{} захватывает область {} у {} (−{:.0} армии)",
                att_name, region_name, def_name, cost
            )
        };
        self.log(EventKind::Capture, text);
        self.pending_captures.push((target, col));
        war.focus = Some(target);
        war.last_capture_day = self.day;
        self.handle_loss(def);
        true
    }

    fn advance_war(&mut self, key: (usize, usize)) {
        let Some(mut war) = self.wars.remove(&key) else {
            return;
        };
        let (a, b) = (war.a, war.b);
        if !self.countries[a].alive || !self.countries[b].alive {
            return;
        }
        self.fill_fronts(&mut war);
        let war_fronts = war.fronts.len().max(1);
        let mut survivors = Vec::with_capacity(war.fronts.len());
        for mut front in std::mem::take(&mut war.fronts) {
            let valid = self.owner[front.from] == Some(front.attacker)
                && self.owner[front.target] == Some(front.defender);
            if !valid {
                continue;
            }
            let before = front.progress;
            let captured = self.resolve_front(&mut front, &mut war, war_fronts);
            if captured {
                continue;
            }
            let stuck = front.progress <= before + 0.002;
            if stuck {
                front.stall_days = front.stall_days.saturating_add(1);
            } else {
                front.stall_days = 0;
            }
            let stall_limit = if front.progress >= 0.95 { 12 } else { 6 };
            if front.stall_days >= stall_limit {
                // This offensive ran out of steam: let another stretch of
                // border (or the other side) take over next day.
                continue;
            }
            survivors.push(front);
        }
        war.fronts = survivors;
        self.fill_fronts(&mut war);
        if war.fronts.is_empty() {
            war.stalled_days += 1;
        } else {
            war.stalled_days = 0;
        }
        if self.countries[a].alive && self.countries[b].alive {
            self.wars.insert(key, war);
        }
    }

    /// Neighbouring countries gradually explore and annex adjacent unowned
    /// (unknown) lands. There is no war, no front, no defender losses and no
    /// army cost — the white areas simply become part of the neighbouring state.
    fn maybe_settle_unknown_lands(&mut self) {
        if !self.owner.iter().any(Option::is_none) {
            return;
        }
        let mut claims: Vec<(usize, usize)> = Vec::new();
        for cid in 0..self.countries.len() {
            if !self.countries[cid].alive {
                continue;
            }
            let mut candidates: Vec<usize> = Vec::new();
            for &rid in &self.owned[cid] {
                for &nb in &self.data.adj[rid] {
                    if self.owner[nb].is_none() && !candidates.contains(&nb) {
                        candidates.push(nb);
                    }
                }
            }
            if candidates.is_empty() {
                continue;
            }
            if self.rng.f32() >= UNKNOWN_SETTLE_CHANCE {
                continue;
            }
            let idx = (self.rng.next_u64() as usize) % candidates.len();
            claims.push((cid, candidates[idx]));
        }
        for (cid, rid) in claims {
            self.occupy_unknown_region(cid, rid);
        }
    }

    fn maybe_start_ai_war(&mut self) {
        if !self.ai_wars
            || self.wars.len() >= MAX_AI_WARS
            || self.day < AI_WAR_MIN_DAY
            || self.day.saturating_sub(self.last_ai_war_day) < AI_WAR_COOLDOWN
        {
            return;
        }
        if self.rng.f32() >= AI_WAR_CHANCE {
            return;
        }

        let mut land: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut sea: BTreeSet<(usize, usize)> = BTreeSet::new();
        for (rid, o) in self.owner.iter().enumerate() {
            let Some(a) = *o else { continue };
            if !self.countries[a].alive || self.country_at_war(a) {
                continue;
            }
            for &nb in &self.data.land_adj[rid] {
                if let Some(b) = self.owner[nb] {
                    if a < b
                        && self.countries[b].alive
                        && !self.country_at_war(b)
                        && !self.wars.contains_key(&(a, b))
                    {
                        land.insert((a, b));
                    }
                }
            }
            for &nb in &self.data.sea_adj[rid] {
                if let Some(b) = self.owner[nb] {
                    if a < b
                        && self.countries[b].alive
                        && !self.country_at_war(b)
                        && !self.wars.contains_key(&(a, b))
                    {
                        sea.insert((a, b));
                    }
                }
            }
        }

        let mut list: Vec<(usize, usize)> = land.into_iter().collect();
        let sea_list: Vec<(usize, usize)> = sea.into_iter().collect();
        if !sea_list.is_empty() && (list.is_empty() || self.rng.f32() < 0.25) {
            list = sea_list;
        }
        if list.is_empty() {
            return;
        }
        let weights: Vec<f64> = list
            .iter()
            .map(|&(a, b)| {
                self.countries[a].ideology.aggression() * self.countries[b].ideology.aggression()
            })
            .collect();
        let total: f64 = weights.iter().sum();
        let mut roll = self.rng.f32() as f64 * total;
        let mut idx = list.len() - 1;
        for (i, weight) in weights.iter().enumerate() {
            if roll < *weight {
                idx = i;
                break;
            }
            roll -= weight;
        }
        let (a, b) = list[idx];
        if self.declare_war(a, b) {
            self.last_ai_war_day = self.day;
        }
    }

    /// Daily chance for a war to end in peace: stalled fronts, long quiet
    /// periods and costly wars of attrition that produce no captures.
    fn peace_chance_for(&self, war: &War) -> f64 {
        let age = self.day.saturating_sub(war.start_day);
        let quiet = self.day.saturating_sub(war.last_capture_day);
        if war.stalled_days > 10 {
            return 1.0;
        }
        let mut chance = if age > 320 {
            0.008
        } else if quiet > 140 {
            0.004
        } else {
            0.0
        };
        let ma = self.max_army(war.a).max(1.0);
        let mb = self.max_army(war.b).max(1.0);
        let wear = (war.losses_a / ma).min(4.0) + (war.losses_b / mb).min(4.0);
        if age > 60 && quiet > 25 && wear > 1.0 {
            chance += (wear - 1.0) * 0.005;
            if quiet > 60 {
                chance += (wear - 1.0) * 0.004;
            }
        }
        chance.min(0.2)
    }

    fn consider_peace(&mut self) {
        let keys: Vec<(usize, usize)> = self.wars.keys().copied().collect();
        let mut peace = Vec::new();
        for key in keys {
            let chance = self.wars.get(&key).map_or(0.0, |w| self.peace_chance_for(w));
            if chance > 0.0 && (self.rng.f32() as f64) < chance {
                peace.push(key);
            }
        }
        for (a, b) in peace {
            self.make_peace(a, b);
        }
    }

    fn update_ships(&mut self) {
        let mut active: Vec<(usize, usize, [f32; 2], [f32; 2])> = Vec::new();
        for war in self.wars.values() {
            for front in &war.fronts {
                if front.kind == FrontKind::Naval
                    && self.owner[front.target] == Some(front.defender)
                {
                    active.push((
                        front.attacker,
                        front.target,
                        self.data.regions[front.from].label,
                        self.data.regions[front.target].label,
                    ));
                }
            }
        }
        self.ships.retain(|s| {
            active
                .iter()
                .any(|(owner, target, _, _)| *owner == s.owner && *target == s.target)
        });
        for (owner, target, from, to) in active {
            let existing = self
                .ships
                .iter()
                .filter(|s| s.owner == owner && s.target == target)
                .count();
            for k in existing..3 {
                self.ships.push(Ship {
                    owner,
                    target,
                    from,
                    to,
                    t: (k as f32 * 0.31).min(0.95),
                    dir: 1.0,
                    speed: 0.05 + 0.008 * k as f32,
                });
            }
        }
        for ship in &mut self.ships {
            ship.t += ship.speed * ship.dir;
            if ship.t >= 1.0 {
                ship.t = 1.0;
                ship.dir = -1.0;
            } else if ship.t <= 0.0 {
                ship.t = 0.0;
                ship.dir = 1.0;
            }
        }
    }

    // -----------------------------------------------------------------
    // Soldier dots
    // -----------------------------------------------------------------

    fn defender_count_for(&self, rid: usize) -> usize {
        let defense = self.region_defense(rid);
        (4.0 + defense * 0.32).round().clamp(4.0, 16.0) as usize
    }

    /// How many regional defenders survive at a given occupation progress.
    /// Even at 0.98 one defender holds out; the region is captured together
    /// with the death of the last one.
    fn defender_keep_count(&self, rid: usize, progress: f32) -> usize {
        let total = self.defender_count_for(rid);
        if progress >= 1.0 {
            0
        } else {
            let p = progress.clamp(0.0, 1.0);
            (((1.0 - p) * total as f32).ceil() as usize).clamp(1, total)
        }
    }

    fn cull_region_defenders(&mut self, region: usize, defender: usize, keep: usize) {
        self.soldiers.retain(|s| {
            !(s.side == SoldierSide::Defender
                && s.owner == defender
                && s.region == region
                && s.slot as usize >= keep)
        });
    }

    fn active_land_fronts(&self) -> Vec<ActiveFront> {
        let mut out = Vec::new();
        for (&key, war) in &self.wars {
            for front in &war.fronts {
                if front.kind != FrontKind::Land {
                    continue;
                }
                if self.owner.get(front.from).copied().flatten() != Some(front.attacker)
                    || self.owner.get(front.target).copied().flatten() != Some(front.defender)
                {
                    continue;
                }
                out.push(ActiveFront {
                    key,
                    attacker: front.attacker,
                    defender: front.defender,
                    from: front.from,
                    target: front.target,
                });
            }
        }
        out
    }

    fn spawn_attackers(&mut self, f: &ActiveFront) {
        for slot in 0..ATTACKER_SQUAD_SIZE {
            let seed = (f.key.0 as u32).wrapping_mul(0x9E37_79B1)
                ^ (f.key.1 as u32).wrapping_mul(0x85EB_CA6B)
                ^ (f.target as u32).wrapping_mul(0xC2B2_AE35)
                ^ (f.from as u32).wrapping_mul(0x27D4_EB2F)
                ^ (slot as u32).wrapping_mul(0x1656_67B1)
                ^ 0x1F83_D9AB;
            let start = region_offset(&self.data, f.from, seed, 0.20);
            let goal = region_offset(&self.data, f.target, seed ^ 0x6C8E_9CF5, 0.25);
            let dx = goal[0] - start[0];
            let dy = goal[1] - start[1];
            let distance = (dx * dx + dy * dy).sqrt();
            let speed =
                (distance / SOLDIER_TRAVEL_DAYS).clamp(SOLDIER_MIN_SPEED, SOLDIER_MAX_SPEED);
            self.soldiers.push(Soldier {
                owner: f.attacker,
                enemy: f.defender,
                war: f.key,
                region: f.target,
                from: f.from,
                side: SoldierSide::Attacker,
                slot: slot as u8,
                pos: start,
                prev_pos: start,
                goal,
                speed,
                spawn_day: self.day,
            });
        }
    }

    fn spawn_defenders(&mut self, f: &ActiveFront) {
        let count = self.defender_count_for(f.target);
        for slot in 0..count {
            let seed = (f.target as u32).wrapping_mul(0x9E37_79B1)
                ^ (f.defender as u32).wrapping_mul(0x85EB_CA6B)
                ^ (slot as u32).wrapping_mul(0xC2B2_AE35)
                ^ 0x51ED_270B;
            let pos = region_offset(&self.data, f.target, seed, 0.30);
            self.soldiers.push(Soldier {
                owner: f.defender,
                enemy: f.attacker,
                war: f.key,
                region: f.target,
                from: f.from,
                side: SoldierSide::Defender,
                slot: slot as u8,
                pos,
                prev_pos: pos,
                goal: pos,
                speed: 0.0,
                spawn_day: self.day,
            });
        }
    }

    /// Match soldier squads to active land fronts. Obsolete squads disappear
    /// immediately when a front is captured, replaced or a peace is signed.
    fn sync_soldiers(&mut self) {
        let fronts = self.active_land_fronts();
        self.soldiers.retain(|s| match s.side {
            SoldierSide::Attacker => fronts.iter().any(|f| {
                f.key == s.war
                    && f.attacker == s.owner
                    && f.defender == s.enemy
                    && f.target == s.region
                    && f.from == s.from
            }),
            SoldierSide::Defender => fronts
                .iter()
                .any(|f| f.defender == s.owner && f.target == s.region),
        });

        for f in &fronts {
            let has_attackers = self.soldiers.iter().any(|s| {
                s.side == SoldierSide::Attacker
                    && s.war == f.key
                    && s.owner == f.attacker
                    && s.enemy == f.defender
                    && s.region == f.target
                    && s.from == f.from
            });
            if !has_attackers {
                self.spawn_attackers(f);
            }
        }
        for f in &fronts {
            let has_defenders = self.soldiers.iter().any(|s| {
                s.side == SoldierSide::Defender && s.owner == f.defender && s.region == f.target
            });
            if !has_defenders {
                self.spawn_defenders(f);
            }
        }
    }

    /// Advance the visual soldier squads by one simulation day.
    fn update_soldiers(&mut self) {
        self.sync_soldiers();
        let day = self.day;
        for s in &mut self.soldiers {
            s.prev_pos = s.pos;
            if s.side == SoldierSide::Attacker && s.spawn_day < day {
                let dx = s.goal[0] - s.pos[0];
                let dy = s.goal[1] - s.pos[1];
                let dist = (dx * dx + dy * dy).sqrt();
                if dist > 1e-6 {
                    let step = s.speed.min(dist);
                    s.pos[0] += dx / dist * step;
                    s.pos[1] += dy / dist * step;
                }
            }
        }
    }

    /// Data for the renderer: each active front paints a growing slice of its
    /// target region in the attacker's colour.
    pub fn front_views(&self) -> Vec<FrontView> {
        let mut views = Vec::new();
        for war in self.wars.values() {
            for front in &war.fronts {
                if self.owner[front.target] == Some(front.defender)
                    && self.owner[front.from] == Some(front.attacker)
                {
                    views.push(FrontView {
                        target: front.target,
                        from: front.from,
                        progress: front.progress,
                        color: self.countries[front.attacker].color,
                        naval: front.kind == FrontKind::Naval,
                    });
                }
            }
        }
        views
    }

    /// Advance the simulation by one day.
    pub fn tick_day(&mut self) {
        self.day += 1;
        let n = self.countries.len();
        // Economy: armies grow over time from the value of owned regions.
        for cid in 0..n {
            if !self.countries[cid].alive {
                continue;
            }
            let growth = self.army_growth(cid);
            let max = self.max_army(cid);
            if self.countries[cid].army < max {
                self.countries[cid].army = (self.countries[cid].army + growth).min(max);
            }
        }

        self.maybe_settle_unknown_lands();
        self.maybe_start_ai_war();
        self.maybe_change_ideologies();

        // Battles: every active front of every war advances simultaneously.
        let keys: Vec<(usize, usize)> = self.wars.keys().copied().collect();
        for key in keys {
            self.advance_war(key);
        }
        self.wars
            .retain(|&(a, b), _| self.countries[a].alive && self.countries[b].alive);

        self.consider_peace();
        self.update_ships();
        self.update_soldiers();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_pair_sharing_border(g: &Game) -> (usize, usize, usize) {
        for (rid, o) in g.owner.iter().enumerate() {
            if let Some(a) = *o {
                for &nb in &g.data.land_adj[rid] {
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

    fn country_id(g: &Game, code: &str) -> usize {
        g.data
            .countries
            .iter()
            .position(|c| c.code == code)
            .unwrap_or_else(|| panic!("country {code} not found"))
    }

    #[test]
    fn map_loads_with_regions_and_adjacency() {
        let g = Game::new(42);
        assert!(
            g.data.regions.len() > 1000,
            "the map should keep its detailed administrative regions"
        );
        assert_eq!(g.data.countries.len(), 62);
        assert!(g.data.adj.iter().all(|a| !a.is_empty()));
        assert!(g.countries.iter().all(|c| c.alive));
        // Microstates are represented by one region each, and Vatican is gone.
        for code in ["AD", "LI", "LU", "MC", "MT", "SM"] {
            let cid = g
                .data
                .countries
                .iter()
                .position(|c| c.code == code)
                .unwrap();
            assert_eq!(g.owned[cid].len(), 1, "{code} should be a single region");
        }
        let france = country_id(&g, "FR");
        let moldova = country_id(&g, "MD");
        assert!(
            g.owned[france].len() >= 90,
            "France should be split into its administrative departments"
        );
        assert_eq!(
            g.owned[moldova].len(),
            10,
            "Moldova should be split into 10 regions"
        );
        assert!(g.data.countries.iter().all(|c| c.code != "VA"));
        // The map reaches the Urals and includes the Caucasus and western
        // Central Asia / Middle East.
        for code in [
            "GE", "AM", "AZ", "KZ", "UZ", "TM", "IR", "IQ", "SY", "LB", "AF",
        ] {
            country_id(&g, code);
        }
        for code in ["MA", "DZ", "TN", "LY", "EG"] {
            let cid = country_id(&g, code);
            assert!(
                !g.owned[cid].is_empty(),
                "{code} should have visible regions"
            );
        }
        assert!(
            g.data
                .regions
                .iter()
                .any(|r| r.name == "Свердловская область")
        );
        assert!(g.countries.iter().all(|c| c.capital.is_some()));
        assert!(g.data.land_adj.iter().any(|a| !a.is_empty()));
        assert!(g.data.sea_adj.iter().any(|a| !a.is_empty()));
    }

    #[test]
    fn land_and_sea_links_are_kept_apart() {
        let g = Game::new(42);
        // France and Britain have no land border but do have a sea route.
        let fr = country_id(&g, "FR");
        let gb = country_id(&g, "GB");
        assert!(
            g.data
                .sea_adj
                .iter()
                .enumerate()
                .any(|(rid, nbs)| g.data.regions[rid].country == fr
                    && nbs.iter().any(|&nb| g.data.regions[nb].country == gb)),
            "FR-GB should be connected by sea"
        );
        assert!(
            !g.data
                .land_adj
                .iter()
                .enumerate()
                .any(|(rid, nbs)| g.data.regions[rid].country == fr
                    && nbs.iter().any(|&nb| g.data.regions[nb].country == gb)),
            "FR-GB should not be a land border"
        );
        // Germany and France share a land border.
        let de = country_id(&g, "DE");
        assert!(
            g.data
                .land_adj
                .iter()
                .enumerate()
                .any(|(rid, nbs)| g.data.regions[rid].country == de
                    && nbs.iter().any(|&nb| g.data.regions[nb].country == fr)),
            "DE-FR should share a land border"
        );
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
        let mut g = Game::new_scenario(12345, Scenario::Modern2022);
        let a = country_id(&g, "FR");
        let b = country_id(&g, "DE");
        assert!(g.declare_war(a, b));
        assert!(!g.declare_war(a, b));
        let v0 = g.map_version;
        for _ in 0..120 {
            g.tick_day();
        }
        assert!(g.map_version > v0, "war produced no captures");
        assert!(!g.pending_captures.is_empty());
        // Peace ends the war (unless somebody was already wiped out).
        assert!(g.make_peace(a, b) || !g.alive(a) || !g.alive(b));
    }

    #[test]
    fn war_produces_captures() {
        let mut g = Game::new(999);
        let de = country_id(&g, "DE");
        let fr = country_id(&g, "FR");
        assert!(g.declare_war(de, fr));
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

    #[test]
    fn capture_progress_is_gradual() {
        let mut g = Game::new_scenario(2024, Scenario::Modern2022);
        let a = country_id(&g, "FR");
        let b = country_id(&g, "DE");
        assert!(g.declare_war(a, b));
        g.tick_day();
        let war = g.wars.values().next().expect("war should exist");
        assert!(
            !war.fronts.is_empty(),
            "war should have fronts after one day"
        );
        assert!(
            war.fronts.iter().any(|f| f.progress > 0.0),
            "at least one front should be advancing"
        );
        assert!(
            war.fronts.iter().all(|f| f.progress < 1.0),
            "no region should fall in one day"
        );
    }

    #[test]
    fn territory_is_measured_by_country_area_not_region_count() {
        let mut g = Game::new(42);
        assert!(g.data.regions.iter().all(|r| r.area > 0.0));
        let fr = country_id(&g, "FR");
        let de = country_id(&g, "DE");
        assert!(g.country_area(fr) > g.country_area(de));
        assert!(g.territory_units(fr) > g.territory_units(de));
        let share = g.country_area(fr) / g.map_area * 100.0;
        assert!((g.country_area_share(fr) - share).abs() < 1e-9);
        let expected_max =
            (20.0 + g.total_value(de) * 3.5 + g.territory_units(de) * 1.5) * g.mobilization_mult(de);
        assert!((g.max_army(de) - expected_max).abs() < 1e-9);

        // A single huge region must count as more than one average region.
        let big = g
            .data
            .regions
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.area.total_cmp(&b.1.area))
            .unwrap()
            .0;
        let cid = g.new_country_from_region(big).unwrap();
        assert_eq!(g.region_count(cid), 1);
        assert!(g.territory_units(cid) > 1.0);
        assert!((g.country_area(cid) - g.data.regions[big].area as f64).abs() < 1e-9);
    }

    #[test]
    fn war_opens_and_advances_several_fronts_at_once() {
        let mut g = Game::new(999);
        let de = country_id(&g, "DE");
        let fr = country_id(&g, "FR");
        assert!(g.declare_war(de, fr));
        g.tick_day();
        let key = (de.min(fr), de.max(fr));
        let war = &g.wars[&key];
        assert!(
            war.fronts.len() >= 2,
            "a broad border should be attacked in several places at once"
        );
        assert!(war.fronts.len() <= MAX_FRONTS_PER_WAR);
        let targets: BTreeSet<usize> = war.fronts.iter().map(|f| f.target).collect();
        assert_eq!(targets.len(), war.fronts.len(), "front targets must differ");
        assert!(
            war.fronts.iter().all(|f| f.progress > 0.0),
            "all simultaneous fronts should advance on the same day"
        );
        assert_eq!(g.front_views().len(), war.fronts.len());
    }

    #[test]
    fn two_fronts_can_capture_regions_on_the_same_day() {
        let mut g = Game::new(999);
        let de = country_id(&g, "DE");
        let fr = country_id(&g, "FR");
        assert!(g.declare_war(de, fr));
        g.tick_day();
        let key = (de.min(fr), de.max(fr));
        g.grant_army(de, 5000.0);
        g.grant_army(fr, 5000.0);

        let expected: Vec<(usize, usize, usize)> = {
            let war = g.wars.get_mut(&key).unwrap();
            war.fronts
                .iter_mut()
                .take(2)
                .map(|f| {
                    f.progress = 1.5;
                    (f.target, f.attacker, f.defender)
                })
                .collect()
        };
        assert_eq!(
            expected.len(),
            2,
            "need two fronts for a simultaneous capture"
        );
        let before = g.pending_captures.len();
        g.tick_day();
        let captured: Vec<usize> = g.pending_captures[before..]
            .iter()
            .map(|&(rid, _)| rid)
            .collect();
        for (target, attacker, defender) in expected {
            assert_eq!(
                g.owner[target],
                Some(attacker),
                "target {target} should fall to its attacker"
            );
            assert_ne!(attacker, defender);
            assert!(
                captured.contains(&target),
                "both fronts should capture their regions in the same day"
            );
        }
    }

    #[test]
    fn naval_war_spawns_ships() {
        let mut g = Game::new(77);
        let fr = country_id(&g, "FR");
        let gb = country_id(&g, "GB");
        assert!(g.declare_war(fr, gb));
        for _ in 0..5 {
            g.tick_day();
        }
        assert!(
            g.wars
                .values()
                .any(|w| w.fronts.iter().any(|f| f.kind == FrontKind::Naval)),
            "FR-GB should fight across the sea"
        );
        assert!(!g.ships.is_empty(), "a naval front should have ships");
    }

    #[test]
    fn countries_without_contact_cannot_declare_war() {
        let g = Game::new(5);
        // Iceland has no land border and no short sea route to the mainland.
        let is = country_id(&g, "IS");
        let mut found = false;
        for other in 0..g.countries.len() {
            if other != is && g.alive(other) && !g.has_contact(is, other) {
                found = true;
                break;
            }
        }
        assert!(found, "some country should be out of reach of Iceland");
    }

    #[test]
    fn land_links_include_regions_of_the_same_country() {
        let g = Game::new(42);
        let same_country_links = g
            .data
            .land_adj
            .iter()
            .enumerate()
            .map(|(rid, nbs)| {
                nbs.iter()
                    .filter(|&&nb| g.data.regions[rid].country == g.data.regions[nb].country)
                    .count()
            })
            .sum::<usize>();
        assert!(
            same_country_links > 500,
            "internal region borders are needed for wars to keep advancing"
        );
    }

    #[test]
    fn army_grows_over_time_and_caps_at_support() {
        let mut g = Game::new(42);
        let cid = country_id(&g, "DE");
        let growth = g.army_growth(cid);
        assert!(growth > 0.0, "army should grow every day");
        g.countries[cid].army = 1.0;
        g.tick_day();
        assert!((g.countries[cid].army - (1.0 + growth)).abs() < 1e-6);
        let max = g.max_army(cid);
        g.countries[cid].army = max - 0.01;
        g.tick_day();
        assert!((g.countries[cid].army - max).abs() < 1e-6);
        // Growth never reduces an army granted above the support cap.
        g.countries[cid].army = max + 25.0;
        g.tick_day();
        assert!((g.countries[cid].army - (max + 25.0)).abs() < 1e-6);
    }

    #[test]
    fn capture_cost_depends_on_region_and_is_paid() {
        let mut g = Game::new(42);
        let min_cost = g
            .data
            .regions
            .iter()
            .enumerate()
            .filter(|(_, r)| r.value == 1)
            .map(|(rid, _)| g.capture_cost(rid, false))
            .fold(f64::INFINITY, f64::min);
        let max_cost = g
            .data
            .regions
            .iter()
            .enumerate()
            .filter(|(_, r)| r.value == 6)
            .map(|(rid, _)| g.capture_cost(rid, false))
            .fold(0.0_f64, f64::max);
        assert!(min_cost > 0.0);
        assert!(
            max_cost > min_cost,
            "more valuable regions should cost more army"
        );
        let rid = g.owned[0][0];
        assert!(g.capture_cost(rid, true) > g.capture_cost(rid, false));

        // Now force a single capture and verify the region cost is subtracted.
        let (a, b, from) = find_pair_sharing_border(&g);
        let target = g.data.land_adj[from]
            .iter()
            .copied()
            .find(|&nb| g.owner[nb] == Some(b))
            .expect("border target");
        let cost = g.capture_cost(target, false);
        let cur_a = g.countries[a].army;
        let cur_b = g.countries[b].army;
        g.grant_army(a, 5000.0 - cur_a);
        g.grant_army(b, -cur_b);
        let mut front = Front {
            attacker: a,
            defender: b,
            from,
            target,
            progress: 1.5,
            kind: FrontKind::Land,
            stall_days: 0,
        };
        let key = (a.min(b), a.max(b));
        let mut war = War {
            a: key.0,
            b: key.1,
            fronts: Vec::new(),
            start_day: g.day,
            last_capture_day: g.day,
            focus: None,
            stalled_days: 0,
            losses_a: 0.0,
            losses_b: 0.0,
        };
        assert!(g.resolve_front(&mut front, &mut war, 1));
        assert_eq!(g.owner[target], Some(a));
        assert!(
            g.countries[a].army <= 5000.0 - cost + 1e-9,
            "capturing a region must spend its cost in army"
        );
    }

    #[test]
    fn combat_outcomes_vary_with_fortune() {
        let mut g1 = Game::new(42);
        let mut g2 = Game::new(43);
        let de = country_id(&g1, "DE");
        let fr = country_id(&g1, "FR");
        assert!(g1.declare_war(de, fr));
        assert!(g2.declare_war(de, fr));
        g1.tick_day();
        g2.tick_day();
        let key = (de.min(fr), de.max(fr));
        let p1: f32 = g1.wars[&key].fronts.iter().map(|f| f.progress).sum();
        let p2: f32 = g2.wars[&key].fronts.iter().map(|f| f.progress).sum();
        assert!(
            (p1 - p2).abs() > 1e-6,
            "same war under different fortune should not play out identically"
        );
    }

    #[test]
    fn peer_war_faces_resistance_and_does_not_steamroll() {
        let mut g = Game::new(999);
        let de = country_id(&g, "DE");
        let pl = country_id(&g, "PL");
        let v0 = g.map_version;
        assert!(g.declare_war(de, pl));
        for _ in 0..120 {
            g.tick_day();
        }
        assert!(
            g.map_version > v0,
            "war should still capture border regions"
        );
        assert!(
            g.alive(de) && g.alive(pl),
            "equal neighbours should resist instead of being steamrolled in months; Germany {} regions, Poland {} regions",
            g.owned[de].len(),
            g.owned[pl].len()
        );
        let mut ctrl = Game::new(999);
        for _ in 0..120 {
            ctrl.tick_day();
        }
        assert!(
            g.countries[de].army < ctrl.countries[de].army
                || g.countries[pl].army < ctrl.countries[pl].army,
            "war should visibly drain armies compared to peace"
        );
    }

    #[test]
    fn scenario_1939_starts_with_borders_and_opening_wars() {
        let g = Game::new_scenario(42, Scenario::Europe1939);
        assert_eq!(g.data.countries.len(), 36);
        assert!(
            g.countries
                .iter()
                .enumerate()
                .all(|(cid, c)| c.alive && !g.owned[cid].is_empty() && c.capital.is_some())
        );
        assert_eq!(g.date_string(), "1 сентября 1939");

        let ger = country_id(&g, "GER");
        let pol = country_id(&g, "POL");
        let fra = country_id(&g, "FRA");
        let gbr = country_id(&g, "GBR");
        let svk = country_id(&g, "SVK");
        assert!(g.is_at_war(ger, pol));
        assert!(g.is_at_war(ger, fra));
        assert!(g.is_at_war(ger, gbr));
        assert!(g.is_at_war(svk, pol));
        assert_eq!(g.wars.len(), 4);
        assert!(
            g.wars.values().all(|w| !w.fronts.is_empty()),
            "opening fronts should already be visible while paused"
        );
        assert!(g.events.iter().any(|e| e.kind == EventKind::War));

        let region = |name: &str| {
            g.data
                .regions
                .iter()
                .position(|r| r.name == name)
                .unwrap_or_else(|| panic!("region {name} not found"))
        };
        let lit = country_id(&g, "LIT");
        let ita = country_id(&g, "ITA");
        let rom = country_id(&g, "ROM");
        assert_eq!(g.owner[region("Вена")], Some(ger));
        assert_eq!(g.owner[region("Калининградская область")], Some(ger));
        assert_eq!(g.owner[region("Львовская область")], Some(pol));
        assert_eq!(g.owner[region("Гродненская область")], Some(pol));
        assert_eq!(g.owner[region("Истрийская жупания")], Some(ita));
        assert_eq!(g.owner[region("Добричская область")], Some(rom));
        assert_eq!(g.countries[ger].name, "Третий рейх");
        assert_eq!(
            g.countries[ger].ideology,
            Ideology::NationalSocialism,
            "1939 Germany should start national-socialist"
        );
        assert_eq!(g.countries[pol].ideology, Ideology::Authoritarianism);
        assert_eq!(
            g.countries[country_id(&g, "SUN")].ideology,
            Ideology::Communism
        );
        assert_eq!(
            g.countries[country_id(&g, "GBR")].ideology,
            Ideology::Monarchy
        );
        assert_eq!(
            g.countries[country_id(&g, "FRA")].ideology,
            Ideology::Democracy
        );
        assert_eq!(g.countries[ita].ideology, Ideology::Fascism);
        assert_eq!(g.countries[ger].capital_name, "Берлин");
        assert_eq!(g.countries[pol].capital_name, "Варшава");
        assert_eq!(g.countries[lit].capital_name, "Каунас");
        assert_eq!(g.owner[region("Кахетия")], Some(country_id(&g, "SUN")));
        assert_eq!(g.owner[region("Тегеран")], Some(country_id(&g, "IRN")));
        assert_eq!(g.owner[region("Багдад")], Some(country_id(&g, "IRQ")));
        assert_eq!(g.owner[region("Герат")], Some(country_id(&g, "AFG")));
    }

    #[test]
    fn scenario_1812_starts_with_borders_and_opening_wars() {
        let mut g = Game::new_scenario(42, Scenario::Napoleonic1812);
        assert_eq!(g.data.countries.len(), 25);
        assert!(
            g.countries
                .iter()
                .enumerate()
                .all(|(cid, c)| c.alive && !g.owned[cid].is_empty() && c.capital.is_some()),
            "every 1812 country should own land and have a capital"
        );
        assert_eq!(g.date_string(), "24 июня 1812");

        let fra = country_id(&g, "FRA");
        let rus = country_id(&g, "RUS");
        let gbr = country_id(&g, "GBR");
        let aut = country_id(&g, "AUT");
        let pru = country_id(&g, "PRU");
        let war = country_id(&g, "WAR");
        let esp = country_id(&g, "ESP");
        assert!(g.is_at_war(fra, rus));
        assert!(g.is_at_war(fra, gbr));
        assert!(g.is_at_war(fra, esp));
        assert!(g.is_at_war(pru, rus));
        assert_eq!(g.wars.len(), 4, "every opening war should have contact");
        assert!(
            g.wars.values().all(|w| !w.fronts.is_empty()),
            "opening fronts should already be visible while paused"
        );
        assert!(g.events.iter().any(|e| e.kind == EventKind::War));
        assert!(
            !g.events
                .iter()
                .any(|e| e.text.contains("не имеют общей границы")),
            "opening wars should not be skipped for missing contact"
        );

        let region = |name: &str| {
            g.data
                .regions
                .iter()
                .position(|r| r.name == name)
                .unwrap_or_else(|| panic!("region {name} not found"))
        };
        assert_eq!(g.owner[region("Подляское воеводство")], Some(fra));
        assert_eq!(g.owner[region("Каталония")], Some(fra));
        assert_eq!(g.owner[region("Москва")], Some(rus));
        assert_eq!(g.owner[region("Санкт-Петербург")], Some(rus));
        assert_eq!(g.owner[region("Большой Лондон")], Some(gbr));
        assert_eq!(g.owner[region("Вена")], Some(aut));
        assert_eq!(g.owner[region("Берлин")], Some(pru));
        assert_eq!(g.owner[region("Мазовецкое воеводство")], Some(war));

        assert_eq!(g.countries[fra].name, "Французская империя");
        assert_eq!(g.countries[rus].name, "Российская империя");
        assert_eq!(g.countries[fra].capital_name, "Париж");
        assert_eq!(g.countries[rus].capital_name, "Санкт-Петербург");
        assert_eq!(g.countries[gbr].capital_name, "Лондон");
        assert_eq!(g.countries[aut].capital_name, "Вена");
        assert_eq!(g.countries[pru].capital_name, "Берлин");
        assert_eq!(g.countries[war].capital_name, "Варшава");
        assert_eq!(g.countries[fra].ideology, Ideology::Authoritarianism);
        assert_eq!(g.countries[rus].ideology, Ideology::Monarchy);

        let v0 = g.map_version;
        for _ in 0..60 {
            g.tick_day();
        }
        assert!(
            g.map_version > v0,
            "opening wars should capture regions once time runs"
        );
        assert!(g.alive(fra) && g.alive(rus) && g.alive(gbr));
    }

    #[test]
    fn ideologies_can_be_imposed_inherited_and_affect_growth() {
        let mut g = Game::new_scenario(42, Scenario::Europe1939);
        let ger = country_id(&g, "GER");
        assert!(!g.set_ideology(ger, Ideology::NationalSocialism));
        assert!(g.set_ideology(ger, Ideology::Democracy));
        assert_eq!(g.countries[ger].ideology, Ideology::Democracy);
        assert_eq!(g.countries[ger].ideology_since, g.day);
        assert!(g.events.iter().any(|e| e.kind == EventKind::Ideology));

        // Modern Germany keeps its normal name and starts as a democracy.
        let mut modern = Game::new(100);
        let de = country_id(&modern, "DE");
        assert_eq!(modern.countries[de].name, "Германия");
        assert_eq!(modern.countries[de].ideology, Ideology::Democracy);
        let base_growth = modern.army_growth(de);
        assert!(modern.set_ideology(de, Ideology::NationalSocialism));
        assert!(
            modern.army_growth(de) > base_growth,
            "ideology should change army growth"
        );

        // A newly independent region inherits the parent country's ideology.
        let rid = modern.owned[de][0];
        let new_id = modern.new_country_from_region(rid).unwrap();
        assert_eq!(
            modern.countries[new_id].ideology,
            Ideology::NationalSocialism
        );
    }

    #[test]
    fn countries_change_ideology_over_time_with_chance() {
        let mut g = Game::new_scenario(123, Scenario::Modern2022);
        let before: Vec<Ideology> = g.countries.iter().map(|c| c.ideology).collect();

        // Fresh governments are stable for a while.
        g.day = 10;
        g.maybe_change_ideologies();
        assert!(
            g.countries
                .iter()
                .zip(before.iter())
                .all(|(c, old)| c.ideology == *old)
        );

        // Over several years rare ideological shifts should happen, at most
        // one per cooldown window, just like AI wars.
        let mut changes = 0;
        let mut last_change: Option<u32> = None;
        for _ in 0..4000 {
            g.day += 1;
            let before_events = g.events.len();
            g.maybe_change_ideologies();
            if g.events.len() > before_events {
                let changed = g.events[before_events..]
                    .iter()
                    .filter(|e| e.kind == EventKind::Ideology)
                    .count();
                assert_eq!(changed, 1, "at most one country changes per day");
                if let Some(prev) = last_change {
                    assert!(
                        g.day - prev >= IDEOLOGY_COOLDOWN,
                        "ideology shifts must stay as rare as wars"
                    );
                }
                last_change = Some(g.day);
                changes += changed;
            }
        }
        assert!(
            changes > 0,
            "countries should spontaneously change ideology with some chance"
        );
        assert_eq!(g.last_ideology_change_day, last_change.unwrap());
    }

    #[test]
    fn scenario_1939_date_rolls_over_and_scenario_switch_keeps_ai_flag() {
        let mut g = Game::new_scenario(42, Scenario::Europe1939);
        g.day = 29;
        assert_eq!(g.date_string(), "30 сентября 1939");
        g.day = 30;
        assert_eq!(g.date_string(), "1 октября 1939");
        g.day = 122;
        assert_eq!(g.date_string(), "1 января 1940");

        g.ai_wars = true;
        g.switch_scenario(Scenario::Modern2022);
        assert_eq!(g.scenario, Scenario::Modern2022);
        assert!(g.ai_wars, "AI setting should survive switching scenario");
        assert_eq!(g.countries.len(), 62);
        assert!(g.wars.is_empty());
        assert_eq!(g.date_string(), "1 января 2022");
    }

    #[test]
    fn scenario_1939_opening_wars_play_out() {
        let mut g = Game::new_scenario(7, Scenario::Europe1939);
        let v0 = g.map_version;
        for _ in 0..60 {
            g.tick_day();
        }
        assert!(
            g.map_version > v0,
            "opening wars should capture regions once time runs"
        );
        assert!(g.alive(country_id(&g, "GER")));
        assert!(g.alive(country_id(&g, "FRA")));
        assert!(g.alive(country_id(&g, "GBR")));
    }

    #[test]
    fn large_country_can_still_conquer_a_small_neighbor() {
        let mut g = Game::new(999);
        let ru = country_id(&g, "RU");
        let by = country_id(&g, "BY");
        assert!(g.declare_war(ru, by));
        let mut ended = false;
        for _ in 0..150 {
            g.tick_day();
            if !g.alive(by) {
                ended = true;
                break;
            }
        }
        assert!(ended, "a lopsided war should still reach a conclusion");
    }

    fn defenders_in_region(g: &Game, region: usize, defender: usize) -> usize {
        g.soldiers
            .iter()
            .filter(|s| {
                s.side == SoldierSide::Defender && s.region == region && s.owner == defender
            })
            .count()
    }

    #[test]
    fn war_spawns_soldiers_that_run_into_enemy_territory() {
        let mut g = Game::new(999);
        let de = country_id(&g, "DE");
        let fr = country_id(&g, "FR");
        assert!(g.soldiers.is_empty(), "peace has no soldiers on the map");
        assert!(g.declare_war(de, fr));
        assert!(
            g.soldiers.is_empty(),
            "soldiers appear once a front is active"
        );

        g.tick_day();
        let key = (de.min(fr), de.max(fr));
        let land_fronts = g.wars[&key]
            .fronts
            .iter()
            .filter(|f| f.kind == FrontKind::Land)
            .count();
        assert!(
            land_fronts >= 2,
            "DE-FR should open several land fronts at once"
        );
        let attackers: Vec<Soldier> = g
            .soldiers
            .iter()
            .filter(|s| s.side == SoldierSide::Attacker)
            .cloned()
            .collect();
        let defenders: Vec<Soldier> = g
            .soldiers
            .iter()
            .filter(|s| s.side == SoldierSide::Defender)
            .cloned()
            .collect();
        assert_eq!(attackers.len(), ATTACKER_SQUAD_SIZE * land_fronts);
        let targets: BTreeSet<usize> = attackers.iter().map(|s| s.region).collect();
        assert_eq!(
            targets.len(),
            land_fronts,
            "every land front should have its own target"
        );
        for &target in &targets {
            let count = attackers.iter().filter(|s| s.region == target).count();
            assert_eq!(count, ATTACKER_SQUAD_SIZE, "one squad per front");
            let defending = defenders.iter().filter(|s| s.region == target).count();
            assert!(defending >= 4, "each target has a defending squad");
        }
        assert!(defenders.iter().all(|s| targets.contains(&s.region)));

        let target = *targets.iter().next().unwrap();
        let target_label = g.data.regions[target].label;
        let before: Vec<(u8, [f32; 2])> = attackers
            .iter()
            .filter(|s| s.region == target)
            .map(|s| (s.slot, s.pos))
            .collect();
        g.tick_day();
        for &(slot, old_pos) in &before {
            let Some(now) = g
                .soldiers
                .iter()
                .find(|s| s.side == SoldierSide::Attacker && s.slot == slot && s.region == target)
            else {
                continue;
            };
            assert_ne!(old_pos, now.pos, "attackers should move every day");
            let old_d = label_dist2(old_pos, target_label).sqrt();
            let new_d = label_dist2(now.pos, target_label).sqrt();
            assert!(
                new_d < old_d + 1e-6,
                "attackers should run toward the enemy region"
            );
        }

        let mut entered_enemy_region = false;
        for _ in 0..40 {
            if g.soldiers.iter().any(|s| {
                s.side == SoldierSide::Attacker
                    && region_at(&g.data, s.pos[0], s.pos[1]) == Some(s.region)
            }) {
                entered_enemy_region = true;
                break;
            }
            g.tick_day();
        }
        assert!(
            entered_enemy_region,
            "attackers should cross into the enemy region"
        );
    }

    #[test]
    fn killing_region_defenders_leads_to_capture() {
        let mut g = Game::new(999);
        let de = country_id(&g, "DE");
        let fr = country_id(&g, "FR");
        assert!(g.declare_war(de, fr));
        g.tick_day();
        let key = (de.min(fr), de.max(fr));
        let front0 = g.wars[&key]
            .fronts
            .first()
            .cloned()
            .expect("front should exist after a day");
        let attacker = front0.attacker;
        let defender = front0.defender;
        let target = front0.target;

        let initial = defenders_in_region(&g, target, defender);
        assert!(initial >= 4, "the target region must have defenders");

        // Halfway through the offensive some, but not all, defenders are dead.
        let keep = g.defender_keep_count(target, 0.5);
        assert!(keep >= 1 && keep < initial);
        g.cull_region_defenders(target, defender, keep);
        assert_eq!(defenders_in_region(&g, target, defender), keep);
        assert_eq!(
            g.owner[target],
            Some(defender),
            "killing only part of the garrison must not capture the region"
        );

        // Once the offensive completes, the last defenders die and only then
        // does the region change hands.
        g.grant_army(attacker, 5000.0 - g.countries[attacker].army);
        let mut front = front0;
        front.progress = 1.6;
        let mut war = War {
            a: key.0,
            b: key.1,
            fronts: Vec::new(),
            start_day: g.day,
            last_capture_day: g.day,
            focus: None,
            stalled_days: 0,
            losses_a: 0.0,
            losses_b: 0.0,
        };
        assert!(g.resolve_front(&mut front, &mut war, 1));
        assert_eq!(g.owner[target], Some(attacker));
        assert_eq!(defenders_in_region(&g, target, defender), 0);
        assert!(g.pending_captures.iter().any(|&(rid, _)| rid == target));
    }

    #[test]
    fn peace_removes_soldier_dots() {
        let mut g = Game::new(999);
        let de = country_id(&g, "DE");
        let fr = country_id(&g, "FR");
        assert!(g.declare_war(de, fr));
        g.tick_day();
        assert!(!g.soldiers.is_empty());
        assert!(g.make_peace(de, fr));
        assert!(
            g.soldiers.is_empty(),
            "soldiers should leave the map when peace is signed"
        );
    }

    #[test]
    fn unknown_lands_start_unowned_white_and_offer_zero_resistance() {
        let expected = [
            (Scenario::Modern2022, 0),
            (Scenario::Europe1939, 0),
            (Scenario::Napoleonic1812, 0),
            (Scenario::Europe480, 20),
            (Scenario::Europe862, 13),
            (Scenario::Europe1380, 2),
            (Scenario::Europe1548, 1),
            (Scenario::Europe1709, 0),
        ];
        for (scenario, count) in expected {
            let g = Game::new_scenario(42, scenario);
            assert_eq!(
                g.owner.iter().filter(|o| o.is_none()).count(),
                count,
                "unexpected unknown-land count in {}",
                scenario.label()
            );
            for (cid, owned) in g.owned.iter().enumerate() {
                for &rid in owned {
                    assert_eq!(g.owner[rid], Some(cid));
                }
            }
        }

        for scenario in [Scenario::Europe480, Scenario::Europe862] {
            let mut g = Game::new_scenario(42, scenario);
            let region = |name: &str| {
                g.data
                    .regions
                    .iter()
                    .position(|r| r.name == name)
                    .unwrap_or_else(|| panic!("region {name} not found"))
            };
            // Iceland was uninhabited and unknown in both 480 and 862.
            assert_eq!(g.owner[region("Рейкьявик")], None);
            assert!(g.owner[region("Лацио")].is_some());

            for rid in 0..g.owner.len() {
                if g.owner[rid].is_none() {
                    assert_eq!(g.capture_cost(rid, false), 0.0);
                    assert_eq!(g.capture_cost(rid, true), 0.0);
                    assert_eq!(g.region_defense(rid), 0.0);
                } else {
                    assert!(g.capture_cost(rid, false) > 0.0);
                    assert!(g.region_defense(rid) > 0.0);
                }
            }

            // Claiming unknown land via god mode costs nothing and starts no war.
            let rid = g.owner.iter().position(Option::is_none).unwrap();
            let cid = (0..g.countries.len())
                .find(|&c| g.countries[c].alive)
                .unwrap();
            let army_before = g.countries[cid].army;
            let wars_before = g.wars.len();
            assert!(g.assign_region(rid, cid));
            assert_eq!(g.owner[rid], Some(cid));
            assert!(g.owned[cid].contains(&rid));
            assert_eq!(g.countries[cid].army, army_before);
            assert_eq!(g.wars.len(), wars_before);
            assert!(g.capture_cost(rid, false) > 0.0);
            assert!(g.region_defense(rid) > 0.0);
        }
    }

    #[test]
    fn unknown_lands_can_be_occupied_with_no_army_and_no_resistance() {
        let mut g = Game::new_scenario(5, Scenario::Europe480);
        let rid = g.owner.iter().position(Option::is_none).unwrap();
        let cid = (0..g.countries.len())
            .find(|&c| g.countries[c].alive)
            .unwrap();
        g.countries[cid].army = 0.0;
        g.pending_captures.clear();

        assert!(g.occupy_unknown_region(cid, rid));
        assert_eq!(g.owner[rid], Some(cid));
        assert_eq!(g.countries[cid].army, 0.0);
        assert!(g.wars.is_empty());
        assert!(g.soldiers.is_empty());
        assert!(g.pending_captures.iter().any(|&(r, _)| r == rid));
        assert!(g.dirty_regions.contains(&rid));
        assert!(
            g.events
                .iter()
                .any(|e| e.text.contains("неизвестные земли")
                    && e.text.contains("без сопротивления"))
        );

        // Already claimed land is not an unknown land anymore.
        assert!(!g.occupy_unknown_region(cid, rid));
    }

    #[test]
    fn neighbouring_countries_peacefully_settle_unknown_lands_over_time() {
        let mut g = Game::new_scenario(7, Scenario::Europe480);
        g.ai_wars = false;
        g.wars.clear();
        let initial_unknown = g.owner.iter().filter(|o| o.is_none()).count();
        assert!(initial_unknown > 0);
        let initial_army: Vec<f64> = g.countries.iter().map(|c| c.army).collect();

        for _ in 0..400 {
            g.tick_day();
        }

        let remaining = g.owner.iter().filter(|o| o.is_none()).count();
        assert!(
            remaining < initial_unknown,
            "neighbours should have settled some unknown lands (before {initial_unknown}, after {remaining})"
        );
        assert!(
            g.wars.is_empty(),
            "settling unknown lands must not start wars"
        );
        assert!(
            g.soldiers.is_empty(),
            "no battles on unresisted unknown lands"
        );
        for (cid, c) in g.countries.iter().enumerate() {
            assert!(
                c.army >= initial_army[cid] - 1e-9,
                "country {cid} lost army while settling unresisted lands"
            );
        }
        for (cid, owned) in g.owned.iter().enumerate() {
            for &rid in owned {
                assert_eq!(g.owner[rid], Some(cid));
            }
        }
        assert!(g.events.iter().any(|e| {
            e.kind == EventKind::Capture
                && e.text.contains("неизвестные земли")
                && e.text.contains("без сопротивления")
        }));
    }

    #[test]
    fn scenarios_have_era_card_metadata() {
        for sc in Scenario::ALL {
            assert!(!sc.title().is_empty());
            assert!(!sc.date_label().is_empty());
            assert!(!sc.badge().is_empty());
            assert!(!sc.description().is_empty());
            assert_ne!(sc.accent(), [0, 0, 0]);
        }
    }

    #[test]
    fn scenario_1939_starts_with_soldiers_on_its_land_fronts() {
        let g = Game::new_scenario(42, Scenario::Europe1939);
        let attackers = g
            .soldiers
            .iter()
            .filter(|s| s.side == SoldierSide::Attacker)
            .count();
        let defenders = g
            .soldiers
            .iter()
            .filter(|s| s.side == SoldierSide::Defender)
            .count();
        assert!(
            attackers >= ATTACKER_SQUAD_SIZE,
            "opening land wars should already have attacking dots while paused"
        );
        assert!(defenders >= 4);
        assert!(g.soldiers.iter().all(|s| s.owner < g.countries.len()));
    }

    /// Find a land-border pair `(big, small, big_border_regions, small_border_regions)`
    /// where `big` owns at least 4x the land of `small` and both share a border.
    fn find_lopsided_land_pair(g: &Game) -> (usize, usize, Vec<usize>, Vec<usize>) {
        for (rid, o) in g.owner.iter().enumerate() {
            let Some(a) = *o else { continue };
            for &nb in &g.data.land_adj[rid] {
                if let Some(b) = g.owner[nb] {
                    if a == b || !g.alive(a) || !g.alive(b) {
                        continue;
                    }
                    let (big, small) = if g.territory_units(a) >= g.territory_units(b) * 4.0 {
                        (a, b)
                    } else if g.territory_units(b) >= g.territory_units(a) * 4.0 {
                        (b, a)
                    } else {
                        continue;
                    };
                    let big_border: Vec<usize> = g.owned[big]
                        .iter()
                        .copied()
                        .filter(|&r| g.data.land_adj[r].iter().any(|&n| g.owner[n] == Some(small)))
                        .collect();
                    let small_border: Vec<usize> = g.owned[small]
                        .iter()
                        .copied()
                        .filter(|&r| g.data.land_adj[r].iter().any(|&n| g.owner[n] == Some(big)))
                        .collect();
                    if !big_border.is_empty() && !small_border.is_empty() {
                        return (big, small, big_border, small_border);
                    }
                }
            }
        }
        panic!("no lopsided land-border pair found");
    }

    #[test]
    fn region_mil_levels_affect_defense_growth_and_limits() {
        let mut g = Game::new(42);
        let de = country_id(&g, "DE");
        let rid = g.owned[de]
            .iter()
            .copied()
            .find(|&r| g.countries[de].capital != Some(r))
            .expect("non-capital region");
        g.set_region_mil(rid, 2.0, 2.0);
        let base_def = g.region_defense(rid);
        let base_growth = g.army_growth(de);
        let base_max = g.max_army(de);
        let base_mob = g.mobilization_mult(de);

        g.set_region_mil(rid, 10.0, 10.0);
        assert!(g.region_defense(rid) > base_def * 2.0);
        assert!(g.mobilization_mult(de) > base_mob);
        assert!(g.army_growth(de) > base_growth);
        assert!(g.max_army(de) > base_max);

        g.set_region_mil(rid, 0.0, 0.0);
        assert!(g.region_defense(rid) < base_def * 0.7);
        assert!(g.mobilization_mult(de) < base_mob);

        // Values are clamped to 0..=REGION_MIL_MAX and reset restores base.
        g.set_region_mil(rid, 99.0, -4.0);
        assert_eq!(g.region_mil(rid).fort, REGION_MIL_MAX);
        assert_eq!(g.region_mil(rid).recruit, 0.0);
        g.reset_region_mil(rid);
        assert_eq!(g.region_mil(rid), g.base_region_mil[rid]);
    }

    #[test]
    fn war_capture_ruins_part_of_mil_but_peaceful_transfer_preserves_it() {
        let mut g = Game::new(42);
        let (a, b, from) = find_pair_sharing_border(&g);
        let target = g.data.land_adj[from]
            .iter()
            .copied()
            .find(|&nb| g.owner[nb] == Some(b))
            .expect("border target");
        g.set_region_mil(target, 10.0, 8.0);
        // God transfer without war keeps all levels.
        assert!(g.assign_region(target, a));
        assert_eq!(g.region_mil(target), RegionMil { fort: 10.0, recruit: 8.0 });

        // Transfer back to b, then storm it in war.
        assert!(g.assign_region(target, b));
        g.set_region_mil(target, 10.0, 8.0);
        assert!(g.declare_war(a, b));
        let cost = g.capture_cost(target, false);
        g.grant_army(a, 5000.0 - g.countries[a].army);
        g.grant_army(b, -g.countries[b].army);
        let mut front = Front {
            attacker: a,
            defender: b,
            from,
            target,
            progress: 1.5,
            kind: FrontKind::Land,
            stall_days: 0,
        };
        let key = (a.min(b), a.max(b));
        let mut war = War {
            a: key.0,
            b: key.1,
            fronts: Vec::new(),
            start_day: g.day,
            last_capture_day: g.day,
            focus: None,
            stalled_days: 0,
            losses_a: 0.0,
            losses_b: 0.0,
        };
        assert!(g.resolve_front(&mut front, &mut war, 1));
        assert_eq!(g.owner[target], Some(a));
        let after = g.region_mil(target);
        assert!((after.fort - 4.0).abs() < 1e-6, "fort should drop by 60%, got {}", after.fort);
        assert!(
            (after.recruit - 6.0).abs() < 1e-6,
            "recruit should drop by 25%, got {}",
            after.recruit
        );
        assert!(cost < 5000.0);
    }

    #[test]
    fn ruining_giant_border_lets_smaller_country_capture_it() {
        let mut ctrl = Game::new(999);
        ctrl.ai_wars = false;
        let (big, small, big_border, small_border) = find_lopsided_land_pair(&ctrl);
        ctrl.wars.clear();
        assert!(ctrl.declare_war(big, small));

        let mut boosted = Game::new(999);
        boosted.ai_wars = false;
        boosted.wars.clear();
        assert!(boosted.declare_war(big, small));

        for &r in &big_border {
            boosted.set_region_mil(r, 0.0, 0.0);
        }
        for &r in &small_border {
            boosted.set_region_mil(r, 6.0, 7.0);
        }

        let start_small_owned = ctrl.owned[small].len();
        let initial_big_owned: Vec<usize> = ctrl.owned[big].clone();
        for _ in 0..45 {
            ctrl.tick_day();
            boosted.tick_day();
        }
        let ctrl_gain = ctrl.owned[small].len() as i64 - start_small_owned as i64;
        let boost_gain = boosted.owned[small].len() as i64 - start_small_owned as i64;
        assert!(
            boost_gain > ctrl_gain,
            "small country should capture more from a giant with ruined borders (ruined gain {boost_gain}, control gain {ctrl_gain})"
        );
        let held_giant_land = initial_big_owned
            .iter()
            .filter(|&&r| boosted.owner[r] == Some(small))
            .count();
        assert!(
            held_giant_land >= 1,
            "small country should still hold at least one originally giant-owned region on day 45 (held {held_giant_land})"
        );
    }

    #[test]
    fn fortified_small_country_holds_longer_against_giant() {
        let mut ctrl = Game::new(1234);
        ctrl.ai_wars = false;
        ctrl.wars.clear();
        let (big, small, _, small_border) = find_lopsided_land_pair(&ctrl);
        assert!(ctrl.declare_war(big, small));

        let mut fortified = Game::new(1234);
        fortified.ai_wars = false;
        fortified.wars.clear();
        assert!(fortified.declare_war(big, small));
        for &r in &small_border {
            fortified.set_region_mil(r, 10.0, 10.0);
        }

        for _ in 0..45 {
            ctrl.tick_day();
            fortified.tick_day();
        }
        let ctrl_kept = small_border.iter().filter(|&&r| ctrl.owner[r] == Some(small)).count();
        let fort_kept = small_border
            .iter()
            .filter(|&&r| fortified.owner[r] == Some(small))
            .count();
        assert!(
            fort_kept > ctrl_kept,
            "fortified small country should hold more border regions (kept {fort_kept} vs {ctrl_kept})"
        );
    }

    #[test]
    fn encircled_region_is_cut_off_but_island_is_supplied_by_sea() {
        let mut g = Game::new(42);
        // Find a pure island region (no land neighbours) with an owner.
        let island = g
            .owner
            .iter()
            .enumerate()
            .find(|(rid, o)| o.is_some() && g.supply_adj[*rid].is_empty())
            .map(|(rid, _)| rid);
        if let Some(isl) = island {
            assert!(g.region_supplied(isl), "island without land borders gets sea supply");
        }

        // Cut off a non-capital mainland region from all its land neighbours,
        // leaving its owner at least one other region for its capital.
        let mut target = None;
        for (rid, o) in g.owner.iter().enumerate() {
            let Some(c) = *o else { continue };
            if g.supply_adj[rid].len() >= 2
                && g.countries[c].capital != Some(rid)
                && g.owned[c].len() > g.supply_adj[rid].len() + 1
            {
                target = Some((rid, c));
                break;
            }
        }
        let (rid, c) = target.expect("cutoff candidate");
        let cost_before = g.capture_cost(rid, false);
        let def_before = g.region_defense(rid);
        assert!(g.region_supplied(rid));
        let other = (0..g.countries.len()).find(|&o| o != c).unwrap();
        let nbs = g.supply_adj[rid].clone();
        for &nb in &nbs {
            if g.owner[nb] != Some(other) {
                g.assign_region(nb, other);
            }
        }
        // Capital may have moved (possibly onto `rid`, which is the most
        // valuable survivor). Keep the capital elsewhere so `rid` is genuinely
        // encircled by foreign land rather than being its own supply source.
        if g.countries[c].capital == Some(rid) {
            let fallback = g.owned[c].iter().copied().find(|&r| r != rid).unwrap();
            g.countries[c].capital = Some(fallback);
            g.countries[c].capital_name = g.data.regions[fallback].name.clone();
            g.countries[c].capital_pos = Some(g.data.regions[fallback].label);
        }
        assert_ne!(g.countries[c].capital, Some(rid));
        assert!(!g.region_supplied(rid), "region surrounded by foreign land must be cut off");
        assert!(g.capture_cost(rid, false) < cost_before * 0.85);
        assert!(g.region_defense(rid) < def_before * 0.8);
    }

    #[test]
    fn war_exhaustion_raises_peace_chance_only_for_stalled_wars() {
        let mut g = Game::new(42);
        let (a, b, _) = find_pair_sharing_border(&g);
        assert!(g.declare_war(a, b));
        let key = (a.min(b), a.max(b));
        g.day = 200;
        let mut war = g.wars[&key].clone();
        war.start_day = 100; // age 100 days
        war.last_capture_day = 160; // 40 days without captures
        war.stalled_days = 0;
        war.losses_a = 0.0;
        war.losses_b = 0.0;
        let low = g.peace_chance_for(&war);
        war.losses_a = g.max_army(a) * 2.0;
        war.losses_b = g.max_army(b) * 2.0;
        let high = g.peace_chance_for(&war);
        assert!(high > low && high > 0.0, "attrition should add peace chance ({low} -> {high})");

        // Actively conquering war (recent capture) is not ended by exhaustion.
        war.last_capture_day = 195;
        assert_eq!(g.peace_chance_for(&war), 0.0);
    }
}

