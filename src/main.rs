use std::{collections::HashMap, io::Write, path::Path, sync::Arc};

use chrono::{DateTime, Timelike, Utc};
use grammers_client::{
    Client, SignInError,
    client::{UpdateStream, UpdatesConfiguration},
    update::Update,
};
use grammers_mtsender::SenderPool;
use grammers_session::{storages::SqliteSession, types::PeerId};
use log::{debug, error, info, warn};
use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
    sync::mpsc,
    time::{Duration, sleep},
};

use telegram_bot::{
    app::commands::{AdminCommand, HELP},
    features::{
        health::{app::CheckHealthUseCase, web::handlers as health},
        job_processor::{
            app::{
                ports::{JobStore, MessagePublisher, PortError},
                use_cases::{
                    CategorizeAndPublishJob, Outcome, PublishReviewedJobUseCase, ReviewOutcome,
                },
            },
            domain::{JobPost, JobStatus},
            infra::{
                gemini::{DEFAULT_MODELS, GeminiClassifier},
                parsers::TelegramParser,
                store::SqliteStore,
                telegram::TelegramPublisher,
            },
        },
        social::{
            app::{
                ports::SocialPublisher,
                use_cases::{
                    daily_digest::{DailyDigest, DigestOutcome},
                    post_text::PostText,
                },
            },
            infra::{
                card_renderer::SvgCardRenderer,
                instagram::{Instagram, InstagramConfig},
                tiktok_pack::TikTokPack,
            },
            web::media::{self, MediaStore},
        },
    },
    infra::config::AppConfig,
};

/// After a restart, read this far back for jobs posted while the bot was off.
const CATCH_UP: chrono::Duration = chrono::Duration::hours(24);
const CATCH_UP_MESSAGES: usize = 40;
/// On the very first run, only a few jobs per channel, not a whole day at once.
const FIRST_RUN_MESSAGES: usize = 3;
const HISTORY_DAYS: u32 = 90;
const IMAGE_LIFETIME: Duration = Duration::from_secs(3 * 24 * 60 * 60);

struct Bot {
    client: Client,
    config: AppConfig,
    telegram: Arc<TelegramPublisher>,
    store: Arc<SqliteStore>,
    media: Arc<MediaStore>,
    process_job: CategorizeAndPublishJob,
    publish_reviewed: PublishReviewedJobUseCase,
    post_text: PostText,
    digest: DailyDigest,
    instagram: Option<Arc<Instagram>>,
    social_names: Vec<&'static str>,
}

fn main() -> Result<(), PortError> {
    dotenv::dotenv().ok();
    simple_logger::SimpleLogger::new()
        .with_level(log::LevelFilter::Info)
        .env()
        .init()?;

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(run());
    // The thread that waits for keyboard input would block a normal shutdown.
    runtime.shutdown_background();
    if let Err(e) = &result {
        error!("Stopped: {e}");
    }
    result
}

async fn run() -> Result<(), PortError> {
    let config = AppConfig::from_env()?;
    let store = Arc::new(SqliteStore::open(&config.database_file).await?);
    let interrupted = store.recover_interrupted().await?;
    if interrupted > 0 {
        warn!("{interrupted} jobs were being sent when the bot last stopped; check the channel");
    }

    let media = Arc::new(MediaStore::new(config.media_dir.clone()));
    let listener = TcpListener::bind(("0.0.0.0", config.port)).await?;
    let web = health::router(Arc::new(CheckHealthUseCase::new(
        env!("CARGO_PKG_VERSION").to_string(),
    )))
    .merge(media::router(media.clone()));
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, web).await {
            error!("Web server stopped: {e}");
        }
    });

    if let Some(folder) = config.session_file.parent().filter(|p| *p != Path::new("")) {
        std::fs::create_dir_all(folder)?;
    }
    let session = Arc::new(SqliteSession::open(&config.session_file).await?);
    let SenderPool {
        runner,
        updates,
        handle,
    } = SenderPool::new(session, config.telegram_api_id);
    let client = Client::new(handle.clone());
    let connection = tokio::spawn(runner.run());

    sign_in(&client, &config).await?;
    // Started before reading history, so nothing posted in between is lost.
    let mut stream = client
        .stream_updates(
            updates,
            UpdatesConfiguration {
                catch_up: false,
                ..Default::default()
            },
        )
        .await;

    let bot = Arc::new(Bot::new(client, config, store, media).await?);
    let (jobs, queue) = mpsc::channel::<JobPost>(1000);
    tokio::spawn(work_through_queue(bot.clone(), queue));
    tokio::spawn(daily_tasks(bot.clone()));
    let sources = bot.resolve_sources().await;
    tokio::spawn(catch_up(bot.clone(), sources.clone(), jobs.clone()));

    let result = listen(&bot, &mut stream, &sources, jobs).await;

    info!("Saving the Telegram session");
    stream.sync_update_state().await;
    handle.quit();
    let _ = connection.await;
    result
}

