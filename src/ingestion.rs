use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub severity:  String,
    pub message:   String,
    pub id:        Option<String>,
    pub timestamp: i64,
    pub extra:     HashMap<String, String>,
}

#[derive(Debug)]
pub enum IngestionError {
    MissingField(&'static str),
    InvalidSeverity(String),
}

impl std::fmt::Display for IngestionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IngestionError::MissingField(s)    => write!(f, "Missing required field: {s}"),
            IngestionError::InvalidSeverity(s) => write!(f, "Invalid severity '{s}' — must be info/warn/error/debug"),
        }
    }
}

const VALID_SEVERITIES: &[&str] = &["info", "warn", "error", "debug"];

// ── Required field aliases ─────────────────────────────────────────────────────
const SEVERITY_KEYS:  &[&str] = &["severity", "level", "log_type"];
const MESSAGE_KEYS:   &[&str] = &["message", "msg"];
const ID_KEYS:        &[&str] = &["id", "trace_id", "group_id"];
const TIMESTAMP_KEYS: &[&str] = &["timestamp", "ts", "time"];
const ALL_KNOWN: &[&str] = &[
    "severity", "level", "log_type",
    "message",  "msg",
    "id",       "trace_id", "group_id",
    "timestamp","ts",       "time",
];

/// Parse a flat JSON object (no nesting required) into a LogEntry.
/// Unknown fields are collected as `extra`.
pub fn parse_entry(json: &str) -> Result<LogEntry, IngestionError> {
    let pairs = extract_all_pairs(json);

    let severity = find_first(&pairs, SEVERITY_KEYS)
        .ok_or(IngestionError::MissingField("severity / level / log_type"))?;

    let message = find_first(&pairs, MESSAGE_KEYS)
        .ok_or(IngestionError::MissingField("message / msg"))?;

    let id = find_first(&pairs, ID_KEYS);

    let severity_lower = severity.to_lowercase();
    if !VALID_SEVERITIES.contains(&severity_lower.as_str()) {
        return Err(IngestionError::InvalidSeverity(severity));
    }

    let timestamp = find_first(&pairs, TIMESTAMP_KEYS)
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or_else(now_ms);

    // Collect all unknown fields as extra
    let extra: HashMap<String, String> = pairs
        .iter()
        .filter(|(k, _)| !ALL_KNOWN.contains(&k.as_str()))
        .cloned()
        .collect();

    Ok(LogEntry { severity: severity_lower, message, id, timestamp, extra })
}

// ── Helpers ────────────────────────────────────────────────────────────────────

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn find_first(pairs: &[(String, String)], keys: &[&str]) -> Option<String> {
    for (k, v) in pairs {
        if keys.contains(&k.as_str()) {
            return Some(v.clone());
        }
    }
    None
}

/// Very simple flat-JSON pair extractor.
/// Handles string values and bare numeric / boolean values.
/// Does NOT support nested objects or arrays.
fn extract_all_pairs(json: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let bytes = json.as_bytes();
    let len   = bytes.len();
    let mut i = 0;

    while i < len {
        // Find opening quote of key
        while i < len && bytes[i] != b'"' { i += 1; }
        if i >= len { break; }
        i += 1; // skip "

        // Read key
        let key_start = i;
        while i < len && bytes[i] != b'"' { i += 1; }
        let key = std::str::from_utf8(&bytes[key_start..i]).unwrap_or("").to_string();
        i += 1; // skip closing "

        // Find colon
        while i < len && bytes[i] != b':' { i += 1; }
        i += 1; // skip :

        // Skip whitespace
        while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') { i += 1; }

        if i >= len { break; }

        let value = if bytes[i] == b'"' {
            // String value
            i += 1;
            let val_start = i;
            while i < len && bytes[i] != b'"' {
                if bytes[i] == b'\\' { i += 1; } // skip escape
                i += 1;
            }
            let v = std::str::from_utf8(&bytes[val_start..i]).unwrap_or("").to_string();
            i += 1; // skip closing "
            v
        } else {
            // Numeric / bool / null value
            let val_start = i;
            while i < len && bytes[i] != b',' && bytes[i] != b'}' && bytes[i] != b'\n' {
                i += 1;
            }
            std::str::from_utf8(&bytes[val_start..i])
                .unwrap_or("")
                .trim()
                .to_string()
        };

        if !key.is_empty() {
            pairs.push((key, value));
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_minimal_required_fields() {
        let json = r#"{"severity":"error","message":"payment failed","id":"trace-001"}"#;
        let entry = parse_entry(json).unwrap();
        assert_eq!(entry.severity, "error");
        assert_eq!(entry.message,  "payment failed");
        assert_eq!(entry.id, Some("trace-001".to_string()));
    }

    #[test]
    fn accepts_level_alias() {
        let json = r#"{"level":"warn","msg":"disk low","id":"t-002"}"#;
        let entry = parse_entry(json).unwrap();
        assert_eq!(entry.severity, "warn");
        assert_eq!(entry.message,  "disk low");
    }

    #[test]
    fn accepts_group_id_alias() {
        let json = r#"{"severity":"info","message":"ok","group_id":"g-123"}"#;
        let entry = parse_entry(json).unwrap();
        assert_eq!(entry.id, Some("g-123".to_string()));
    }

    #[test]
    fn extra_fields_collected() {
        let json = r#"{"severity":"info","message":"ok","id":"t","service":"payment","host":"10.0.0.1"}"#;
        let entry = parse_entry(json).unwrap();
        assert_eq!(entry.extra.get("service"), Some(&"payment".to_string()));
        assert_eq!(entry.extra.get("host"),    Some(&"10.0.0.1".to_string()));
    }

    #[test]
    fn missing_severity_errors() {
        let json = r#"{"message":"ok","id":"t"}"#;
        assert!(parse_entry(json).is_err());
    }

    #[test]
    fn missing_message_errors() {
        let json = r#"{"severity":"info","id":"t"}"#;
        assert!(parse_entry(json).is_err());
    }

    #[test]
    fn standalone_log_has_no_id() {
        let json = r#"{"severity":"info","message":"ok"}"#;
        assert!(parse_entry(json).unwrap().id.is_none());
    }

    #[test]
    fn invalid_severity_errors() {
        let json = r#"{"severity":"critical","message":"ok","id":"t"}"#;
        assert!(parse_entry(json).is_err());
    }

    #[test]
    fn severity_case_insensitive() {
        let json = r#"{"severity":"ERROR","message":"fail","id":"t"}"#;
        let entry = parse_entry(json).unwrap();
        assert_eq!(entry.severity, "error");
    }

    #[test]
    fn timestamp_parsed_when_present() {
        let json = r#"{"severity":"info","message":"ok","id":"t","timestamp":1715000000000}"#;
        let entry = parse_entry(json).unwrap();
        assert_eq!(entry.timestamp, 1_715_000_000_000);
    }

    #[test]
    fn timestamp_defaults_when_absent() {
        let json = r#"{"severity":"info","message":"ok","id":"t"}"#;
        let entry = parse_entry(json).unwrap();
        assert!(entry.timestamp > 0);
    }
}
