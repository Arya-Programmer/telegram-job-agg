use std::io::Cursor;

use grammers_client::{Client, media::InputMedia, message::InputMessage};
use grammers_session::types::PeerRef;
use log::info;

use crate::features::job_processor::app::ports::{MessagePublisher, PortError};

/// Sends to the two places the bot writes to. Both are looked up once at start,
/// because Telegram limits how often a username may be looked up.
pub struct TelegramPublisher {
    client: Client,
    channel: PeerRef,
    admin_group: PeerRef,
}

impl TelegramPublisher {
    /// `channel` is a username, `admin_group` the group's title.
    pub async fn connect(
        client: Client,
        channel: &str,
        admin_group: &str,
    ) -> Result<Self, PortError> {
        let channel_ref = match client.resolve_username(channel).await? {
            Some(peer) => peer.to_ref().await,
            None => None,
        }
        .ok_or_else(|| format!("Channel @{channel} was not found"))?;
        let admin_ref = find_dialog(&client, admin_group).await?;
        info!("Posting to @{channel}, reviews go to \"{admin_group}\"");

        Ok(Self {
            client,
            channel: channel_ref,
            admin_group: admin_ref,
        })
    }

    pub fn admin_group(&self) -> PeerRef {
        self.admin_group
    }

    async fn upload(
        &self,
        jpeg: Vec<u8>,
        name: String,
    ) -> Result<grammers_client::media::Uploaded, PortError> {
        let size = jpeg.len();
        Ok(self
            .client
            .upload_stream(&mut Cursor::new(jpeg), size, name)
            .await?)
    }
}

async fn find_dialog(client: &Client, title: &str) -> Result<PeerRef, PortError> {
    let wanted = title.trim().to_lowercase();
    let mut dialogs = client.iter_dialogs();
    while let Some(dialog) = dialogs.next().await? {
        if dialog
            .peer()
            .name()
            .is_some_and(|name| name.trim().to_lowercase() == wanted)
        {
            return Ok(dialog.peer_ref());
        }
    }
    Err(format!("Admin group \"{title}\" was not found among this account's chats").into())
}

#[async_trait::async_trait]
impl MessagePublisher for TelegramPublisher {
    async fn post_to_channel(&self, text: &str) -> Result<i32, PortError> {
        let message = InputMessage::new().text(text).link_preview(false);
        Ok(self.client.send_message(self.channel, message).await?.id())
    }

    async fn post_photo_to_channel(&self, jpeg: Vec<u8>, caption: &str) -> Result<i32, PortError> {
        let photo = self.upload(jpeg, "post.jpg".to_string()).await?;
        let message = InputMessage::new().text(caption).photo(photo);
        Ok(self.client.send_message(self.channel, message).await?.id())
    }

    async fn send_to_admins(&self, text: &str) -> Result<i32, PortError> {
        let message = InputMessage::new().text(text).link_preview(false);
        Ok(self
            .client
            .send_message(self.admin_group, message)
            .await?
            .id())
    }

    async fn send_files_to_admins(
        &self,
        jpegs: Vec<Vec<u8>>,
        caption: &str,
    ) -> Result<i32, PortError> {
        if jpegs.is_empty() {
            return Err("No images to send".into());
        }

        let mut first_id = None;
        // Telegram allows ten files per album.
        for (album_index, album) in jpegs.chunks(10).enumerate() {
            let mut files = Vec::with_capacity(album.len());
            for (index, jpeg) in album.iter().enumerate() {
                let number = album_index * 10 + index + 1;
                let file = self.upload(jpeg.clone(), format!("{number}.jpg")).await?;
                let text = if number == 1 { caption } else { "" };
                files.push(InputMedia::new().caption(text).file(file));
            }
            let sent = self.client.send_album(self.admin_group, files).await?;
            if first_id.is_none() {
                first_id = sent.into_iter().flatten().next().map(|m| m.id());
            }
        }
        first_id.ok_or_else(|| "Telegram did not confirm the files".into())
    }

    async fn react_in_admin_group(&self, message_id: i32, emoji: &str) -> Result<(), PortError> {
        self.client
            .send_reactions(self.admin_group, message_id, emoji)
            .await?;
        Ok(())
    }

    async fn delete_from_admin_group(&self, message_id: i32) -> Result<(), PortError> {
        self.client
            .delete_messages(self.admin_group, &[message_id])
            .await?;
        Ok(())
    }
}
