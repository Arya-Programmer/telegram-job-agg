use std::{cmp::Reverse, collections::BTreeMap, fmt, sync::Arc};

use chrono::{DateTime, Duration, NaiveDate, Utc};
use log::{error, warn};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use super::{
    post_text::render_slides,
    report::{PostReport, TargetResult, UnconfirmedPost},
    text::{channel_link, eastern_arabic_digits},
};
use crate::features::{
    job_processor::{
        app::ports::{JobStore, PortError, SettingsStore},
        domain::{Category, JobRecord, JobStatus},
    },
    social::{
        app::ports::{CardRenderer, SocialPublisher},
        domain::{Card, CardJob, SocialPost},
    },
};

const STATE_KEY: &str = "daily_digest";
const MIN_JOBS: usize = 3;
const MAX_DIGEST_CARDS: usize = 3;
/// How many past professions are avoided.
const REMEMBERED: usize = 3;
const MAX_ATTEMPTS: u32 = 3;
const PREFERRED: [Category; 4] = [
    Category::Accounting,
    Category::Engineering,
    Category::Marketing,
    Category::Design,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Progress {
    /// Saved before publishing. If it is still here later, the bot stopped halfway
    /// and the post may be live, so it is never sent again.
    Started,
    Finished,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Target {
    progress: Progress,
    attempts: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct State {
    /// Calendar day in Iraq.
    day: NaiveDate,
    /// A retry uses the same 24 hours, so every platform gets the same post.
    started_at: DateTime<Utc>,
    category: Category,
    targets: BTreeMap<String, Target>,
    /// Professions of the last digests, newest first, including this one.
    recent: Vec<Category>,
}

impl State {
    fn can_publish(&self, target: &str) -> bool {
        self.targets
            .get(target)
            .is_none_or(|t| t.progress == Progress::Failed && t.attempts < MAX_ATTEMPTS)
    }
}

/// `to_string()` gives the message for the admins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DigestOutcome {
    /// Something was tried now. On a later run that day it lists only the platforms tried again.
    Posted {
        category: Category,
        total: usize,
        report: PostReport,
    },
    /// Today's digest is out, or its failed platforms ran out of attempts.
    AlreadyPosted,
    NotEnoughJobs,
}

impl fmt::Display for DigestOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Posted {
                category,
                total,
                report,
            } => write!(
                f,
                "Daily digest: {} ({total} jobs)\n{report}",
                category.tag()
            ),
            Self::AlreadyPosted => write!(f, "Daily digest: already done for today"),
            Self::NotEnoughJobs => write!(
                f,
                "Daily digest: nothing posted, no profession has {MIN_JOBS} jobs in the last 24 hours"
            ),
        }
    }
}

/// One post a day with the new jobs of one profession.
pub struct DailyDigest {
    jobs: Arc<dyn JobStore>,
    settings: Arc<dyn SettingsStore>,
    renderer: Arc<dyn CardRenderer>,
    publishers: Vec<Arc<dyn SocialPublisher>>,
    channel: String,
    running: Mutex<()>,
}

impl DailyDigest {
    pub fn new(
        jobs: Arc<dyn JobStore>,
        settings: Arc<dyn SettingsStore>,
        renderer: Arc<dyn CardRenderer>,
        publishers: Vec<Arc<dyn SocialPublisher>>,
        channel: String,
    ) -> Self {
        Self {
            jobs,
            settings,
            renderer,
            publishers,
            channel,
            running: Mutex::new(()),
        }
    }

