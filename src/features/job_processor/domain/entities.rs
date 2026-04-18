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
        let category: &str = self.category.as_deref().unwrap_or("Uncategorized");
        let ready_to_publish: String = category
            .split(" ")
            .map(|c| {
                if c.starts_with("#") {
                    format!("{}@hali_kar_kurdistan", c)
                } else {
                    format!("#{c}@hali_kar_kurdistan")
                }
            })
            .collect::<Vec<String>>()
            .join(" ");
        format!("{}\n\n{}", self.original_text.trim(), ready_to_publish)
    }

    pub fn is_in_target_location(&self) -> bool {
        let t = self.original_text.to_lowercase();
        t.contains("هەولێر")
            || t.contains("erbil")
            || t.contains("سلێمانی")
            || t.contains("سلەیمانی")
            || t.contains("suli")
            || t.contains("sulaimani")
            || t.contains("sulaymaniyah")
    }
}
