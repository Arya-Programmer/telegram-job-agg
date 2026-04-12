use dotenv::dotenv;
use std::{env, sync::Arc};

// Import the logging macros
use log::{debug, error, info, warn};

use grammers_client::{Client, client::UpdatesConfiguration, update::Update};
use grammers_mtsender::SenderPool;
use grammers_session::storages::SqliteSession;
use serde_json::json;
use simple_logger::SimpleLogger;
use tokio::runtime;
use tokio::task::JoinSet;

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

const SESSION_FILE: &str = "echo.session";

// ==========================================
// THE GEMINI AI ENGINE
// ==========================================
async fn get_job_category(api_key: &str, job_text: &str) -> String {
    let client = reqwest::Client::new();

    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/gemini-flash-latest:generateContent?key={}",
        api_key
    );

    let prompt = format!(
        "Identify the job role in this text. Reply with ONLY one English word (e.g., Developer, Accountant, Driver, Sales). If unclear, reply 'General'.\n\nText:\n{}",
        job_text
    );

    let body = json!({
        "contents": [{
            "parts": [{"text": prompt}]
        }]
    });

    let response = match client.post(&url).json(&body).send().await {
        Ok(res) => res,
        Err(e) => {
            error!("Network Error connecting to Gemini: {}", e);
            return "Uncategorized".to_string();
        }
    };

    if !response.status().is_success() {
        let err_json: serde_json::Value = response.json().await.unwrap_or_default();
        error!("API Error: {}", err_json);
        return "Uncategorized".to_string();
    }

    let json_data: serde_json::Value = response.json().await.unwrap_or_default();

    if let Some(text) = json_data["candidates"][0]["content"]["parts"][0]["text"].as_str() {
        let result = text.trim().replace(" ", "").replace("#", "");
        if result.is_empty() {
            "General".to_string()
        } else {
            result
        }
    } else {
        "Uncategorized".to_string()
    }
}

// ==========================================
// HELPER: SAFELY EXTRACT USERNAMES
// ==========================================
fn get_peer_username(peer: &grammers_client::peer::Peer) -> Option<String> {
    match peer {
        grammers_client::peer::Peer::User(u) => u.username().map(|s| s.to_string()),
        grammers_client::peer::Peer::Group(_) => None,
        grammers_client::peer::Peer::Channel(c) => c.username().map(|s| s.to_string()),
    }
}

// ==========================================
// HELPER: PROCESS AND FORWARD JOB
// ==========================================
async fn process_and_forward_job(
    client: &Client,
    text: &str,
    source_username: &str,
    dest_channel: &str,
    gemini_key: &str,
) {
    let clean_text = text.trim();
    if clean_text.is_empty() {
        debug!("Skipping empty text for @{}", source_username);
        return;
    }

    info!("Analyzing job from @{}...", source_username);
    let category = get_job_category(gemini_key, clean_text).await;

    let clean_category = category.trim().replace("#", "").replace(" ", "");
    info!("Gemini Category: #{}", clean_category);

    let final_text = format!("{}\n\n#{}", clean_text, clean_category);

    if let Some(input_peer) = client
        .resolve_username(dest_channel)
        .await
        .unwrap()
        .unwrap()
        .to_ref()
        .await
    {
        if let Err(e) = client.send_message(input_peer, final_text.as_str()).await {
            error!("Failed to post to @{}: {}", dest_channel, e);
        } else {
            info!("Successfully posted to @{}!", dest_channel);
        }
    }
}

// ==========================================
// THE NEW MESSAGE LISTENER
// ==========================================
async fn handle_update(
    client: Client,
    update: Update,
    source_channels: Arc<Vec<String>>,
    dest_channel: Arc<String>,
    gemini_key: Arc<String>,
) {
    if let Update::NewMessage(message) = update {
        if message.outgoing() {
            return;
        }

        let peer = match message.peer() {
            Some(p) => p,
            None => return,
        };

        let username = match get_peer_username(&peer) {
            Some(u) => u,
            None => return,
        };

        let clean_username = username.to_lowercase();

        if source_channels.contains(&clean_username) {
            process_and_forward_job(
                &client,
                message.text(),
                &username,
                &dest_channel,
                &gemini_key,
            )
            .await;
        }
    }
}

