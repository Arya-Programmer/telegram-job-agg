use std::{error::Error, fmt, sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use log::{info, warn};
use reqwest::{Client, RequestBuilder, Url, redirect};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{sync::Mutex, time::sleep};

use crate::features::{
    job_processor::app::ports::{PortError, SettingsStore},
    social::{
        app::{
            ports::SocialPublisher,
            use_cases::{report::UnconfirmedPost, text::truncate_utf16},
        },
        domain::SocialPost,
        web::media::MediaStore,
    },
};

const BASE_URL: &str = "https://graph.instagram.com";
const API_VERSION: &str = "v27.0";
const TOKEN_KEY: &str = "instagram_token";

const MAX_IMAGES: usize = 20;
const MAX_CAPTION: usize = 2200;
const MAX_HASHTAGS: usize = 30;
const CONTAINER_ATTEMPTS: u32 = 3;

/// Tokens last 60 days. They can be refreshed once they are 24 hours old.
const REFRESH_EVERY: chrono::Duration = chrono::Duration::days(7);
/// We cannot see how old a token from the configuration is, so it is refreshed
/// as soon as we have had it for a day.
const FIRST_REFRESH: chrono::Duration = chrono::Duration::hours(25);

#[derive(Clone)]
pub struct InstagramConfig {
    /// The professional account's `user_id`, not the app-scoped `id`.
    pub user_id: String,
    pub access_token: String,
    /// Where the internet reaches our `/media` route, for example "https://jobs.example.com".
    pub public_base_url: String,
}

impl fmt::Debug for InstagramConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstagramConfig")
            .field("user_id", &self.user_id)
            .field("access_token", &"[hidden]")
            .field("public_base_url", &self.public_base_url)
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedToken {
    token: String,
    /// The configured token this one came from. When it no longer matches, the
    /// owner has put in a new one.
    config_token: String,
    since: DateTime<Utc>,
    refreshed: bool,
}

enum CallError {
    /// Instagram said no.
    Refused(String),
    /// No clear answer. The request may have gone through.
    Unclear(String),
}

impl CallError {
    fn message(self) -> String {
        match self {
            CallError::Refused(m) | CallError::Unclear(m) => m,
        }
    }
}

pub struct Instagram {
    config: InstagramConfig,
    settings: Arc<dyn SettingsStore>,
    media: Arc<MediaStore>,
    client: Client,
    base_url: String,
    poll_interval: Duration,
    max_polls: u32,
    token: Mutex<Option<SavedToken>>,
}

impl Instagram {
    pub fn new(
        config: InstagramConfig,
        settings: Arc<dyn SettingsStore>,
        media: Arc<MediaStore>,
    ) -> Self {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .redirect(redirect::Policy::none())
            .build()
            .expect("the HTTP client has a valid setup");
        Self {
            config: InstagramConfig {
                user_id: config.user_id.trim().to_string(),
                access_token: config.access_token.trim().to_string(),
                public_base_url: config
                    .public_base_url
                    .trim()
                    .trim_end_matches('/')
                    .to_string(),
            },
            settings,
            media,
            client,
            base_url: BASE_URL.to_string(),
            poll_interval: Duration::from_secs(5),
            max_polls: 60,
            token: Mutex::new(None),
        }
    }

    /// For tests: another server instead of Instagram.
    pub fn with_base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = url.into();
        self
    }

    /// How often to ask whether an image is ready, and how many times before giving up.
    pub fn with_polling(mut self, interval: Duration, max_polls: u32) -> Self {
        self.poll_interval = interval;
        self.max_polls = max_polls;
        self
    }

    /// Refreshes the token if it is due. Publishing does this too, but call it
    /// daily as well: with no posts for 60 days the token would run out.
    pub async fn refresh_token_if_due(&self) -> Result<(), PortError> {
        self.current_token().await.1.map_err(Into::into)
    }

    /// The token to use, and how a refresh went if one was due. A failed refresh
    /// is no reason to stop: the old token usually still works.
    async fn current_token(&self) -> (String, Result<(), String>) {
        let mut slot = self.token.lock().await;
        let mut saved = match slot.clone() {
            Some(saved) => saved,
            None => match self.load_token().await {
                Ok(saved) => saved,
                Err(e) => {
                    return (
                        self.config.access_token.clone(),
                        Err(format!("reading the saved Instagram token failed: {e}")),
                    );
                }
            },
        };

        let wait = if saved.refreshed {
            REFRESH_EVERY
        } else {
            FIRST_REFRESH
        };
        let mut outcome = Ok(());
        if Utc::now() - saved.since >= wait {
            match self.refresh(&saved.token).await {
                Ok(token) => {
                    saved.token = token;
                    saved.since = Utc::now();
                    saved.refreshed = true;
                    info!("Instagram token refreshed");
                    if let Err(e) = self.save_token(&saved).await {
                        outcome = Err(format!("saving the new Instagram token failed: {e}"));
                    }
                }
                Err(e) => outcome = Err(format!("refreshing the Instagram token failed: {e}")),
            }
        }
        *slot = Some(saved.clone());
        (saved.token, outcome)
    }

    async fn load_token(&self) -> Result<SavedToken, PortError> {
        let saved = self
            .settings
            .get_setting(TOKEN_KEY)
            .await?
            .and_then(|json| serde_json::from_str::<SavedToken>(&json).ok())
            .filter(|saved| saved.config_token == self.config.access_token);
        if let Some(saved) = saved {
            return Ok(saved);
        }
        let fresh = SavedToken {
            token: self.config.access_token.clone(),
            config_token: self.config.access_token.clone(),
            since: Utc::now(),
            refreshed: false,
        };
        self.save_token(&fresh).await?;
        Ok(fresh)
    }

    async fn save_token(&self, token: &SavedToken) -> Result<(), PortError> {
        self.settings
            .set_setting(TOKEN_KEY, &serde_json::to_string(token)?)
            .await
    }

    async fn refresh(&self, token: &str) -> Result<String, String> {
        // The docs only offer the query string here, so the URL must never be printed.
        let url = Url::parse_with_params(
            &format!("{}/refresh_access_token", self.base_url),
            [("grant_type", "ig_refresh_token"), ("access_token", token)],
        )
        .map_err(|_| "wrong Instagram address".to_string())?;
        let answer = send(self.client.get(url), token)
            .await
            .map_err(CallError::message)?;
        text_field(&answer, "access_token").ok_or("the answer had no token".to_string())
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{API_VERSION}/{path}", self.base_url)
    }

    async fn get(&self, token: &str, path: &str) -> Result<Value, CallError> {
        send(self.client.get(self.url(path)).bearer_auth(token), token).await
    }

    async fn post(&self, token: &str, edge: &str, body: &Value) -> Result<Value, CallError> {
        let url = self.url(&format!("{}/{edge}", self.config.user_id));
        send(self.client.post(url).bearer_auth(token).json(body), token).await
    }

    /// Trying this again is harmless: a container nobody publishes just expires.
    async fn create_container(&self, token: &str, body: &Value) -> Result<String, String> {
        let mut attempt = 1;
        loop {
            match self.post(token, "media", body).await {
                Ok(answer) => {
                    return text_field(&answer, "id")
                        .ok_or("Instagram did not return a container id".to_string());
                }
                Err(CallError::Unclear(_)) if attempt < CONTAINER_ATTEMPTS => {
                    attempt += 1;
                    sleep(self.poll_interval).await;
                }
                Err(e) => return Err(e.message()),
            }
        }
    }

    async fn wait_until_ready(&self, token: &str, container: &str) -> Result<(), String> {
        for poll in 0..self.max_polls {
            if poll > 0 {
                sleep(self.poll_interval).await;
            }
            match self.status(token, container).await {
                Ok(status) => match status.as_str() {
                    "FINISHED" => return Ok(()),
                    "ERROR" => return Err("Instagram could not process the image".to_string()),
                    "EXPIRED" => return Err("the Instagram container expired".to_string()),
                    _ => {}
                },
                Err(CallError::Unclear(_)) => {}
                Err(e) => return Err(e.message()),
            }
        }
        Err("Instagram took too long to process the image".to_string())
    }

    async fn status(&self, token: &str, container: &str) -> Result<String, CallError> {
        let answer = self
            .get(token, &format!("{container}?fields=status_code"))
            .await?;
        Ok(text_field(&answer, "status_code").unwrap_or_default())
    }

    /// Sent exactly once. After an unclear answer we only look, never send again.
    async fn publish_container(&self, token: &str, container: &str) -> Result<String, PortError> {
        let body = json!({ "creation_id": container });
        let reason = match self.post(token, "media_publish", &body).await {
            Ok(answer) => match text_field(&answer, "id") {
                Some(id) => {
                    let mut line = self.permalink(token, &id).await;
                    if answer["config_issue"] == "CAPTION_NOT_ATTACHED" {
                        line += " (Instagram dropped the caption, please add it by hand)";
                    }
                    return Ok(line);
                }
                None => "the answer had no post id".to_string(),
            },
            Err(CallError::Refused(reason)) => return Err(reason.into()),
            Err(CallError::Unclear(reason)) => reason,
        };

        for _ in 0..self.max_polls.min(3) {
            sleep(self.poll_interval).await;
            if let Ok(status) = self.status(token, container).await
                && status == "PUBLISHED"
            {
                return Ok("posted, but Instagram gave no link".to_string());
            }
        }
        Err(Box::new(UnconfirmedPost(format!(
            "it may or may not be posted, look at the account before posting again ({reason})"
        ))))
    }

    /// The post is already live, so a missing link is not an error.
    async fn permalink(&self, token: &str, media_id: &str) -> String {
        match self
            .get(token, &format!("{media_id}?fields=permalink"))
            .await
        {
            Ok(answer) => text_field(&answer, "permalink"),
            Err(_) => None,
        }
        .unwrap_or_else(|| "posted, but Instagram gave no link".to_string())
    }
}

