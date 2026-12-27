use super::{Category, text::words};

/// Other names admins and posts use for a category. Spelling variants of the same
/// letters and upper/lower case do not need their own entry.
const ALIASES: [(Category, &[&str]); 22] = [
    (
        Category::Accounting,
        &[
            "accountant",
            "accountants",
            "account",
            "finance",
            "financial",
            "auditor",
            "audit",
            "cashier",
            "ژمێریار",
            "محاسب",
            "محاسبة",
            "محاسبه",
            "کاشێر",
            "وردبین",
            "دارایی",
        ],
    ),
    (
        Category::Sales,
        &[
            "sale",
            "salesperson",
            "salesman",
            "saleswoman",
            "salesperson",
            "seller",
            "salesrepresentative",
            "salesrep",
            "salesexecutive",
            "retail",
            "فرۆشیار",
            "فرۆش",
            "مبيعات",
            "مندوب",
            "مندوب مبيعات",
            "نوێنەری فرۆشتن",
        ],
    ),
    (
        Category::Marketing,
        &[
            "marketer",
            "socialmedia",
            "contentcreator",
            "content",
            "advertising",
            "promoter",
            "بازاڕکردن",
            "تسويق",
            "سۆشیال میدیا",
            "پرۆمۆتەر",
        ],
    ),
    (
        Category::Design,
        &[
            "designer",
            "graphicdesigner",
            "graphicdesign",
            "graphic",
            "videoeditor",
            "videographer",
            "photographer",
            "دیزاینەر",
            "مصمم",
            "تصميم",
            "مۆنتێر",
            "وێنەگر",
        ],
    ),
    (
        Category::Engineering,
        &[
            "engineer",
            "engineers",
            "architect",
            "civilengineer",
            "ئەندازیار",
            "مهندس",
            "هندسة",
            "تەلارساز",
        ],
    ),
    (
        Category::IT,
        &[
            "developer",
            "dev",
            "programmer",
            "software",
            "softwaredeveloper",
            "itsupport",
            "informationtechnology",
            "network",
            "tech",
            "پرۆگرامەر",
            "ئای تی",
            "مبرمج",
            "برمجة",
            "تقنية المعلومات",
        ],
    ),
    (
        Category::HR,
        &[
            "humanresources",
            "humanresource",
            "recruiter",
            "recruitment",
            "hrofficer",
            "موارد بشرية",
            "الموارد البشرية",
        ],
    ),
    (
        Category::Admin,
        &[
            "administration",
            "administrative",
            "administrator",
            "secretary",
            "receptionist",
            "office",
            "dataentry",
            "assistant",
            "سکرتێر",
            "کارگێر",
            "سكرتير",
            "سكرتيرة",
            "إداري",
            "پێشوازی",
        ],
    ),
    (
        Category::CustomerService,
        &[
            "customersupport",
            "customercare",
            "callcenter",
            "callcentre",
            "support",
            "خدمة العملاء",
            "خدمة الزبائن",
            "کۆڵ سەنتەر",
        ],
    ),
    (
        Category::Medical,
        &[
            "doctor",
            "nurse",
            "pharmacist",
            "pharmacy",
            "health",
            "healthcare",
            "dentist",
            "laboratory",
            "پزیشک",
            "پەرستار",
            "دەرمانساز",
            "طبيب",
            "ممرض",
            "ممرضة",
            "صيدلي",
            "طبي",
        ],
    ),
    (
        Category::Teaching,
        &[
            "teacher",
            "teachers",
            "education",
            "tutor",
            "trainer",
            "instructor",
            "lecturer",
            "مامۆستا",
            "وانەبێژ",
            "معلم",
            "معلمة",
            "مدرس",
            "تدريس",
            "ڕاهێنەر",
        ],
    ),
    (
        Category::Driver,
        &[
            "drivers",
            "driving",
            "delivery",
            "courier",
            "شۆفێر",
            "شوفێر",
            "سائق",
            "گەیاندن",
            "دلیڤەری",
        ],
    ),
    (
        Category::Restaurant,
        &[
            "restaurants",
            "cafe",
            "coffee",
            "barista",
            "waiter",
            "waitress",
            "chef",
            "cook",
            "kitchen",
            "چێشتخانە",
            "ڕێستۆرانت",
            "کافێ",
            "چێشتلێنەر",
            "وەیتەر",
            "مطعم",
            "طباخ",
            "باریستا",
        ],
    ),
    (
        Category::Hotel,
        &[
            "hotels",
            "hospitality",
            "housekeeping",
            "ئوتێل",
            "میوانخانە",
            "فندق",
        ],
    ),
    (
        Category::Technician,
        &[
            "technicians",
            "technical",
            "maintenance",
            "mechanic",
            "electrician",
            "plumber",
            "hvac",
            "تەکنیکار",
            "تەکنیشیان",
            "فەننی",
            "فني",
            "کارەباچی",
            "میکانیک",
            "صيانة",
        ],
    ),
    (
        Category::Labor,
        &[
            "labour",
            "laborer",
            "labourer",
            "worker",
            "workers",
            "cleaner",
            "cleaning",
            "کرێکار",
            "پاککەرەوە",
            "پاککردنەوە",
            "عامل",
            "عمال",
            "تنظيف",
        ],
    ),
    (
        Category::Security,
        &[
            "guard",
            "securityguard",
            "guards",
            "پاسەوان",
            "ئاسایش",
            "حارس",
            "حارس أمن",
        ],
    ),
    (
        Category::Beauty,
        &[
            "salon",
            "barber",
            "hairdresser",
            "makeup",
            "spa",
            "cosmetics",
            "سالۆن",
            "ئارایشتگا",
            "ئارایشت",
            "دەلاک",
            "تجميل",
            "صالون",
        ],
    ),
    (
        Category::Legal,
        &[
            "lawyer",
            "law",
            "attorney",
            "پارێزەر",
            "یاسا",
            "محامي",
            "قانوني",
            "قانون",
        ],
    ),
    (
        Category::Logistics,
        &[
            "logistic",
            "warehouse",
            "storekeeper",
            "store",
            "supplychain",
            "procurement",
            "purchasing",
            "کۆگا",
            "کۆگادار",
            "گواستنەوە",
            "لۆجستیک",
            "مخزن",
            "مخازن",
            "لوجستي",
        ],
    ),
    (
        Category::Management,
        &[
            "manager",
            "managers",
            "supervisor",
            "director",
            "بەڕێوەبەر",
            "سەرپەرشتیار",
            "مدير",
            "مشرف",
            "إدارة",
        ],
    ),
    (
        Category::NGO,
        &[
            "ngos",
            "un",
            "humanitarian",
            "nonprofit",
            "ڕێکخراو",
            "منظمة",
            "منظمات",
        ],
    ),
];

