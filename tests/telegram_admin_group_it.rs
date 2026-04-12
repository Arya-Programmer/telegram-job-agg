use std::error::Error;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use grammers_client::Client;
use grammers_mtsender::SenderPool;
use grammers_session::storages::MemorySession;

use telegram_bot::features::job_processor::infra::telegram::TelegramPublisher;
use telegram_bot::infra::config::AppConfig;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "hits the real Telegram API"]
async fn sends_message_to_admin_group() -> Result<(), Box<dyn Error + Send + Sync>> {
    let config = AppConfig::from_env();

    // MemorySession is fine in tests.
    let session = Arc::new(MemorySession::default());
    let pool = SenderPool::new(session, config.telegram_api_id);

    let runner_handle = tokio::spawn(pool.runner.run());
    let client = Client::new(pool.handle);

    if !client.is_authorized().await? {
        let login_token = client
            .request_login_code(&config.telegram_phone, &config.telegram_api_hash)
            .await?;
        println!("Enter the code you received: ");
        let mut code = String::new();
        std::io::stdin().read_line(&mut code)?;
        client.sign_in(&login_token, code.trim()).await?;
    }

    let publisher = TelegramPublisher::new(client.clone());
    let admin_peer = publisher.init_admin_peer(&config.admin_group).await?;

    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();

    let text = format!("integration-test-admin-group-{nonce}");

    // Send directly to the already-resolved admin group.
    let sent = client.send_message(admin_peer, text.as_str()).await?;

    let mut messages = client.iter_messages(admin_peer).limit(10);
    let mut found = false;

    while let Some(message) = messages.next().await? {
        if message.id() == sent.id() && message.text() == text {
            found = true;

            // optional cleanup
            // message.delete().await?;
            break;
        }
    }

    runner_handle.abort();

    assert!(
        found,
        "did not find the sent message in admin group history"
    );
    Ok(())
}
