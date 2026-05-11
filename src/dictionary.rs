use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::sync::atomic::{AtomicU16, Ordering};

/// ID ranges — purely for organization, never checked at runtime.
/// The dictionary lookup gives you the value directly from any id.
pub const ROOT_START:    u16 = 1;
pub const AFFIX_START:   u16 = 10_000;
pub const STOP_START:    u16 = 10_300;
pub const SYMBOL_START:  u16 = 10_800;
pub const DYNAMIC_START: u16 = 10_816;

/// Fixed symbol ids
pub const SYM_SPACE:      u16 = 10_800;
pub const SYM_COMBINE:    u16 = 10_801;
pub const SYM_EOL:        u16 = 10_803;
pub const SYM_FIELD_SEP:  u16 = 10_804;
pub const SYM_META:       u16 = 10_805;
pub const SYM_SEVERITY:   u16 = 10_806;
pub const SYM_UNIQUE_REF: u16 = 10_807;

struct Inner {
    word_to_id: RwLock<HashMap<String, u16>>,
    id_to_word: RwLock<HashMap<u16, String>>,
    next_id:    AtomicU16,
}

/// Flat, thread-safe dictionary.
/// One number → one value. That's it.
/// No type checking. No range logic. Just look up the number, get the word.
#[derive(Clone)]
pub struct Dictionary(Arc<Inner>);

impl Dictionary {
    pub fn new() -> Self {
        let mut w2i: HashMap<String, u16> = HashMap::new();
        let mut i2w: HashMap<u16, String> = HashMap::new();

        let mut seed = |word: &str, id: u16| {
            w2i.insert(word.to_string(), id);
            i2w.insert(id, word.to_string());
        };

        // Symbols
        seed("_",  SYM_SPACE);
        seed(":",  SYM_COMBINE);
        seed(".",  SYM_EOL);
        seed("|",  SYM_FIELD_SEP);
        seed("@",  SYM_META);
        seed("#",  SYM_SEVERITY);
        seed("~",  SYM_UNIQUE_REF);

        // Affixes
        let affixes: &[(&str, u16)] = &[
            ("ed",    AFFIX_START),
            ("ing",   AFFIX_START + 1),
            ("ment",  AFFIX_START + 2),
            ("ion",   AFFIX_START + 3),
            ("ure",   AFFIX_START + 4),
            ("ness",  AFFIX_START + 5),
            ("ly",    AFFIX_START + 6),
            ("er",    AFFIX_START + 7),
            ("tion",  AFFIX_START + 8),
            ("ity",   AFFIX_START + 9),
            ("ive",   AFFIX_START + 10),
            ("ous",   AFFIX_START + 11),
            ("able",  AFFIX_START + 12),
            ("al",    AFFIX_START + 13),
            ("ice",   AFFIX_START + 14),
            ("s",     AFFIX_START + 15),
            ("es",    AFFIX_START + 16),
            ("un",    AFFIX_START + 50),
            ("re",    AFFIX_START + 51),
            ("dis",   AFFIX_START + 52),
        ];
        for &(w, id) in affixes { seed(w, id); }

        // Stopwords
        let stops: &[(&str, u16)] = &[
            ("the",  STOP_START),
            ("and",  STOP_START + 1),
            ("for",  STOP_START + 2),
            ("with", STOP_START + 3),
            ("at",   STOP_START + 4),
            ("in",   STOP_START + 5),
            ("to",   STOP_START + 6),
            ("of",   STOP_START + 7),
            ("is",   STOP_START + 8),
            ("by",   STOP_START + 9),
            ("not",  STOP_START + 10),
            ("or",   STOP_START + 11),
            ("a",    STOP_START + 12),
        ];
        for &(w, id) in stops { seed(w, id); }

        // Common log roots
        let roots: &[(&str, u16)] = &[
            ("error",    ROOT_START),
            ("warn",     ROOT_START + 1),
            ("info",     ROOT_START + 2),
            ("debug",    ROOT_START + 3),
            ("fail",     ROOT_START + 4),
            ("success",  ROOT_START + 5),
            ("connect",  ROOT_START + 6),
            ("timeout",  ROOT_START + 7),
            ("request",  ROOT_START + 8),
            ("respons",  ROOT_START + 9),
            ("pay",      ROOT_START + 10),
            ("serv",     ROOT_START + 11),
            ("auth",     ROOT_START + 12),
            ("user",     ROOT_START + 13),
            ("order",    ROOT_START + 14),
            ("databas",  ROOT_START + 15),
            ("network",  ROOT_START + 16),
            ("server",   ROOT_START + 17),
            ("client",   ROOT_START + 18),
            ("start",    ROOT_START + 19),
            ("stop",     ROOT_START + 20),
            ("read",     ROOT_START + 21),
            ("write",    ROOT_START + 22),
            ("send",     ROOT_START + 23),
            ("receiv",   ROOT_START + 24),
            ("process",  ROOT_START + 25),
            ("creat",    ROOT_START + 26),
            ("delet",    ROOT_START + 27),
            ("updat",    ROOT_START + 28),
            ("cach",     ROOT_START + 29),
            ("session",  ROOT_START + 30),
            ("token",    ROOT_START + 31),
            ("valid",    ROOT_START + 32),
            ("retry",    ROOT_START + 33),
            ("health",   ROOT_START + 34),
            ("charg",    ROOT_START + 35),
            ("initi",    ROOT_START + 36),
            ("miss",     ROOT_START + 37),
            ("queri",    ROOT_START + 38),
        ];
        for &(w, id) in roots { seed(w, id); }

        Dictionary(Arc::new(Inner {
            word_to_id: RwLock::new(w2i),
            id_to_word: RwLock::new(i2w),
            next_id:    AtomicU16::new(DYNAMIC_START),
        }))
    }

