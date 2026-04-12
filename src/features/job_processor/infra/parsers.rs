use crate::features::job_processor::domain::JobPost;

pub struct TelegramParser;

impl TelegramParser {
    pub fn parse(channel: &str, raw_text: &str) -> Vec<JobPost> {
        match channel {
            "ijobsiq" => Self::parse_ijf(raw_text),
            "allkurdistanjobs" => Self::parse_akj(raw_text),
            "bestwnjobs" => Self::parse_bestwnjobs(raw_text),
            "fjkurdistan10" => Self::parse_fjkurdistan10(raw_text),
            _ => vec![],
        }
    }

    fn parse_ijf(raw_text: &str) -> Vec<JobPost> {
        let mut clean_lines = Vec::new();

        for line in raw_text.lines() {
            let trimmed = line.trim();

            let is_junk = trimmed.contains("فرص عمل")
                || trimmed.contains("هەلی کار -")
                || trimmed.contains("Job Vacancies")
                || trimmed.contains("Mention You Applied Via")
                || trimmed.contains("Iraq Jobs Foundation");

            if !is_junk {
                clean_lines.push(trimmed);
            }
        }

        let sanitized_text = clean_lines.join("\n");

        match sanitized_text
            .split("⸻")
            .map(|chunk| chunk.trim())
            .filter(|chunk| !chunk.is_empty())
            .map(|clean_chunk| JobPost::new(clean_chunk.to_string()))
            .collect()
        {
            Ok(jobs) => jobs,
            Err(_) => vec![],
        }
    }

    fn parse_akj(raw_text: &str) -> Vec<JobPost> {
        let mut cleaned_text = raw_text.to_string();
        let tags_to_remove = ["#All_Kurdistan_Jobs", "#Kurdistan_Jobs", "#All_Iraq_Jobs"];

        for tag in tags_to_remove.iter() {
            cleaned_text = cleaned_text.replace(tag, "");
        }

        let final_text = cleaned_text.trim().to_string();
        match JobPost::new(final_text) {
            Ok(job) => vec![job],
            Err(_) => vec![],
        }
    }

    fn parse_bestwnjobs(raw_text: &str) -> Vec<JobPost> {
        let final_text = raw_text
            .replace("#Bestwnjobs", "")
            .replace("#bestwnjobs", "")
            .trim()
            .to_string();

        match JobPost::new(final_text) {
            Ok(job) => vec![job],
            Err(_) => vec![],
        }
    }

    fn parse_fjkurdistan10(raw_text: &str) -> Vec<JobPost> {
        let final_text = raw_text.trim().to_string();

        match JobPost::new(final_text) {
            Ok(job) => vec![job],
            Err(_) => vec![],
        }
    }
}
