/// A single RLE run: (character, count)
/// e.g. '9' repeated 2 times → ('9', 2)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run(pub char, pub u8);

/// Encode a numeric string using RLE
/// "9984577" → [('9',2), ('8',1), ('4',1), ('5',1), ('7',2)]
pub fn encode(s: &str) -> Vec<Run> {
    let mut runs = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let mut count = 1u8;
        while i + (count as usize) < chars.len() && chars[i + (count as usize)] == c {
            count += 1;
            if count == u8::MAX { break; } // guard overflow
        }
        runs.push(Run(c, count));
        i += count as usize;
    }
    runs
}

/// Decode RLE back to original string
pub fn decode(runs: &[Run]) -> String {
    runs.iter()
        .flat_map(|Run(c, n)| std::iter::repeat(*c).take(*n as usize))
        .collect()
}

/// Encode a number that may include a decimal point
/// "99183746251.50" → encode integer + encode decimal separately
pub fn encode_number(s: &str) -> (Vec<Run>, Option<Vec<Run>>) {
    if let Some(dot) = s.find('.') {
        let integer = encode(&s[..dot]);
        let decimal = encode(&s[dot + 1..]);
        (integer, Some(decimal))
    } else {
        (encode(s), None)
    }
}

/// Decode a number back from (integer_runs, decimal_runs)
pub fn decode_number(integer: &[Run], decimal: Option<&[Run]>) -> String {
    let int_str = decode(integer);
    match decimal {
        Some(d) => format!("{}.{}", int_str, decode(d)),
        None    => int_str,
    }
}

/// Serialize runs to raw bytes: each run is 2 bytes [char_as_u8, count]
pub fn runs_to_bytes(runs: &[Run]) -> Vec<u8> {
    runs.iter().flat_map(|Run(c, n)| [*c as u8, *n]).collect()
}

/// Deserialize runs from raw bytes
pub fn runs_from_bytes(bytes: &[u8]) -> Vec<Run> {
    bytes.chunks(2)
        .filter(|c| c.len() == 2)
        .map(|c| Run(c[0] as char, c[1]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_with_repeats() {
        let runs = encode("9984577");
        assert_eq!(runs, vec![Run('9', 2), Run('8', 1), Run('4', 1), Run('5', 1), Run('7', 2)]);
    }

    #[test]
    fn encode_all_same() {
        let runs = encode("99999");
        assert_eq!(runs, vec![Run('9', 5)]);
    }

    #[test]
    fn encode_no_repeats() {
        let runs = encode("12345");
        assert_eq!(runs, vec![Run('1', 1), Run('2', 1), Run('3', 1), Run('4', 1), Run('5', 1)]);
    }

    #[test]
    fn decode_roundtrip() {
        let original = "9984577";
        assert_eq!(decode(&encode(original)), original);
    }

    #[test]
    fn encode_million() {
        let runs = encode("1000000");
        assert_eq!(runs, vec![Run('1', 1), Run('0', 6)]);
        assert_eq!(decode(&runs), "1000000");
    }

    #[test]
    fn float_roundtrip() {
        let s = "99183746251.50";
        let (int_runs, dec_runs) = encode_number(s);
        let decoded = decode_number(&int_runs, dec_runs.as_deref());
        assert_eq!(decoded, s);
    }

    #[test]
    fn integer_only_roundtrip() {
        let s = "42";
        let (int_runs, dec_runs) = encode_number(s);
        assert!(dec_runs.is_none());
        assert_eq!(decode_number(&int_runs, None), s);
    }

    #[test]
    fn bytes_roundtrip() {
        let runs = encode("9984577");
        let bytes = runs_to_bytes(&runs);
        let decoded = runs_from_bytes(&bytes);
        assert_eq!(decoded, runs);
    }
}
