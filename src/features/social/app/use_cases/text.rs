//! Small text helpers shared by the publishers.

/// Telegram's limit for the text under a photo or file, in UTF-16 units.
pub const TELEGRAM_CAPTION_LIMIT: usize = 1024;

pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Cuts `text` to at most `limit` UTF-16 units, ending with "…" if anything was cut.
pub fn truncate_utf16(text: &str, limit: usize) -> String {
    if utf16_len(text) <= limit {
        return text.to_string();
    }
    let mut left = limit.saturating_sub(1);
    let mut cut: String = text
        .chars()
        .take_while(|c| match left.checked_sub(c.len_utf16()) {
            Some(rest) => {
                left = rest;
                true
            }
            None => false,
        })
        .collect();
    cut.truncate(cut.trim_end().len());
    cut.push('…');
    cut
}

/// Username of a public channel given as "name", "@name" or a t.me link.
/// `None` for private channels, which have no public link.
fn channel_username(channel: &str) -> Option<&str> {
    let name = channel
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_start_matches("t.me/")
        .trim_start_matches('@')
        .trim_end_matches('/');
    let valid = name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    valid.then_some(name)
}

pub fn channel_link(channel: &str) -> Option<String> {
    channel_username(channel).map(|name| format!("https://t.me/{name}"))
}

pub fn eastern_arabic_digits(number: usize) -> String {
    number
        .to_string()
        .bytes()
        .map(|b| char::from_u32('٠' as u32 + u32::from(b - b'0')).unwrap_or('٠'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_by_utf16_units() {
        assert_eq!(truncate_utf16("سڵاو", 4), "سڵاو");
        assert_eq!(truncate_utf16("abcdef", 4), "abc…");
        // Each of these emoji is two units.
        assert_eq!(truncate_utf16("😀😀😀", 4), "😀…");
    }

    #[test]
    fn channel_links() {
        for channel in [
            "jobs_krd",
            "@jobs_krd",
            "https://t.me/jobs_krd",
            "t.me/jobs_krd/",
        ] {
            assert_eq!(
                channel_link(channel).as_deref(),
                Some("https://t.me/jobs_krd")
            );
        }
        assert_eq!(channel_link("-1001234"), None);
        assert_eq!(channel_link("https://t.me/+abc"), None);
    }

    #[test]
    fn digits() {
        assert_eq!(eastern_arabic_digits(105), "١٠٥");
    }
}
