use std::{env, sync::Arc};

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub telegram_api_id: i32,
    pub telegram_api_hash: String,
    pub telegram_phone: String,

    pub admin_group: String,
    pub dest_channel: String,
    pub source_channels: Arc<Vec<String>>,

    pub gemini_api_key: String,
}

impl AppConfig {
    pub fn from_env() -> Self {
        dotenv::dotenv().ok();
        let source_env = Self::require_env("SOURCE_CHANNELS");

        Self {
            telegram_api_id: Self::require_env("TG_ID")
                .parse()
                .expect("TELEGRAM_API_ID must be a valid number"),
            telegram_api_hash: Self::require_env("TG_HASH"),
            telegram_phone: Self::require_env("TG_PHONE"),

            admin_group: Self::require_env("ADMIN_GROUP"),

            dest_channel: Self::require_env("DEST_CHANNEL"),

            gemini_api_key: Self::require_env("GEMINI_API_KEY"),
            source_channels: Arc::new(
                source_env
                    .split(',')
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect(),
            ),
        }
    }

    fn require_env(key: &str) -> String {
        env::var(key).unwrap_or_else(|_| {
            panic!(
                "❌ FATAL ERROR: Missing environment variable '{}' in .env file",
                key
            )
        })
    }
}
