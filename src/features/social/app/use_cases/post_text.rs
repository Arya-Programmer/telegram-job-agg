use std::sync::Arc;

use log::warn;

use super::{
    report::{PostReport, TargetResult},
    text::{TELEGRAM_CAPTION_LIMIT, channel_link, truncate_utf16, utf16_len},
};
use crate::features::{
    job_processor::app::ports::{MessagePublisher, PortError},
    social::{
        app::ports::{CardRenderer, SocialPublisher},
        domain::{Card, CardSize, SocialPost},
    },
};

/// Renders every card in both sizes, off the async threads.
pub(super) async fn render_slides(
    renderer: Arc<dyn CardRenderer>,
    cards: Vec<Card>,
    caption: String,
) -> Result<SocialPost, PortError> {
    tokio::task::spawn_blocking(move || {
        let render_all = |size| {
            cards
                .iter()
                .map(|card| renderer.render(card, size))
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(SocialPost {
            feed_images: render_all(CardSize::Feed)?,
            tall_images: render_all(CardSize::Tall)?,
            caption,
        })
    })
    .await?
}

/// Posts any text an admin sends, everywhere.
pub struct PostText {
    renderer: Arc<dyn CardRenderer>,
    publishers: Vec<Arc<dyn SocialPublisher>>,
    messages: Arc<dyn MessagePublisher>,
    channel: String,
}

impl PostText {
    pub fn new(
        renderer: Arc<dyn CardRenderer>,
        publishers: Vec<Arc<dyn SocialPublisher>>,
        messages: Arc<dyn MessagePublisher>,
        channel: String,
    ) -> Self {
        Self {
            renderer,
            publishers,
            messages,
            channel,
        }
    }

    /// `Err` means nothing was posted anywhere. Otherwise the report says how each platform went.
    pub async fn execute(&self, text: &str) -> Result<PostReport, PortError> {
        let text = text.trim();
        if text.is_empty() {
            return Err("There is no text to post".into());
        }
        let (headline, body) = text.split_once('\n').unwrap_or((text, ""));
        let (headline, body) = (headline.trim(), body.trim());

        let card = Card::Text {
            headline: headline.to_string(),
            body: body.to_string(),
        };
        let post = render_slides(self.renderer.clone(), vec![card], text.to_string()).await?;

        let mut results = vec![TargetResult::new(
            "Telegram",
            &self.post_to_channel(&post, headline).await,
        )];
        for publisher in &self.publishers {
            let result = publisher.publish(&post).await;
            if let Err(e) = &result {
                warn!("Posting to {} failed: {e}", publisher.name());
            }
            results.push(TargetResult::new(publisher.name(), &result));
        }
        Ok(PostReport { results })
    }

    async fn post_to_channel(
        &self,
        post: &SocialPost,
        headline: &str,
    ) -> Result<String, PortError> {
        let photo = post.feed_images.first().cloned().ok_or("no image")?;
        let fits = utf16_len(&post.caption) <= TELEGRAM_CAPTION_LIMIT;
        let caption = if fits {
            post.caption.clone()
        } else {
            truncate_utf16(headline, TELEGRAM_CAPTION_LIMIT)
        };
        let id = self.messages.post_photo_to_channel(photo, &caption).await?;
        if !fits {
            self.messages
                .post_to_channel(&post.caption)
                .await
                .map_err(|e| format!("the photo is posted, but the full text failed: {e}"))?;
        }
        Ok(match channel_link(&self.channel) {
            Some(link) => format!("{link}/{id}"),
            None => "posted".to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::social::app::use_cases::test_support::*;

    fn post_text(
        messages: &Arc<FakeMessages>,
        renderer: &Arc<FakeRenderer>,
        publishers: &[Arc<FakePublisher>],
    ) -> PostText {
        PostText::new(
            renderer.clone(),
            publishers
                .iter()
                .map(|p| p.clone() as Arc<dyn SocialPublisher>)
                .collect(),
            messages.clone(),
            "@jobs_krd".to_string(),
        )
    }

    #[tokio::test]
    async fn one_failure_does_not_stop_the_others() {
        let messages = Arc::new(FakeMessages::default());
        let renderer = Arc::new(FakeRenderer::default());
        let publishers = [
            FakePublisher::new("Instagram", Behavior::Fail),
            FakePublisher::new("TikTok", Behavior::Work),
        ];
        let report = post_text(&messages, &renderer, &publishers)
            .execute("\n Headline \n\nline one\nline two\n")
            .await
            .unwrap();

        assert_eq!(
            report.to_string(),
            "✅ Telegram: https://t.me/jobs_krd/1\n❌ Instagram: it broke\n✅ TikTok: https://example.test/post"
        );
        let card = Card::Text {
            headline: "Headline".into(),
            body: "line one\nline two".into(),
        };
        assert_eq!(
            *renderer.cards.lock().unwrap(),
            [(card.clone(), CardSize::Feed), (card, CardSize::Tall)]
        );
        let post = &publishers[1].posts.lock().unwrap()[0];
        assert_eq!(post.caption, "Headline \n\nline one\nline two");
        assert!(post.feed_images[0].starts_with(b"Feed"));
        assert!(post.tall_images[0].starts_with(b"Tall"));
    }

    #[tokio::test]
    async fn telegram_failure_does_not_stop_the_publishers() {
        let messages = Arc::new(FakeMessages {
            fail_photos: true,
            ..Default::default()
        });
        let instagram = FakePublisher::new("Instagram", Behavior::Work);
        let report = post_text(&messages, &Arc::default(), std::slice::from_ref(&instagram))
            .execute("Only a headline")
            .await
            .unwrap();
        assert!(report.results[0].result.is_err());
        assert!(report.results[1].result.is_ok());
    }

    #[tokio::test]
    async fn caption_limit_counts_utf16_units() {
        // 1024 units fit, although it is fewer characters.
        let fits = format!("Head\n{}", "😀".repeat(509) + "x");
        let long = format!("{fits}x");
        for (text, messages_sent) in [(&fits, 1), (&long, 2)] {
            let messages = Arc::new(FakeMessages::default());
            post_text(&messages, &Arc::default(), &[])
                .execute(text)
                .await
                .unwrap();
            let sent = messages.sent();
            assert_eq!(sent.len(), messages_sent);
            if messages_sent == 2 {
                assert!(matches!(&sent[0], Sent::ChannelPhoto(_, c) if c == "Head"));
                assert_eq!(sent[1], Sent::Channel(long.clone()));
            } else {
                assert!(matches!(&sent[0], Sent::ChannelPhoto(_, c) if c == text));
            }
        }
    }

    #[tokio::test]
    async fn nothing_is_posted_without_text_or_image() {
        let messages = Arc::new(FakeMessages::default());
        let broken = Arc::new(FakeRenderer {
            fail: true,
            ..Default::default()
        });
        assert!(
            post_text(&messages, &Arc::default(), &[])
                .execute(" \n")
                .await
                .is_err()
        );
        assert!(
            post_text(&messages, &broken, &[])
                .execute("Hi")
                .await
                .is_err()
        );
        assert!(messages.sent().is_empty());
    }
}