    /// Return existing id or insert new word and return its id.
    /// Lock-free on hot path (existing words).
    pub fn get_or_insert(&self, word: &str) -> u16 {
        {
            let r = self.0.word_to_id.read().unwrap();
            if let Some(&id) = r.get(word) { return id; }
        }
        let mut w = self.0.word_to_id.write().unwrap();
        if let Some(&id) = w.get(word) { return id; }
        let id = self.0.next_id.fetch_add(1, Ordering::SeqCst);
        w.insert(word.to_string(), id);
        drop(w);
        self.0.id_to_word.write().unwrap().insert(id, word.to_string());
        id
    }

    /// Look up word by id — O(1)
    pub fn lookup(&self, id: u16) -> Option<String> {
        self.0.id_to_word.read().unwrap().get(&id).cloned()
    }

    pub fn get(&self, word: &str) -> Option<u16> {
        self.0.word_to_id.read().unwrap().get(word).copied()
    }

    pub fn len(&self) -> usize {
        self.0.word_to_id.read().unwrap().len()
    }
}

impl Default for Dictionary {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_returns_correct_word() {
        let d = Dictionary::new();
        let id = d.get("fail").unwrap();
        assert_eq!(d.lookup(id), Some("fail".to_string()));
    }

    #[test]
    fn dynamic_word_inserted_and_retrieved() {
        let d = Dictionary::new();
        let id = d.get_or_insert("brandnewword");
        assert!(id >= DYNAMIC_START);
        assert_eq!(d.lookup(id), Some("brandnewword".to_string()));
    }

    #[test]
    fn same_word_same_id_always() {
        let d = Dictionary::new();
        let a = d.get_or_insert("testword");
        let b = d.get_or_insert("testword");
        assert_eq!(a, b);
    }

    #[test]
    fn different_words_different_ids() {
        let d = Dictionary::new();
        let a = d.get_or_insert("alpha");
        let b = d.get_or_insert("beta");
        assert_ne!(a, b);
    }

    #[test]
    fn clone_shares_state() {
        let d1 = Dictionary::new();
        let d2 = d1.clone();
        let id = d1.get_or_insert("shared");
        assert_eq!(d2.lookup(id), Some("shared".to_string()));
    }

    #[test]
    fn pre_seeded_words_exist() {
        let d = Dictionary::new();
        assert!(d.get("fail").is_some());
        assert!(d.get("auth").is_some());
        assert!(d.get("timeout").is_some());
    }

    #[test]
    fn symbols_seeded() {
        let d = Dictionary::new();
        assert_eq!(d.get("_"), Some(SYM_SPACE));
        assert_eq!(d.get("#"), Some(SYM_SEVERITY));
    }
}
