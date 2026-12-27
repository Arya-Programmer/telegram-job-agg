use crate::features::job_processor::domain::Category;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardSize {
    /// 1080x1350, Instagram feed.
    Feed,
    /// 1080x1920, TikTok and stories.
    Tall,
}

impl CardSize {
    pub fn pixels(self) -> (u32, u32) {
        match self {
            CardSize::Feed => (1080, 1350),
            CardSize::Tall => (1080, 1920),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardJob {
    pub title: String,
    pub company: Option<String>,
    pub city: Option<String>,
    pub salary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Card {
    /// "5 accounting jobs today" with the jobs listed. At most `Card::JOBS_PER_CARD` jobs.
    Digest {
        category: Category,
        /// Total for the day, which can be more than the jobs shown.
        total: usize,
        jobs: Vec<CardJob>,
    },
    /// Any text an admin wants to post.
    Text { headline: String, body: String },
    /// Last slide: where to find the channel.
    FollowUs,
}

impl Card {
    pub const JOBS_PER_CARD: usize = 5;
}

#[derive(Debug, Clone)]
pub struct SocialPost {
    pub caption: String,
    /// JPEG files, 1080x1350.
    pub feed_images: Vec<Vec<u8>>,
    /// JPEG files, 1080x1920. Same slides, same order.
    pub tall_images: Vec<Vec<u8>>,
}
