use super::{Category, City, Contacts};
use crate::shared::domain::errors::DomainError;

/// Telegram's limit for one message, in UTF-16 units.
const MESSAGE_LIMIT: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobPost {
    /// The cleaned text, without any trace of the channel it came from.
    pub original_text: String,
    /// Handle of the channel it was read from. For our records only, never published.
    pub source: String,
}

impl JobPost {
    pub fn new(text: impl Into<String>, source: impl Into<String>) -> Result<Self, DomainError> {
        let text = text.into().trim().to_string();
        if text.is_empty() {
            return Err(DomainError::EmptyValue("Job text cannot be empty".into()));
        }
        Ok(Self {
            original_text: text,
            source: source.into(),
        })
    }

    pub fn is_in_target_location(&self) -> bool {
        !City::all_in(&self.original_text).is_empty()
    }

    /// The post as it goes into the channel: text, blank line, hashtags.
    pub fn format_for_publishing(&self, categories: &[Category], channel: &str) -> String {
        let channel = channel.trim().trim_start_matches('@');
        let mut tags: Vec<String> = Vec::new();
        for category in categories {
            let tag = format!("#{}@{channel}", category.tag());
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
        if tags.is_empty() {
            return shorten(&self.original_text, MESSAGE_LIMIT);
        }
        let end = format!("\n\n{}", tags.join(" "));
        let room = MESSAGE_LIMIT - utf16_len(&end);
        shorten(&self.original_text, room) + &end
    }

    /// The message that asks the admins for a category.
    pub fn format_for_review(&self) -> String {
        let end = format!(
            "\n\n———\nReply with one or more tags to publish:\n{}\n\n#skip = do not publish",
            valid_tags()
        );
        let start = "⚠️ Needs review\n\n";
        let room = MESSAGE_LIMIT - utf16_len(start) - utf16_len(&end);
        format!("{start}{}{end}", shorten(&self.original_text, room))
    }
}

/// Every tag an admin can answer with.
pub fn valid_tags() -> String {
    Category::ALL.map(|c| format!("#{}", c.tag())).join(" ")
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Cuts the end off a long text, but keeps the lines that say how to apply.
fn shorten(text: &str, limit: usize) -> String {
    let text = text.trim();
    if utf16_len(text) <= limit {
        return text.to_string();
    }
    let mut contacts = String::new();
    for line in text.lines().filter(|l| !Contacts::of(l).is_empty()) {
        let fits = utf16_len(&contacts) + utf16_len(line) < limit / 3;
        if fits && !contacts.contains(line) {
            contacts.push('\n');
            contacts.push_str(line);
        }
    }
    let mut room = limit - utf16_len(&contacts) - 2;
    let mut end = 0;
    for (i, c) in text.char_indices() {
        if c.len_utf16() > room {
            break;
        }
        room -= c.len_utf16();
        end = i + c.len_utf8();
    }
    let head = &text[..end];
    // End at a line or a word, unless that would throw away a lot.
    let cut = head
        .rfind('\n')
        .filter(|n| *n > end / 2)
        .or_else(|| head.rfind(char::is_whitespace).filter(|n| *n > end / 2))
        .unwrap_or(end);
    format!("{}\n…{contacts}", head[..cut].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(text: &str) -> JobPost {
        JobPost::new(text, "somechannel").unwrap()
    }

    #[test]
    fn target_location_in_three_languages() {
        assert!(job("مكان العمل: أربيل").is_in_target_location());
        assert!(job("الموقع: السليمانية").is_in_target_location());
        assert!(job("شوێنی کار: هەولێر").is_in_target_location());
        assert!(job("Location: Suli").is_in_target_location());
        assert!(!job("Nurse with insulin experience, Baghdad").is_in_target_location());
    }

    #[test]
    fn text_blank_line_tags() {
        let out = job("Driver needed").format_for_publishing(
            &[Category::Driver, Category::Logistics, Category::Driver],
            "@erbil_jobs_x",
        );
        assert_eq!(
            out,
            "Driver needed\n\n#Driver@erbil_jobs_x #Logistics@erbil_jobs_x"
        );
    }

    #[test]
    fn long_text_is_shortened_but_tags_and_contacts_stay() {
        // Emoji count twice in UTF-16.
        let text = format!(
            "{}\n📱 0750 111 2222\n{}",
            "🚚 شۆفێر ".repeat(600),
            "end ".repeat(300)
        );
        let out = job(&text).format_for_publishing(&[Category::Driver], "ch");
        assert!(utf16_len(&out) <= 4096, "{}", utf16_len(&out));
        assert!(utf16_len(&out) > 3900);
        assert!(out.ends_with("📱 0750 111 2222\n\n#Driver@ch"), "{out}");

        let one_word = job(&"a".repeat(9000)).format_for_publishing(&[Category::IT], "ch");
        assert!(utf16_len(&one_word) <= 4096 && one_word.ends_with("#IT@ch"));
        assert!(utf16_len(&job(&text).format_for_review()) <= 4096);
    }

    #[test]
    fn review_message_lists_the_tags() {
        let out = job("Some job").format_for_review();
        assert!(out.contains("Some job"));
        for c in Category::ALL {
            assert!(out.contains(&format!("#{}", c.tag())));
        }
        assert!(out.contains("#skip"));
        assert!(!out.contains("LLM"));
    }
}
