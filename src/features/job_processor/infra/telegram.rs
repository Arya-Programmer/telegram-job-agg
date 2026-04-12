use std::error::Error;
use tokio::sync::RwLock;

use grammers_client::Client;
use grammers_session::types::PeerRef;

use crate::features::job_processor::app::ports::MessagePublisher;

pub struct TelegramPublisher {
    pub client: Client,
    pub admin_peer: RwLock<Option<PeerRef>>,
}

impl TelegramPublisher {
    pub fn new(client: Client) -> Self {
        Self {
            client,
            admin_peer: RwLock::new(None),
        }
    }

    pub async fn init_admin_peer(
        &self,
        admin_group: &str,
    ) -> Result<PeerRef, Box<dyn Error + Send + Sync>> {
        let admin_group = admin_group.trim().to_lowercase();
        let mut dialogs = self.client.iter_dialogs();

        while let Some(dialog) = dialogs.next().await? {
            let Some(name) = dialog.peer().name() else {
                continue;
            };

            if name.to_lowercase() == admin_group {
                let peer_ref = dialog
                    .peer()
                    .to_ref()
                    .await
                    .ok_or_else(|| format!("Could not convert '{name}' to PeerRef"))?;

                println!("Found admin group: {:?}", peer_ref);
                println!("The admin group's name is: {}", name);
                self.client
                    .send_message(peer_ref, "✅ Bot started and admin group resolved!")
                    .await?;
                *self.admin_peer.write().await = Some(peer_ref);
                return Ok(peer_ref);
            }
        }

        Err(format!("Admin group '{admin_group}' was not found in dialogs").into())
    }
}

#[async_trait::async_trait]
impl MessagePublisher for TelegramPublisher {
    async fn publish_message(
        &self,
        dest: &str,
        text: &str,
    ) -> Result<(), Box<dyn Error + Send + Sync>> {
        println!("Resolving @{}...", dest);

        match self.client.resolve_username(dest).await {
            Ok(Some(input_peer)) => {
                println!("Posting to @{}...", dest);
                self.client
                    .send_message(input_peer.to_ref().await.unwrap(), text)
                    .await?;
                return Ok(());
            }
            Ok(None) => {
                println!("Username not found, falling back to admin group");
            }
            Err(err) => {
                println!("Resolve failed: {:?}, falling back to admin group", err);
            }
        }

        if let Some(admin_peer) = *self.admin_peer.read().await {
            println!("Posting to admin group...");
            self.client.send_message(admin_peer, text).await?;
            return Ok(());
        }

        println!("{:?}", self.admin_peer.read().await);
        println!("Could not resolve destination channel: @{}", dest);
        Err(format!("Could not resolve destination channel: @{}", dest).into())
    }

    async fn react_to_message(
        &self,
        dest: &str,
        reply_to_msg_id: i32,
        emoticon: &str,
    ) -> Result<(), Box<dyn Error + Send + Sync>> {
        println!("Sending reaction to @{}...", dest);
        if let Some(peer) = *self.admin_peer.read().await {
            self.client
                .send_reactions(peer, reply_to_msg_id, emoticon)
                .await?;
            Ok(())
        } else {
            println!("Could not resolve reaction @{}", dest);
            Err(format!("Could not resolve @{}", dest).into())
        }
    }

    async fn delete_message(
        &self,
        dest: &str,
        admin_msg_id: i32,
    ) -> Result<(), Box<dyn Error + Send + Sync>> {
        println!("Sending reaction to @{}...", dest);
        if let Some(peer) = *self.admin_peer.read().await {
            self.client.delete_messages(peer, &[admin_msg_id]).await?;
            Ok(())
        } else {
            println!("Could not resolve reaction @{}", dest);
            Err(format!("Could not resolve @{}", dest).into())
        }
    }
}