// ==========================================
// THE MAIN BOOT SEQUENCE
// ==========================================
async fn async_main() -> Result {
    // Note: LevelFilter is set to Info.
    // debug! logs will be hidden unless you change this to LevelFilter::Debug
    SimpleLogger::new()
        .with_level(log::LevelFilter::Info)
        .init()
        .unwrap();

    let api_id: i32 = env::var("TG_ID").expect("TG_ID missing").parse().unwrap();

    let session = Arc::new(SqliteSession::open(SESSION_FILE).await?);
    let SenderPool {
        runner,
        updates,
        handle,
    } = SenderPool::new(Arc::clone(&session), api_id);
    let client = Client::new(handle.clone());
    let pool_task = tokio::spawn(runner.run());

    // USERBOT LOGIN LOGIC
    if !client.is_authorized().await? {
        info!("Signing in as a USER (Phone Number)...");
        let phone = env::var("TG_PHONE").expect("TG_PHONE missing in .env");
        let api_hash = env::var("TG_HASH").expect("TG_HASH missing");

        let login_token = client.request_login_code(&phone, &api_hash).await?;

        // Keep this as println! so the terminal prompt formats correctly
        println!("Enter the code you received: ");
        let mut code = String::new();
        std::io::stdin().read_line(&mut code)?;

        client.sign_in(&login_token, code.trim()).await?;
        info!("Signed in successfully as a User!");
    }

    let dest_channel = Arc::new(
        env::var("DEST_CHANNEL")
            .expect("DEST_CHANNEL missing")
            .to_lowercase(),
    );
    let gemini_key = Arc::new(env::var("GEMINI_API_KEY").expect("GEMINI_API_KEY missing"));

    let source_env = env::var("SOURCE_CHANNELS").unwrap_or_default();
    let mut source_names = Vec::new();
    for channel in source_env.split(',') {
        let clean_name = channel.trim().to_lowercase();
        if !clean_name.is_empty() {
            source_names.push(clean_name);
            info!("Monitoring source: @{}", channel.trim());
        }
    }

    // ==========================================
    // INITIAL FETCH: Get the last message from each channel
    // ==========================================
    info!("--- FETCHING RECENT MESSAGES ---");
    for channel_name in source_names.iter() {
        if let Some(input_peer) = client
            .resolve_username(channel_name)
            .await?
            .unwrap()
            .to_ref()
            .await
        {
            info!("Fetching recent messages from @{}...", channel_name);
            let mut message_iter = client.iter_messages(input_peer).limit(1);
            let mut found_valid_job = false;

            debug!("Got a total of {} messages", message_iter.total().await?);

            while let Some(message) = message_iter.next().await? {
                debug!("Checking message ID {} in @{}", message.id(), channel_name);
                let text = message.text().trim();

                if text.is_empty() {
                    continue;
                }

                info!(
                    "Found last post in @{} (ID: {})",
                    channel_name,
                    message.id()
                );

                process_and_forward_job(&client, text, channel_name, &dest_channel, &gemini_key)
                    .await;

                found_valid_job = true;
                break;
            }

            if !found_valid_job {
                warn!(
                    "Scanned messages in @{}, but found no text captions.",
                    channel_name
                );
            }
        }
    }
    info!("--- FINISHED FETCHING HISTORY ---");

    let source_channels = Arc::new(source_names);

    info!("Job Aggregator is online and listening for NEW messages...");

    let mut handler_tasks: JoinSet<()> = JoinSet::new();
    let mut update_stream = client
        .stream_updates(
            updates,
            UpdatesConfiguration {
                catch_up: true,
                ..Default::default()
            },
        )
        .await;

    loop {
        while let Some(_) = handler_tasks.try_join_next() {}

        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                info!("Ctrl+C detected! Initiating graceful shutdown...");
                break;
            }
            update = update_stream.next() => {
                match update {
                    Ok(update) => {
                        let handle = client.clone();
                        let sources = Arc::clone(&source_channels);
                        let dest = Arc::clone(&dest_channel);
                        let key = Arc::clone(&gemini_key);

                        handler_tasks.spawn(handle_update(handle, update, sources, dest, key));
                    }
                    Err(e) => {
                        error!("Error receiving update: {}", e);
                        break;
                    }
                }
            }
        }
    }

    info!("Saving session state...");
    update_stream.sync_update_state().await;
    handle.quit();
    let _ = pool_task.await;
    while let Some(_) = handler_tasks.join_next().await {}

    Ok(())
}

fn main() -> Result {
    dotenv().expect("Failed to read .env file");
    runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async_main())
}
