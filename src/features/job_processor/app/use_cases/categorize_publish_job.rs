use std::sync::Arc;

use chrono::{Duration, Utc};
use log::{error, info, warn};
use tokio::sync::Mutex;

use crate::features::job_processor::{
    app::{
        errors::{AppError, IntegrationError},
        ports::{AnalysisCache, JobClassifier, JobStore, MessagePublisher, PortError},
    },
    domain::{JobAnalysis, JobPost, JobRecord, JobStatus, NewJobRecord, duplicate::Fingerprint},
};

/// How far back a job counts as a repeat.
const REPEAT_WINDOW_DAYS: i64 = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Published,
    SentForReview,
    Duplicate,
    OutsideArea,
    NotAJob,
    /// Sending failed. The same job may be tried again.
    Failed,
}

pub struct CategorizeAndPublishJob {
    classifier: Arc<dyn JobClassifier>,
    publisher: Arc<dyn MessagePublisher>,
    jobs: Arc<dyn JobStore>,
    analyses: Arc<dyn AnalysisCache>,
    channel: String,
    /// One job at a time, so two copies arriving together cannot both pass the repeat check.
    turn: Mutex<()>,
}

pub(super) fn store_error(e: PortError) -> AppError {
    IntegrationError::StoreFailed(e.to_string()).into()
}

impl CategorizeAndPublishJob {
    pub fn new(
        classifier: Arc<dyn JobClassifier>,
        publisher: Arc<dyn MessagePublisher>,
        jobs: Arc<dyn JobStore>,
        analyses: Arc<dyn AnalysisCache>,
        channel: String,
    ) -> Self {
        Self {
            classifier,
            publisher,
            jobs,
            analyses,
            channel,
            turn: Mutex::new(()),
        }
    }

    /// `Err` means our own storage failed before anything was sent, or a review
    /// message was sent but could not be remembered.
    pub async fn execute(&self, job: JobPost) -> Result<Outcome, AppError> {
        if !job.is_in_target_location() {
            return Ok(Outcome::OutsideArea);
        }
        let _turn = self.turn.lock().await;
        if self.is_repeat(&job).await? {
            info!("Repeat from {}, skipped", job.source);
            return Ok(Outcome::Duplicate);
        }

        // None: the AI failed, so a person decides.
        let analysis = self.analyse(&job.original_text).await;
        if let Some(a) = &analysis
            && !a.is_job
        {
            self.save(&job, a.clone(), JobStatus::Rejected).await?;
            return Ok(Outcome::NotAJob);
        }
        let analysis = analysis.unwrap_or_else(|| JobAnalysis {
            is_job: true,
            ..Default::default()
        });

        let needs_review = analysis.categories.is_empty();
        let record = self.save(&job, analysis, JobStatus::Publishing).await?;
        if needs_review {
            self.send_for_review(&job, record).await
        } else {
            self.publish(&job, record).await
        }
    }

    async fn is_repeat(&self, job: &JobPost) -> Result<bool, AppError> {
        let since = Utc::now() - Duration::days(REPEAT_WINDOW_DAYS);
        let recent = self.jobs.since(since, None).await.map_err(store_error)?;
        let print = Fingerprint::of(&job.original_text);
        Ok(recent
            .iter()
            .filter(|r| r.status != JobStatus::Failed)
            .any(|r| r.text == job.original_text || print.is_same_as(&Fingerprint::of(&r.text))))
    }

    async fn analyse(&self, text: &str) -> Option<JobAnalysis> {
        match self.analyses.get_analysis(text).await {
            Ok(Some(known)) => return Some(known),
            Ok(None) => {}
            Err(e) => warn!("Could not read the analysis cache: {e}"),
        }
        match self.classifier.classify(text).await {
            Ok(analysis) => {
                if let Err(e) = self.analyses.put_analysis(text, &analysis).await {
                    warn!("Could not write the analysis cache: {e}");
                }
                Some(analysis)
            }
            Err(e) => {
                error!("Classification failed, sending to review: {e}");
                None
            }
        }
    }

