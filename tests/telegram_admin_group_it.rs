//! Sends one real message to the admin group and removes it again.
//! Needs a filled-in .env and a signed-in session file:
//! `cargo test --test telegram_admin_group_it -- --ignored`

use std::sync::Arc;

use grammers_client::Client;
use grammers_mtsender::SenderPool;
use grammers_session::storages::SqliteSession;
use telegram_bot::{
    features::job_processor::{
        app::ports::{MessagePublisher, PortError},
        infra::telegram::TelegramPublisher,
    },
    infra::config::AppConfig,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "hits the real Telegram API"]
async fn sends_message_to_admin_group() -> Result<(), PortError> {
    dotenv::dotenv().ok();
    let config = AppConfig::from_env()?;
    let session = Arc::new(SqliteSession::open(&config.session_file).await?);
    let pool = SenderPool::new(session, config.telegram_api_id);
    let runner = tokio::spawn(pool.runner.run());
    let client = Client::new(pool.handle);
    assert!(client.is_authorized().await?, "run the bot once to sign in");

    let publisher =
        TelegramPublisher::connect(client.clone(), &config.channel, &config.admin_group).await?;
    let id = publisher.send_to_admins("Integration test").await?;
    let found = client
        .get_messages_by_id(publisher.admin_group(), &[id])
        .await?;
    assert!(
        found
            .into_iter()
            .flatten()
            .any(|m| m.text() == "Integration test")
    );
    publisher.delete_from_admin_group(id).await?;

    runner.abort();
    Ok(())
}
