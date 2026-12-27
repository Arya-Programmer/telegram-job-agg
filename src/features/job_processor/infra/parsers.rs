use std::{collections::HashSet, ops::Range, sync::LazyLock};

use crate::features::job_processor::domain::{
    Category, City, Contacts, JobPost,
    text::{Mark, MarkKind, marks, normalize, words},
};

/// Turns a message from a source channel into job posts without any trace of the
/// channel. The channels only copy jobs; the employer is the real source, so the
/// employer's name, contacts and instructions always stay.
pub struct TelegramParser;

/// Names the aggregators go by, joined into one word: "All Kurdistan Jobs",
/// "#All_Kurdistan_Jobs" and "@allkurdistanjobs" are all the first one.
const NAMES: [&str; 40] = [
    "allkurdistanjobs",
    "allkurdistanjob",
    "alliraqjobs",
    "allmedicaljobs",
    "akj",
    "iraqjobsfoundation",
    "iraqjobfoundation",
    "ijobsiq",
    "ijobs",
    "ijf",
    "bestwnjobs",
    "bestwnjob",
    "bestwn",
    "findjobinkurdistan",
    "findjobsinkurdistan",
    "findjobinkurdistaniraq",
    "findjobinkurdistanandiraq",
    "findjobiniraq",
    "findjobiniraqkurdistan",
    "findjobiniraqandkurdistan",
    "fjik",
    "fjk",
    "fjikurdistan",
    "fjkurdistan",
    "fjkurdistan10",
    "ئۆل کوردستان جۆبس",
    "ئۆل کوردستان جۆبز",
    "هەموو کارەکانی کوردستان",
    "بێستون جۆبس",
    "بێستون جۆبز",
    "بيستون جوبز",
    "بيستون جوبس",
    "دامەزراوەی کاری عێراق",
    "دەزگای کاری عێراق",
    "مؤسسة وظائف العراق",
    "مؤسسة عراق جوبز",
    "جميع وظائف كردستان",
    "كل وظائف كردستان",
    "وظائف كل كردستان",
    "فايند جوب ان كردستان",
];
const LONGEST_NAME: usize = 6;
static JOINED_NAMES: LazyLock<HashSet<String>> =
    LazyLock::new(|| NAMES.iter().map(|n| joined(n)).collect());

/// Slogans, removed only when they are the whole line.
const SLOGANS: [&str; 8] = [
    "هەلی کار لە کوردستان",
    "هەلی کار بدۆزەرەوە لە کوردستان",
    "هەلی کار بدۆزەرەوە لە کوردستان و عێراق",
    "ئیش بدۆزەرەوە لە کوردستان",
    "ابحث عن عمل في كردستان",
    "ابحث عن وظيفة في كردستان والعراق",
    "پلاتفۆرمی متمانەپێکراوی هەلی کار لە ساڵی ٢٠١٤ەوە",
    "Exclusive Recruitment",
];

/// Hosts where a link leads to somebody's page, so the page name decides whose it is.
const SOCIAL: [&str; 13] = [
    "t.me",
    "telegram.me",
    "whatsapp.com",
    "chat.whatsapp.com",
    "facebook.com",
    "fb.com",
    "instagram.com",
    "tiktok.com",
    "youtube.com",
    "linkedin.com",
    "x.com",
    "play.google.com",
    "apps.apple.com",
];

/// A post has to have this many letters and words to be a job.
const MIN_LETTERS: usize = 30;
const MIN_WORDS: usize = 5;

impl TelegramParser {
    pub fn parse(channel: &str, raw_text: &str) -> Vec<JobPost> {
        let channel = channel
            .trim()
            .trim_start_matches("https://")
            .trim_start_matches("t.me/")
            .trim_start_matches('@')
            .to_lowercase();
        let raw = raw_text
            .replace("<escape>", "")
            .replace("</escape>", "")
            .replace("\r\n", "\n");

        if channel != "ijobsiq" || !raw.contains('⸻') {
            return clean(&channel, &raw, "").into_iter().collect();
        }

        // One message with many jobs: "Job Vacancies – Erbil ⸻ 1. ... ⸻ 2. ...".
        let mut chunks: Vec<&str> = raw.split('⸻').collect();
        let mut header = "";
        if let Some(first) = chunks.first().copied() {
            match first_numbered_line(first) {
                Some(at) => {
                    header = &first[..at];
                    chunks[0] = &first[at..];
                }
                None if letters(first) < 80 => {
                    header = first;
                    chunks.remove(0);
                }
                None => {}
            }
        }
        chunks
            .into_iter()
            .filter_map(|chunk| clean(&channel, without_number(chunk), header))
            .collect()
    }
}

