//! Reading job posts written in Kurdish, Arabic and English: letters that look the
//! same are made the same, and phones, emails and links are found.

use std::{collections::BTreeSet, ops::Range};

/// One letter in its comparison form. `None` for marks that carry no meaning
/// (tatweel, vowel signs, zero-width characters).
pub fn fold_char(c: char) -> Option<char> {
    Some(match c {
        '\u{0640}'
        | '\u{064B}'..='\u{065F}'
        | '\u{0670}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2069}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{FEFF}'
        | '\u{00AD}' => return None,
        'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
        'ي' | 'ى' | 'ێ' | 'ې' => 'ی',
        'ك' => 'ک',
        'ة' | 'ە' | 'ھ' | 'ہ' | 'ۀ' => 'ه',
        'ڕ' => 'ر',
        'ڵ' => 'ل',
        'ۆ' => 'و',
        '٠'..='٩' => digit(c as u32 - '٠' as u32),
        '۰'..='۹' => digit(c as u32 - '۰' as u32),
        // Bold and italic look-alike letters, common in copied posts.
        '\u{1D400}'..='\u{1D6A3}' => {
            let i = (c as u32 - 0x1D400) % 52;
            char::from(b'a' + (i % 26) as u8)
        }
        '\u{1D7CE}'..='\u{1D7FF}' => digit((c as u32 - 0x1D7CE) % 10),
        _ => c.to_lowercase().next().unwrap_or(c),
    })
}

fn digit(n: u32) -> char {
    char::from(b'0' + n as u8)
}

pub fn normalize(text: &str) -> String {
    text.chars().filter_map(fold_char).collect()
}

/// A word in comparison form, and where it stands in the original text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    pub span: Range<usize>,
}

pub fn words(text: &str) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut open = false;
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        match fold_char(c) {
            None if open => out.last_mut().expect("open word").span.end = end,
            None => {}
            Some(f) if f.is_alphanumeric() => {
                if !open {
                    out.push(Word {
                        text: String::new(),
                        span: i..end,
                    });
                    open = true;
                }
                let word = out.last_mut().expect("open word");
                word.text.push(f);
                word.span.end = end;
            }
            Some(_) => open = false,
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Link,
    Email,
    Handle,
    Hashtag,
    Phone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub kind: MarkKind,
    pub span: Range<usize>,
}

/// Links, emails, @handles, #hashtags and phone numbers of one line, in order.
pub fn marks(line: &str) -> Vec<Mark> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in line.char_indices().chain([(line.len(), ' ')]) {
        match (c.is_whitespace(), start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                chunk_marks(line, s..i, &mut out);
                start = None;
            }
            _ => {}
        }
    }
    phone_marks(line, &mut out);
    out.sort_by_key(|m| m.span.start);
    out
}

fn chunk_marks(line: &str, span: Range<usize>, out: &mut Vec<Mark>) {
    let chunk = &line[span.clone()];
    let lower = chunk.to_ascii_lowercase();
    let mut push = |kind, from: usize, to: usize| {
        out.push(Mark {
            kind,
            span: span.start + from..span.start + to,
        });
    };

    const BARE: [&str; 6] = [
        "www.",
        "t.me/",
        "wa.me/",
        "chat.whatsapp.com/",
        "whatsapp.com/channel",
        "fjik.krd",
    ];
    // rfind: some posts say "https:https://...".
    let link = lower
        .rfind("https://")
        .or_else(|| lower.rfind("http://"))
        .or_else(|| BARE.iter().filter_map(|b| lower.find(b)).min());
    if let Some(from) = link {
        let len = chunk[from..]
            .find(|c: char| !c.is_ascii_graphic() || "<>\"|".contains(c))
            .unwrap_or(chunk.len() - from);
        let end = chunk[from..from + len].trim_end_matches(['.', ',', ')', ']', ';', ':', '!']);
        push(MarkKind::Link, from, from + end.len());
        return;
    }

    let is_mail = |c: char| c.is_ascii_alphanumeric() || "._%+-".contains(c);
    if let Some(at) = chunk.find('@') {
        let before = chunk[..at].trim_end_matches(is_mail).len();
        let after = chunk[at + 1..]
            .find(|c: char| !is_mail(c))
            .map_or(chunk.len(), |n| at + 1 + n);
        let domain = chunk[at + 1..after].trim_end_matches('.');
        if before < at && !chunk[..at].contains('#') && domain.contains('.') {
            push(MarkKind::Email, before, at + 1 + domain.len());
            return;
        }
        if at == 0 || !chunk[..at].ends_with(|c: char| c.is_alphanumeric()) {
            if !domain.is_empty() {
                push(MarkKind::Handle, at, at + 1 + domain.len());
            }
            return;
        }
    }

    let mut from = 0;
    while let Some(hash) = chunk[from..].find('#').map(|n| n + from) {
        let body = &chunk[hash + 1..];
        let len = body
            .find(|c: char| {
                !(c.is_alphanumeric() || c == '_' || c == '@' || fold_char(c).is_none())
            })
            .unwrap_or(body.len());
        if len > 0 {
            push(MarkKind::Hashtag, hash, hash + 1 + len);
        }
        from = hash + 1 + len;
    }
}