#[async_trait::async_trait]
impl SocialPublisher for Instagram {
    fn name(&self) -> &'static str {
        "Instagram"
    }

    async fn publish(&self, post: &SocialPost) -> Result<String, PortError> {
        let images = &post.feed_images;
        if images.is_empty() || images.len() > MAX_IMAGES {
            return Err(format!(
                "Instagram takes 1 to {MAX_IMAGES} images, not {}",
                images.len()
            )
            .into());
        }
        let (token, refresh) = self.current_token().await;
        if let Err(e) = refresh {
            warn!("Still using the old Instagram token: {e}");
        }

        let mut links = Vec::new();
        for image in images {
            let name = self.media.save(image).await?;
            links.push(format!("{}/media/{name}", self.config.public_base_url));
        }
        let caption = fit_caption(&post.caption);

        let container = if let [link] = links.as_slice() {
            let body = json!({ "image_url": link, "caption": caption });
            self.create_container(&token, &body).await?
        } else {
            let mut children = Vec::new();
            for link in &links {
                let body = json!({ "image_url": link, "is_carousel_item": true });
                children.push(self.create_container(&token, &body).await?);
            }
            for child in &children {
                self.wait_until_ready(&token, child).await?;
            }
            let body = json!({
                "media_type": "CAROUSEL",
                "children": children.join(","),
                "caption": caption,
            });
            self.create_container(&token, &body).await?
        };
        self.wait_until_ready(&token, &container).await?;
        self.publish_container(&token, &container).await
    }
}

