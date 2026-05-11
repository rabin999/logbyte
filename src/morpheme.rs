use rust_stemmers::{Algorithm, Stemmer};
use crate::dictionary::Dictionary;
use crate::token::Token;

pub struct Morpheme {
    stemmer: Stemmer,
}

impl Morpheme {
    pub fn new() -> Self {
        Morpheme { stemmer: Stemmer::create(Algorithm::English) }
    }

    /// Decompose word into (root, Option<suffix>)
    pub fn decompose(&self, word: &str) -> (String, Option<String>) {
        let lower = word.to_lowercase();
        let root  = self.stemmer.stem(&lower).to_string();
        let suffix = if root.len() < lower.len() {
            let s = lower[root.len()..].to_string();
            if s.is_empty() { None } else { Some(s) }
        } else {
            None
        };
        (root, suffix)
    }

    /// Encode one word into tokens [root_id] or [root_id, suffix_id]
    pub fn encode_word(&self, word: &str, dict: &Dictionary) -> Vec<Token> {
        let (root, suffix) = self.decompose(word);
        let mut tokens = vec![Token::new(dict.get_or_insert(&root))];
        if let Some(suf) = suffix {
            tokens.push(Token::new(dict.get_or_insert(&suf)));
        }
        tokens
    }

    /// Encode a full message into a flat token list
    pub fn encode_message(&self, message: &str, dict: &Dictionary) -> Vec<Token> {
        message
            .split_whitespace()
            .flat_map(|word| self.encode_word(word, dict))
            .collect()
    }

    /// Decode token list back to human readable string.
    /// Consecutive [root, suffix] pairs are joined directly.
    /// l2_reverse maps L2 id → original unique value.
    pub fn decode_tokens(
        &self,
        tokens: &[Token],
        dict: &Dictionary,
        l2_reverse: &std::collections::HashMap<u16, String>,
    ) -> String {
        let mut parts: Vec<String> = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            let id  = tokens[i].id();
            let val = dict.lookup(id)
                .or_else(|| l2_reverse.get(&id).cloned())
                .unwrap_or_default();

            // Check next token — if it's a known suffix, combine
            if i + 1 < tokens.len() {
                let next_id  = tokens[i + 1].id();
                let next_val = dict.lookup(next_id).unwrap_or_default();
                if is_suffix(&next_val) {
                    parts.push(format!("{}{}", val, next_val));
                    i += 2;
                    continue;
                }
            }
            if !val.is_empty() { parts.push(val); }
            i += 1;
        }
        parts.join(" ")
    }
}

/// Simple check: is this string a known suffix?
/// Avoids joining two roots accidentally.
fn is_suffix(s: &str) -> bool {
    matches!(s, "ed"|"ing"|"ment"|"ion"|"ure"|"ness"|"ly"|"er"
              |"tion"|"ity"|"ive"|"ous"|"able"|"al"|"ice"|"s"|"es"
              |"un"|"re"|"dis"|"e"|"en"|"ry"|"gy"|"cy"|"ty")
}

impl Default for Morpheme {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Morpheme, Dictionary) {
        (Morpheme::new(), Dictionary::new())
    }

    #[test]
    fn decompose_failed_gives_fail_root() {
        let m = Morpheme::new();
        let (root, suffix) = m.decompose("failed");
        assert_eq!(root, "fail");
        assert_eq!(suffix, Some("ed".to_string()));
    }

    #[test]
    fn decompose_auth_no_suffix() {
        let m = Morpheme::new();
        let (root, suffix) = m.decompose("auth");
        assert_eq!(root, "auth");
        assert!(suffix.is_none());
    }

    #[test]
    fn decompose_consistent() {
        let m = Morpheme::new();
        assert_eq!(m.decompose("failed"), m.decompose("failed"));
    }

    #[test]
    fn failed_and_failing_share_root_token() {
        let (m, d) = setup();
        let failed  = m.encode_word("failed",  &d);
        let failing = m.encode_word("failing", &d);
        assert_eq!(failed[0], failing[0]);
        assert_ne!(failed, failing);
    }

    #[test]
    fn encode_message_produces_tokens() {
        let (m, d) = setup();
        let tokens = m.encode_message("payment failed", &d);
        assert!(!tokens.is_empty());
    }

    #[test]
    fn decode_reconstructs_message() {
        let (m, d) = setup();
        let tokens  = m.encode_message("auth failed", &d);
        let decoded = m.decode_tokens(&tokens, &d, &std::collections::HashMap::new());
        assert!(decoded.contains("auth"));
        assert!(decoded.contains("fail"));
    }

    #[test]
    fn same_input_same_tokens() {
        let (m, d) = setup();
        assert_eq!(
            m.encode_message("payment failed", &d),
            m.encode_message("payment failed", &d)
        );
    }
}
