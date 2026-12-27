/// What an admin can write in the admin group.
#[derive(Debug, PartialEq, Eq)]
pub enum AdminCommand {
    /// `#Sales` as a reply to a job waiting for review.
    Review {
        review_message_id: i32,
        reply: String,
    },
    /// `/post` followed by any text.
    Post(String),
    /// `/digest`: make today's picture post now.
    Digest,
    Status,
    Help,
}

pub const HELP: &str = "Reply to a job with a tag such as #Sales to publish it, or #skip to drop it.\n\n\
Commands:\n\
/post and then your text: posts it to every account\n\
/digest: makes today's picture post now\n\
/status: shows what is connected and today's numbers";

impl AdminCommand {
    pub fn parse(text: &str, reply_to: Option<i32>) -> Option<Self> {
        let text = text.trim();
        if text.starts_with('#') {
            return reply_to.map(|id| AdminCommand::Review {
                review_message_id: id,
                reply: text.to_string(),
            });
        }

        let (command, rest) = match text.split_once(char::is_whitespace) {
            Some((command, rest)) => (command, rest.trim()),
            None => (text, ""),
        };
        match command.to_lowercase().as_str() {
            "/post" if rest.is_empty() => Some(AdminCommand::Help),
            "/post" => Some(AdminCommand::Post(rest.to_string())),
            "/digest" => Some(AdminCommand::Digest),
            "/status" => Some(AdminCommand::Status),
            "/help" => Some(AdminCommand::Help),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_only_counts_as_a_reply() {
        assert_eq!(AdminCommand::parse("#Sales", None), None);
        assert_eq!(
            AdminCommand::parse(" #Sales #Driver ", Some(7)),
            Some(AdminCommand::Review {
                review_message_id: 7,
                reply: "#Sales #Driver".to_string()
            })
        );
    }

    #[test]
    fn post_keeps_line_breaks_and_needs_text() {
        assert_eq!(
            AdminCommand::parse("/post Title\nline one\nline two", None),
            Some(AdminCommand::Post("Title\nline one\nline two".to_string()))
        );
        assert_eq!(
            AdminCommand::parse("/post\nTitle", None),
            Some(AdminCommand::Post("Title".to_string()))
        );
        assert_eq!(AdminCommand::parse("/post", None), Some(AdminCommand::Help));
    }

    #[test]
    fn normal_chat_is_ignored() {
        assert_eq!(AdminCommand::parse("ok thanks", Some(3)), None);
        assert_eq!(AdminCommand::parse("/poster hi", None), None);
    }
}
