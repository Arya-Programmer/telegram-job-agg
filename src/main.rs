use dotenv::dotenv;
use log::{debug, error, info};
use std::sync::Arc;
use tokio::{
    runtime,
    sync::mpsc,
    time::{Duration, sleep},
};

use grammers_client::{Client, client::UpdatesConfiguration, update::Update};
use grammers_mtsender::SenderPool;
use grammers_session::storages::SqliteSession;

use telegram_bot::{
    features::{
        health::{app::CheckHealthUseCase, web::handlers::start_health_server},
        job_processor::{
            app::{
                ports::MessagePublisher,
                use_cases::{CategorizeAndPublishJob, PublishReviewedJobUseCase},
            },
            domain::JobPost,
            infra::{
                cache::MokaJobCache, gemini::GeminiClassifier, parsers::TelegramParser,
                telegram::TelegramPublisher,
            },
        },
    },
    infra::config::AppConfig,
};

const SESSION_FILE: &str = "bot.session";

async fn async_main() -> Result<(), Box<dyn std::error::Error>> {
    let health_use_case = Arc::new(CheckHealthUseCase::new(
        env!("CARGO_PKG_VERSION").to_string(),
    ));

    tokio::spawn(async move {
        start_health_server(8080, health_use_case).await;
    });

    // ==========================================
    // 1. CONFIGURATION
    // ==========================================
    info!("⚙️ Loading application configuration...");
    let config = AppConfig::from_env();
    info!("✅ Configuration loaded successfully!");

    // ==========================================
    // 2. TELEGRAM CLIENT SETUP (Raw Infrastructure)
    // ==========================================
    let session = Arc::new(SqliteSession::open(SESSION_FILE).await?);
    let SenderPool {
        runner,
        updates,
        handle,
    } = SenderPool::new(Arc::clone(&session), config.telegram_api_id);
    let client = Client::new(handle.clone());
    let pool_task = tokio::spawn(runner.run());

    if !client.is_authorized().await? {
        info!("Signing in...");
        let login_token = client
            .request_login_code(&config.telegram_phone, &config.telegram_api_hash)
            .await?;
        println!("Enter the code you received: ");
        let mut code = String::new();
        std::io::stdin().read_line(&mut code)?;
        client.sign_in(&login_token, code.trim()).await?;
        info!("Signed in successfully!");
    }

    // ==========================================
    // 3. WIRE THE ARCHITECTURE TOGETHER
    // ==========================================
    let classifier = Arc::new(GeminiClassifier::new(config.gemini_api_key));
    let cache = Arc::new(MokaJobCache::new());
    let raw_publisher = Arc::new(TelegramPublisher::new(client.clone()));

    raw_publisher.init_admin_peer(&config.admin_group).await;

    let publisher: Arc<dyn MessagePublisher> = raw_publisher.clone();

    let publish_reviewed_use_case = Arc::new(PublishReviewedJobUseCase::new(
        Arc::clone(&publisher),
        cache.clone(),
        config.dest_channel.clone(),
        config.admin_group.clone(),
    ));
    let process_job_use_case = Arc::new(CategorizeAndPublishJob::new(
        classifier,
        publisher,
        cache,
        config.dest_channel,
        config.admin_group,
    ));

    let (tx, mut rx) = mpsc::channel::<JobPost>(1000);

    let worker_use_case = Arc::clone(&process_job_use_case);
    tokio::spawn(async move {
        info!("Waiting for jobs");

        while let Some(job) = rx.recv().await {
            info!("Pulled job from queue");

            let was_processed: bool = worker_use_case.execute(job).await;

            info!("Finished job waiting 6min");
            if was_processed {
                sleep(Duration::from_secs(240)).await;
            }
        }
    });

    // ==========================================
    // 4. BOOT SEQUENCE: FETCH LATEST MESSAGES
    // ==========================================
    info!("\n--- STARTING INITIAL HISTORY FETCH ---");

    for channel in config.source_channels.iter() {
        debug!("Checking recent history for @{}...", channel);

        if let Some(input_peer) = client
            .resolve_username(channel)
            .await?
            .unwrap()
            .to_ref()
            .await
        {
            let mut message_iter = client.iter_messages(input_peer).limit(1);
            let mut found_valid_job = false;

            while let Some(message) = message_iter.next().await? {
                let raw_text = message.text();

                if raw_text.trim().is_empty() {
                    continue;
                }

                debug!(
                    "Found latest text post in @{} (ID: {})",
                    channel,
                    message.id()
                );

                let domain_jobs = TelegramParser::parse(channel, raw_text);

                for job in domain_jobs {
                    debug!("Processing historical job from @{}...", channel);
                    if let Err(e) = tx.send(job).await {
                        error!("Error sending job to queue: {}", e);
                    }
                }

                found_valid_job = true;
                break;
            }

            if !found_valid_job {
                info!(
                    "❌ No text messages found in the last 10 posts for @{}",
                    channel
                );
            }
        }
    }
    info!("--- FINISHED HISTORY FETCH ---\n");

    // ==========================================
    // 5. START THE LIVE EVENT LOOP (Input Adapter)
    // ==========================================
    info!("System online. Listening for NEW live jobs...");

    let mut update_stream = client
        .stream_updates(
            updates,
            UpdatesConfiguration {
                catch_up: false,
                ..Default::default()
            },
        )
        .await;

    let (q_tx, mut q_rx) = mpsc::channel::<()>(1);

    // Spawn a dedicated thread to read standard input
    tokio::task::spawn_blocking(move || {
        let stdin = std::io::stdin();
        let mut unformatted_input = String::new();
        loop {
            unformatted_input.clear();
            match stdin.read_line(&mut unformatted_input) {
                // If EOF is reached (detached Docker mode), exit thread silently
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let input = unformatted_input.trim().to_lowercase();
                    if input == "quit" || input == "exit" || input == "q" {
                        let _ = q_tx.blocking_send(());
                        break;
                    }
                }
            }
        }
    });

    // Control flag to prevent infinite loops in detached mode
    let mut q_listener_active = true;

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("Ctrl + C received! Graceful shutdown intitiated");
                break;
            }

            opt = q_rx.recv(), if q_listener_active => {
                match opt {
                    Some(_) => {
                        info!("🛑 'q' command received! Shutting down gracefully...");
                        break;
                    }
                    None => {
                        // The stdin thread closed (container is running detached).
                        // Disable this branch to prevent infinite looping.
                        q_listener_active = false;
                    }
                }
            }

            update_res = update_stream.next() => {
                match update_res {
                    Ok(update) => {
                        if let Update::NewMessage(message) = update {
                            if let Some(peer) = message.peer() {
                                if message.outgoing() {
                                    println!("Outgoing message");
                                    continue;
                                }

                                let source_username = match peer.clone().username() {
                                    Some(u) => u.to_lowercase(),
                                    None => continue,
                                };

                                println!("Source username: {}", source_username);

                                if config.source_channels.contains(&source_username) {
                                    let raw_text = message.text();

                                    let domain_jobs = TelegramParser::parse(&source_username, raw_text);

                                    for job in domain_jobs {
                                        let use_case = Arc::clone(&process_job_use_case);

                                        if let Err(e) = tx.send(job).await {
                                            error!("Error sending job to queue: {}", e);
                                        } else {
                                            debug!("Sent job to queue");
                                        }
                                    }
                                }
                            } else {
                                let admin_text = message.text().trim();

                                info!("We are resolving admin group message");
                                if admin_text.starts_with('#')
                                    && let Some(reply_id) = message.reply_to_message_id()
                                {
                                    let target_peer = raw_publisher.admin_peer.read().await.unwrap();
                                    let messages = client.get_messages_by_id(target_peer, &[reply_id]).await?;

                                    if let Some(Some(replied_message)) = messages.into_iter().next() {
                                        let original_bot_text = replied_message.text();

                                        if original_bot_text.contains("⚠️ **NEEDS REVIEW** ⚠️") {
                                            info!("👨‍💻 Admin categorized job as: {}", admin_text);

                                            let admin_use_case = Arc::clone(&publish_reviewed_use_case);
                                            let msg_id = message.id();
                                            let hashtag = admin_text.to_string();
                                            let bot_msg_id = replied_message.id();
                                            let original_text = original_bot_text.to_string();

                                            tokio::spawn(async move {
                                                admin_use_case
                                                    .execute(msg_id, &hashtag, bot_msg_id, &original_text)
                                                    .await;
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => {
                        error!("Telegram stream error: {}", e);
                        break;
                    }
                }
            }
        }
    }

    info!("Graceful shutdown saving state");
    update_stream.sync_update_state().await;
    handle.quit();
    let _ = pool_task.await;

    Ok(())
}

fn main() {
    dotenv().ok();

    simple_logger::SimpleLogger::new()
        .with_level(log::LevelFilter::Info)
        .init()
        .expect("Failed to init logger");

    info!("Booting up telegram bot");

    runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async_main())
        .unwrap();
}