fn phone_marks(line: &str, out: &mut Vec<Mark>) {
    let mut digits = String::new();
    let mut span = 0..0;
    let mut found = Vec::new();
    let mut flush = |digits: &mut String, span: &Range<usize>| {
        if (9..=15).contains(&digits.len()) {
            found.push(span.clone());
        }
        digits.clear();
    };
    let full = |d: &str| d.len() >= if d.starts_with("964") { 12 } else { 10 };
    for (i, c) in line.char_indices() {
        match fold_char(c) {
            None => {}
            Some(d) if d.is_ascii_digit() => {
                if digits.is_empty() {
                    span.start = i;
                }
                digits.push(d);
                span.end = i + c.len_utf8();
            }
            Some(' ' | '\u{A0}' | '-' | '–' | '(' | ')' | '.' | '+') if !full(&digits) => {}
            _ => flush(&mut digits, &span),
        }
    }
    flush(&mut digits, &span);
    for span in found {
        let taken = |m: &Mark| m.span.start < span.end && span.start < m.span.end;
        if !out.iter().any(taken) {
            out.push(Mark {
                kind: MarkKind::Phone,
                span,
            });
        }
    }
}

/// Everything in a post that says where to apply, in comparison form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contacts {
    pub phones: BTreeSet<String>,
    pub emails: BTreeSet<String>,
    pub links: BTreeSet<String>,
}

impl Contacts {
    pub fn of(text: &str) -> Self {
        let mut contacts = Self::default();
        for line in text.lines() {
            for mark in marks(line) {
                let raw = &line[mark.span];
                match mark.kind {
                    MarkKind::Phone => {
                        let d: Vec<char> = raw
                            .chars()
                            .filter_map(fold_char)
                            .filter(char::is_ascii_digit)
                            .collect();
                        // The last ten digits are the same with 0, +964 or 00964 in front.
                        let tail = d[d.len().saturating_sub(10)..].iter().collect();
                        contacts.phones.insert(tail);
                    }
                    MarkKind::Email => {
                        contacts.emails.insert(raw.to_lowercase());
                    }
                    MarkKind::Link => {
                        let link = raw
                            .trim_start_matches("https://")
                            .trim_start_matches("http://")
                            .trim_start_matches("www.");
                        contacts
                            .links
                            .insert(link.trim_end_matches('/').to_string());
                    }
                    MarkKind::Handle | MarkKind::Hashtag => {}
                }
            }
        }
        contacts
    }

    pub fn is_empty(&self) -> bool {
        self.phones.is_empty() && self.emails.is_empty() && self.links.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_that_look_the_same_become_the_same() {
        assert_eq!(normalize("أربيـــل"), normalize("اربیل"));
        assert_eq!(normalize("السُّليمانيّة"), normalize("السلیمانیە"));
        assert_eq!(normalize("هه\u{200c}ولێر"), normalize("هەولێر"));
        assert_eq!(normalize("𝗘𝗿𝗯𝗶𝗹 ٢٠٢٧"), "erbil 2027");
    }

    #[test]
    fn finds_contacts_in_every_writing() {
        let c = Contacts::of(
            "📱 +964 750 111 2222\nواتساپ: ٠٧٥٠١١١٢٢٢٢\n0770 333 4444 - 0751 555 6666\n\
             📧 HR@Example.com.\n•Applicationlink:https:https://ats.example.com/a-1/",
        );
        assert_eq!(
            c.phones,
            ["7501112222", "7703334444", "7515556666"]
                .map(String::from)
                .into()
        );
        assert_eq!(c.emails, ["hr@example.com".to_string()].into());
        assert_eq!(c.links, ["ats.example.com/a-1".to_string()].into());
    }

    #[test]
    fn dates_and_salaries_are_not_phones() {
        assert!(Contacts::of("2027-01-20, 1,000,000 IQD, 9:00 - 17:00").is_empty());
    }
}
