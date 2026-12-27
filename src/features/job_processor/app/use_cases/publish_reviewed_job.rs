use std::sync::Arc;

use log::{error, info, warn};
use tokio::sync::Mutex;

use super::categorize_publish_job::store_error;
use crate::features::job_processor::{
    app::{
        errors::{AppError, IntegrationError},
        ports::{AnalysisCache, JobStore, MessagePublisher},
    },
    domain::{Category, JobPost, JobRecord, JobStatus, entities::valid_tags},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewOutcome {
    Published,
    /// The admin answered "#skip".
    Rejected,
    /// Nothing was published. The admins got the list of valid tags.
    UnknownTag,
    /// The job was already published or thrown away.
    AlreadyHandled,
    /// The admin replied to a message that is no review message.
    NotAReview,
}

enum Answer {
    Skip,
    Tags(Vec<Category>),
    /// What could not be read.
    Unknown(String),
}

pub struct PublishReviewedJobUseCase {
    publisher: Arc<dyn MessagePublisher>,
    jobs: Arc<dyn JobStore>,
    analyses: Arc<dyn AnalysisCache>,
    channel: String,
    /// One reply at a time, so two quick replies cannot both publish.
    turn: Mutex<()>,
}

impl PublishReviewedJobUseCase {
    pub fn new(
        publisher: Arc<dyn MessagePublisher>,
        jobs: Arc<dyn JobStore>,
        analyses: Arc<dyn AnalysisCache>,
        channel: String,
    ) -> Self {
        Self {
            publisher,
            jobs,
            analyses,
            channel,
            turn: Mutex::new(()),
        }
    }

    pub async fn execute(
        &self,
        review_message_id: i32,
        admin_message_id: i32,
        reply: &str,
    ) -> Result<ReviewOutcome, AppError> {
        let _turn = self.turn.lock().await;
        let found = self
            .jobs
            .by_review_message(review_message_id)
            .await
            .map_err(store_error)?;
        let Some(mut record) = found else {
            return Ok(ReviewOutcome::NotAReview);
        };
        if record.status != JobStatus::PendingReview {
            info!("Job {} was already handled", record.id);
            return Ok(ReviewOutcome::AlreadyHandled);
        }

        let outcome = match read_answer(reply) {
            Answer::Unknown(what) => {
                let help = format!(
                    "❌ Not published. I do not know \"{what}\".\n\nReply to the job with one or \
                     more of these tags:\n{}\n\n#skip = do not publish",
                    valid_tags()
                );
                self.publisher
                    .send_to_admins(&help)
                    .await
                    .map_err(|e| IntegrationError::RequestFailed(e.to_string()))?;
                return Ok(ReviewOutcome::UnknownTag);
            }
            Answer::Skip => {
                record.status = JobStatus::Rejected;
                self.jobs.update(&record).await.map_err(store_error)?;
                ReviewOutcome::Rejected
            }
            Answer::Tags(categories) => {
                self.publish(record, categories).await?;
                ReviewOutcome::Published
            }
        };

        // Only tidying up. The decision above stands even if this fails.
        if let Err(e) = self
            .publisher
            .react_in_admin_group(admin_message_id, "👍")
            .await
        {
            warn!("Could not react to the admin's reply: {e}");
        }
        if let Err(e) = self
            .publisher
            .delete_from_admin_group(review_message_id)
            .await
        {
            warn!("Could not delete the review message: {e}");
        }
        Ok(outcome)
    }

    async fn publish(
        &self,
        mut record: JobRecord,
        categories: Vec<Category>,
    ) -> Result<(), AppError> {
        let job = JobPost::new(record.text.clone(), record.source.clone())?;
        record.analysis.is_job = true;
        record.analysis.categories = categories;
        record.status = JobStatus::Publishing;
        self.jobs.update(&record).await.map_err(store_error)?;

        let text = job.format_for_publishing(&record.analysis.categories, &self.channel);
        match self.publisher.post_to_channel(&text).await {
            Ok(message_id) => {
                record.status = JobStatus::Published;
                record.channel_message_id = Some(message_id);
                if let Err(e) = self.jobs.update(&record).await {
                    error!("Job {} is published but not marked so: {e}", record.id);
                }
                // The admin's answer is better than the AI's, so it is the one to keep.
                if let Err(e) = self
                    .analyses
                    .put_analysis(&record.text, &record.analysis)
                    .await
                {
                    warn!("Could not write the analysis cache: {e}");
                }
                Ok(())
            }
            Err(e) => {
                // Back to waiting, so the admin can reply again.
                record.status = JobStatus::PendingReview;
                self.jobs.update(&record).await.map_err(store_error)?;
                Err(IntegrationError::PublishFailed(e.to_string()).into())
            }
        }
    }
}

/// Reads "#Driver #Sales", "driver, sales", "شۆفێر" or "#skip". One word that is no
/// tag makes the whole answer unknown, so a typo never publishes half the tags.
fn read_answer(reply: &str) -> Answer {
    let mut tags = Vec::new();
    let mut skip = false;
    let pieces = reply
        .split(['#', ',', '،', '\n'])
        // "#Driver@channel" is how the tag looks when copied from the channel.
        .map(|p| p.split('@').next().unwrap_or(p).trim())
        .filter(|p| p.chars().any(char::is_alphanumeric));
    for piece in pieces {
        // First as one name ("customer service"), then word by word.
        let words = match Category::from_alias(piece) {
            Some(_) => vec![piece],
            None => piece.split_whitespace().collect(),
        };
        for word in words {
            if word.eq_ignore_ascii_case("skip") {
                skip = true;
            } else if let Some(category) = Category::from_alias(word) {
                if !tags.contains(&category) {
                    tags.push(category);
                }
            } else {
                return Answer::Unknown(word.chars().take(60).collect());
            }
        }
    }
    match (skip, tags.is_empty()) {
        (true, true) => Answer::Skip,
        (false, false) => Answer::Tags(tags),
        _ => Answer::Unknown(reply.trim().chars().take(60).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::job_processor::{
        app::use_cases::fakes::Fakes,
        domain::{JobAnalysis, NewJobRecord},
    };

    const TEXT: &str = "Someone needed in Erbil, call 0750 111 2222";
    const REVIEW: i32 = 77;

    async fn pending() -> (Arc<Fakes>, PublishReviewedJobUseCase) {
        let f = Fakes::answering(Ok(JobAnalysis::default()));
        let mut r = f
            .insert(NewJobRecord {
                text: TEXT.into(),
                source: "s".into(),
                status: JobStatus::PendingReview,
                analysis: JobAnalysis {
                    is_job: true,
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        r.review_message_id = Some(REVIEW);
        f.update(&r).await.unwrap();
        let u = PublishReviewedJobUseCase::new(f.clone(), f.clone(), f.clone(), "ch".into());
        (f, u)
    }

    #[tokio::test]
    async fn publishes_with_the_admins_tags_and_tidies_up() {
        let (f, u) = pending().await;
        let out = u.execute(REVIEW, 80, "#driver #SALES").await.unwrap();
        assert_eq!(out, ReviewOutcome::Published);
        assert_eq!(f.channel(), [format!("{TEXT}\n\n#Driver@ch #Sales@ch")]);
        assert_eq!(f.records()[0].status, JobStatus::Published);
        assert_eq!(f.reactions(), [(80, "👍".to_string())]);
        assert_eq!(f.deleted(), [REVIEW]);
        let cached = f.get_analysis(TEXT).await.unwrap().unwrap();
        assert_eq!(cached.categories, [Category::Driver, Category::Sales]);
    }

    #[tokio::test]
    async fn reads_aliases_and_kurdish() {
        for (reply, tags) in [
            ("#Developer", "#IT@ch"),
            ("Accountant", "#Accounting@ch"),
            ("#Salesperson", "#Sales@ch"),
            ("شۆفێر", "#Driver@ch"),
            ("customer service, driver", "#CustomerService@ch #Driver@ch"),
            ("#Driver@ch #driver", "#Driver@ch"),
        ] {
            let (f, u) = pending().await;
            u.execute(REVIEW, 80, reply).await.unwrap();
            assert_eq!(f.channel(), [format!("{TEXT}\n\n{tags}")], "{reply}");
        }
    }

    #[tokio::test]
    async fn unknown_tag_publishes_nothing_and_helps() {
        for reply in ["#Wizard", "#Driver #Wizard", "👍", "#skip #Driver"] {
            let (f, u) = pending().await;
            assert_eq!(
                u.execute(REVIEW, 80, reply).await.unwrap(),
                ReviewOutcome::UnknownTag,
                "{reply}"
            );
            assert!(f.channel().is_empty());
            assert!(f.admins()[0].contains("#CustomerService"));
            assert_eq!(f.records()[0].status, JobStatus::PendingReview);
            assert!(f.deleted().is_empty());
            // The admin can still answer properly.
            let again = u.execute(REVIEW, 81, "#Driver").await.unwrap();
            assert_eq!(again, ReviewOutcome::Published);
        }
    }

    #[tokio::test]
    async fn second_reply_does_not_publish_again() {
        let (f, u) = pending().await;
        let (a, b) = tokio::join!(
            u.execute(REVIEW, 80, "#Driver"),
            u.execute(REVIEW, 81, "#Sales")
        );
        assert_eq!(a.unwrap(), ReviewOutcome::Published);
        assert_eq!(b.unwrap(), ReviewOutcome::AlreadyHandled);
        assert_eq!(f.channel().len(), 1);
    }

    #[tokio::test]
    async fn skip_rejects() {
        let (f, u) = pending().await;
        assert_eq!(
            u.execute(REVIEW, 80, "#Skip").await.unwrap(),
            ReviewOutcome::Rejected
        );
        assert_eq!(f.records()[0].status, JobStatus::Rejected);
        assert!(f.channel().is_empty());
        assert_eq!(f.deleted(), [REVIEW]);
    }

    #[tokio::test]
    async fn failing_to_tidy_up_does_not_fail_the_publish() {
        let (f, u) = pending().await;
        f.fail_tidying(true);
        assert_eq!(
            u.execute(REVIEW, 80, "#Driver").await.unwrap(),
            ReviewOutcome::Published
        );
        assert_eq!(f.records()[0].status, JobStatus::Published);
    }

    #[tokio::test]
    async fn failed_publish_can_be_answered_again() {
        let (f, u) = pending().await;
        f.fail_sending(true);
        assert!(u.execute(REVIEW, 80, "#Driver").await.is_err());
        assert_eq!(f.records()[0].status, JobStatus::PendingReview);
        assert!(f.deleted().is_empty());
        f.fail_sending(false);
        assert_eq!(
            u.execute(REVIEW, 81, "#Driver").await.unwrap(),
            ReviewOutcome::Published
        );
    }

    #[tokio::test]
    async fn replies_to_other_messages_are_ignored() {
        let (f, u) = pending().await;
        assert_eq!(
            u.execute(5, 80, "#Driver").await.unwrap(),
            ReviewOutcome::NotAReview
        );
        assert!(f.channel().is_empty() && f.admins().is_empty());
    }
}