    /// Safe to call as often as you like. Another call on the same day only
    /// tries the platforms that failed.
    pub async fn run(&self, now: DateTime<Utc>) -> Result<DigestOutcome, PortError> {
        let _running = self.running.lock().await;
        if self.publishers.is_empty() {
            return Err("No social media account is set up for the daily digest".into());
        }

        // Iraq is UTC+3 all year.
        let today = (now + Duration::hours(3)).date_naive();
        let saved = self.load().await?;
        let (resumed, recent) = match saved {
            Some(state) if state.day == today => (Some(state), Vec::new()),
            Some(state) => (None, state.recent),
            None => (None, Vec::new()),
        };
        if let Some(state) = &resumed
            && !self.publishers.iter().any(|p| state.can_publish(p.name()))
        {
            return Ok(DigestOutcome::AlreadyPosted);
        }

        let until = resumed.as_ref().map_or(now, |s| s.started_at);
        let groups = self.jobs_by_category(until).await?;
        let mut state = match resumed {
            Some(state) => state,
            None => {
                let Some(category) = choose(&groups, &recent) else {
                    return Ok(DigestOutcome::NotEnoughJobs);
                };
                let mut recent = recent;
                recent.insert(0, category);
                recent.truncate(REMEMBERED);
                State {
                    day: today,
                    started_at: now,
                    category,
                    targets: BTreeMap::new(),
                    recent,
                }
            }
        };

        let category = state.category;
        let Some(group) = groups.iter().find(|g| g.category == category) else {
            return Ok(DigestOutcome::NotEnoughJobs);
        };
        let post = self.build_post(group).await?;
        let report = self.publish(&mut state, &post).await?;
        Ok(DigestOutcome::Posted {
            category,
            total: group.total,
            report,
        })
    }

    async fn load(&self) -> Result<Option<State>, PortError> {
        let Some(json) = self.settings.get_setting(STATE_KEY).await? else {
            return Ok(None);
        };
        Ok(serde_json::from_str(&json)
            .inspect_err(|e| warn!("Ignoring unreadable digest state: {e}"))
            .ok())
    }

    async fn save(&self, state: &State) -> Result<(), PortError> {
        self.settings
            .set_setting(STATE_KEY, &serde_json::to_string(state)?)
            .await
    }

    /// Groups that are big enough to post.
    async fn jobs_by_category(&self, until: DateTime<Utc>) -> Result<Vec<Group>, PortError> {
        let records = self
            .jobs
            .since(until - Duration::hours(24), Some(JobStatus::Published))
            .await?;
        let mut groups: Vec<Group> = Vec::new();
        for record in records.iter().filter(|r| r.created_at <= until) {
            let Some(&category) = record.analysis.categories.first() else {
                continue;
            };
            let index = groups
                .iter()
                .position(|g| g.category == category)
                .unwrap_or_else(|| {
                    groups.push(Group {
                        category,
                        total: 0,
                        titled: Vec::new(),
                    });
                    groups.len() - 1
                });
            groups[index].total += 1;
            groups[index].titled.extend(card_job(record));
        }
        groups.retain(|g| g.titled.len() >= MIN_JOBS);
        Ok(groups)
    }

    async fn build_post(&self, group: &Group) -> Result<SocialPost, PortError> {
        let shown = &group.titled[..group
            .titled
            .len()
            .min(MAX_DIGEST_CARDS * Card::JOBS_PER_CARD)];
        // Spread evenly: 6 jobs become 3 and 3, not 5 and 1.
        let cards = shown.len().div_ceil(Card::JOBS_PER_CARD);
        let slides = shown
            .chunks(shown.len().div_ceil(cards))
            .map(|jobs| Card::Digest {
                category: group.category,
                total: group.total,
                jobs: jobs.to_vec(),
            })
            .chain([Card::FollowUs])
            .collect();
        let caption = caption(group.category, group.total, &self.channel);
        render_slides(self.renderer.clone(), slides, caption).await
    }

