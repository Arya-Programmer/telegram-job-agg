use std::{
    collections::{BTreeSet, HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::LazyLock,
};

use super::{
    Category,
    city::City,
    text::{Contacts, MarkKind, Word, marks, words},
};

/// Shared runs of three words needed to call two posts the same.
const MIN_OVERLAP: f64 = 0.75;
/// Below this many words, only identical text counts.
const MIN_WORDS: usize = 8;

/// Words an aggregator's own headline is made of. A difference in these says nothing.
const HEADLINE: [&str; 54] = [
    "job",
    "jobs",
    "new",
    "hiring",
    "we",
    "are",
    "re",
    "is",
    "now",
    "opportunity",
    "opportunities",
    "vacancy",
    "vacancies",
    "urgent",
    "available",
    "in",
    "at",
    "the",
    "a",
    "for",
    "of",
    "and",
    "iraq",
    "kurdistan",
    "region",
    "هەلی",
    "هەل",
    "کار",
    "کاری",
    "نوێ",
    "نوێی",
    "لە",
    "بۆ",
    "بە",
    "و",
    "دەرفەتی",
    "دەرفەتێکی",
    "چەندین",
    "کوردستان",
    "هەرێمی",
    "عێراق",
    "فرصة",
    "فرص",
    "عمل",
    "جديدة",
    "وظيفة",
    "وظائف",
    "شاغرة",
    "في",
    "من",
    "العراق",
    "كردستان",
    "مطلوب",
    "إعلان",
];

/// Words that change which job it is, even when they are the only difference.
const QUALIFIERS: [&str; 36] = [
    "senior",
    "junior",
    "assistant",
    "head",
    "chief",
    "lead",
    "deputy",
    "intern",
    "trainee",
    "male",
    "female",
    "part",
    "full",
    "night",
    "day",
    "remote",
    "باڵا",
    "یاریدەدەر",
    "یاریدەدەری",
    "جێگری",
    "سەرۆکی",
    "نێر",
    "مێ",
    "خانم",
    "کچ",
    "کوڕ",
    "پیاو",
    "ئافرەت",
    "أول",
    "مساعد",
    "رئيس",
    "نائب",
    "ذكر",
    "أنثى",
    "متدرب",
    "ليلي",
];

fn folded(list: &[&str]) -> HashSet<String> {
    list.iter()
        .flat_map(|w| words(w).into_iter().map(|w| w.text))
        .collect()
}

static HEADLINE_WORDS: LazyLock<HashSet<String>> = LazyLock::new(|| folded(&HEADLINE));
static QUALIFIER_WORDS: LazyLock<HashSet<String>> = LazyLock::new(|| folded(&QUALIFIERS));

/// A post prepared for comparing, so one post can be checked against many.
pub struct Fingerprint {
    words: Vec<String>,
    /// Words above the last two lines. The last lines are where credits stand.
    body: HashSet<String>,
    runs: HashSet<u64>,
    contacts: Contacts,
    cities: Vec<City>,
}

impl Fingerprint {
    pub fn of(text: &str) -> Self {
        let lines: Vec<Vec<String>> = text
            .lines()
            .map(|line| {
                let marks = marks(line);
                let marked = |w: &Word, tags: bool| {
                    marks.iter().any(|m| {
                        m.span.start < w.span.end
                            && w.span.start < m.span.end
                            && (tags || m.kind != MarkKind::Hashtag)
                    })
                };
                let words = words(line);
                // "#Erbil" inside a sentence is a word of it, a row of tags is not.
                let only_marks = words.iter().all(|w| marked(w, true));
                words
                    .into_iter()
                    .filter(|w| !marked(w, only_marks))
                    .map(|w| w.text)
                    .collect::<Vec<_>>()
            })
            .filter(|line| !line.is_empty())
            .collect();
        let body = lines[..lines.len().saturating_sub(2)]
            .iter()
            .flatten()
            .cloned()
            .collect();
        let words: Vec<String> = lines.into_iter().flatten().collect();
        let runs = words
            .windows(3)
            .map(|run| {
                let mut hasher = DefaultHasher::new();
                run.hash(&mut hasher);
                hasher.finish()
            })
            .collect();
        Self {
            words,
            body,
            runs,
            contacts: Contacts::of(text),
            cities: City::all_in(text),
        }
    }

    pub fn is_same_as(&self, other: &Self) -> bool {
        if !self.contacts_agree(other) {
            return false;
        }
        if self.words == other.words {
            return !self.words.is_empty();
        }
        if self.words.len().min(other.words.len()) < MIN_WORDS {
            return false;
        }
        let shared = self.runs.intersection(&other.runs).count() as f64;
        let all = (self.runs.len() + other.runs.len()) as f64 - shared;
        if shared / all < MIN_OVERLAP {
            return false;
        }
        let (mine, telling_a) = self.extra_words(other);
        let (theirs, telling_b) = other.extra_words(self);
        // Words swapped for others, such as another job title in the same template.
        !telling_a && !telling_b && (mine == 0 || theirs == 0)
    }

    /// Two different phone numbers (or emails, or links) mean two different jobs.
    fn contacts_agree(&self, other: &Self) -> bool {
        let agree = |a: &BTreeSet<String>, b: &BTreeSet<String>| a.is_subset(b) || b.is_subset(a);
        agree(&self.contacts.phones, &other.contacts.phones)
            && agree(&self.contacts.emails, &other.contacts.emails)
            && agree(&self.contacts.links, &other.contacts.links)
    }

    /// Words only this post has: how many stand in the body, and whether any of
    /// them tells two jobs apart by itself (a number, a city, a title, "senior").
    fn extra_words(&self, other: &Self) -> (usize, bool) {
        let theirs: HashSet<&String> = other.words.iter().collect();
        let extra: HashSet<&String> = self
            .words
            .iter()
            .filter(|w| !theirs.contains(w) && !HEADLINE_WORDS.contains(*w))
            // "Erbil" and "هەولێر" are one city.
            .filter(|w| {
                let cities = City::all_in(w);
                cities.is_empty() || !cities.iter().all(|c| other.cities.contains(c))
            })
            .collect();
        let telling = extra.iter().any(|w| {
            w.chars().any(|c| c.is_ascii_digit())
                || QUALIFIER_WORDS.contains(*w)
                || City::any_named(w)
                || Category::from_alias(w).is_some()
        });
        let in_body = extra.iter().filter(|w| self.body.contains(**w)).count();
        (in_body, telling)
    }
}

/// True if both texts are the same vacancy, copied by different channels.
/// Careful on purpose: a repeat that slips through is better than a lost job.
pub fn is_same_job(a: &str, b: &str) -> bool {
    Fingerprint::of(a).is_same_as(&Fingerprint::of(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    const JOB: &str = "کارمەندی فرۆشتن\nکۆمپانیای نموونە پێویستی بە کارمەندێکە بۆ بەشی فرۆشتن.\n\
        📍 ناونیشان: هەولێر – پیشەسازی باکوور\n👤 تەمەن: تا ٣٥ ساڵ\n💰 مووچە: ٦٠٠ دۆلار\n\
        • شارەزایی تەواو لە زمانی کوردی و عەرەبی.\n• کێشەی هاتووچۆی نەبێت.\n\
        📩 تەنها CV ـەکەت لە ڕێگەی واتساپەوە بنێرە:\n📱 0750 111 2222";

    #[test]
    fn same_job_with_other_emoji_header_and_credit() {
        let copy = format!(
            "🔥 هەلی کاری نوێ لە هەولێر\n\n{}\n\n━━━━━━\nنموونەی کەناڵێکی تر\n#ErbilJobs #هەلی_کار",
            JOB.replace("📍", "🏠")
                .replace('•', "▪️")
                .replace("٣٥", "35")
                .replace('ی', "ي")
                .replace("0750 111 2222", "+964 750 111 2222")
        );
        assert!(is_same_job(JOB, &copy));
        assert!(is_same_job(&copy, JOB));
    }

    #[test]
    fn a_headline_in_another_language_changes_nothing() {
        let job = "Example Company is looking for a receptionist in Erbil with good English \
            and a friendly manner.\nSend your CV to hr@example.com";
        assert!(is_same_job(
            job,
            &format!("هەلی کاری نوێ لە هەولێر\n\n{job}")
        ));
        assert!(!is_same_job(
            job,
            &format!("هەلی کاری نوێ لە سلێمانی\n\n{job}")
        ));
    }

    #[test]
    fn two_vacancies_in_one_template_stay_two() {
        for (from, to) in [
            ("فرۆشتن", "ژمێریاری"),
            ("کارمەندی فرۆشتن", "یاریدەدەری فرۆشتن"),
            ("هەولێر", "سلێمانی"),
            ("٦٠٠", "٨٠٠"),
            ("0750 111 2222", "0750 333 4444"),
        ] {
            let other = JOB.replace(from, to);
            assert!(!is_same_job(JOB, &other), "{from} -> {to}");
        }
    }

    #[test]
    fn one_added_word_can_make_another_job() {
        let long = "We are hiring a Sales Manager for our office in Erbil. The candidate is \
            fluent in English, has a car, and enjoys working with people every day.\n\
            Send your CV to hr@example.com";
        let senior = long.replace("Sales Manager", "Senior Sales Manager");
        assert!(!is_same_job(long, &senior));
        assert!(!is_same_job(&senior, long));
    }

    #[test]
    fn same_words_with_another_link_are_another_job() {
        let a = "Company X is hiring in Erbil, details and application here:\nhttps://e.com/1";
        assert!(is_same_job(a, a));
        assert!(!is_same_job(a, &a.replace("com/1", "com/2")));
    }

    #[test]
    fn short_or_empty_texts_only_match_exactly() {
        assert!(!is_same_job("", ""));
        assert!(!is_same_job("Driver Erbil", "Driver Suli"));
        assert!(is_same_job("Driver, Erbil!", "driver erbil"));
    }
}