/// `context` is text that stood above the job, used only to learn its city.
fn clean(channel: &str, raw: &str, context: &str) -> Option<JobPost> {
    let mut cleaner = Cleaner {
        channel_name: joined(channel),
        channel,
        kept: Vec::new(),
        removed: context.to_string(),
        details_were_elsewhere: false,
        links_removed: 0,
    };
    for line in raw.lines() {
        cleaner.add(line);
    }
    cleaner.finish()
}

struct Cleaner<'a> {
    channel: &'a str,
    channel_name: String,
    kept: Vec<String>,
    /// Everything taken out, in case the city was only named there.
    removed: String,
    /// The post sent readers to the aggregator's own page to apply.
    details_were_elsewhere: bool,
    /// How many links to aggregators were taken out.
    links_removed: usize,
}

impl Cleaner<'_> {
    fn add(&mut self, raw: &str) {
        let line = raw.replace('\u{A0}', " ");
        let line = line.trim();
        if letters(line) == 0 {
            self.kept.push(line.to_string());
            return;
        }

        let found = marks(line);
        let ours: Vec<&Mark> = found
            .iter()
            .filter(|m| self.is_aggregator_mark(&line[m.span.clone()], m.kind))
            .collect();
        let had_link = ours.iter().any(|m| m.kind == MarkKind::Link);
        let names = self.names_in(line, &found);
        self.links_removed += usize::from(had_link);
        let has_contact = found.iter().any(|m| {
            matches!(m.kind, MarkKind::Phone | MarkKind::Email | MarkKind::Link)
                && !ours.contains(&m)
        });

        if !has_contact && (is_credit(line) || is_promo(line, !names.is_empty())) {
            self.details_were_elsewhere |= !names.is_empty() && is_about_applying(line);
            self.drop_line(line, had_link);
            return;
        }

        let mut spans: Vec<Range<usize>> = ours.iter().map(|m| m.span.clone()).collect();
        spans.extend(names);
        if spans.is_empty() {
            self.kept.push(line.to_string());
            return;
        }
        spans.sort_by_key(|s| s.start);
        let rest = cut_out(line, &spans);
        if is_leftover(&rest) {
            self.drop_line(line, had_link);
        } else {
            // A label such as "🔗 Apply here:" whose link is gone says nothing.
            if had_link && !has_contact {
                self.details_were_elsewhere |= is_about_applying(&rest);
                self.drop_line(line, false);
                return;
            }
            self.removed.push_str(line);
            self.removed.push('\n');
            self.kept.push(rest);
        }
    }

    fn drop_line(&mut self, line: &str, had_link: bool) {
        self.removed.push_str(line);
        self.removed.push('\n');
        if !had_link {
            return;
        }
        // The line above only introduced the link: "Click here for details: 👇".
        while self.kept.last().is_some_and(|l| letters(l) == 0) {
            self.kept.pop();
        }
        let introduces = |l: &String| {
            let text = l.trim_end();
            let folded = normalize(text);
            Contacts::of(text).is_empty()
                && (text.ends_with([':', '👇', '⬇'])
                    || ["لینک", "link", "رابط"].iter().any(|w| folded.contains(w)))
        };
        if self.kept.last().is_some_and(introduces) {
            let above = self.kept.pop().unwrap_or_default();
            self.details_were_elsewhere |= is_about_applying(&above) && !asks_to_join(&above);
            self.removed.push_str(&above);
            self.removed.push('\n');
        }
    }

    fn is_name(&self, joined: &str) -> bool {
        joined == self.channel_name || JOINED_NAMES.contains(joined)
    }

    fn is_aggregator_mark(&self, raw: &str, kind: MarkKind) -> bool {
        match kind {
            MarkKind::Handle => self.is_name(&joined(raw)),
            MarkKind::Hashtag => {
                let tag = raw.split('@').next().unwrap_or(raw);
                self.is_name(&joined(tag))
                    || ["#kurdistan_jobs", "#iraq_jobs"].contains(&tag.to_lowercase().as_str())
            }
            MarkKind::Link => self.is_aggregator_link(raw),
            MarkKind::Email | MarkKind::Phone => false,
        }
    }

    fn is_aggregator_link(&self, raw: &str) -> bool {
        let link = raw.to_lowercase();
        let link = link
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_start_matches("www.");
        let (host, path) = link.split_once('/').unwrap_or((link, ""));
        if host == "fjik.krd" || self.is_name(&joined(host.split('.').next().unwrap_or(host))) {
            return true;
        }
        if !SOCIAL.contains(&host) {
            return false;
        }
        // Channels, groups and invites are places to follow, not to apply.
        let to_follow = host == "chat.whatsapp.com"
            || (host == "whatsapp.com" && path.starts_with("channel"))
            || (host == "facebook.com"
                && (path.starts_with("share/g/") || path.starts_with("groups/")))
            || path.starts_with('+')
            || path.starts_with("joinchat");
        let page = joined(path);
        to_follow
            || path.split(['/', '?']).any(|p| p == self.channel)
            || JOINED_NAMES
                .iter()
                .any(|n| n.len() > 8 && page.contains(n.as_str()))
            || page.contains("findjobin")
            // FJIK's page behind a Facebook share link.
            || page == "sharevf4etuqkv8ssvawp"
    }

    /// Where the line names an aggregator, outside of links and addresses.
    fn names_in(&self, line: &str, marks: &[Mark]) -> Vec<Range<usize>> {
        let words: Vec<_> = words(line)
            .into_iter()
            .filter(|w| {
                !marks
                    .iter()
                    .any(|m| m.span.start < w.span.end && w.span.start < m.span.end)
            })
            .collect();
        let mut found = Vec::new();
        let mut i = 0;
        while i < words.len() {
            let longest = (1..=LONGEST_NAME.min(words.len() - i)).rev().find(|n| {
                let name: String = words[i..i + n].iter().map(|w| w.text.as_str()).collect();
                self.is_name(&name)
            });
            let Some(n) = longest else {
                i += 1;
                continue;
            };
            let start = words[i].span.start;
            let mut end = words[i + n - 1].span.end;
            // Kurdish endings written apart from a Latin name: "FJK ـەوە".
            let ending = line[end..].trim_start();
            if ending.starts_with('ـ') {
                let len = ending.find(char::is_whitespace).unwrap_or(ending.len());
                end = line.len() - ending.len() + len;
            }
            found.push(start..end);
            i += n;
        }
        found
    }

    fn finish(mut self) -> Option<JobPost> {
        self.strip_ending();
        let mut text = String::new();
        let mut blank = false;
        for line in &self.kept {
            if line.is_empty() {
                blank = !text.is_empty();
                continue;
            }
            if !text.is_empty() {
                text.push_str(if blank { "\n\n" } else { "\n" });
            }
            text.push_str(line);
            blank = false;
        }

        if letters(&text) < MIN_LETTERS || words(&text).len() < MIN_WORDS {
            return None;
        }
        // Nobody can apply to a job whose details stand in another channel, and a
        // list of such links is an advert for the aggregator itself.
        if (self.details_were_elsewhere || self.links_removed > 2) && Contacts::of(&text).is_empty()
        {
            return None;
        }
        if !City::any_named(&text) {
            let cities: Vec<_> = City::all_in(&self.removed)
                .into_iter()
                .map(City::kurdish)
                .collect();
            if !cities.is_empty() {
                text.push_str(&format!("\n\n📍 {}", cities.join(" - ")));
            }
        }
        JobPost::new(text, self.channel).ok()
    }

    /// Drops lines, tags and empty labels left at the top and the bottom.
    fn strip_ending(&mut self) {
        let mut tags = Vec::new();
        while let Some(line) = self.kept.last() {
            let found = marks(line);
            let is_tag_row = !found.is_empty()
                && found.iter().all(|m| m.kind == MarkKind::Hashtag)
                && words(line).iter().all(|w| {
                    found
                        .iter()
                        .any(|m| m.span.start <= w.span.start && w.span.end <= m.span.end)
                });
            if is_tag_row {
                tags.push(line.clone());
            } else if letters(line) > 0 && !(line.ends_with(':') && !self.removed.is_empty()) {
                break;
            }
            self.kept.pop();
        }
        let decoration = self.kept.iter().take_while(|l| letters(l) == 0).count();
        self.kept.drain(..decoration);

        // The source's tags go, but one that tells something new stays, such as the
        // employer's name.
        let body = joined(&self.kept.join("\n"));
        let mut useful = Vec::new();
        for row in tags.iter().rev() {
            self.removed.push_str(row);
            self.removed.push('\n');
            for mark in marks(row) {
                let tag = &row[mark.span];
                let known = body.contains(&joined(tag)) || is_generic_tag(tag);
                if !known && !useful.contains(&tag) {
                    useful.push(tag);
                }
            }
        }
        if !useful.is_empty() {
            self.kept.push(String::new());
            self.kept.push(useful.join(" "));
        }
    }
}

