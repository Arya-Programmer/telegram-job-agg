use serde::{Deserialize, Serialize};

use super::Category;

/// What the AI read out of one job post. Empty `categories` means "unclear".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobAnalysis {
    /// False for adverts, greetings, courses and anything else that is no vacancy.
    pub is_job: bool,
    /// Best match first, three at most.
    pub categories: Vec<Category>,
    /// Short job title in Sorani Kurdish, for image cards.
    pub title_ku: Option<String>,
    pub company: Option<String>,
    /// City as written in Kurdish, for example "هەولێر".
    pub city_ku: Option<String>,
    /// Only when the post states it.
    pub salary: Option<String>,
}
