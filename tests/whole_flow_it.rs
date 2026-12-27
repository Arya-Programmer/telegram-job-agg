//! A post from a source channel all the way to the channel, the admin group and the daily
//! picture post. Everything is real except Telegram and the Gemini server.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicI32, AtomicUsize, Ordering},
};

use axum::{Json, Router, extract::State, routing::post};
use chrono::Utc;
use serde_json::{Value, json};
use telegram_bot::features::{
    job_processor::{
        app::{
            ports::{MessagePublisher, PortError},
            use_cases::{
                CategorizeAndPublishJob, Outcome, PublishReviewedJobUseCase, ReviewOutcome,
            },
        },
        infra::{gemini::GeminiClassifier, parsers::TelegramParser, store::SqliteStore},
    },
    social::{
        app::use_cases::{
            daily_digest::{DailyDigest, DigestOutcome},
            post_text::PostText,
        },
        infra::{card_renderer::SvgCardRenderer, tiktok_pack::TikTokPack},
    },
};

#[derive(Default)]
struct FakeTelegram {
    next_id: AtomicI32,
    channel: Mutex<Vec<String>>,
    photos: Mutex<Vec<Vec<u8>>>,
    admins: Mutex<Vec<(i32, String)>>,
    files: Mutex<Vec<Vec<u8>>>,
}

impl FakeTelegram {
    fn id(&self) -> i32 {
        self.next_id.fetch_add(1, Ordering::SeqCst) + 1
    }
}

#[async_trait::async_trait]
impl MessagePublisher for FakeTelegram {
    async fn post_to_channel(&self, text: &str) -> Result<i32, PortError> {
        self.channel.lock().unwrap().push(text.to_string());
        Ok(self.id())
    }
    async fn post_photo_to_channel(&self, jpeg: Vec<u8>, _: &str) -> Result<i32, PortError> {
        self.photos.lock().unwrap().push(jpeg);
        Ok(self.id())
    }
    async fn send_to_admins(&self, text: &str) -> Result<i32, PortError> {
        let id = self.id();
        self.admins.lock().unwrap().push((id, text.to_string()));
        Ok(id)
    }
    async fn send_files_to_admins(&self, jpegs: Vec<Vec<u8>>, _: &str) -> Result<i32, PortError> {
        self.files.lock().unwrap().extend(jpegs);
        Ok(self.id())
    }
    async fn react_in_admin_group(&self, _: i32, _: &str) -> Result<(), PortError> {
        Ok(())
    }
    async fn delete_from_admin_group(&self, _: i32) -> Result<(), PortError> {
        Ok(())
    }
}

/// Knows accountants. Everything else is unclear.
async fn gemini(State(calls): State<Arc<AtomicUsize>>, Json(body): Json<Value>) -> Json<Value> {
    calls.fetch_add(1, Ordering::SeqCst);
    let known = body["input"].to_string().contains("ژمێریار");
    let answer = json!({
        "is_job": true,
        "categories": if known { vec!["Accounting"] } else { vec![] },
        "title_ku": if known { json!("ژمێریار") } else { Value::Null },
        "company": "کۆمپانیای نموونە",
        "city_ku": "هەولێر",
        "salary": null,
    });
    Json(json!({
        "status": "completed",
        "steps": [{
            "type": "model_output",
            "content": [{ "type": "text", "text": answer.to_string() }],
        }],
    }))
}

