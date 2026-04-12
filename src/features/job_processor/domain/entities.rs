use crate::shared::domain::errors::DomainError;

#[derive(Debug, Clone)]
pub struct JobPost {
    pub original_text: String,
    pub category: Option<String>,
}

impl JobPost {
    pub fn new(text: String) -> Result<Self, DomainError> {
        if text.is_empty() {
            return Err(DomainError::EmptyValue("Job text cannot be empty".to_string()).into());
        }

        Ok(Self {
            original_text: text,
            category: None,
        })
    }

    pub fn set_category(&mut self, category: String) {
        let clean = category.trim().to_string();
        self.category = Some(if clean.is_empty() {
            "General".to_string()
        } else {
            clean
        });
    }

    pub fn format_for_publishing(&self) -> String {
        let category = self.category.as_deref().unwrap_or("Uncategorized");
        if category.starts_with("#") {
            format!("{}\n\n{}", self.original_text.trim(), category)
        } else {
            format!("{}\n\n#{}", self.original_text.trim(), category)
        }
    }

    pub fn is_in_target_location(&self) -> bool {
        let t = self.original_text.to_lowercase();
        t.contains("هەولێر")
            || t.contains("erbil")
            || t.contains("سلێمانی")
            || t.contains("suli")
            || t.contains("sulaymaniyah")
    }
}