/// Only letters and digits, in comparison form.
fn joined(text: &str) -> String {
    words(text).into_iter().map(|w| w.text).collect()
}

fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

fn first_numbered_line(text: &str) -> Option<usize> {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if without_number(line).len() < line.trim_start().len() {
            return Some(at);
        }
        at += line.len();
    }
    None
}

/// Drops the "3. " in front of a job taken from a list.
fn without_number(chunk: &str) -> &str {
    let chunk = chunk.trim_start();
    let digits = chunk.find(|c: char| !c.is_numeric()).unwrap_or(chunk.len());
    match chunk[digits..].strip_prefix(['.', ')', '-']) {
        Some(rest) if digits > 0 && chunk[..digits].chars().count() < 3 => {
            if rest.starts_with(|c: char| c.is_numeric()) {
                chunk
            } else {
                rest.trim_start()
            }
        }
        _ => chunk,
    }
}

/// Joins what is left around the removed parts, without doubled separators.
fn cut_out(line: &str, spans: &[Range<usize>]) -> String {
    let is_edge = |c: char| c.is_whitespace() || "|–—-•·/&,،()[]".contains(c);
    let mut parts = Vec::new();
    let mut from = 0;
    for span in spans {
        parts.push(&line[from.min(span.start)..span.start]);
        from = from.max(span.end);
    }
    parts.push(&line[from..]);

    let mut out = String::new();
    for part in parts {
        let part = if out.is_empty() {
            // The channel's logo stands in front of its name.
            if letters(part) == 0 {
                continue;
            }
            part.trim_start_matches(|c| is_edge(c) && c != '(' && c != '-' && c != '•')
        } else {
            part
        };
        let split = out.trim_end_matches(is_edge).len();
        let separated = out[split..].contains(['|', '–', '—'])
            || part.trim_start().starts_with(['|', '–', '—']);
        let next = if out.is_empty() {
            part
        } else {
            part.trim_start_matches(is_edge)
        };
        if out.is_empty() {
            out.push_str(next);
        } else if letters(next) > 0 {
            out.truncate(split);
            if separated {
                out.push_str(" | ");
            } else if !next.starts_with([':', '.', '!', '؟', '?']) {
                out.push(' ');
            }
            out.push_str(next);
        } else {
            out.truncate(split);
            out.push_str(next.trim());
        }
    }
    let out = out.trim();
    out.trim_end_matches(|c| is_edge(c) && c != ')').to_string()
}

