use serde::{Deserialize, Serialize};

/// The fixed list of professions. A tag is only ever one of these, so tapping a
/// hashtag in the channel always finds every job of that profession.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Category {
    Accounting,
    Sales,
    Marketing,
    Design,
    Engineering,
    IT,
    HR,
    Admin,
    CustomerService,
    Medical,
    Teaching,
    Driver,
    Restaurant,
    Hotel,
    Technician,
    Labor,
    Security,
    Beauty,
    Legal,
    Logistics,
    Management,
    NGO,
}

impl Category {
    pub const ALL: [Category; 22] = [
        Category::Accounting,
        Category::Sales,
        Category::Marketing,
        Category::Design,
        Category::Engineering,
        Category::IT,
        Category::HR,
        Category::Admin,
        Category::CustomerService,
        Category::Medical,
        Category::Teaching,
        Category::Driver,
        Category::Restaurant,
        Category::Hotel,
        Category::Technician,
        Category::Labor,
        Category::Security,
        Category::Beauty,
        Category::Legal,
        Category::Logistics,
        Category::Management,
        Category::NGO,
    ];

    /// The hashtag, without `#`. Also the value Gemini has to answer with.
    pub fn tag(self) -> &'static str {
        match self {
            Category::Accounting => "Accounting",
            Category::Sales => "Sales",
            Category::Marketing => "Marketing",
            Category::Design => "Design",
            Category::Engineering => "Engineering",
            Category::IT => "IT",
            Category::HR => "HR",
            Category::Admin => "Admin",
            Category::CustomerService => "CustomerService",
            Category::Medical => "Medical",
            Category::Teaching => "Teaching",
            Category::Driver => "Driver",
            Category::Restaurant => "Restaurant",
            Category::Hotel => "Hotel",
            Category::Technician => "Technician",
            Category::Labor => "Labor",
            Category::Security => "Security",
            Category::Beauty => "Beauty",
            Category::Legal => "Legal",
            Category::Logistics => "Logistics",
            Category::Management => "Management",
            Category::NGO => "NGO",
        }
    }

    pub fn kurdish(self) -> &'static str {
        match self {
            Category::Accounting => "ژمێریاری",
            Category::Sales => "فرۆشتن",
            Category::Marketing => "مارکێتینگ",
            Category::Design => "دیزاین",
            Category::Engineering => "ئەندازیاری",
            Category::IT => "تەکنەلۆژیای زانیاری",
            Category::HR => "سەرچاوە مرۆییەکان",
            Category::Admin => "کارگێڕی",
            Category::CustomerService => "خزمەتگوزاری کڕیار",
            Category::Medical => "پزیشکی",
            Category::Teaching => "مامۆستایەتی",
            Category::Driver => "شۆفێری",
            Category::Restaurant => "چێشتخانە و کافێ",
            Category::Hotel => "هوتێل",
            Category::Technician => "تەکنیکی",
            Category::Labor => "کرێکاری",
            Category::Security => "پاسەوانی",
            Category::Beauty => "جوانکاری",
            Category::Legal => "یاسایی",
            Category::Logistics => "گواستنەوە و کۆگا",
            Category::Management => "بەڕێوەبردن",
            Category::NGO => "ڕێکخراوەکان",
        }
    }
}