    async fn publish(&self, state: &mut State, post: &SocialPost) -> Result<PostReport, PortError> {
        let mut report = PostReport::default();
        for publisher in &self.publishers {
            let name = publisher.name();
            if !state.can_publish(name) {
                continue;
            }
            let target = state.targets.entry(name.to_string()).or_insert(Target {
                progress: Progress::Started,
                attempts: 0,
            });
            target.progress = Progress::Started;
            target.attempts += 1;
            // Without this note a restart could post twice, so no note means no post.
            if let Err(e) = self.save(state).await {
                if report.results.is_empty() {
                    return Err(e);
                }
                report.results.push(TargetResult {
                    target: name.to_string(),
                    result: Err(format!("not tried, saving the progress failed: {e}")),
                });
                break;
            }

            let result = publisher.publish(post).await;
            let progress = match &result {
                Ok(_) => Progress::Finished,
                Err(e) => {
                    warn!("Digest on {name} failed: {e}");
                    if e.is::<UnconfirmedPost>() {
                        Progress::Started
                    } else {
                        Progress::Failed
                    }
                }
            };
            if let Some(target) = state.targets.get_mut(name) {
                target.progress = progress;
            }
            if let Err(e) = self.save(state).await {
                error!("Saving the digest progress failed: {e}");
            }
            report.results.push(TargetResult::new(name, &result));
        }
        Ok(report)
    }
}

struct Group {
    category: Category,
    /// Every job of the profession, also those without a title.
    total: usize,
    /// Newest first.
    titled: Vec<CardJob>,
}

fn card_job(record: &JobRecord) -> Option<CardJob> {
    let filled = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let analysis = &record.analysis;
    Some(CardJob {
        title: filled(&analysis.title_ku)?,
        company: filled(&analysis.company),
        city: filled(&analysis.city_ku),
        salary: filled(&analysis.salary),
    })
}

/// Not posted lately first, then the preferred professions, then the most jobs.
/// If all were posted lately, the one that was longest ago.
fn choose(groups: &[Group], recent: &[Category]) -> Option<Category> {
    groups
        .iter()
        .min_by_key(|g| {
            let recency = recent
                .iter()
                .position(|c| *c == g.category)
                .map_or(0, |i| recent.len() - i);
            let order = Category::ALL.iter().position(|c| *c == g.category);
            (
                recency,
                !PREFERRED.contains(&g.category),
                Reverse(g.titled.len()),
                order,
            )
        })
        .map(|g| g.category)
}