async fn sign_in(client: &Client, config: &AppConfig) -> Result<(), PortError> {
    if client.is_authorized().await? {
        return Ok(());
    }
    let token = client
        .request_login_code(&config.telegram_phone, &config.telegram_api_hash)
        .await?;
    let code = ask("Enter the code Telegram sent you: ").await?;
    match client.sign_in(&token, &code).await {
        Ok(_) => {}
        Err(SignInError::PasswordRequired(password)) => {
            let answer = ask("Enter your two-step verification password: ").await?;
            client.check_password(password, answer).await?;
        }
        Err(e) => return Err(e.into()),
    }
    info!("Signed in");
    Ok(())
}

async fn ask(question: &'static str) -> Result<String, PortError> {
    let answer = tokio::task::spawn_blocking(move || {
        print!("{question}");
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        Ok::<_, std::io::Error>(line.trim().to_string())
    })
    .await??;
    if answer.is_empty() {
        return Err("Sign-in needs a keyboard: run the bot once in a terminal".into());
    }
    Ok(answer)
}

impl Bot {
    async fn new(
        client: Client,
        config: AppConfig,
        store: Arc<SqliteStore>,
        media: Arc<MediaStore>,
    ) -> Result<Self, PortError> {
        let channel = config.channel.clone();
        let telegram = Arc::new(
            TelegramPublisher::connect(client.clone(), &channel, &config.admin_group).await?,
        );
        let models = if config.gemini_models.is_empty() {
            DEFAULT_MODELS.iter().map(|m| m.to_string()).collect()
        } else {
            config.gemini_models.clone()
        };
        let classifier = Arc::new(GeminiClassifier::new(config.gemini_api_key.clone(), models));
        let renderer = Arc::new(SvgCardRenderer::new(&channel)?);

        let mut social: Vec<Arc<dyn SocialPublisher>> = Vec::new();
        let instagram = config.instagram.as_ref().map(|settings| {
            Arc::new(Instagram::new(
                InstagramConfig {
                    user_id: settings.user_id.clone(),
                    access_token: settings.access_token.clone(),
                    public_base_url: settings.public_base_url.clone(),
                },
                store.clone(),
                media.clone(),
            ))
        });
        if let Some(instagram) = &instagram {
            social.push(instagram.clone());
        }
        if config.tiktok_pack {
            social.push(Arc::new(TikTokPack::new(telegram.clone())));
        }
        let social_names = social.iter().map(|s| s.name()).collect();

        Ok(Self {
            process_job: CategorizeAndPublishJob::new(
                classifier,
                telegram.clone(),
                store.clone(),
                store.clone(),
                channel.clone(),
            ),
            publish_reviewed: PublishReviewedJobUseCase::new(
                telegram.clone(),
                store.clone(),
                store.clone(),
                channel.clone(),
            ),
            post_text: PostText::new(
                renderer.clone(),
                social.clone(),
                telegram.clone(),
                channel.clone(),
            ),
            digest: DailyDigest::new(store.clone(), store.clone(), renderer, social, channel),
            instagram,
            client,
            config,
            telegram,
            store,
            media,
            social_names,
        })
    }

