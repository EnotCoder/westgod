//! Historical setups: era metadata and loading country/ideology/war data.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::ideology::{Ideology, default_modern_ideology};
use engine::data::{CountryDef, MapData, load_map};

/// Playable historical setup. All scenarios share the same region geometry,
/// but have different countries, borders, starting dates and opening wars.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scenario {
    Modern2022,
    Europe1939,
    Napoleonic1812,
    Europe480,
    Europe862,
    Europe1380,
    Europe1548,
    Europe1709,
}

impl Scenario {
    pub const ALL: [Scenario; 8] = [
        Scenario::Europe480,
        Scenario::Europe862,
        Scenario::Europe1380,
        Scenario::Europe1548,
        Scenario::Europe1709,
        Scenario::Napoleonic1812,
        Scenario::Europe1939,
        Scenario::Modern2022,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Scenario::Modern2022 => "2022",
            Scenario::Europe1939 => "1939",
            Scenario::Napoleonic1812 => "1812",
            Scenario::Europe480 => "480",
            Scenario::Europe862 => "862",
            Scenario::Europe1380 => "1380",
            Scenario::Europe1548 => "1548",
            Scenario::Europe1709 => "1709",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Scenario::Modern2022 => "Современная Европа",
            Scenario::Europe1939 => "Европа 1939",
            Scenario::Napoleonic1812 => "Наполеоновская Европа",
            Scenario::Europe480 => "Европа 480",
            Scenario::Europe862 => "Европа 862",
            Scenario::Europe1380 => "Европа 1380",
            Scenario::Europe1548 => "Европа 1548",
            Scenario::Europe1709 => "Европа 1709",
        }
    }

    pub fn date_label(self) -> &'static str {
        match self {
            Scenario::Modern2022 => "1 января 2022",
            Scenario::Europe1939 => "1 сентября 1939",
            Scenario::Napoleonic1812 => "24 июня 1812",
            Scenario::Europe480 => "1 января 480",
            Scenario::Europe862 => "1 января 862",
            Scenario::Europe1380 => "1 января 1380",
            Scenario::Europe1548 => "1 января 1548",
            Scenario::Europe1709 => "8 июля 1709",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Scenario::Modern2022 => "МИРНОЕ НАЧАЛО",
            Scenario::Europe1939 => "ВОЙНА УЖЕ ИДЁТ",
            Scenario::Napoleonic1812 => "ВЕЛИКАЯ АРМИЯ ИДЁТ",
            Scenario::Europe480 => "ПАДЕНИЕ РИМА",
            Scenario::Europe862 => "ПРИЗВАНИЕ РЮРИКА",
            Scenario::Europe1380 => "СРЕДНЕВЕКОВЬЕ",
            Scenario::Europe1548 => "ЭПОХА РЕФОРМАЦИИ",
            Scenario::Europe1709 => "ПОЛТАВСКИЙ ГОД",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Scenario::Modern2022 => {
                "Современные государства и границы. Мирное начало — войны начнутся только по вашей воле или с включёнными ИИ-войнами."
            }
            Scenario::Europe1939 => {
                "Германия и СССР уже наступают на Польшу. Перекроите границы воюющей Европы и решите, кто выстоит."
            }
            Scenario::Napoleonic1812 => {
                "Наполеон перешёл Неман и ведёт Великую армию на Москву. Пылает война на Пиренеях — перекроите карту наполеоновской Европы."
            }
            Scenario::Europe480 => {
                "Западная Римская империя пала, на её землях правят вестготы, вандалы, франки и Одоакр. Мирное начало."
            }
            Scenario::Europe862 => {
                "Каролингская империя разделена, Великая Моравия и Болгария на подъёме, Рюрик приходит на Русь. Мирное начало."
            }
            Scenario::Europe1380 => {
                "Европа позднего Средневековья: Золотая Орда, Литва, ордена, итальянские республики и растущий Османский бейлик. Мирное начало."
            }
            Scenario::Europe1548 => {
                "Эпоха Карла V, Генриха II и Ивана Грозного. Османы стоят в Буде, а ханства делят степь. Мирное начало."
            }
            Scenario::Europe1709 => {
                "Накануне Полтавы: Великая Северная война и война за испанское наследство ещё впереди. Мирное начало."
            }
        }
    }

    pub fn accent(self) -> [u8; 3] {
        match self {
            Scenario::Modern2022 => [92, 180, 255],
            Scenario::Europe1939 => [255, 180, 96],
            Scenario::Napoleonic1812 => [226, 106, 106],
            Scenario::Europe480 => [190, 150, 110],
            Scenario::Europe862 => [120, 200, 150],
            Scenario::Europe1380 => [180, 130, 220],
            Scenario::Europe1548 => [230, 200, 100],
            Scenario::Europe1709 => [110, 160, 230],
        }
    }

    pub fn start_date(self) -> (i32, u32, u32) {
        match self {
            Scenario::Modern2022 => (2022, 1, 1),
            Scenario::Europe1939 => (1939, 9, 1),
            Scenario::Napoleonic1812 => (1812, 6, 24),
            Scenario::Europe480 => (480, 1, 1),
            Scenario::Europe862 => (862, 1, 1),
            Scenario::Europe1380 => (1380, 1, 1),
            Scenario::Europe1548 => (1548, 1, 1),
            Scenario::Europe1709 => (1709, 7, 8),
        }
    }
}

