use reqwest::Client;
use serde_json::json;
use std::error::Error;

use crate::features::job_processor::app::ports::JobClassifier;

pub struct GeminiClassifier {
    api_key: String,
    client: Client,
}

impl GeminiClassifier {
    pub fn new(api_key: String) -> Self {
        Self {
            api_key,
            client: Client::new(),
        }
    }
}

#[async_trait::async_trait]
impl JobClassifier for GeminiClassifier {
    async fn classify_text(&self, text: &str) -> Result<String, Box<dyn Error + Send + Sync>> {
        let url = format!(
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-flash-latest:generateContent?key={}",
            self.api_key
        );

        let prompt = format!(
            "Identify the job role in this text. Reply with ONLY one English word (e.g., Developer, Accountant, Driver, Sales). If unclear, reply 'General'.\n\nText:\n{}",
            text
        );

        let body = json!({ "contents": [{ "parts": [{"text": prompt}] }] });

        let response = self.client.post(&url).json(&body).send().await?;
        if !response.status().is_success() {
            return Ok("Uncategorized".to_string());
        }

        let json_data: serde_json::Value = response.json().await?;
        if let Some(text) = json_data["candidates"][0]["content"]["parts"][0]["text"].as_str() {
            Ok(text.to_string())
        } else {
            Ok("Uncategorized".to_string())
        }
    }
}