async fn send(request: RequestBuilder, token: &str) -> Result<Value, CallError> {
    // Whatever text comes back, the token must not be in it.
    let clean = |text: String| {
        let encoded: String = reqwest::Url::parse_with_params("http://x", [("", token)])
            .ok()
            .and_then(|u| u.query().map(|q| q.trim_start_matches('=').to_string()))
            .unwrap_or_default();
        let mut text = text;
        for secret in [token, encoded.as_str()] {
            if !secret.is_empty() {
                text = text.replace(secret, "[token]");
            }
        }
        truncate_utf16(&text, 300)
    };
    let network = |e: reqwest::Error| {
        let e = e.without_url();
        let mut text = if e.is_timeout() {
            "Instagram did not answer in time".to_string()
        } else {
            format!("no connection to Instagram: {e}")
        };
        let mut source = e.source();
        while let Some(inner) = source {
            text += &format!(": {inner}");
            source = inner.source();
        }
        CallError::Unclear(clean(text))
    };

    let response = request.send().await.map_err(network)?;
    let status = response.status();
    let body = response.text().await.map_err(network)?;
    let answer: Option<Value> = serde_json::from_str(&body).ok();

    let error = answer.as_ref().and_then(|a| a.get("error"));
    let code = error.and_then(|e| e["code"].as_i64());
    if status.is_success() && error.is_none() {
        return answer
            .ok_or_else(|| CallError::Unclear("Instagram's answer could not be read".to_string()));
    }
    // Their own text for a bad token can contain part of it.
    if code == Some(190) {
        return Err(CallError::Refused(
            "the Instagram token is no longer valid, create a new one on Meta's site and put it in the configuration"
                .to_string(),
        ));
    }
    let detail = error
        .and_then(|e| text_field(e, "error_user_msg").or_else(|| text_field(e, "message")))
        .unwrap_or_else(|| "no explanation".to_string());
    let code = code.map(|c| format!(", code {c}")).unwrap_or_default();
    let text = clean(format!(
        "Instagram answered with an error (HTTP {}{code}): {detail}",
        status.as_u16()
    ));
    // Codes 1 and 2 are Meta's "unknown" and "temporary" errors.
    if status.is_client_error() && !matches!(error.and_then(|e| e["code"].as_i64()), Some(1 | 2)) {
        Err(CallError::Refused(text))
    } else {
        Err(CallError::Unclear(text))
    }
}

