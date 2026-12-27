use std::{env, path::PathBuf, time::Duration};

#[derive(Clone)]
pub struct AppConfig {
    pub telegram_api_id: i32,
    pub telegram_api_hash: String,
    pub telegram_phone: String,
    pub session_file: PathBuf,

    /// Title of the private group where unclear jobs are reviewed.
    pub admin_group: String,
    /// Username of our channel, without `@`.
    pub channel: String,
    /// Usernames of the channels we read, lowercase.
    pub source_channels: Vec<String>,

    pub gemini_api_key: String,
    /// Tried in this order. Empty means the built-in list.
    pub gemini_models: Vec<String>,

    pub database_file: PathBuf,
    pub media_dir: PathBuf,
    pub port: u16,

    /// Pause after each published job, so followers are not flooded.
    pub post_interval: Duration,
    /// Hour in Iraq, 0-23, from which the daily picture post goes out.
    pub digest_hour: u32,

    pub instagram: Option<InstagramSettings>,
    pub tiktok_pack: bool,
}

#[derive(Clone)]
pub struct InstagramSettings {
    pub user_id: String,
    pub access_token: String,
    /// Where Instagram can download our images, for example https://bot.example.com
    pub public_base_url: String,
}

impl AppConfig {
    pub fn from_env() -> Result<Self, String> {
        Self::read(|key| env::var(key).ok())
    }

    fn read(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let optional = |key: &str| {
            get(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let required =
            |key: &str| optional(key).ok_or_else(|| format!("{key} is missing from .env"));
        let username = |v: &str| {
            v.trim()
                .trim_start_matches("https://t.me/")
                .trim_start_matches('@')
                .to_string()
        };
        let list = |v: String| -> Vec<String> {
            v.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        };

        let source_channels: Vec<String> = list(required("SOURCE_CHANNELS")?)
            .iter()
            .map(|c| username(c).to_lowercase())
            .collect();
        if source_channels.is_empty() {
            return Err("SOURCE_CHANNELS has no channel in it".to_string());
        }

        let digest_hour = number(optional("DIGEST_HOUR"), "DIGEST_HOUR", 18)?;
        if digest_hour > 23 {
            return Err("DIGEST_HOUR must be between 0 and 23".to_string());
        }

        Ok(Self {
            telegram_api_id: required("TG_ID")?
                .parse()
                .map_err(|_| "TG_ID must be a number".to_string())?,
            telegram_api_hash: required("TG_HASH")?,
            telegram_phone: required("TG_PHONE")?,
            session_file: optional("SESSION_FILE")
                .unwrap_or_else(|| "bot.session".to_string())
                .into(),
            admin_group: required("ADMIN_GROUP")?,
            channel: username(&required("DEST_CHANNEL")?),
            source_channels,
            gemini_api_key: required("GEMINI_API_KEY")?,
            gemini_models: optional("GEMINI_MODELS").map(list).unwrap_or_default(),
            database_file: optional("DATABASE_FILE")
                .unwrap_or_else(|| "data/jobs.db".to_string())
                .into(),
            media_dir: optional("MEDIA_DIR")
                .unwrap_or_else(|| "data/media".to_string())
                .into(),
            port: number(optional("PORT"), "PORT", 8080)?,
            post_interval: Duration::from_secs(number(
                optional("POST_INTERVAL_SECONDS"),
                "POST_INTERVAL_SECONDS",
                240,
            )?),
            digest_hour,
            instagram: instagram(
                optional("INSTAGRAM_USER_ID"),
                optional("INSTAGRAM_ACCESS_TOKEN"),
                optional("PUBLIC_BASE_URL"),
            )?,
            tiktok_pack: match optional("TIKTOK_PACK").as_deref() {
                None | Some("true") => true,
                Some("false") => false,
                Some(_) => return Err("TIKTOK_PACK must be true or false".to_string()),
            },
        })
    }
}

fn number<T: std::str::FromStr>(value: Option<String>, key: &str, default: T) -> Result<T, String> {
    match value {
        None => Ok(default),
        Some(v) => v.parse().map_err(|_| format!("{key} must be a number")),
    }
}

fn instagram(
    user_id: Option<String>,
    access_token: Option<String>,
    public_base_url: Option<String>,
) -> Result<Option<InstagramSettings>, String> {
    match (user_id, access_token, public_base_url) {
        (None, None, _) => Ok(None),
        (Some(user_id), Some(access_token), Some(url)) if url.starts_with("https://") => {
            Ok(Some(InstagramSettings {
                user_id,
                access_token,
                public_base_url: url.trim_end_matches('/').to_string(),
            }))
        }
        _ => Err(
            "Instagram needs INSTAGRAM_USER_ID, INSTAGRAM_ACCESS_TOKEN and \
                  PUBLIC_BASE_URL (starting with https://)"
                .to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(extra: &[(&str, &str)]) -> Result<AppConfig, String> {
        let base = [
            ("TG_ID", "1"),
            ("TG_HASH", "h"),
            ("TG_PHONE", "+1"),
            ("ADMIN_GROUP", "Admins"),
            ("DEST_CHANNEL", "https://t.me/MyJobs"),
            ("SOURCE_CHANNELS", "@IJobsIQ, https://t.me/bestwnjobs,,"),
            ("GEMINI_API_KEY", "k"),
        ];
        let find = |key: &str| {
            extra
                .iter()
                .chain(base.iter())
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        };
        AppConfig::read(find)
    }

    #[test]
    fn reads_channel_names_in_any_form_and_fills_defaults() {
        let config = read(&[]).unwrap();
        assert_eq!(config.channel, "MyJobs");
        assert_eq!(config.source_channels, ["ijobsiq", "bestwnjobs"]);
        assert_eq!(config.digest_hour, 18);
        assert!(config.instagram.is_none());
        assert!(config.tiktok_pack);
    }

    #[test]
    fn names_the_missing_setting() {
        assert!(read(&[("TG_HASH", " ")]).err().unwrap().contains("TG_HASH"));
    }

    #[test]
    fn half_configured_instagram_is_an_error() {
        assert!(read(&[("INSTAGRAM_USER_ID", "5")]).is_err());
        let full = [
            ("INSTAGRAM_USER_ID", "5"),
            ("INSTAGRAM_ACCESS_TOKEN", "t"),
            ("PUBLIC_BASE_URL", "https://bot.example.com/"),
        ];
        let instagram = read(&full).unwrap().instagram.unwrap();
        assert_eq!(instagram.public_base_url, "https://bot.example.com");
    }

    #[test]
    fn rejects_an_impossible_hour() {
        assert!(read(&[("DIGEST_HOUR", "24")]).is_err());
    }
}