fn accountant(company: &str, phone: &str, duty: &str) -> String {
    format!(
        "کۆمپانیای {company} پێویستی بە ژمێریار هەیە\n📍 شوێنی کار: هەولێر\n\
         مەرجەکان: {duty}\n📱 پەیوەندی: {phone}"
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn from_source_post_to_daily_picture() {
    let calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = Router::new()
        .route("/v1beta/interactions", post(gemini))
        .with_state(calls.clone());
    tokio::spawn(async move { axum::serve(listener, server).await });

    let folder = tempfile::tempdir().unwrap();
    let database = folder.path().join("jobs.db");
    let telegram = Arc::new(FakeTelegram::default());
    let bot = |store: Arc<SqliteStore>| {
        CategorizeAndPublishJob::new(
            Arc::new(GeminiClassifier::new("test-key".into(), vec![]).with_base_url(&address)),
            telegram.clone(),
            store.clone(),
            store,
            "MyJobs".into(),
        )
    };

    let store = Arc::new(SqliteStore::open(&database).await.unwrap());
    let process = bot(store.clone());
    let posts = [
        accountant(
            "یەکەم",
            "0750 111 1111",
            "دوو ساڵ ئەزموون لە بواری ژمێریاری و زمانی ئینگلیزی",
        ),
        accountant(
            "دووەم",
            "0750 222 2222",
            "شارەزای بەرنامەی ئۆدوو و ئامادەکردنی ڕاپۆرتی باج بێت",
        ),
        accountant(
            "سێیەم",
            "0750 333 3333",
            "دەرچووی بەشی دارایی بێت و لە نزیک عەنکاوە بژی",
        ),
    ];
    for text in &posts {
        let raw =
            format!("#All_Kurdistan_Jobs\n{text}\n@akamsuleman\nhttps://t.me/allkurdistanjobs");
        for job in TelegramParser::parse("allkurdistanjobs", &raw) {
            assert_eq!(process.execute(job).await.unwrap(), Outcome::Published);
        }
    }
    let channel = telegram.channel.lock().unwrap().clone();
    assert_eq!(channel.len(), 3);
    assert!(channel[0].contains("0750 111 1111"));
    assert!(channel[0].ends_with("#Accounting@MyJobs"));
    assert!(
        !channel[0].to_lowercase().contains("kurdistan"),
        "{}",
        channel[0]
    );

    // After a restart, another channel posts the first job with its own header.
    drop(process);
    drop(store);
    let store = Arc::new(SqliteStore::open(&database).await.unwrap());
    let process = bot(store.clone());
    let calls_before = calls.load(Ordering::SeqCst);
    let raw = format!("🔴 FJIK | هەلی کاری نوێ لە هەولێر\n\n{}", posts[0]);
    for job in TelegramParser::parse("fjkurdistan10", &raw) {
        assert_eq!(process.execute(job).await.unwrap(), Outcome::Duplicate);
    }
    assert_eq!(calls.load(Ordering::SeqCst), calls_before);

    // An unclear job waits for an admin, also when it shows up again.
    let unclear = "کۆمپانیایەک لە سلێمانی پێویستی بە کارمەندی نوێ هەیە بۆ کارکردن لە ئۆفیس\n\
                   کاتی دەوام لە ٩ی بەیانی تا ٥ی ئێوارە\n📱 0770 444 4444";
    let job = || TelegramParser::parse("bestwnjobs", unclear).remove(0);
    assert_eq!(
        process.execute(job()).await.unwrap(),
        Outcome::SentForReview
    );
    assert_eq!(process.execute(job()).await.unwrap(), Outcome::Duplicate);
    assert_eq!(telegram.channel.lock().unwrap().len(), 3);

    let review_id = telegram.admins.lock().unwrap().last().unwrap().0;
    let review = PublishReviewedJobUseCase::new(
        telegram.clone(),
        store.clone(),
        store.clone(),
        "MyJobs".into(),
    );
    let outcome = review.execute(review_id, 900, "#admin").await.unwrap();
    assert_eq!(outcome, ReviewOutcome::Published);
    let outcome = review.execute(review_id, 901, "#admin").await.unwrap();
    assert_eq!(outcome, ReviewOutcome::AlreadyHandled);
    assert_eq!(telegram.channel.lock().unwrap().len(), 4);

    // The daily picture post, once.
    let renderer = Arc::new(SvgCardRenderer::new("MyJobs").unwrap());
    let tiktok = Arc::new(TikTokPack::new(telegram.clone()));
    let digest = DailyDigest::new(
        store.clone(),
        store,
        renderer.clone(),
        vec![tiktok.clone()],
        "MyJobs".into(),
    );
    let first = digest.run(Utc::now()).await.unwrap();
    assert!(
        matches!(first, DigestOutcome::Posted { total: 3, .. }),
        "{first}"
    );
    let second = digest.run(Utc::now()).await.unwrap();
    assert!(matches!(second, DigestOutcome::AlreadyPosted), "{second}");

    // Any text an admin sends.
    let post = PostText::new(renderer, vec![tiktok], telegram.clone(), "MyJobs".into());
    post.execute("کارمەندت پێویستە؟\nهەلی کارەکەت بنێرە، بەخۆڕایی بڵاوی دەکەینەوە.")
        .await
        .unwrap();
    assert_eq!(telegram.photos.lock().unwrap().len(), 1);

    // Two digest slides and one text slide.
    let files = telegram.files.lock().unwrap();
    assert_eq!(files.len(), 3);
    if let Ok(folder) = std::env::var("SAVE_IMAGES") {
        for (index, jpeg) in files.iter().enumerate() {
            std::fs::write(format!("{folder}/flow-{index}.jpg"), jpeg).unwrap();
        }
    }
}