/// True if nothing of value remains of a line after the name was removed.
fn is_leftover(rest: &str) -> bool {
    const FILLER: [&str; 14] = [
        "iraq",
        "kurdistan",
        "krd",
        "app",
        "since",
        "2014",
        "online",
        "website",
        "telegram",
        "whatsapp",
        "and",
        "کوردستان",
        "عێراق",
        "و",
    ];
    let mut left = 0;
    for word in words(rest) {
        let filler = FILLER.iter().any(|f| normalize(f) == word.text);
        if !filler && !City::any_named(&word.text) {
            left += 1;
        }
    }
    left == 0
}

/// "Mention You Applied Via ..." and the like.
fn is_credit(line: &str) -> bool {
    const CREDITS: [&str; 9] = [
        "applied via",
        "applied through",
        "saw this job on",
        "found this job on",
        "saw this post on",
        "اذكر أنك قدمت عبر",
        "يرجى ذكر أنك قدمت",
        "التوظيف حصريا عن طريق",
        "ئاماژە بەوە بکە لە ڕێگەی",
    ];
    let folded = normalize(line);
    let slogan = joined(line);
    CREDITS.iter().any(|c| folded.contains(&normalize(c)))
        || SLOGANS.iter().any(|s| joined(s) == slogan)
}

fn is_promo(line: &str, names_aggregator: bool) -> bool {
    const PLACES: [&str; 20] = [
        "channel",
        "channels",
        "telegram",
        "whatsapp",
        "app",
        "application",
        "page",
        "platforms",
        "کەناڵ",
        "کەناڵی",
        "کەناڵەکەمان",
        "ئەپی",
        "ئەپڵیکەیشنی",
        "ئەکاونتی",
        "پەیجی",
        "قناة",
        "قناتنا",
        "تطبيق",
        "تيليجرام",
        "فۆڵۆوی",
    ];
    const SHARE: [&str; 4] = [
        "پۆستەکە هاوبەش بکە",
        "هاوڕێکانیشت بڵاوی بکەرەوە",
        "شارك المنشور",
        "share this post",
    ];
    let folded = normalize(line);
    if SHARE.iter().any(|s| folded.contains(&normalize(s))) {
        return true;
    }
    if names_aggregator {
        let places: Vec<String> = PLACES.iter().map(|p| normalize(p)).collect();
        return words(line).iter().any(|w| places.contains(&w.text));
    }
    asks_to_join(line)
}