/// Political regimes that shape a country's army growth and appetite for war.
/// Countries can change them over time, and the player can impose any of them.
#[derive(Deserialize)]
#[allow(dead_code)]
pub(super) struct ScenarioCountryDef {
    code: String,
    name: String,
    color: String,
    #[serde(default)]
    ideology: Option<String>,
    #[serde(default)]
    capital_from: Option<String>,
    #[serde(default)]
    capital_region: Option<String>,
    #[serde(default)]
    capital_name: String,
}

#[derive(Deserialize)]
#[allow(dead_code)]
pub(super) struct ScenarioFile {
    title: String,
    start_year: i32,
    start_month: u32,
    start_day: u32,
    countries: Vec<ScenarioCountryDef>,
    base_map: BTreeMap<String, String>,
    #[serde(default)]
    overrides: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default)]
    extra_sea_links: Vec<[String; 2]>,
    /// Region names that were still unknown / uncharted in this era. They start
    /// unowned (`owner == None`), render white and are taken without resistance.
    #[serde(default)]
    unknown: Vec<String>,
    #[serde(default)]
    wars: Vec<[String; 2]>,
}

pub struct ScenarioSetup {
    pub scenario: Scenario,
    pub data: MapData,
    pub ideologies: Vec<Ideology>,
    pub initial_wars: Vec<(usize, usize)>,
    pub unknown_regions: Vec<usize>,
}

pub(super) fn scenario_setup(scenario: Scenario) -> ScenarioSetup {
    match scenario {
        Scenario::Modern2022 => {
            let data = load_map();
            let ideologies = data
                .countries
                .iter()
                .map(|c| default_modern_ideology(&c.code))
                .collect();
            ScenarioSetup {
                scenario,
                data,
                ideologies,
                initial_wars: Vec::new(),
                unknown_regions: Vec::new(),
            }
        }
        Scenario::Europe1939 => load_file_scenario(
            scenario,
            include_str!("../../assets/scenario_1939.json"),
            "1939",
        ),
        Scenario::Napoleonic1812 => load_file_scenario(
            scenario,
            include_str!("../../assets/scenario_1812.json"),
            "1812",
        ),
        Scenario::Europe480 => load_file_scenario(
            scenario,
            include_str!("../../assets/scenario_480.json"),
            "480",
        ),
        Scenario::Europe862 => load_file_scenario(
            scenario,
            include_str!("../../assets/scenario_862.json"),
            "862",
        ),
        Scenario::Europe1380 => load_file_scenario(
            scenario,
            include_str!("../../assets/scenario_1380.json"),
            "1380",
        ),
        Scenario::Europe1548 => load_file_scenario(
            scenario,
            include_str!("../../assets/scenario_1548.json"),
            "1548",
        ),
        Scenario::Europe1709 => load_file_scenario(
            scenario,
            include_str!("../../assets/scenario_1709.json"),
            "1709",
        ),
    }
}

