use std::collections::HashMap;
use crate::token::Token;

/// Adler-32 checksum — no external crate needed
pub fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

/// One block = one group of related log lines.
///
/// trace_id is OPTIONAL:
///   Some("trace-001") → logs grouped by shared trace
///   None              → standalone log, its own block
///
/// L2 table deduplicates unique values (IPs, user IDs, UUIDs)
/// that repeat across multiple lines within the same block.
/// Stored once in the header, referenced by a small u16 id in lines.
pub struct Block {
    pub trace_id:   Option<String>,
    pub start_time: i64,
    pub end_time:   i64,
    pub severity:   String,
    pub service:    Option<String>,
    /// unique value → local L2 id (block-scoped)
    pub l2_table:   HashMap<String, u16>,
    l2_next:        u16,
    pub lines:      Vec<Vec<Token>>,
}

impl Block {
    pub fn new(trace_id: Option<String>, severity: String, service: Option<String>, timestamp: i64) -> Self {
        Block {
            trace_id,
            start_time: timestamp,
            end_time:   timestamp,
            severity,
            service,
            l2_table:   HashMap::new(),
            l2_next:    1,
            lines:      Vec::new(),
        }
    }

    /// Get or create an L2 id for a unique value
    pub fn get_or_insert_l2(&mut self, value: &str) -> u16 {
        if let Some(&id) = self.l2_table.get(value) { return id; }
        let id = self.l2_next;
        self.l2_next += 1;
        self.l2_table.insert(value.to_string(), id);
        id
    }

    /// Reverse L2 table for decoding: id → value
    pub fn l2_reverse(&self) -> HashMap<u16, String> {
        self.l2_table.iter().map(|(k, &v)| (v, k.clone())).collect()
    }

    pub fn add_line(&mut self, tokens: Vec<Token>, timestamp: i64) {
        if timestamp > self.end_time { self.end_time = timestamp; }
        self.lines.push(tokens);
    }

    // ── Serialization ─────────────────────────────────────────────────────────
    // Each token stored as u16 (2 bytes) — no type bits, just the id.

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut buf: Vec<u8> = Vec::new();

        // trace_id (0 length = None)
        match &self.trace_id {
            Some(tid) => {
                let b = tid.as_bytes();
                buf.extend_from_slice(&(b.len() as u16).to_le_bytes());
                buf.extend_from_slice(b);
            }
            None => buf.extend_from_slice(&0u16.to_le_bytes()),
        }

        // timestamps
        buf.extend_from_slice(&self.start_time.to_le_bytes());
        buf.extend_from_slice(&self.end_time.to_le_bytes());

        // severity
        let sb = self.severity.as_bytes();
        buf.extend_from_slice(&(sb.len() as u16).to_le_bytes());
        buf.extend_from_slice(sb);

        // service (0 length = None)
        match &self.service {
            Some(svc) => {
                let b = svc.as_bytes();
                buf.extend_from_slice(&(b.len() as u16).to_le_bytes());
                buf.extend_from_slice(b);
            }
            None => buf.extend_from_slice(&0u16.to_le_bytes()),
        }

        // L2 table
        buf.extend_from_slice(&(self.l2_table.len() as u16).to_le_bytes());
        for (val, &id) in &self.l2_table {
            buf.extend_from_slice(&id.to_le_bytes());
            let vb = val.as_bytes();
            buf.extend_from_slice(&(vb.len() as u16).to_le_bytes());
            buf.extend_from_slice(vb);
        }

        // lines — each token is u16
        buf.extend_from_slice(&(self.lines.len() as u32).to_le_bytes());
        for line in &self.lines {
            buf.extend_from_slice(&(line.len() as u16).to_le_bytes());
            for tok in line {
                buf.extend_from_slice(&tok.to_u16().to_le_bytes());
            }
        }

