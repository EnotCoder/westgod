//! Political regimes and the default regime mapping for the modern map.

/// Political regimes that shape a country's army growth and appetite for war.
/// Countries can change them over time, and the player can impose any of them.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Ideology {
    Democracy,
    Monarchy,
    Authoritarianism,
    Fascism,
    NationalSocialism,
    Communism,
}

impl Ideology {
    pub const ALL: [Ideology; 6] = [
        Ideology::Democracy,
        Ideology::Monarchy,
        Ideology::Authoritarianism,
        Ideology::Fascism,
        Ideology::NationalSocialism,
        Ideology::Communism,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Ideology::Democracy => "Демократия",
            Ideology::Monarchy => "Монархия",
            Ideology::Authoritarianism => "Авторитаризм",
            Ideology::Fascism => "Фашизм",
            Ideology::NationalSocialism => "Национал-социализм",
            Ideology::Communism => "Коммунизм",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Ideology::Democracy => "Демокр.",
            Ideology::Monarchy => "Монархия",
            Ideology::Authoritarianism => "Авторит.",
            Ideology::Fascism => "Фашизм",
            Ideology::NationalSocialism => "Нац.-соц.",
            Ideology::Communism => "Коммунизм",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Ideology::Democracy => {
                "Демократия: миролюбива и реже начинает войны; обычный прирост армии."
            }
            Ideology::Monarchy => "Монархия: умеренная агрессия; прирост армии ×1.05.",
            Ideology::Authoritarianism => {
                "Авторитаризм: твёрдая власть и частые войны; прирост армии ×1.08."
            }
            Ideology::Fascism => "Фашизм: реваншизм и высокая агрессия; прирост армии ×1.12.",
            Ideology::NationalSocialism => {
                "Национал-социализм: военная машина и максимальная агрессия; прирост армии ×1.15."
            }
            Ideology::Communism => {
                "Коммунизм: всеобщая мобилизация и высокая агрессия; прирост армии ×1.10."
            }
        }
    }

    pub fn color(self) -> [u8; 3] {
        match self {
            Ideology::Democracy => [92, 180, 255],
            Ideology::Monarchy => [196, 154, 255],
            Ideology::Authoritarianism => [186, 176, 156],
            Ideology::Fascism => [222, 166, 96],
            Ideology::NationalSocialism => [206, 118, 108],
            Ideology::Communism => [232, 98, 88],
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "democracy" => Some(Ideology::Democracy),
            "monarchy" => Some(Ideology::Monarchy),
            "authoritarianism" => Some(Ideology::Authoritarianism),
            "fascism" => Some(Ideology::Fascism),
            "national_socialism" => Some(Ideology::NationalSocialism),
            "communism" => Some(Ideology::Communism),
            _ => None,
        }
    }

    pub fn army_growth_mult(self) -> f64 {
        match self {
            Ideology::Democracy => 1.0,
            Ideology::Monarchy => 1.05,
            Ideology::Authoritarianism => 1.08,
            Ideology::Fascism => 1.12,
            Ideology::NationalSocialism => 1.15,
            Ideology::Communism => 1.10,
        }
    }

    /// Relative weight when choosing which pair of neighbours goes to war.
    pub fn aggression(self) -> f64 {
        match self {
            Ideology::Democracy => 0.70,
            Ideology::Monarchy => 0.90,
            Ideology::Authoritarianism => 1.10,
            Ideology::Fascism => 1.40,
            Ideology::NationalSocialism => 1.60,
            Ideology::Communism => 1.25,
        }
    }

    /// Possible ideological shifts and their relative weights. The current
    /// ideology is never included.
    pub(super) fn transitions(self) -> &'static [(Ideology, f32)] {
        use Ideology::*;
        match self {
            Democracy => &[
                (Monarchy, 2.0),
                (Authoritarianism, 2.0),
                (Fascism, 0.7),
                (NationalSocialism, 0.4),
                (Communism, 1.0),
            ],
            Monarchy => &[
                (Democracy, 3.0),
                (Authoritarianism, 2.0),
                (Fascism, 1.0),
                (NationalSocialism, 0.4),
                (Communism, 0.8),
            ],
            Authoritarianism => &[
                (Democracy, 2.2),
                (Monarchy, 1.3),
                (Fascism, 1.6),
                (NationalSocialism, 1.0),
                (Communism, 1.4),
            ],
            Fascism => &[
                (Authoritarianism, 2.2),
                (NationalSocialism, 1.8),
                (Monarchy, 0.9),
                (Democracy, 0.7),
                (Communism, 0.4),
            ],
            NationalSocialism => &[
                (Authoritarianism, 2.2),
                (Fascism, 2.0),
                (Monarchy, 0.8),
                (Democracy, 0.5),
                (Communism, 0.3),
            ],
            Communism => &[
                (Authoritarianism, 2.0),
                (Democracy, 1.3),
                (NationalSocialism, 0.4),
                (Fascism, 0.5),
                (Monarchy, 0.8),
            ],
        }
    }
}

impl Default for Ideology {
    fn default() -> Self {
        Ideology::Democracy
    }
}

/// Default regimes for the modern 2022 map.
pub(super) fn default_modern_ideology(code: &str) -> Ideology {
    match code {
        "GB" | "ES" | "SE" | "NO" | "DK" | "NL" | "BE" | "LU" | "MC" | "LI" | "AD" => {
            Ideology::Monarchy
        }
        "RU" | "BY" | "TR" | "AZ" | "KZ" | "UZ" | "TM" | "IR" | "SY" | "AF" => {
            Ideology::Authoritarianism
        }
        _ => Ideology::Democracy,
    }
}
