pub mod analysis;
pub mod category;
pub mod category_alias;
pub mod city;
pub mod duplicate;
pub mod entities;
pub mod errors;
pub mod record;
pub mod text;

pub use analysis::JobAnalysis;
pub use category::Category;
pub use city::City;
pub use duplicate::is_same_job;
pub use entities::JobPost;
pub use record::{JobRecord, JobStatus, NewJobRecord};
pub use text::Contacts;