fn caption(category: Category, total: usize, channel: &str) -> String {
    let mut lines = vec![format!(
        "{} هەلی کاری {} لە هەولێر و سلێمانی، ئەمڕۆ",
        eastern_arabic_digits(total),
        category.kurdish()
    )];
    if let Some(link) = channel_link(channel) {
        lines.push(format!("هەموو هەلی کارەکان لە تێلیگرام:\n{link}"));
    }
    lines.push(format!(
        "#هەلی_کار #کار #هەولێر #سلێمانی #{}",
        category.tag()
    ));
    lines.join("\n\n")
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use std::sync::Mutex as StdMutex;

    use super::*;
    use crate::features::{
        job_processor::domain::{JobAnalysis, NewJobRecord},
        social::{app::use_cases::test_support::*, domain::CardSize},
    };

    #[derive(Default)]
    struct FakeJobs(StdMutex<Vec<JobRecord>>);

    #[async_trait::async_trait]
    impl JobStore for FakeJobs {
        async fn insert(&self, _: NewJobRecord) -> Result<JobRecord, PortError> {
            unimplemented!()
        }
        async fn update(&self, _: &JobRecord) -> Result<(), PortError> {
            unimplemented!()
        }
        async fn since(
            &self,
            since: DateTime<Utc>,
            status: Option<JobStatus>,
        ) -> Result<Vec<JobRecord>, PortError> {
            let mut found: Vec<_> = self
                .0
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.created_at >= since && status.is_none_or(|s| s == r.status))
                .cloned()
                .collect();
            found.sort_by_key(|r| Reverse(r.created_at));
            Ok(found)
        }
        async fn by_review_message(&self, _: i32) -> Result<Option<JobRecord>, PortError> {
            unimplemented!()
        }
    }

    struct Setup {
        jobs: Arc<FakeJobs>,
        settings: Arc<FakeSettings>,
        renderer: Arc<FakeRenderer>,
        publishers: Vec<Arc<FakePublisher>>,
    }

    impl Setup {
        fn new(publishers: &[Arc<FakePublisher>]) -> Self {
            Self {
                jobs: Arc::default(),
                settings: Arc::default(),
                renderer: Arc::default(),
                publishers: publishers.to_vec(),
            }
        }

        fn add(&self, category: Category, count: usize, at: DateTime<Utc>) {
            let mut jobs = self.jobs.0.lock().unwrap();
            for n in 0..count {
                let id = jobs.len() as i64;
                jobs.push(JobRecord {
                    id,
                    text: String::new(),
                    source: String::new(),
                    status: JobStatus::Published,
                    analysis: JobAnalysis {
                        is_job: true,
                        categories: vec![category],
                        title_ku: Some(format!("{} {n}", category.tag())),
                        ..Default::default()
                    },
                    review_message_id: None,
                    channel_message_id: None,
                    created_at: at,
                });
            }
        }

        /// A fresh use case each time, as after a restart.
        async fn run(&self, now: DateTime<Utc>) -> DigestOutcome {
            DailyDigest::new(
                self.jobs.clone(),
                self.settings.clone(),
                self.renderer.clone(),
                self.publishers
                    .iter()
                    .map(|p| p.clone() as Arc<dyn SocialPublisher>)
                    .collect(),
                "@jobs_krd".to_string(),
            )
            .run(now)
            .await
            .unwrap()
        }
    }

    fn at(day: u32, hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, hour, 0, 0).unwrap()
    }

    fn category(outcome: &DigestOutcome) -> Category {
        match outcome {
            DigestOutcome::Posted { category, .. } => *category,
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn posts_cards_and_a_true_count() {
        let instagram = FakePublisher::new("Instagram", Behavior::Work);
        let setup = Setup::new(std::slice::from_ref(&instagram));
        setup.add(Category::Accounting, 17, at(1, 9));
        // Counted, but there is no title to show.
        setup.jobs.0.lock().unwrap()[0].analysis.title_ku = Some(" ".into());

        let outcome = setup.run(at(1, 10)).await;
        assert_eq!(
            outcome.to_string(),
            "Daily digest: Accounting (17 jobs)\n✅ Instagram: https://example.test/post"
        );
        let post = instagram.posts.lock().unwrap()[0].clone();
        assert!(
            post.caption
                .starts_with("١٧ هەلی کاری ژمێریاری لە هەولێر و سلێمانی، ئەمڕۆ")
        );
        assert!(post.caption.contains("https://t.me/jobs_krd"));
        assert_eq!((post.feed_images.len(), post.tall_images.len()), (4, 4));

        let cards = setup.renderer.cards.lock().unwrap();
        let feed: Vec<_> = cards.iter().filter(|(_, s)| *s == CardSize::Feed).collect();
        for (card, _) in &feed[..3] {
            assert!(matches!(card, Card::Digest { total: 17, jobs, .. } if jobs.len() == 5));
        }
        assert_eq!(feed[3].0, Card::FollowUs);
    }

    #[tokio::test]
    async fn six_jobs_are_split_evenly() {
        let setup = Setup::new(&[FakePublisher::new("Instagram", Behavior::Work)]);
        setup.add(Category::Sales, 6, at(1, 9));
        setup.run(at(1, 10)).await;
        let cards = setup.renderer.cards.lock().unwrap();
        let sizes: Vec<_> = cards
            .iter()
            .filter_map(|(card, size)| match card {
                Card::Digest { jobs, .. } if *size == CardSize::Feed => Some(jobs.len()),
                _ => None,
            })
            .collect();
        assert_eq!(sizes, [3, 3]);
    }

    #[tokio::test]
    async fn too_few_jobs_posts_nothing() {
        let instagram = FakePublisher::new("Instagram", Behavior::Work);
        let setup = Setup::new(std::slice::from_ref(&instagram));
        setup.add(Category::Accounting, 2, at(1, 9));
        // Too old, not published, and without titles.
        setup.add(Category::Sales, 3, at(1, 9) - Duration::hours(24));
        setup.add(Category::Design, 3, at(1, 9));
        setup.add(Category::Marketing, 3, at(1, 9));
        for record in setup.jobs.0.lock().unwrap().iter_mut() {
            match record.analysis.categories[0] {
                Category::Design => record.status = JobStatus::Rejected,
                Category::Marketing => record.analysis.title_ku = None,
                _ => {}
            }
        }
        assert_eq!(setup.run(at(1, 10)).await, DigestOutcome::NotEnoughJobs);
        assert_eq!(instagram.calls(), 0);

        // Not enough in the morning does not use up the day.
        setup.add(Category::Accounting, 1, at(1, 12));
        assert_eq!(category(&setup.run(at(1, 13)).await), Category::Accounting);
    }

    #[tokio::test]
    async fn once_per_iraqi_day_even_after_a_restart() {
        let instagram = FakePublisher::new("Instagram", Behavior::Work);
        let setup = Setup::new(std::slice::from_ref(&instagram));
        setup.add(Category::Accounting, 3, at(1, 9));
        setup.add(Category::Sales, 3, at(1, 20));

        setup.run(at(1, 10)).await;
        assert_eq!(setup.run(at(1, 11)).await, DigestOutcome::AlreadyPosted);
        // 20:59 UTC is still the same day in Iraq, 21:00 is midnight.
        let almost = at(1, 20) + Duration::minutes(59);
        assert_eq!(setup.run(almost).await, DigestOutcome::AlreadyPosted);
        assert_eq!(category(&setup.run(at(1, 21)).await), Category::Sales);
        assert_eq!(instagram.calls(), 2);
    }

    #[tokio::test]
    async fn rotates_and_prefers_some_professions() {
        let setup = Setup::new(&[FakePublisher::new("Instagram", Behavior::Work)]);
        let mut order = Vec::new();
        for day in 1..=6 {
            setup.add(Category::Driver, 9, at(day, 9));
            setup.add(Category::Accounting, 3, at(day, 9));
            setup.add(Category::Design, 4, at(day, 9));
            order.push(category(&setup.run(at(day, 10)).await));
        }
        use Category::*;
        assert_eq!(
            order,
            [Design, Accounting, Driver, Design, Accounting, Driver]
        );
    }

    #[tokio::test]
    async fn retries_only_what_failed_with_the_same_jobs() {
        let instagram = FakePublisher::new("Instagram", Behavior::Fail);
        let tiktok = FakePublisher::new("TikTok", Behavior::Work);
        let setup = Setup::new(&[instagram.clone(), tiktok.clone()]);
        setup.add(Category::Accounting, 3, at(1, 9));

        let first = setup.run(at(1, 10)).await.to_string();
        assert!(first.contains("❌ Instagram: it broke") && first.contains("✅ TikTok"));

        setup.add(Category::Accounting, 2, at(1, 11));
        *instagram.behavior.lock().unwrap() = Behavior::Work;
        let second = setup.run(at(1, 12)).await.to_string();
        assert!(second.contains("✅ Instagram") && !second.contains("TikTok"));
        assert_eq!((instagram.calls(), tiktok.calls()), (2, 1));
        {
            let posts = instagram.posts.lock().unwrap();
            assert_eq!(posts[0].caption, posts[1].caption);
        }
        assert_eq!(setup.run(at(1, 13)).await, DigestOutcome::AlreadyPosted);
    }

    #[tokio::test]
    async fn gives_up_after_a_few_attempts() {
        let instagram = FakePublisher::new("Instagram", Behavior::Fail);
        let setup = Setup::new(std::slice::from_ref(&instagram));
        setup.add(Category::Accounting, 3, at(1, 9));
        for hour in 10..16 {
            setup.run(at(1, hour)).await;
        }
        assert_eq!(instagram.calls(), 3);
    }

    #[tokio::test]
    async fn never_repeats_a_post_that_may_be_live() {
        let instagram = FakePublisher::new("Instagram", Behavior::Unconfirmed);
        let setup = Setup::new(std::slice::from_ref(&instagram));
        setup.add(Category::Accounting, 3, at(1, 9));
        assert!(
            setup
                .run(at(1, 10))
                .await
                .to_string()
                .contains("❌ Instagram: not sure")
        );
        assert_eq!(setup.run(at(1, 11)).await, DigestOutcome::AlreadyPosted);
        assert_eq!(instagram.calls(), 1);
    }
}
