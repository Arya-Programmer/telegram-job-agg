//! Fakes for the tests in this feature.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use crate::features::{
    job_processor::app::ports::{MessagePublisher, PortError, SettingsStore},
    social::{
        app::{
            ports::{CardRenderer, SocialPublisher},
            use_cases::report::UnconfirmedPost,
        },
        domain::{Card, CardSize, SocialPost},
    },
};

#[derive(Default)]
pub struct FakeSettings {
    pub values: Mutex<HashMap<String, String>>,
}

#[async_trait::async_trait]
impl SettingsStore for FakeSettings {
    async fn get_setting(&self, key: &str) -> Result<Option<String>, PortError> {
        Ok(self.values.lock().unwrap().get(key).cloned())
    }

    async fn set_setting(&self, key: &str, value: &str) -> Result<(), PortError> {
        self.values
            .lock()
            .unwrap()
            .insert(key.to_string(), value.to_string());
        Ok(())
    }
}

/// The "image" is the size and card as text.
#[derive(Default)]
pub struct FakeRenderer {
    pub fail: bool,
    pub cards: Mutex<Vec<(Card, CardSize)>>,
}

impl CardRenderer for FakeRenderer {
    fn render(&self, card: &Card, size: CardSize) -> Result<Vec<u8>, PortError> {
        if self.fail {
            return Err("no font".into());
        }
        self.cards.lock().unwrap().push((card.clone(), size));
        Ok(format!("{size:?} {card:?}").into_bytes())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Behavior {
    Work,
    Fail,
    Unconfirmed,
}

pub struct FakePublisher {
    pub name: &'static str,
    pub behavior: Mutex<Behavior>,
    pub posts: Mutex<Vec<SocialPost>>,
}

impl FakePublisher {
    pub fn new(name: &'static str, behavior: Behavior) -> Arc<Self> {
        Arc::new(Self {
            name,
            behavior: Mutex::new(behavior),
            posts: Mutex::default(),
        })
    }

    pub fn calls(&self) -> usize {
        self.posts.lock().unwrap().len()
    }
}

#[async_trait::async_trait]
impl SocialPublisher for FakePublisher {
    fn name(&self) -> &'static str {
        self.name
    }

    async fn publish(&self, post: &SocialPost) -> Result<String, PortError> {
        self.posts.lock().unwrap().push(post.clone());
        match *self.behavior.lock().unwrap() {
            Behavior::Work => Ok("https://example.test/post".to_string()),
            Behavior::Fail => Err("it broke".into()),
            Behavior::Unconfirmed => Err(Box::new(UnconfirmedPost("not sure".to_string()))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    Channel(String),
    ChannelPhoto(Vec<u8>, String),
    Admins(String),
    AdminFiles(Vec<Vec<u8>>, String),
}

#[derive(Default)]
pub struct FakeMessages {
    pub fail_photos: bool,
    pub fail_texts: bool,
    pub sent: Mutex<Vec<Sent>>,
}

impl FakeMessages {
    fn record(&self, sent: Sent, fail: bool) -> Result<i32, PortError> {
        if fail {
            return Err("Telegram is down".into());
        }
        let mut all = self.sent.lock().unwrap();
        all.push(sent);
        Ok(all.len() as i32)
    }

    pub fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl MessagePublisher for FakeMessages {
    async fn post_to_channel(&self, text: &str) -> Result<i32, PortError> {
        self.record(Sent::Channel(text.to_string()), self.fail_texts)
    }

    async fn post_photo_to_channel(&self, jpeg: Vec<u8>, caption: &str) -> Result<i32, PortError> {
        self.record(
            Sent::ChannelPhoto(jpeg, caption.to_string()),
            self.fail_photos,
        )
    }

    async fn send_to_admins(&self, text: &str) -> Result<i32, PortError> {
        self.record(Sent::Admins(text.to_string()), self.fail_texts)
    }

    async fn send_files_to_admins(
        &self,
        jpegs: Vec<Vec<u8>>,
        caption: &str,
    ) -> Result<i32, PortError> {
        self.record(
            Sent::AdminFiles(jpegs, caption.to_string()),
            self.fail_photos,
        )
    }

    async fn react_in_admin_group(&self, _: i32, _: &str) -> Result<(), PortError> {
        Ok(())
    }

    async fn delete_from_admin_group(&self, _: i32) -> Result<(), PortError> {
        Ok(())
    }
}