    async fn resolve_sources(&self) -> HashMap<PeerId, String> {
        let mut sources = HashMap::new();
        for name in &self.config.source_channels {
            match self.client.resolve_username(name).await {
                Ok(Some(peer)) => {
                    sources.insert(peer.id(), name.clone());
                }
                Ok(None) => warn!("Source channel @{name} does not exist"),
                Err(e) => warn!("Source channel @{name} could not be opened: {e}"),
            }
        }
        info!("Reading {} source channels", sources.len());
        sources
    }

    async fn tell_admins(&self, text: &str) {
        if let Err(e) = self.telegram.send_to_admins(text).await {
            error!("Could not write to the admin group: {e}");
        }
    }

    async fn run_command(&self, command: AdminCommand, message_id: i32) {
        let answer = match command {
            AdminCommand::Review {
                review_message_id,
                reply,
            } => {
                match self
                    .publish_reviewed
                    .execute(review_message_id, message_id, &reply)
                    .await
                {
                    Ok(ReviewOutcome::AlreadyHandled) => {
                        "That job was already published or skipped.".to_string()
                    }
                    Ok(outcome) => {
                        info!("Review: {outcome:?}");
                        return;
                    }
                    Err(e) => format!("That job could not be published: {e}"),
                }
            }
            AdminCommand::Post(text) => match self.post_text.execute(&text).await {
                Ok(report) => report.to_string(),
                Err(e) => format!("Nothing was posted: {e}"),
            },
            AdminCommand::Digest => match self.digest.run(Utc::now()).await {
                Ok(outcome) => outcome.to_string(),
                Err(e) => format!("The daily post failed: {e}"),
            },
            AdminCommand::Status => match self.status().await {
                Ok(text) => text,
                Err(e) => format!("Could not read the numbers: {e}"),
            },
            AdminCommand::Help => HELP.to_string(),
        };
        self.tell_admins(&answer).await;
    }

    async fn status(&self) -> Result<String, PortError> {
        let jobs = self
            .store
            .since(Utc::now() - chrono::Duration::hours(24), None)
            .await?;
        let count = |status| jobs.iter().filter(|j| j.status == status).count();
        let social = if self.social_names.is_empty() {
            "none".to_string()
        } else {
            self.social_names.join(", ")
        };
        Ok(format!(
            "Last 24 hours: {} published, {} waiting for review, {} failed.\n\
             Channel: @{}\nPicture posts: {social}",
            count(JobStatus::Published),
            count(JobStatus::PendingReview),
            count(JobStatus::Failed),
            self.config.channel,
        ))
    }
}

/// Publishes one job at a time, with a pause after each one that went out.
async fn work_through_queue(bot: Arc<Bot>, mut queue: mpsc::Receiver<JobPost>) {
    while let Some(job) = queue.recv().await {
        let source = job.source.clone();
        match bot.process_job.execute(job).await {
            Ok(outcome) => {
                info!("Job from @{source}: {outcome:?}");
                if outcome == Outcome::Published {
                    sleep(bot.config.post_interval).await;
                }
            }
            Err(e) => error!("Job from @{source} failed: {e}"),
        }
    }
}

async fn catch_up(bot: Arc<Bot>, sources: HashMap<PeerId, String>, jobs: mpsc::Sender<JobPost>) {
    let long_ago = DateTime::<Utc>::from_timestamp(0, 0).unwrap_or_default();
    let first_run = match bot.store.since(long_ago, None).await {
        Ok(known) => known.is_empty(),
        Err(e) => {
            error!("Could not read the job history, so older posts are skipped: {e}");
            return;
        }
    };
    let limit = if first_run {
        FIRST_RUN_MESSAGES
    } else {
        CATCH_UP_MESSAGES
    };

    for name in sources.values() {
        match recent_posts(&bot.client, name, limit).await {
            Ok(texts) => {
                for job in texts.iter().flat_map(|t| TelegramParser::parse(name, t)) {
                    if jobs.send(job).await.is_err() {
                        return;
                    }
                }
            }
            Err(e) => warn!("Could not read older posts of @{name}: {e}"),
        }
    }
    info!("Finished reading older posts");
}