    async fn save(
        &self,
        job: &JobPost,
        analysis: JobAnalysis,
        status: JobStatus,
    ) -> Result<JobRecord, AppError> {
        self.jobs
            .insert(NewJobRecord {
                text: job.original_text.clone(),
                source: job.source.clone(),
                status,
                analysis,
            })
            .await
            .map_err(store_error)
    }

    async fn publish(&self, job: &JobPost, mut record: JobRecord) -> Result<Outcome, AppError> {
        let text = job.format_for_publishing(&record.analysis.categories, &self.channel);
        match self.publisher.post_to_channel(&text).await {
            Ok(message_id) => {
                record.status = JobStatus::Published;
                record.channel_message_id = Some(message_id);
                // The post is out. The row stays "Publishing", which still blocks repeats.
                if let Err(e) = self.jobs.update(&record).await {
                    error!("Job {} is published but not marked so: {e}", record.id);
                }
                Ok(Outcome::Published)
            }
            Err(e) => {
                error!("Publishing job {} failed: {e}", record.id);
                self.mark_failed(record).await
            }
        }
    }

    async fn send_for_review(
        &self,
        job: &JobPost,
        mut record: JobRecord,
    ) -> Result<Outcome, AppError> {
        match self
            .publisher
            .send_to_admins(&job.format_for_review())
            .await
        {
            Ok(message_id) => {
                record.status = JobStatus::PendingReview;
                record.review_message_id = Some(message_id);
                self.jobs.update(&record).await.map_err(store_error)?;
                Ok(Outcome::SentForReview)
            }
            Err(e) => {
                error!("Sending job {} to review failed: {e}", record.id);
                self.mark_failed(record).await
            }
        }
    }

