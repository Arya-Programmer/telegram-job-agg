use crate::shared::domain::errors::DomainError;

#[derive(Debug, Clone)]
pub struct JobPost {
    pub original_text: String,
    pub categories: Vec<String>,
}

impl JobPost {
    pub fn new(text: String) -> Result<Self, DomainError> {
        if text.is_empty() {
            return Err(DomainError::EmptyValue("Job text cannot be empty".to_string()).into());
        }

        Ok(Self {
            original_text: text,
            categories: Vec::new(),
        })
    }

    pub fn set_categories(&mut self, categories: String) {
        let clean = categories.trim().to_string();
        let parsed: Vec<String> = clean
            .split(" ")
            .map(|c| c.trim().trim_start_matches("#").to_string())
            .filter(|c| !c.is_empty())
            .collect();

        if parsed.is_empty() {
            self.categories.push("General".to_string());
        } else {
            self.categories = parsed;
        }
    }

    pub fn format_for_publishing(&self, channel_tag: &str) -> String {
        if self.categories.is_empty() {
            return format!("{}\n\n#Uncategorized", self.original_text.trim());
        }

        let hashtags = self
            .categories
            .iter()
            .map(|c| format!("#{}@{}", c, channel_tag))
            .collect::<Vec<String>>()
            .join(" ");

        format!("{}\n\n{}", self.original_text.trim(), hashtags)
    }

    pub fn requires_admin_review(&self) -> bool {
        self.categories.is_empty()
            || self.categories.contains(&"General".to_string())
            || self.categories.contains(&"Uncategorized".to_string())
    }

    pub fn is_in_target_location(&self) -> bool {
        let t = self.original_text.to_lowercase();
        t.contains("هەولێر")
            || t.contains("erbil")
            || t.contains("اربیل")
            || t.contains("أربیل")
            || t.contains("سلێمانی")
            || t.contains("سلەیمانی")
            || t.contains("suli")
            || t.contains("sulaimani")
            || t.contains("sulaymaniyah")
    }
}