        // checksum
        let cs = adler32(&buf);
        buf.extend_from_slice(&cs.to_le_bytes());
        buf
    }

    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        if data.len() < 4 { return None; }

        let payload   = &data[..data.len() - 4];
        let stored_cs = u32::from_le_bytes(data[data.len()-4..].try_into().ok()?);
        if adler32(payload) != stored_cs { return None; }

        let mut pos = 0usize;

        macro_rules! read {
            ($n:expr) => {{ let s = data.get(pos..pos+$n)?; pos += $n; s }};
        }
        macro_rules! u16 { () => { u16::from_le_bytes(read!(2).try_into().ok()?) }; }
        macro_rules! u32 { () => { u32::from_le_bytes(read!(4).try_into().ok()?) }; }
        macro_rules! i64 { () => { i64::from_le_bytes(read!(8).try_into().ok()?) }; }
        macro_rules! str_field { () => {{
            let len = u16!() as usize;
            if len == 0 { None } else {
                Some(String::from_utf8(read!(len).to_vec()).ok()?)
            }
        }}; }

        let trace_id   = str_field!();
        let start_time = i64!();
        let end_time   = i64!();

        let sev_len  = u16!() as usize;
        let severity = String::from_utf8(read!(sev_len).to_vec()).ok()?;
        let service  = str_field!();

        let l2_count = u16!() as usize;
        let mut l2_table: HashMap<String, u16> = HashMap::new();
        let mut l2_next = 1u16;
        for _ in 0..l2_count {
            let id   = u16!();
            let vlen = u16!() as usize;
            let val  = String::from_utf8(read!(vlen).to_vec()).ok()?;
            l2_table.insert(val, id);
            if id >= l2_next { l2_next = id + 1; }
        }

        let line_count = u32!() as usize;
        let mut lines: Vec<Vec<Token>> = Vec::with_capacity(line_count);
        for _ in 0..line_count {
            let tok_count = u16!() as usize;
            let mut line  = Vec::with_capacity(tok_count);
            for _ in 0..tok_count {
                line.push(Token::from_u16(u16!()));
            }
            lines.push(line);
        }

        Some(Block { trace_id, start_time, end_time, severity, service, l2_table, l2_next, lines })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Block {
        let mut b = Block::new(Some("trace-001".to_string()), "error".to_string(), Some("payment".to_string()), 1000);
        b.add_line(vec![Token::new(10), Token::new(10_002), Token::new(4), Token::new(10_000)], 1001);
        b
    }

    #[test]
    fn roundtrip_with_trace_id() {
        let b   = sample();
        let raw = b.to_bytes();
        let b2  = Block::from_bytes(&raw).unwrap();
        assert_eq!(b2.trace_id,    Some("trace-001".to_string()));
        assert_eq!(b2.severity,    "error");
        assert_eq!(b2.lines.len(), 1);
    }

    #[test]
    fn roundtrip_without_trace_id() {
        let mut b = Block::new(None, "info".to_string(), None, 500);
        b.add_line(vec![Token::new(1)], 500);
        let b2 = Block::from_bytes(&b.to_bytes()).unwrap();
        assert!(b2.trace_id.is_none());
        assert!(b2.service.is_none());
    }

    #[test]
    fn tokens_stored_as_u16() {
        let b   = sample();
        let raw = b.to_bytes();
        let b2  = Block::from_bytes(&raw).unwrap();
        assert_eq!(b2.lines[0], vec![Token::new(10), Token::new(10_002), Token::new(4), Token::new(10_000)]);
    }

    #[test]
    fn checksum_catches_corruption() {
        let b   = sample();
        let mut raw = b.to_bytes();
        if raw.len() > 5 { raw[5] ^= 0xFF; }
        assert!(Block::from_bytes(&raw).is_none());
    }

    #[test]
    fn l2_deduplication() {
        let mut b = Block::new(None, "info".to_string(), None, 0);
        let id1 = b.get_or_insert_l2("user_abc");
        let id2 = b.get_or_insert_l2("user_abc");
        assert_eq!(id1, id2);
    }

    #[test]
    fn l2_reverse_correct() {
        let mut b = Block::new(None, "info".to_string(), None, 0);
        let id  = b.get_or_insert_l2("192.168.1.1");
        let rev = b.l2_reverse();
        assert_eq!(rev[&id], "192.168.1.1");
    }

    #[test]
    fn adler32_detects_change() {
        let d1 = adler32(b"hello");
        let d2 = adler32(b"hellx");
        assert_ne!(d1, d2);
    }
}