    async fn mark_failed(&self, mut record: JobRecord) -> Result<Outcome, AppError> {
        record.status = JobStatus::Failed;
        self.jobs.update(&record).await.map_err(store_error)?;
        Ok(Outcome::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::job_processor::{app::use_cases::fakes::Fakes, domain::Category};

    const DRIVER: &str = "کۆمپانیای نموونە پێویستی بە شۆفێرێک هەیە\n📍 شوێنی کار: هەولێر\n\
                          مەرجەکان: مۆڵەتی شۆفێری هەبێت و شارەزای شەقامەکانی شار بێت\n📱 0750 111 2222";

    fn job(text: &str) -> JobPost {
        JobPost::new(text, "somechannel").unwrap()
    }

    fn driver() -> JobAnalysis {
        JobAnalysis {
            is_job: true,
            categories: vec![Category::Driver],
            ..Default::default()
        }
    }

    fn unclear() -> JobAnalysis {
        JobAnalysis {
            is_job: true,
            ..Default::default()
        }
    }

    fn use_case(f: &Arc<Fakes>) -> CategorizeAndPublishJob {
        CategorizeAndPublishJob::new(f.clone(), f.clone(), f.clone(), f.clone(), "@ch".into())
    }

    #[tokio::test]
    async fn publishes_with_tags_and_remembers() {
        let f = Fakes::answering(Ok(driver()));
        let out = use_case(&f).execute(job(DRIVER)).await.unwrap();
        assert_eq!(out, Outcome::Published);
        assert_eq!(f.channel(), [format!("{DRIVER}\n\n#Driver@ch")]);
        let r = &f.records()[0];
        assert_eq!(r.status, JobStatus::Published);
        assert!(r.channel_message_id.is_some());
        assert_eq!(r.source, "somechannel");
        // Saved before sending, so a crash in between never posts twice.
        assert_eq!(f.log(), ["insert Publishing", "post", "update Published"]);
    }

    #[tokio::test]
    async fn repeat_is_not_republished() {
        let f = Fakes::answering(Ok(driver()));
        let u = use_case(&f);
        u.execute(job(DRIVER)).await.unwrap();
        let copy = format!(
            "🔥 هەلی کاری نوێ لە هەولێر\n\n{}",
            DRIVER.replace('📍', "🏠")
        );
        assert_eq!(u.execute(job(&copy)).await.unwrap(), Outcome::Duplicate);
        assert_eq!(f.channel().len(), 1);
        assert_eq!(f.classified(), 1);
    }

    #[tokio::test]
    async fn two_copies_at_the_same_moment_publish_once() {
        let f = Fakes::answering(Ok(driver()));
        let u = use_case(&f);
        let (a, b) = tokio::join!(u.execute(job(DRIVER)), u.execute(job(DRIVER)));
        assert_eq!(
            [a.unwrap(), b.unwrap()],
            [Outcome::Published, Outcome::Duplicate]
        );
    }

    #[tokio::test]
    async fn pending_job_seen_again_is_not_published() {
        let f = Fakes::answering(Ok(unclear()));
        let u = use_case(&f);
        assert_eq!(
            u.execute(job(DRIVER)).await.unwrap(),
            Outcome::SentForReview
        );
        let r = &f.records()[0];
        assert_eq!(r.status, JobStatus::PendingReview);
        assert!(r.review_message_id.is_some());

        f.set_answer(Ok(driver()));
        assert_eq!(u.execute(job(DRIVER)).await.unwrap(), Outcome::Duplicate);
        assert!(f.channel().is_empty());
        assert_eq!(f.admins().len(), 1);
    }

    #[tokio::test]
    async fn failed_send_can_be_retried() {
        let f = Fakes::answering(Ok(driver()));
        let u = use_case(&f);
        f.fail_sending(true);
        assert_eq!(u.execute(job(DRIVER)).await.unwrap(), Outcome::Failed);
        assert_eq!(f.records()[0].status, JobStatus::Failed);

        f.fail_sending(false);
        assert_eq!(u.execute(job(DRIVER)).await.unwrap(), Outcome::Published);
        assert_eq!(f.channel().len(), 1);
        // The answer was cached the first time.
        assert_eq!(f.classified(), 1);
    }

    #[tokio::test]
    async fn failed_review_message_can_be_retried() {
        let f = Fakes::answering(Ok(unclear()));
        let u = use_case(&f);
        f.fail_sending(true);
        assert_eq!(u.execute(job(DRIVER)).await.unwrap(), Outcome::Failed);
        f.fail_sending(false);
        assert_eq!(
            u.execute(job(DRIVER)).await.unwrap(),
            Outcome::SentForReview
        );
    }

    #[tokio::test]
    async fn classifier_error_goes_to_review_and_is_not_cached() {
        let f = Fakes::answering(Err("down".into()));
        assert_eq!(
            use_case(&f).execute(job(DRIVER)).await.unwrap(),
            Outcome::SentForReview
        );
        assert!(f.channel().is_empty());
        assert!(f.get_analysis(DRIVER).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn adverts_are_stored_but_not_sent() {
        let f = Fakes::answering(Ok(JobAnalysis::default()));
        let u = use_case(&f);
        assert_eq!(u.execute(job(DRIVER)).await.unwrap(), Outcome::NotAJob);
        assert_eq!(f.records()[0].status, JobStatus::Rejected);
        assert!(f.channel().is_empty() && f.admins().is_empty());
        assert_eq!(u.execute(job(DRIVER)).await.unwrap(), Outcome::Duplicate);
    }

    #[tokio::test]
    async fn other_cities_cost_nothing() {
        let f = Fakes::answering(Ok(driver()));
        let out = use_case(&f).execute(job("Driver needed in Baghdad")).await;
        assert_eq!(out.unwrap(), Outcome::OutsideArea);
        assert_eq!(f.classified(), 0);
        assert!(f.records().is_empty());
    }

    #[tokio::test]
    async fn jobs_older_than_two_weeks_may_come_back() {
        let f = Fakes::answering(Ok(driver()));
        let u = use_case(&f);
        u.execute(job(DRIVER)).await.unwrap();
        f.age_records(Duration::days(15));
        assert_eq!(u.execute(job(DRIVER)).await.unwrap(), Outcome::Published);
    }

    #[tokio::test]
    async fn nothing_is_sent_when_the_store_is_down() {
        let f = Fakes::answering(Ok(driver()));
        f.fail_store(true);
        assert!(use_case(&f).execute(job(DRIVER)).await.is_err());
        assert!(f.channel().is_empty());
    }
}