fn text_field(value: &Value, key: &str) -> Option<String> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// At most 2,200 characters and 30 hashtags. Later hashtags stay as plain words.
fn fit_caption(caption: &str) -> String {
    let caption = truncate_utf16(caption.trim(), MAX_CAPTION);
    let mut hashtags = 0;
    let mut fitted = String::with_capacity(caption.len());
    let mut chars = caption.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '#'
            && chars
                .peek()
                .is_some_and(|n| n.is_alphanumeric() || *n == '_')
        {
            hashtags += 1;
            if hashtags > MAX_HASHTAGS {
                continue;
            }
        }
        fitted.push(c);
    }
    fitted
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use axum::{
        Json, Router,
        body::Bytes,
        extract::State,
        http::{HeaderMap, Method, StatusCode, Uri},
        response::{IntoResponse, Response},
    };

    use super::*;
    use crate::features::social::app::use_cases::test_support::FakeSettings;

    const TOKEN: &str = "SECRET|token/1";

    #[derive(Debug, Clone)]
    struct Call {
        method: Method,
        path: String,
        query: String,
        auth: String,
        body: Value,
    }

    /// A small stand-in for Instagram.
    #[derive(Default)]
    struct Mock {
        calls: StdMutex<Vec<Call>>,
        /// Status answers, one per question. After that FINISHED.
        statuses: StdMutex<Vec<&'static str>>,
        /// What media_publish answers instead of success.
        publish_error: Option<(u16, Value)>,
        create_error: Option<(u16, Value)>,
        refresh_error: bool,
        slow_publish: bool,
    }

    impl Mock {
        fn calls_to(&self, method: Method, end: &str) -> Vec<Call> {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|c| c.method == method && c.path.ends_with(end))
                .cloned()
                .collect()
        }
    }

    async fn handle(
        State(mock): State<Arc<Mock>>,
        method: Method,
        uri: Uri,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        let call = Call {
            method: method.clone(),
            path: uri.path().to_string(),
            query: uri.query().unwrap_or_default().to_string(),
            auth: headers
                .get("authorization")
                .map(|v| v.to_str().unwrap().to_string())
                .unwrap_or_default(),
            body: serde_json::from_slice(&body).unwrap_or_default(),
        };
        let number = {
            let mut calls = mock.calls.lock().unwrap();
            calls.push(call.clone());
            calls.len()
        };
        let error = |(code, body): &(u16, Value)| {
            (StatusCode::from_u16(*code).unwrap(), Json(body.clone())).into_response()
        };
        match (method, call.path.as_str()) {
            (Method::GET, "/refresh_access_token") if mock.refresh_error => error(&(
                400,
                json!({"error": {"message": format!("Cannot refresh {TOKEN}"), "code": 10}}),
            )),
            (Method::GET, "/refresh_access_token") => {
                Json(json!({"access_token": "NEW", "token_type": "bearer", "expires_in": 5183944}))
                    .into_response()
            }
            (Method::POST, "/v27.0/42/media") => match &mock.create_error {
                Some(e) => error(e),
                None => Json(json!({"id": format!("c{number}")})).into_response(),
            },
            (Method::POST, "/v27.0/42/media_publish") => {
                if mock.slow_publish {
                    sleep(Duration::from_secs(5)).await;
                }
                match &mock.publish_error {
                    Some(e) => error(e),
                    None => Json(json!({"id": "m1"})).into_response(),
                }
            }
            (Method::GET, "/v27.0/m1") => {
                Json(json!({"permalink": "https://www.instagram.com/p/abc/", "id": "m1"}))
                    .into_response()
            }
            (Method::GET, _) => {
                let mut statuses = mock.statuses.lock().unwrap();
                let status = if statuses.is_empty() {
                    "FINISHED"
                } else {
                    statuses.remove(0)
                };
                Json(json!({"status_code": status})).into_response()
            }
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    struct Setup {
        mock: Arc<Mock>,
        settings: Arc<FakeSettings>,
        instagram: Instagram,
        _dir: tempfile::TempDir,
    }

    async fn setup(mock: Mock) -> Setup {
        let mock = Arc::new(mock);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = Router::new().fallback(handle).with_state(mock.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });

        let settings = Arc::new(FakeSettings::default());
        let dir = tempfile::tempdir().unwrap();
        let instagram =
            instagram(&settings, &dir, TOKEN).with_base_url(format!("http://{address}"));
        Setup {
            mock,
            settings,
            instagram,
            _dir: dir,
        }
    }

    fn instagram(settings: &Arc<FakeSettings>, dir: &tempfile::TempDir, token: &str) -> Instagram {
        Instagram::new(
            InstagramConfig {
                user_id: "42".into(),
                access_token: token.into(),
                public_base_url: "https://jobs.example.test/".into(),
            },
            settings.clone(),
            Arc::new(MediaStore::new(dir.path().to_path_buf())),
        )
        .with_polling(Duration::from_millis(1), 5)
    }

    fn post(images: usize) -> SocialPost {
        SocialPost {
            caption: "سڵاو #کار".into(),
            feed_images: vec![b"jpeg".to_vec(); images],
            tall_images: vec![b"tall".to_vec(); images],
        }
    }

    fn save_token(settings: &FakeSettings, token: &str, refreshed: bool, age: chrono::Duration) {
        let saved = SavedToken {
            token: token.into(),
            config_token: TOKEN.into(),
            since: Utc::now() - age,
            refreshed,
        };
        settings
            .values
            .lock()
            .unwrap()
            .insert(TOKEN_KEY.into(), serde_json::to_string(&saved).unwrap());
    }

    #[tokio::test]
    async fn single_image() {
        let s = setup(Mock::default()).await;
        let link = s.instagram.publish(&post(1)).await.unwrap();
        assert_eq!(link, "https://www.instagram.com/p/abc/");

        let created = s.mock.calls_to(Method::POST, "/media");
        assert_eq!(created.len(), 1);
        assert_eq!(created[0].body["caption"], "سڵاو #کار");
        let url = created[0].body["image_url"].as_str().unwrap();
        assert!(url.starts_with("https://jobs.example.test/media/") && url.ends_with(".jpg"));

        let published = s.mock.calls_to(Method::POST, "/media_publish");
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].body, json!({"creation_id": "c1"}));
        for call in s.mock.calls.lock().unwrap().iter() {
            assert_eq!(call.auth, format!("Bearer {TOKEN}"));
            assert!(!call.query.contains("SECRET"));
        }
    }

    #[tokio::test]
    async fn carousel() {
        let s = setup(Mock::default()).await;
        s.instagram.publish(&post(3)).await.unwrap();
        let created = s.mock.calls_to(Method::POST, "/media");
        assert_eq!(created.len(), 4);
        for child in &created[..3] {
            assert_eq!(child.body["is_carousel_item"], true);
            assert!(child.body.get("caption").is_none());
        }
        assert_eq!(created[3].body["media_type"], "CAROUSEL");
        assert_eq!(created[3].body["children"], "c1,c2,c3");
        assert_eq!(created[3].body["caption"], "سڵاو #کار");
    }

    #[tokio::test]
    async fn container_error_is_not_published() {
        for status in ["ERROR", "EXPIRED"] {
            let s = setup(Mock {
                statuses: StdMutex::new(vec!["IN_PROGRESS", status]),
                ..Default::default()
            })
            .await;
            assert!(s.instagram.publish(&post(1)).await.is_err());
            assert!(s.mock.calls_to(Method::POST, "/media_publish").is_empty());
        }
    }

    #[tokio::test]
    async fn slow_container() {
        let s = setup(Mock {
            statuses: StdMutex::new(vec!["IN_PROGRESS"; 3]),
            ..Default::default()
        })
        .await;
        assert!(s.instagram.publish(&post(1)).await.is_ok());

        let s = setup(Mock {
            statuses: StdMutex::new(vec!["IN_PROGRESS"; 5]),
            ..Default::default()
        })
        .await;
        let error = s.instagram.publish(&post(1)).await.unwrap_err();
        assert!(error.to_string().contains("too long"));
        assert!(s.mock.calls_to(Method::POST, "/media_publish").is_empty());
    }

    #[tokio::test]
    async fn refused_publish_is_a_plain_error() {
        let s = setup(Mock {
            publish_error: Some((
                400,
                json!({"error": {"message": "Limit reached", "code": 9}}),
            )),
            ..Default::default()
        })
        .await;
        let error = s.instagram.publish(&post(1)).await.unwrap_err();
        assert!(error.to_string().contains("Limit reached"));
        assert!(!error.is::<UnconfirmedPost>());
    }

    #[tokio::test]
    async fn unclear_publish_is_never_sent_twice() {
        let failure = || Some((500, json!({"error": {"message": "Unknown", "code": 1}})));
        let s = setup(Mock {
            publish_error: failure(),
            ..Default::default()
        })
        .await;
        let error = s.instagram.publish(&post(1)).await.unwrap_err();
        assert!(error.is::<UnconfirmedPost>());
        assert_eq!(s.mock.calls_to(Method::POST, "/media_publish").len(), 1);

        // It turns out the post is live.
        let s = setup(Mock {
            publish_error: failure(),
            statuses: StdMutex::new(vec!["FINISHED", "PUBLISHED"]),
            ..Default::default()
        })
        .await;
        assert!(s.instagram.publish(&post(1)).await.is_ok());
        assert_eq!(s.mock.calls_to(Method::POST, "/media_publish").len(), 1);
    }

    #[tokio::test]
    async fn publish_timeout_is_never_sent_twice() {
        let mut s = setup(Mock {
            slow_publish: true,
            ..Default::default()
        })
        .await;
        s.instagram.client = Client::builder()
            .timeout(Duration::from_millis(300))
            .build()
            .unwrap();
        let error = s.instagram.publish(&post(1)).await.unwrap_err();
        assert!(error.is::<UnconfirmedPost>(), "{error}");
        assert_eq!(s.mock.calls_to(Method::POST, "/media_publish").len(), 1);
    }

    #[tokio::test]
    async fn container_creation_is_tried_again() {
        let s = setup(Mock {
            create_error: Some((500, json!({}))),
            ..Default::default()
        })
        .await;
        assert!(s.instagram.publish(&post(1)).await.is_err());
        assert_eq!(s.mock.calls_to(Method::POST, "/media").len(), 3);
    }

    #[tokio::test]
    async fn refreshes_an_old_token_once() {
        let s = setup(Mock::default()).await;
        save_token(&s.settings, TOKEN, false, chrono::Duration::hours(26));
        s.instagram.publish(&post(1)).await.unwrap();
        s.instagram.refresh_token_if_due().await.unwrap();

        let refreshes = s.mock.calls_to(Method::GET, "/refresh_access_token");
        assert_eq!(refreshes.len(), 1);
        assert!(refreshes[0].query.contains("grant_type=ig_refresh_token"));
        assert_eq!(
            s.mock.calls_to(Method::POST, "/media")[0].auth,
            "Bearer NEW"
        );
        assert!(s.settings.values.lock().unwrap()[TOKEN_KEY].contains("NEW"));
    }

    #[tokio::test]
    async fn young_tokens_are_left_alone() {
        for (refreshed, age) in [
            (false, chrono::Duration::hours(23)),
            (true, chrono::Duration::days(6)),
        ] {
            let s = setup(Mock::default()).await;
            save_token(&s.settings, "CURRENT", refreshed, age);
            s.instagram.publish(&post(1)).await.unwrap();
            assert!(
                s.mock
                    .calls_to(Method::GET, "/refresh_access_token")
                    .is_empty()
            );
            assert_eq!(
                s.mock.calls_to(Method::POST, "/media")[0].auth,
                "Bearer CURRENT"
            );
        }
    }

    #[tokio::test]
    async fn failed_refresh_keeps_the_old_token() {
        let s = setup(Mock {
            refresh_error: true,
            ..Default::default()
        })
        .await;
        save_token(&s.settings, TOKEN, true, chrono::Duration::days(8));
        assert!(s.instagram.publish(&post(1)).await.is_ok());
        let error = s.instagram.refresh_token_if_due().await.unwrap_err();
        assert!(
            error.to_string().contains("Cannot refresh [token]"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn a_new_token_in_the_configuration_wins() {
        let mut s = setup(Mock::default()).await;
        save_token(&s.settings, "REFRESHED", true, chrono::Duration::days(1));
        s.instagram.config.access_token = "FROM_OWNER".into();
        s.instagram.publish(&post(1)).await.unwrap();
        assert_eq!(
            s.mock.calls_to(Method::POST, "/media")[0].auth,
            "Bearer FROM_OWNER"
        );
        assert!(!s.settings.values.lock().unwrap()[TOKEN_KEY].contains("REFRESHED"));
    }

    #[tokio::test]
    async fn the_token_is_never_in_an_error() {
        let echo = |code| {
            Some((
                400,
                json!({"error": {"message": format!("Bad {TOKEN}"), "code": code}}),
            ))
        };
        for code in [100, 190] {
            let s = setup(Mock {
                create_error: echo(code),
                ..Default::default()
            })
            .await;
            let error = s.instagram.publish(&post(1)).await.unwrap_err();
            assert!(!format!("{error} {error:?}").contains("SECRET"), "{error}");
        }

        // Nobody is listening here. The refresh has the token in its URL.
        let s = setup(Mock::default()).await;
        let offline = s.instagram.with_base_url("http://127.0.0.1:1");
        save_token(&s.settings, TOKEN, true, chrono::Duration::days(8));
        for error in [
            offline.refresh_token_if_due().await.unwrap_err(),
            offline.publish(&post(1)).await.unwrap_err(),
        ] {
            assert!(!format!("{error} {error:?}").contains("SECRET"), "{error}");
        }
        assert!(!format!("{:?}", offline.config).contains("SECRET"));
    }

    #[test]
    fn caption_limits() {
        let many = "#tag ".repeat(35);
        assert_eq!(fit_caption(&many).matches('#').count(), 30);
        assert_eq!(fit_caption(&"ک".repeat(3000)).chars().count(), 2200);
        assert_eq!(fit_caption("C# and # alone"), "C# and # alone");
    }

    #[tokio::test]
    async fn image_count_is_checked() {
        let s = setup(Mock::default()).await;
        assert!(s.instagram.publish(&post(0)).await.is_err());
        assert!(s.instagram.publish(&post(21)).await.is_err());
        assert!(s.mock.calls.lock().unwrap().is_empty());
    }
}
