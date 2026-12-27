//! One in-memory stand-in for every port.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};

use chrono::{DateTime, Duration, Utc};

use crate::features::job_processor::{
    app::ports::{AnalysisCache, JobClassifier, JobStore, MessagePublisher, PortError},
    domain::{JobAnalysis, JobRecord, JobStatus, NewJobRecord},
};

type Answer = Result<JobAnalysis, String>;

struct State {
    answer: Answer,
    classified: usize,
    records: Vec<JobRecord>,
    analyses: HashMap<String, JobAnalysis>,
    channel: Vec<String>,
    admins: Vec<String>,
    reactions: Vec<(i32, String)>,
    deleted: Vec<i32>,
    log: Vec<String>,
    fail_sending: bool,
    fail_tidying: bool,
    fail_store: bool,
    next_id: i32,
}

pub struct Fakes(Mutex<State>);

impl Fakes {
    pub fn answering(answer: Answer) -> Arc<Self> {
        Arc::new(Self(Mutex::new(State {
            answer,
            classified: 0,
            records: vec![],
            analyses: HashMap::new(),
            channel: vec![],
            admins: vec![],
            reactions: vec![],
            deleted: vec![],
            log: vec![],
            fail_sending: false,
            fail_tidying: false,
            fail_store: false,
            next_id: 100,
        })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    fn store(&self) -> Result<MutexGuard<'_, State>, PortError> {
        let s = self.state();
        if s.fail_store {
            return Err("store down".into());
        }
        Ok(s)
    }

    pub fn set_answer(&self, answer: Answer) {
        self.state().answer = answer;
    }
    pub fn fail_sending(&self, fail: bool) {
        self.state().fail_sending = fail;
    }
    pub fn fail_tidying(&self, fail: bool) {
        self.state().fail_tidying = fail;
    }
    pub fn fail_store(&self, fail: bool) {
        self.state().fail_store = fail;
    }
    pub fn age_records(&self, by: Duration) {
        for r in &mut self.state().records {
            r.created_at -= by;
        }
    }
    pub fn classified(&self) -> usize {
        self.state().classified
    }
    pub fn records(&self) -> Vec<JobRecord> {
        self.state().records.clone()
    }
    pub fn channel(&self) -> Vec<String> {
        self.state().channel.clone()
    }
    pub fn admins(&self) -> Vec<String> {
        self.state().admins.clone()
    }
    pub fn reactions(&self) -> Vec<(i32, String)> {
        self.state().reactions.clone()
    }
    pub fn deleted(&self) -> Vec<i32> {
        self.state().deleted.clone()
    }
    pub fn log(&self) -> Vec<String> {
        self.state().log.clone()
    }
}

#[async_trait::async_trait]
impl JobClassifier for Fakes {
    async fn classify(&self, _text: &str) -> Result<JobAnalysis, PortError> {
        // Gives other tasks a chance to run, as a real request would.
        tokio::task::yield_now().await;
        let mut s = self.state();
        s.classified += 1;
        s.answer.clone().map_err(Into::into)
    }
}

#[async_trait::async_trait]
impl MessagePublisher for Fakes {
    async fn post_to_channel(&self, text: &str) -> Result<i32, PortError> {
        tokio::task::yield_now().await;
        let mut s = self.state();
        s.log.push("post".into());
        if s.fail_sending {
            return Err("telegram down".into());
        }
        s.channel.push(text.into());
        s.next_id += 1;
        Ok(s.next_id)
    }
    async fn post_photo_to_channel(&self, _: Vec<u8>, _: &str) -> Result<i32, PortError> {
        unreachable!()
    }
    async fn send_to_admins(&self, text: &str) -> Result<i32, PortError> {
        let mut s = self.state();
        if s.fail_sending {
            return Err("telegram down".into());
        }
        s.admins.push(text.into());
        s.next_id += 1;
        Ok(s.next_id)
    }
    async fn send_files_to_admins(&self, _: Vec<Vec<u8>>, _: &str) -> Result<i32, PortError> {
        unreachable!()
    }
    async fn react_in_admin_group(&self, message_id: i32, emoji: &str) -> Result<(), PortError> {
        let mut s = self.state();
        if s.fail_tidying {
            return Err("no".into());
        }
        s.reactions.push((message_id, emoji.into()));
        Ok(())
    }
    async fn delete_from_admin_group(&self, message_id: i32) -> Result<(), PortError> {
        let mut s = self.state();
        if s.fail_tidying {
            return Err("no".into());
        }
        s.deleted.push(message_id);
        Ok(())
    }
}

#[async_trait::async_trait]
impl JobStore for Fakes {
    async fn insert(&self, new: NewJobRecord) -> Result<JobRecord, PortError> {
        let mut s = self.store()?;
        s.log.push(format!("insert {:?}", new.status));
        let record = JobRecord {
            id: s.records.len() as i64 + 1,
            text: new.text,
            source: new.source,
            status: new.status,
            analysis: new.analysis,
            review_message_id: None,
            channel_message_id: None,
            created_at: Utc::now(),
        };
        s.records.push(record.clone());
        Ok(record)
    }
    async fn update(&self, record: &JobRecord) -> Result<(), PortError> {
        let mut s = self.store()?;
        s.log.push(format!("update {:?}", record.status));
        let row = s.records.iter_mut().find(|r| r.id == record.id);
        *row.ok_or("no such row")? = record.clone();
        Ok(())
    }
    async fn since(
        &self,
        since: DateTime<Utc>,
        status: Option<JobStatus>,
    ) -> Result<Vec<JobRecord>, PortError> {
        let s = self.store()?;
        let wanted = |r: &&JobRecord| r.created_at >= since && status.is_none_or(|x| x == r.status);
        Ok(s.records.iter().rev().filter(wanted).cloned().collect())
    }
    async fn by_review_message(&self, message_id: i32) -> Result<Option<JobRecord>, PortError> {
        let s = self.store()?;
        let found = |r: &&JobRecord| r.review_message_id == Some(message_id);
        Ok(s.records.iter().find(found).cloned())
    }
}

#[async_trait::async_trait]
impl AnalysisCache for Fakes {
    async fn get_analysis(&self, text: &str) -> Result<Option<JobAnalysis>, PortError> {
        Ok(self.store()?.analyses.get(text).cloned())
    }
    async fn put_analysis(&self, text: &str, analysis: &JobAnalysis) -> Result<(), PortError> {
        self.store()?.analyses.insert(text.into(), analysis.clone());
        Ok(())
    }
}