/// "Join our channel", "Follow us on Telegram", "Join our WhatsApp group".
fn asks_to_join(line: &str) -> bool {
    const VERBS: [&str; 19] = [
        "join",
        "subscribe",
        "follow",
        "جۆین",
        "جۆینی",
        "فۆڵۆ",
        "فۆڵۆی",
        "فۆڵۆمان",
        "ئەندام",
        "بەشداری",
        "بەشداربن",
        "سەردانی",
        "انضم",
        "انضموا",
        "انضمو",
        "اشترك",
        "اشتركوا",
        "تابعوا",
        "تابعونا",
    ];
    const CHANNEL: [&str; 16] = [
        "channel",
        "telegram",
        "کەناڵ",
        "کەناڵی",
        "کەناڵمان",
        "کەناڵەکەمان",
        "کەناڵەکانمان",
        "تێلیگرام",
        "تێلەگرام",
        "پلاتفۆرمەکانمان",
        "قناة",
        "قناتنا",
        "قنواتنا",
        "تيليجرام",
        "تلغرام",
        "منصاتنا",
    ];
    const GROUP: [&str; 9] = [
        "group",
        "groups",
        "گروپ",
        "گروپی",
        "گرووپ",
        "گرووپی",
        "گروپەکەمان",
        "مجموعة",
        "مجموعتنا",
    ];
    const CHAT_APP: [&str; 6] = ["whatsapp", "واتساپ", "واتسئاپ", "واتسئەپ", "واتساب", "واتس"];
    let words: Vec<String> = words(line).into_iter().map(|w| w.text).collect();
    let any = |list: &[&str]| list.iter().any(|w| words.contains(&normalize(w)));
    words.len() <= 20
        && any(&VERBS)
        && !normalize(line).contains("follow up")
        && (any(&CHANNEL) || (any(&GROUP) && any(&CHAT_APP)))
}

fn is_about_applying(line: &str) -> bool {
    const WORDS: [&str; 17] = [
        "apply",
        "applying",
        "details",
        "register",
        "پێشکەش",
        "داواکار",
        "داواکردن",
        "وردەکاری",
        "بینین",
        "تۆمارکردن",
        "گەیشتن",
        "هەلی کار",
        "تقديم",
        "تفاصيل",
        "اطلاع",
        "سيرة",
        "التسجيل",
    ];
    let folded = normalize(line);
    WORDS.iter().any(|w| folded.contains(&normalize(w)))
}

