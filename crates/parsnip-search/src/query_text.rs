//! The limits of a query text. Each search mode and each caller uses them.

/// The largest part of a query text that a search reads, in characters. The rest is cut.
pub const MAX_QUERY_CHARS: usize = 2_000;

/// The largest number of words of a query text. The rest is cut. For the full-text index
/// the limit is this number of different words for each field.
pub const MAX_QUERY_TERMS: usize = 64;

/// A query text after the limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitedQuery {
    /// The text to search for. `None` when the input is empty or only whitespace: that is
    /// a search with no text.
    pub text: Option<String>,
    /// True when the text was longer than [`MAX_QUERY_CHARS`] and was cut.
    pub cut_chars: bool,
    /// True when the text had more than [`MAX_QUERY_TERMS`] words and was cut.
    pub cut_words: bool,
}

impl LimitedQuery {
    /// True when a part of the input is not in `text`.
    pub fn was_cut(&self) -> bool {
        self.cut_chars || self.cut_words
    }
}

/// Remove whitespace at the two ends of a query text and cut it to the limits.
///
/// A search takes time for each character and each word of its query: the fuzzy mode
/// needed 8.5 s for 300 words on 6,300 entities, and 32 s for a text of 1 MB. No real
/// query has that size, so the rest of a long text is cut. A word is a sequence of
/// characters with no whitespace.
pub fn limit_query_text(text: &str) -> LimitedQuery {
    let mut text = text.trim();
    let mut cut_chars = false;
    let mut cut_words = false;

    if let Some((cut, _)) = text.char_indices().nth(MAX_QUERY_CHARS) {
        text = text[..cut].trim_end();
        cut_chars = true;
    }

    // The end of word number MAX_QUERY_TERMS. The text between the words that stay does
    // not change, because the exact engine looks for the text as it is.
    let mut words = 0;
    let mut in_word = false;
    for (index, character) in text.char_indices() {
        if character.is_whitespace() {
            if in_word && words == MAX_QUERY_TERMS {
                text = &text[..index];
                cut_words = true;
                break;
            }
            in_word = false;
        } else if !in_word {
            in_word = true;
            words += 1;
            if words > MAX_QUERY_TERMS {
                // This word starts after the limit: cut before it.
                text = text[..index].trim_end();
                cut_words = true;
                break;
            }
        }
    }

    LimitedQuery {
        text: (!text.is_empty()).then(|| text.to_string()),
        cut_chars,
        cut_words,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usual_text_does_not_change() {
        for text in ["propcash", "git commit -m", "a  b\tc", "día"] {
            let limited = limit_query_text(text);
            assert_eq!(limited.text.as_deref(), Some(text));
            assert!(!limited.was_cut());
        }
    }

    #[test]
    fn whitespace_at_the_two_ends_is_removed() {
        let limited = limit_query_text("  propcash \n");
        assert_eq!(limited.text.as_deref(), Some("propcash"));
        assert!(!limited.was_cut(), "a trim is not a cut");
    }

    #[test]
    fn text_with_no_character_is_no_text() {
        for text in ["", " ", "\t\n  "] {
            let limited = limit_query_text(text);
            assert_eq!(limited.text, None, "{text:?}");
            assert!(!limited.was_cut());
        }
    }

    #[test]
    fn long_text_is_cut_to_the_character_limit() {
        // One long word: only the character limit applies.
        let limited = limit_query_text(&"x".repeat(MAX_QUERY_CHARS + 500));
        assert_eq!(limited.text.as_deref().map(str::len), Some(MAX_QUERY_CHARS));
        assert!(limited.cut_chars);
        assert!(!limited.cut_words);

        // The limit is in characters, and the cut is between characters.
        let limited = limit_query_text(&"é".repeat(MAX_QUERY_CHARS + 5));
        let text = limited.text.unwrap();
        assert_eq!(text.chars().count(), MAX_QUERY_CHARS);
        assert!(limited.cut_chars);

        // The text at the limit is not cut.
        let limited = limit_query_text(&"x".repeat(MAX_QUERY_CHARS));
        assert!(!limited.was_cut());

        // A text of 1 MB.
        let limited = limit_query_text(&"word ".repeat(200_000));
        assert!(limited.text.unwrap().chars().count() <= MAX_QUERY_CHARS);
    }

    #[test]
    fn many_words_are_cut_to_the_word_limit() {
        let words: Vec<String> = (0..MAX_QUERY_TERMS + 10).map(|i| format!("w{i}")).collect();
        let limited = limit_query_text(&words.join(" "));
        assert_eq!(
            limited.text.as_deref(),
            Some(words[..MAX_QUERY_TERMS].join(" ").as_str())
        );
        assert!(limited.cut_words);
        assert!(!limited.cut_chars);

        // The text between the words that stay does not change.
        let spaced = format!("a  b\tc {}", words.join(" "));
        let limited = limit_query_text(&spaced);
        assert!(limited.text.unwrap().starts_with("a  b\tc w0 w1"));

        // The number of words at the limit is not cut.
        let limited = limit_query_text(&words[..MAX_QUERY_TERMS].join(" "));
        assert!(!limited.was_cut());
    }
}