fn load_file_scenario(scenario: Scenario, source: &str, key: &str) -> ScenarioSetup {
    let base = load_map();
    let file: ScenarioFile = serde_json::from_str(source)
        .unwrap_or_else(|err| panic!("scenario_{key}.json is missing or malformed: {err}"));

    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    let mut new_countries = Vec::with_capacity(file.countries.len());
    let mut ideologies = Vec::with_capacity(file.countries.len());
    for (i, c) in file.countries.iter().enumerate() {
        index.insert(c.code.clone(), i);
        let ideology = match &c.ideology {
            Some(ideology_key) => Ideology::from_key(ideology_key)
                .unwrap_or_else(|| panic!("unknown {key} ideology {ideology_key} for {}", c.code)),
            None => Ideology::default(),
        };
        ideologies.push(ideology);
        let capital_label = if let Some(from) = &c.capital_from {
            base.countries
                .iter()
                .find(|bc| &bc.code == from)
                .and_then(|bc| bc.capital_label)
        } else if let Some(region_name) = &c.capital_region {
            base.regions
                .iter()
                .find(|r| &r.name == region_name)
                .map(|r| r.label)
        } else {
            None
        };
        new_countries.push(CountryDef {
            code: c.code.clone(),
            name: c.name.clone(),
            name_en: String::new(),
            color: c.color.clone(),
            label: capital_label.unwrap_or([0.5, 0.5]),
            capital_name: c.capital_name.clone(),
            capital_label,
        });
    }

    let mut data = base.clone();
    data.countries = new_countries;
    for rid in 0..data.regions.len() {
        let base_code = &base.countries[base.regions[rid].country].code;
        let region_name = &base.regions[rid].name;
        let target_code = match file
            .overrides
            .get(base_code)
            .and_then(|m| m.get(region_name))
            .or_else(|| file.base_map.get(base_code))
        {
            Some(code) => code,
            None => {
                eprintln!("scenario {key}: no owner for {base_code} / {region_name}");
                &file.countries[0].code
            }
        };
        let cid = *index
            .get(target_code)
            .unwrap_or_else(|| panic!("unknown {key} country code {target_code}"));
        data.regions[rid].country = cid;
    }

    for pair in &file.extra_sea_links {
        let find = |name: &str| base.regions.iter().position(|r| r.name == name);
        let (Some(a), Some(b)) = (find(&pair[0]), find(&pair[1])) else {
            eprintln!(
                "scenario {key}: unknown region for sea link: {} / {}",
                pair[0], pair[1]
            );
            continue;
        };
        if !data.sea_adj[a].contains(&b) {
            data.sea_adj[a].push(b);
            data.sea_adj[b].push(a);
        }
    }

    let initial_wars = file
        .wars
        .iter()
        .filter_map(|pair| {
            let a = *index.get(&pair[0])?;
            let b = *index.get(&pair[1])?;
            (a != b).then_some((a, b))
        })
        .collect();

    let mut unknown_set = std::collections::BTreeSet::new();
    for name in &file.unknown {
        let rid = base
            .regions
            .iter()
            .position(|r| &r.name == name)
            .unwrap_or_else(|| panic!("scenario {key}: unknown region in unknown list: {name}"));
        unknown_set.insert(rid);
    }
    let unknown_regions: Vec<usize> = unknown_set.into_iter().collect();

    ScenarioSetup {
        scenario,
        data,
        ideologies,
        initial_wars,
        unknown_regions,
    }
}