/// Tags every job post has: "#ErbilJobs", "#هەلی_کار", "#Truck_Driver".
fn is_generic_tag(tag: &str) -> bool {
    const PARTS: [&str; 15] = [
        "job",
        "hiring",
        "recruit",
        "career",
        "vacanc",
        "opportunit",
        "applynow",
        "هەلیکار",
        "هەلی_کار",
        "دەرفەت",
        "دامەزراندن",
        "وظيف",
        "وظائف",
        "فرص",
        "توظيف",
    ];
    let key = joined(tag);
    PARTS.iter().any(|p| key.contains(&joined(p)))
        || [
            "کار",
            "ئیش",
            "عمل",
            "عێراق",
            "iraq",
            "kurdistan",
            "کوردستان",
            "العراق",
        ]
        .iter()
        .any(|p| joined(p) == key)
        || City::any_named(tag)
        || Category::from_alias(tag).is_some()
        || words(&tag.replace('_', " "))
            .iter()
            .any(|w| Category::from_alias(&w.text).is_some())
}

// Shortened from real posts. Names, phones and emails are made up.
#[cfg(test)]
mod tests {
    use super::*;

    fn one(channel: &str, raw: &str) -> String {
        let jobs = TelegramParser::parse(channel, raw);
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        jobs[0].original_text.clone()
    }

    #[test]
    fn splits_a_digest_and_keeps_the_city_of_its_header() {
        let raw = "هەلی کار – هەولێر\nJob Vacancies – Erbil\n\n⸻\n\n1. کارگەی نموونە\n\n\
            پسپۆڕی خۆراکی ئاژەڵان – \nAnimal Nutritionist\n\n📩 ناردنی CV: hr@example.com\n\n⸻\n\n\
            2. Example Hotel\n\nReceptionist\n📍 شوێن: سلێمانی.\n📞 0750 111 2222\n\n⸻\n\n\
            📌 Mention You Applied Via\nIraq Jobs Foundation – Erbil";
        let jobs = TelegramParser::parse("ijobsiq", raw);
        assert_eq!(jobs.len(), 2, "{jobs:?}");
        assert_eq!(
            jobs[0].original_text,
            "کارگەی نموونە\n\nپسپۆڕی خۆراکی ئاژەڵان –\nAnimal Nutritionist\n\n\
             📩 ناردنی CV: hr@example.com\n\n📍 هەولێر"
        );
        assert_eq!(
            jobs[1].original_text,
            "Example Hotel\n\nReceptionist\n📍 شوێن: سلێمانی.\n📞 0750 111 2222"
        );
        assert_eq!(jobs[0].source, "ijobsiq");
    }

    #[test]
    fn removes_header_credit_and_tags_of_fjik() {
        let raw = "🔴 FJIK | هەلی کاری نوێ لە هەولێر\n\nکارمەندی بەشی فرۆشتن\n\n\
            کۆمپانیای نموونە پێویستی بە کارمەندێکە.\n\n📱 0750 111 2222\n\n\
            🔴 FJIK – Find Job in Iraq & Kurdistan\n\n#FJIK #ErbilJobs #SalesJobs #FindJobInKurdistan";
        assert_eq!(
            one("fjkurdistan10", raw),
            "هەلی کاری نوێ لە هەولێر\n\nکارمەندی بەشی فرۆشتن\n\n\
             کۆمپانیای نموونە پێویستی بە کارمەندێکە.\n\n📱 0750 111 2222"
        );
    }

    #[test]
    fn dividers_split_only_digests() {
        let raw = "🔴 FJIK | فرصة عمل جديدة في أربيل\nمحاسب لدى شركة نموذج\n📱 0750 111 2222\n⸻\n\
            هەلی کار لە هەولێر\nژمێریار بۆ کۆمپانیای نموونە\n📱 0750 111 2222";
        assert_eq!(TelegramParser::parse("fjkurdistan10", raw).len(), 1);
    }