/// Oldest first.
async fn recent_posts(client: &Client, name: &str, limit: usize) -> Result<Vec<String>, PortError> {
    let peer = match client.resolve_username(name).await? {
        Some(peer) => peer.to_ref().await,
        None => None,
    }
    .ok_or("channel not found")?;

    let oldest = Utc::now() - CATCH_UP;
    let mut texts = Vec::new();
    let mut messages = client.iter_messages(peer).limit(limit);
    while let Some(message) = messages.next().await? {
        if message.date() < oldest {
            break;
        }
        if !message.text().trim().is_empty() {
            texts.push(message.text().to_string());
        }
    }
    texts.reverse();
    Ok(texts)
}

async fn daily_tasks(bot: Arc<Bot>) {
    loop {
        let now = Utc::now();
        // Iraq is UTC+3 all year.
        let hour_in_iraq = (now + chrono::Duration::hours(3)).hour();
        if !bot.social_names.is_empty() && hour_in_iraq >= bot.config.digest_hour {
            match bot.digest.run(now).await {
                Ok(outcome @ DigestOutcome::Posted { .. }) => {
                    bot.tell_admins(&outcome.to_string()).await;
                }
                Ok(outcome) => debug!("Daily post: {outcome}"),
                Err(e) => error!("Daily post failed: {e}"),
            }
        }
        if let Some(instagram) = &bot.instagram
            && let Err(e) = instagram.refresh_token_if_due().await
        {
            error!("Could not renew the Instagram token: {e}");
        }
        if let Err(e) = bot.store.prune(HISTORY_DAYS).await {
            warn!("Could not clear old history: {e}");
        }
        if let Err(e) = bot.media.prune(IMAGE_LIFETIME).await {
            warn!("Could not clear old images: {e}");
        }
        sleep(Duration::from_secs(10 * 60)).await;
    }
}

async fn listen(
    bot: &Arc<Bot>,
    stream: &mut UpdateStream,
    sources: &HashMap<PeerId, String>,
    jobs: mpsc::Sender<JobPost>,
) -> Result<(), PortError> {
    let admin_group = bot.telegram.admin_group().id;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut quit = quit_key();
    info!("Ready. Press q and Enter to stop.");

    loop {
        let update = tokio::select! {
            _ = tokio::signal::ctrl_c() => return Ok(()),
            _ = terminate.recv() => return Ok(()),
            Some(()) = quit.recv() => return Ok(()),
            update = stream.next() => update?,
        };
        let Update::NewMessage(message) = update else {
            continue;
        };

        if message.peer_id() == admin_group {
            if let Some(command) =
                AdminCommand::parse(message.text(), message.reply_to_message_id())
            {
                let bot = bot.clone();
                let id = message.id();
                tokio::spawn(async move { bot.run_command(command, id).await });
            }
        } else if let Some(source) = sources.get(&message.peer_id()) {
            for job in TelegramParser::parse(source, message.text()) {
                // Waiting here would stop admin commands from working.
                if jobs.try_send(job).is_err() {
                    error!("Too many jobs are waiting; one from @{source} was dropped");
                }
            }
        }
    }
}

/// Sends once when someone types q, quit or exit. Never sends without a keyboard.
fn quit_key() -> mpsc::Receiver<()> {
    let (sender, receiver) = mpsc::channel(1);
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if matches!(line.trim().to_lowercase().as_str(), "q" | "quit" | "exit") {
                let _ = sender.blocking_send(());
                break;
            }
        }
    });
    receiver
}