fn key(text: &str) -> String {
    words(text).into_iter().map(|w| w.text).collect()
}

impl Category {
    /// Reads a tag as a person would type it: any case, with or without `#`,
    /// in English, Kurdish or Arabic, and with common names such as "Developer".
    pub fn from_alias(text: &str) -> Option<Category> {
        let wanted = key(text);
        if wanted.is_empty() {
            return None;
        }
        Category::ALL
            .into_iter()
            .find(|c| key(c.tag()) == wanted || key(c.kurdish()) == wanted)
            .or_else(|| {
                ALIASES
                    .iter()
                    .find(|(_, names)| names.iter().any(|n| key(n) == wanted))
                    .map(|(category, _)| *category)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_knows_its_own_names() {
        for c in Category::ALL {
            assert_eq!(Category::from_alias(c.tag()), Some(c));
            assert_eq!(
                Category::from_alias(&format!("#{}", c.tag().to_uppercase())),
                Some(c)
            );
            assert_eq!(Category::from_alias(c.kurdish()), Some(c));
            assert!(ALIASES.iter().any(|(a, _)| *a == c));
        }
    }

    #[test]
    fn common_variants() {
        for (text, c) in [
            ("Developer", Category::IT),
            ("accountant", Category::Accounting),
            ("#Salesperson", Category::Sales),
            ("customer_service", Category::CustomerService),
            ("Customer Service", Category::CustomerService),
            ("شۆفێر", Category::Driver),
            ("شوفير", Category::Driver),
            ("مهندس", Category::Engineering),
        ] {
            assert_eq!(Category::from_alias(text), Some(c), "{text}");
        }
        assert_eq!(Category::from_alias("Wizard"), None);
        assert_eq!(Category::from_alias("#"), None);
    }

    #[test]
    fn no_alias_belongs_to_two_categories() {
        let mut seen = std::collections::HashMap::new();
        for (c, names) in ALIASES {
            for n in names {
                let old = seen.insert(key(n), c);
                assert!(old.is_none_or(|o| o == c), "{n} is in {old:?} and {c:?}");
            }
        }
    }
}
