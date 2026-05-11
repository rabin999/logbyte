/// A token is simply a u16 dictionary id.
/// No type bits. No range checks.
/// The dictionary lookup gives you the value directly.
///
/// Combined tokens (root + affix) are stored as consecutive ids:
///   [pay_id, ment_id] → "payment"
///   [fail_id, ed_id]  → "failed"
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token(pub u16);

impl Token {
    pub fn new(id: u16) -> Self { Token(id) }
    pub fn id(self)     -> u16  { self.0 }
    pub fn to_u16(self) -> u16  { self.0 }
    pub fn from_u16(v: u16) -> Self { Token(v) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_id_correctly() {
        let t = Token::new(42);
        assert_eq!(t.id(), 42);
    }

    #[test]
    fn u16_roundtrip() {
        let t = Token::new(9999);
        assert_eq!(Token::from_u16(t.to_u16()), t);
    }

    #[test]
    fn two_tokens_same_id_are_equal() {
        assert_eq!(Token::new(4), Token::new(4));
    }

    #[test]
    fn two_tokens_different_id_not_equal() {
        assert_ne!(Token::new(4), Token::new(5));
    }

    #[test]
    fn max_id_stored() {
        let t = Token::new(u16::MAX);
        assert_eq!(t.id(), u16::MAX);
    }
}