    #[test]
    fn removes_credits_of_other_aggregators_too() {
        let raw = "Company Example is hiring an accountant in Erbil.\n📧 Iraq.jobs@example.com\n\
            ━━━━━━━━━━━━\nAll Kurdistan Jobs | AKJ\n#Bestwnjobs\n#All_Kurdistan_Jobs@allkurdistanjobs";
        assert_eq!(
            one("bestwnjobs", raw),
            "Company Example is hiring an accountant in Erbil.\n📧 Iraq.jobs@example.com"
        );
    }

    #[test]
    fn keeps_everything_that_belongs_to_the_employer() {
        let raw = "Example Group is hiring a Follow-up Officer, join our team in Erbil!\n\
            Please mention the position you are applying for in the email subject.\n\
            Manage our WhatsApp and Telegram channels.\n\
            Send your CV by WhatsApp to 0750 111 2222 or https://wa.me/9647501112222\n\
            https://t.me/example_hr\nhttps://ats.example.com/bestwn-jobs-12/sales\n\
            📧 jobs@example.com\nInstagram: @example_group";
        assert_eq!(one("allkurdistanjobs", raw), raw);
    }

    #[test]
    fn removes_invitations_and_links_to_channels() {
        let raw = "Example Company needs a cook for its restaurant in Erbil.\nCall 0750 111 2222\n\n\
            📢 Join our Telegram channel for more jobs\nJoin our WhatsApp group:\n\
            https://chat.whatsapp.com/AbCdEf\nکەناڵی تێلیگرام:\n👇👇\nhttps://t.me/allkurdistanjobs\n\
            تابعونا على قناتنا\n@All.KurdistanJobs\n🌐 https://fjik.krd";
        assert_eq!(
            one("x", raw),
            "Example Company needs a cook for its restaurant in Erbil.\nCall 0750 111 2222"
        );
    }

    #[test]
    fn unknown_channels_are_cleaned_as_well() {
        let raw = "Driver needed in Erbil for a delivery company.\nCall 0750 111 2222\n\n\
            t.me/kar_x\n@Kar_X #kar_x";
        assert_eq!(
            one("@Kar_X", raw),
            "Driver needed in Erbil for a delivery company.\nCall 0750 111 2222"
        );
    }

    #[test]
    fn a_recruiter_named_in_a_sentence_keeps_the_phone() {
        let raw = "شەڤۆی نموونە لە هەولێر\nCV و نموونەی کارەکانت بنێرە بۆ FJIK: 0750 111 2222";
        assert_eq!(
            one("fjkurdistan10", raw),
            "شەڤۆی نموونە لە هەولێر\nCV و نموونەی کارەکانت بنێرە بۆ: 0750 111 2222"
        );
    }

    #[test]
    fn drops_what_nobody_can_apply_to() {
        let teaser = "🚨 ٦ هەلی کاری تازە لە کۆمپانیای نموونە لە هەولێر!\n💰 مووچەی باش.\n\
            📩 بۆ بینینی هەموو هەلی کارەکان سەردانی لینک بکە\nhttps://whatsapp.com/channel/0029Vb/3";
        for raw in [
            teaser,
            "Iraq Jobs Foundation pinned a photo",
            "",
            "هەولێر",
            "⸻",
        ] {
            assert!(TelegramParser::parse("ijobsiq", raw).is_empty(), "{raw}");
        }
        // With a way to apply, the same post stays.
        let raw = format!("{teaser}\n📱 0750 111 2222");
        assert!(!one("allkurdistanjobs", &raw).contains("whatsapp"));
    }

    #[test]
    fn a_tag_stays_only_if_it_says_something_new() {
        let raw = "هەلی کار: شۆفێری ماتۆڕ بۆ گەیاندن\n📲 0750 111 2222\n\n\
            #هەلی_کار #هەولێر #گەیاندن #Example_Brand\n#All_Kurdistan_Jobs";
        assert_eq!(
            one("allkurdistanjobs", raw),
            "هەلی کار: شۆفێری ماتۆڕ بۆ گەیاندن\n📲 0750 111 2222\n\n#Example_Brand\n\n📍 هەولێر"
        );
    }
}
