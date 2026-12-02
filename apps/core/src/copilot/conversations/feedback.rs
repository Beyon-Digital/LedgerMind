//! Per-answer feedback in the Copilot chat: a thumbs up or down on one
//! assistant message, with an optional short comment.
//!
//! This module holds the vocabulary and the request validation; the SQL lives in
//! `store` with every other statement against the `ai_*` tables. A person rates
//! as themselves (the id always comes from the request's tenant context, never
//! from the body), only an assistant answer of a conversation they own can be
//! rated, and there is at most one rating per (message, person).

use serde::Serialize;
use uuid::Uuid;

/// Longest comment kept, in characters (the column's own check says the same).
pub const MAX_COMMENT_CHARS: usize = 1000;

/// A person's opinion of one answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FeedbackRating {
    Up,
    Down,
}

impl FeedbackRating {
    /// Wire word: `up` or `down` (exact, lowercase).
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "up" => Some(FeedbackRating::Up),
            "down" => Some(FeedbackRating::Down),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            FeedbackRating::Up => "up",
            FeedbackRating::Down => "down",
        }
    }

    /// The stored value: 1 for up, -1 for down.
    pub fn to_db(self) -> i32 {
        match self {
            FeedbackRating::Up => 1,
            FeedbackRating::Down => -1,
        }
    }

    pub fn from_db(value: i32) -> Option<Self> {
        match value {
            1 => Some(FeedbackRating::Up),
            -1 => Some(FeedbackRating::Down),
            _ => None,
        }
    }
}

/// One stored rating: what `PUT .../feedback` returns and what the conversation
/// detail lists for the caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Feedback {
    pub message_id: Uuid,
    pub rating: FeedbackRating,
    pub comment: Option<String>,
}

/// A comment as it will be stored: trimmed, `None` when blank, at most
/// [`MAX_COMMENT_CHARS`] characters, and free of control characters. A newline
/// or tab inside the text is allowed; any other control character is refused.
pub fn clean_comment(raw: Option<&str>) -> Result<Option<String>, &'static str> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let text = raw.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > MAX_COMMENT_CHARS {
        return Err("comment must be at most 1000 characters");
    }
    if text
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err("comment must not contain control characters");
    }
    Ok(Some(text.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{clean_comment, FeedbackRating, MAX_COMMENT_CHARS};

    #[test]
    fn rating_words_are_exact() {
        assert_eq!(FeedbackRating::parse("up"), Some(FeedbackRating::Up));
        assert_eq!(FeedbackRating::parse("down"), Some(FeedbackRating::Down));
        for bad in ["", "Up", "DOWN", "1", "-1", "like", " up"] {
            assert_eq!(FeedbackRating::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn rating_round_trips_through_the_stored_value() {
        for rating in [FeedbackRating::Up, FeedbackRating::Down] {
            assert_eq!(FeedbackRating::from_db(rating.to_db()), Some(rating));
            assert_eq!(FeedbackRating::parse(rating.as_str()), Some(rating));
        }
        assert_eq!(FeedbackRating::from_db(0), None);
        assert_eq!(FeedbackRating::from_db(2), None);
    }

    #[test]
    fn blank_comments_are_no_comment() {
        assert_eq!(clean_comment(None), Ok(None));
        assert_eq!(clean_comment(Some("")), Ok(None));
        assert_eq!(clean_comment(Some("  \n\t ")), Ok(None));
    }

    #[test]
    fn comments_are_trimmed_and_may_span_lines() {
        assert_eq!(
            clean_comment(Some("  too long\nand wrong\tmath ")),
            Ok(Some("too long\nand wrong\tmath".to_string()))
        );
    }

    #[test]
    fn comment_length_is_counted_in_characters() {
        let ok = "é".repeat(MAX_COMMENT_CHARS);
        assert_eq!(clean_comment(Some(&ok)), Ok(Some(ok.clone())));
        let too_long = "é".repeat(MAX_COMMENT_CHARS + 1);
        assert!(clean_comment(Some(&too_long)).is_err());
    }

    #[test]
    fn control_characters_are_refused() {
        for bad in ["a\u{0}b", "a\u{7}b", "a\u{1b}[31mb", "a\u{85}b", "a\rb"] {
            assert!(clean_comment(Some(bad)).is_err(), "{bad:?}");
        }
    }
}
