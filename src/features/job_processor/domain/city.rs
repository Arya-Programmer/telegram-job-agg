use super::text::normalize;

/// The cities the channel covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum City {
    Erbil,
    Sulaymaniyah,
}

// All in the form `normalize` produces.
const ERBIL: [&str; 2] = ["هولیر", "اربیل"];
const SULAYMANIYAH: [&str; 2] = ["سلیمانی", "سلهیمانی"];
const ERBIL_LATIN: [&str; 6] = ["erbil", "arbil", "irbil", "hawler", "hewler", "hewlêr"];
const SULAYMANIYAH_LATIN: [&str; 8] = [
    "sulaim", "sulaym", "suleim", "suleym", "sulayman", "slemani", "slemany", "silemani",
];
const ELSEWHERE: [&str; 26] = [
    "بغداد",
    "بهغدا",
    "بصره",
    "بهسره",
    "موصل",
    "موسل",
    "نینوی",
    "دهوک",
    "کرکوک",
    "کهرکوک",
    "ههلهبجه",
    "حلبجه",
    "زاخو",
    "نجف",
    "کربلا",
    "انبار",
    "baghdad",
    "basra",
    "mosul",
    "duhok",
    "dohuk",
    "kirkuk",
    "halabja",
    "zakho",
    "najaf",
    "karbala",
];

impl City {
    /// The covered cities a text names.
    pub fn all_in(text: &str) -> Vec<City> {
        let text = normalize(text);
        let latin = |names: &[&str]| {
            text.split(|c: char| !c.is_alphanumeric())
                .any(|word| names.iter().any(|n| word.starts_with(n)))
        };
        let mut found = Vec::new();
        if ERBIL.iter().any(|n| text.contains(n)) || latin(&ERBIL_LATIN) {
            found.push(City::Erbil);
        }
        // "suli" only as a whole word, or "insulin" and "consulting" would match.
        let suli = |w: &str| w == "suli" || w == "sulijobs";
        if SULAYMANIYAH.iter().any(|n| text.contains(n))
            || latin(&SULAYMANIYAH_LATIN)
            || text.split(|c: char| !c.is_alphanumeric()).any(suli)
        {
            found.push(City::Sulaymaniyah);
        }
        found
    }

    /// True if the text names any city at all, covered or not.
    pub fn any_named(text: &str) -> bool {
        let folded = normalize(text);
        !Self::all_in(text).is_empty() || ELSEWHERE.iter().any(|n| folded.contains(n))
    }

    pub fn kurdish(self) -> &'static str {
        match self {
            City::Erbil => "هەولێر",
            City::Sulaymaniyah => "سلێمانی",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_every_spelling() {
        for t in [
            "هەولێر",
            "لەهەولێر",
            "هه\u{200c}ولێر",
            "هەولير",
            "أربيل",
            "اربيل",
            "أربیل",
            "أربيـل",
            "أَرْبِيل",
            "Erbil",
            "ERBIL",
            "#ErbilJobs",
            "Hawler",
        ] {
            assert_eq!(City::all_in(t), [City::Erbil], "{t}");
        }
        for t in [
            "سلێمانی",
            "سلێمانى",
            "سليماني",
            "سلەیمانی",
            "السليمانية",
            "السليمانيه",
            "سليمانية",
            "Sulaymaniyah",
            "Sulaimani",
            "Suli.",
            "Slemani",
        ] {
            assert_eq!(City::all_in(t), [City::Sulaymaniyah], "{t}");
        }
    }

    #[test]
    fn does_not_see_a_city_inside_other_words() {
        for t in ["insulin", "consulting", "Suliman", "بغداد", "Duhok", "دهۆک"] {
            assert!(City::all_in(t).is_empty(), "{t}");
        }
        assert!(City::any_named("بەغدا"));
        assert!(City::any_named("كركوك"));
        assert!(!City::any_named("مەرجەکان"));
    }
}
