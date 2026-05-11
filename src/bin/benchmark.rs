/// LogByte Benchmark
///
/// Usage:
///   cargo run --bin benchmark -- --dataset hdfs --scales 1000,100000,1000000
///   cargo run --bin benchmark -- --dataset bgl  --scales 1000,100000
///   cargo run --bin benchmark -- --dataset ssh  --scales 1000,100000
///
/// Output: terminal table + data/benchmark/results.txt
use logbyte::{block::Block, dictionary::Dictionary, morpheme::Morpheme, storage::Storage};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

// ── Metrics ───────────────────────────────────────────────────────────────────

#[derive(Debug)]
struct Metrics {
    dataset: String,
    scale: usize,
    raw_bytes: u64,
    encoded_bytes: u64,
    compression_ratio: f64,
    encode_ms: u128,
    decode_ms: u128,
    search_us: u128,
    mem_before_kb: u64,
    mem_after_kb: u64,
    mem_delta_kb: u64,
    logs_per_sec: u64,
}

impl Metrics {
    fn header() -> String {
        format!(
            "{:<10} {:>8} {:>12} {:>12} {:>8} {:>11} {:>11} {:>11} {:>12} {:>14}",
            "Dataset",
            "Scale",
            "Raw (KB)",
            "LBF (KB)",
            "Ratio",
            "Encode(ms)",
            "Decode(ms)",
            "Search(μs)",
            "Mem Δ (KB)",
            "Logs/sec"
        )
    }

    fn row(&self) -> String {
        format!(
            "{:<10} {:>8} {:>12} {:>12} {:>7.2}x {:>11} {:>11} {:>11} {:>12} {:>14}",
            self.dataset,
            fmt_num(self.scale as u64),
            fmt_num(self.raw_bytes / 1024),
            fmt_num(self.encoded_bytes / 1024),
            self.compression_ratio,
            self.encode_ms,
            self.decode_ms,
            self.search_us,
            self.mem_delta_kb,
            fmt_num(self.logs_per_sec),
        )
    }

    fn detail(&self) -> String {
        format!(
            r#"
Dataset        : {}
Scale          : {} logs
Raw size       : {} KB  ({} bytes)
LBF size       : {} KB  ({} bytes)
Compression    : {:.2}x smaller
Encode time    : {} ms  ({} logs/sec)
Decode time    : {} ms
Search time    : {} μs
Memory before  : {} KB
Memory after   : {} KB
Memory delta   : {} KB
"#,
            self.dataset,
            fmt_num(self.scale as u64),
            fmt_num(self.raw_bytes / 1024),
            fmt_num(self.raw_bytes),
            fmt_num(self.encoded_bytes / 1024),
            fmt_num(self.encoded_bytes),
            self.compression_ratio,
            self.encode_ms,
            fmt_num(self.logs_per_sec),
            self.decode_ms,
            self.search_us,
            fmt_num(self.mem_before_kb),
            fmt_num(self.mem_after_kb),
            fmt_num(self.mem_delta_kb),
        )
    }
}

// ── Log parsers ───────────────────────────────────────────────────────────────

/// A parsed log line ready for ingestion
struct LogLine {
    severity: String,
    message: String,
    id: Option<String>,
    service: Option<String>,
}

/// HDFS log format:
/// 081109 203518 148 INFO dfs.DataNode$PacketResponder: PacketResponder 1 for block blk_...
fn parse_hdfs(line: &str) -> Option<LogLine> {
    let parts: Vec<&str> = line.splitn(6, ' ').collect();
    if parts.len() < 6 {
        return None;
    }
    let severity = normalize_severity(parts[3]);
    let component = parts[4].trim_end_matches(':');
    let message = parts[5].trim().to_string();
    // Extract block id as trace group if present
    let id = message
        .split_whitespace()
        .find(|w| w.starts_with("blk_"))
        .map(|s| s.to_string());
    Some(LogLine {
        severity,
        message,
        id,
        service: Some(component.split('$').next().unwrap_or(component).to_string()),
    })
}

/// BGL log format:
/// - 1117838570 2005.06.03 R02-M1-N0-C:J12-U11 2005-06-03-15.42.50.363779 R02-M1-N0-C:J12-U11 RAS KERNEL INFO ...
fn parse_bgl(line: &str) -> Option<LogLine> {
    let parts: Vec<&str> = line.splitn(9, ' ').collect();
    if parts.len() < 9 {
        return None;
    }
    let severity = normalize_severity(parts[7]);
    let message = parts[8..].join(" ").trim().to_string();
    let node = parts[2].to_string();
    Some(LogLine {
        severity,
        message,
        id: Some(node.clone()),
        service: Some(node),
    })
}

/// OpenSSH log format:
/// Dec 10 06:55:48 LabSZ sshd[24200]: reverse mapping checking getaddrinfo for ...
fn parse_ssh(line: &str) -> Option<LogLine> {
    let parts: Vec<&str> = line.splitn(6, ' ').collect();
    if parts.len() < 6 {
        return None;
    }
    let process = parts[4].split('[').next().unwrap_or("sshd").to_string();
    let message = parts[5..].join(" ").trim().to_string();
    let severity = if message.to_lowercase().contains("fail")
        || message.to_lowercase().contains("error")
        || message.to_lowercase().contains("invalid")
    {
        "error".to_string()
    } else if message.to_lowercase().contains("warn") {
        "warn".to_string()
    } else {
        "info".to_string()
    };
    Some(LogLine {
        severity,
        message,
        id: None,
        service: Some(process),
    })
}

fn normalize_severity(s: &str) -> String {
    match s.to_uppercase().as_str() {
        "INFO" | "NOTICE" | "VERBOSE" => "info".to_string(),
        "WARN" | "WARNING" => "warn".to_string(),
        "ERROR" | "ERR" | "FATAL" | "SEVERE" | "FAILURE" => "error".to_string(),
        "DEBUG" | "TRACE" => "debug".to_string(),
        _ => "info".to_string(),
    }
}

// ── Memory ────────────────────────────────────────────────────────────────────

/// Read current RSS memory usage from /proc/self/status (Linux only).
/// Returns KB. Returns 0 on non-Linux platforms.
fn memory_kb() -> u64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|n| n.parse().ok())
        })
        .unwrap_or(0)
}

// ── Benchmark runner ──────────────────────────────────────────────────────────

fn run_benchmark(
    dataset_name: &str,
    log_file: &Path,
    parser: fn(&str) -> Option<LogLine>,
    scale: usize,
) -> Option<Metrics> {
    println!(
        "  Running {dataset_name} @ {} logs...",
        fmt_num(scale as u64)
    );

    let dict = Dictionary::new();
    let morpheme = Morpheme::new();

    // ── Load lines ────────────────────────────────────────────────────────────
    let file = fs::File::open(log_file).ok()?;
    let reader = BufReader::new(file);
    let lines: Vec<String> = reader
        .lines()
        .filter_map(|l| l.ok())
        .filter(|l| !l.trim().is_empty())
        .take(scale)
        .collect();

    if lines.len() < scale {
        eprintln!(
            "  ⚠ Only {} lines available (requested {})",
            lines.len(),
            scale
        );
    }
    let actual = lines.len();

    // ── Calculate raw size (what JSON would cost) ─────────────────────────────
    let raw_bytes: u64 = lines
        .iter()
        .filter_map(|l| parser(l))
        .map(|log| {
            format!(
                r#"{{"severity":"{}","message":"{}","id":"{}","service":"{}"}}"#,
                log.severity,
                log.message,
                log.id.as_deref().unwrap_or(""),
                log.service.as_deref().unwrap_or(""),
            )
            .len() as u64
        })
        .sum();

    // ── Encode + write ────────────────────────────────────────────────────────
    let lbf_path = PathBuf::from(format!("data/benchmark/{}_{}.lbf", dataset_name, scale));
    fs::create_dir_all(lbf_path.parent().unwrap()).ok();

    let mem_before = memory_kb();
    let encode_start = Instant::now();

    let mut storage = Storage::create(&lbf_path).ok()?;
    let mut encoded_count = 0usize;

    for line in &lines {
        if let Some(log) = parser(line) {
            let tokens = morpheme.encode_message(&log.message, &dict);
            let mut block = Block::new(log.id, log.severity, log.service, now_ms());
            block.add_line(tokens, now_ms());
            if storage.write_block(&block).is_ok() {
                encoded_count += 1;
            }
        }
    }

    let encode_ms = encode_start.elapsed().as_millis();
    let mem_after = memory_kb();
    let mem_delta = mem_after.saturating_sub(mem_before);

    // ── Encoded file size ─────────────────────────────────────────────────────
    let encoded_bytes = fs::metadata(&lbf_path).map(|m| m.len()).unwrap_or(0);

    // ── Decode benchmark ──────────────────────────────────────────────────────
    let mut storage_read = Storage::open(&lbf_path).ok()?;
    let decode_start = Instant::now();
    let mut decoded = 0usize;

    // Sample: decode first 1000 blocks
    let sample = 1000usize.min(encoded_count);
    let step = if encoded_count > sample {
        encoded_count / sample
    } else {
        1
    };
    // We need to track offsets — read sequentially
    let header: u64 = 5;
    let mut off = header;
    let mut checked = 0usize;
    loop {
        match storage_read.read_block_at(off) {
            Ok(Some(block)) => {
                let l2_rev = block.l2_reverse();
                for line in &block.lines {
                    let _ = morpheme.decode_tokens(line, &dict, &l2_rev);
                    decoded += 1;
                }
                let block_size = 4 + block.to_bytes().len() as u64;
                off += block_size;
                checked += 1;
                if checked >= sample {
                    break;
                }
            }
            _ => break,
        }
        // skip blocks for large files to keep decode benchmark fast
        if step > 1 {
            // advance by step-1 more blocks (rough skip by estimating avg block size)
            let avg_block = if off > header {
                off / checked as u64
            } else {
                100
            };
            off += avg_block * (step as u64 - 1);
        }
    }

    let decode_ms = decode_start.elapsed().as_millis();

    // ── Search benchmark ──────────────────────────────────────────────────────
    // Wait briefly for observer to finish indexing
    std::thread::sleep(std::time::Duration::from_millis(50));

    let search_start = Instant::now();
    let idx_arc = storage.observer().index();
    let idx = idx_arc.lock().unwrap();
    let errors = idx.offsets_for_severity("error");
    let _ = errors.len(); // force evaluation
    drop(idx);
    let search_us = search_start.elapsed().as_micros();

    // ── Metrics ───────────────────────────────────────────────────────────────
    let compression_ratio = if encoded_bytes > 0 {
        raw_bytes as f64 / encoded_bytes as f64
    } else {
        0.0
    };

    let logs_per_sec = if encode_ms > 0 {
        (actual as u64 * 1000) / encode_ms as u64
    } else {
        actual as u64
    };

    Some(Metrics {
        dataset: dataset_name.to_string(),
        scale: actual,
        raw_bytes,
        encoded_bytes,
        compression_ratio,
        encode_ms,
        decode_ms,
        search_us,
        mem_before_kb: mem_before,
        mem_after_kb: mem_after,
        mem_delta_kb: mem_delta,
        logs_per_sec,
    })
}

// ── Formatting ────────────────────────────────────────────────────────────────

fn fmt_num(n: u64) -> String {
    let s = n.to_string();
    let mut result = String::new();
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            result.push(',');
        }
        result.push(c);
    }
    result.chars().rev().collect()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ── Dataset config ────────────────────────────────────────────────────────────

struct Dataset {
    name: &'static str,
    path: &'static str,
    parser: fn(&str) -> Option<LogLine>,
    max: usize,
}

const DATASETS: &[Dataset] = &[
    Dataset {
        name: "hdfs",
        path: "data/benchmark/hdfs",
        parser: parse_hdfs,
        max: 11_000_000,
    },
    Dataset {
        name: "bgl",
        path: "data/benchmark/bgl",
        parser: parse_bgl,
        max: 4_700_000,
    },
    Dataset {
        name: "ssh",
        path: "data/benchmark/ssh",
        parser: parse_ssh,
        max: 655_000,
    },
];

const SCALES: &[usize] = &[1_000, 100_000, 1_000_000];

// ── Main ──────────────────────────────────────────────────────────────────────

fn main() {
    let args: Vec<String> = std::env::args().collect();

    // Parse --dataset and --scales flags
    let dataset_filter = args
        .windows(2)
        .find(|w| w[0] == "--dataset")
        .map(|w| w[1].clone());

    let scales: Vec<usize> = args
        .windows(2)
        .find(|w| w[0] == "--scales")
        .map(|w| {
            w[1].split(',')
                .filter_map(|s| s.trim().parse().ok())
                .collect()
        })
        .unwrap_or_else(|| SCALES.to_vec());

    println!("╔══════════════════════════════════════════════════════════════════════════════╗");
    println!("║   LogByte Benchmark — Loghub Datasets                                       ║");
    println!("╚══════════════════════════════════════════════════════════════════════════════╝");
    println!();

    let mut all_metrics: Vec<Metrics> = Vec::new();

    for ds in DATASETS {
        if let Some(ref filter) = dataset_filter {
            if filter != ds.name {
                continue;
            }
        }

        // Find the log file
        let log_file = find_log_file(ds.path);
        let log_file = match log_file {
            Some(f) => f,
            None => {
                eprintln!("  ✗ Dataset '{}' not found at {}", ds.name, ds.path);
                eprintln!("    Run:  bash scripts/download_logs.sh");
                continue;
            }
        };

        println!(
            "── Dataset: {} ({}) ──",
            ds.name.to_uppercase(),
            log_file.display()
        );

        for &scale in &scales {
            if scale > ds.max {
                println!(
                    "  ⚠ Scale {} exceeds dataset max {} — skipping",
                    fmt_num(scale as u64),
                    fmt_num(ds.max as u64)
                );
                continue;
            }
            if let Some(m) = run_benchmark(ds.name, &log_file, ds.parser, scale) {
                all_metrics.push(m);
            }
        }
        println!();
    }

    if all_metrics.is_empty() {
        eprintln!("No benchmarks ran. Download datasets first:");
        eprintln!("  bash scripts/download_logs.sh");
        return;
    }

    // ── Print table ───────────────────────────────────────────────────────────
    println!("── Results ─────────────────────────────────────────────────────────────────────");
    println!("{}", Metrics::header());
    println!("{}", "─".repeat(110));
    for m in &all_metrics {
        println!("{}", m.row());
    }
    println!();

    // ── Write results.txt ─────────────────────────────────────────────────────
    let results_path = "data/benchmark/results.txt";
    let mut f = fs::File::create(results_path).expect("cannot write results.txt");

    writeln!(f, "LogByte Benchmark Results").unwrap();
    writeln!(f, "Generated: {}", chrono_now()).unwrap();
    writeln!(
        f,
        "═══════════════════════════════════════════════════════════"
    )
    .unwrap();
    writeln!(f).unwrap();

    writeln!(f, "SUMMARY TABLE").unwrap();
    writeln!(f, "{}", Metrics::header()).unwrap();
    writeln!(f, "{}", "─".repeat(110)).unwrap();
    for m in &all_metrics {
        writeln!(f, "{}", m.row()).unwrap();
    }
    writeln!(f).unwrap();

    writeln!(f, "DETAILED RESULTS").unwrap();
    writeln!(
        f,
        "═══════════════════════════════════════════════════════════"
    )
    .unwrap();
    for m in &all_metrics {
        writeln!(f, "{}", m.detail()).unwrap();
        writeln!(
            f,
            "───────────────────────────────────────────────────────────"
        )
        .unwrap();
    }

    println!("Results saved → {results_path}");
}

// ── File finder ───────────────────────────────────────────────────────────────

/// Find the first .log or .txt file in a directory tree
fn find_log_file(dir: &str) -> Option<PathBuf> {
    let path = Path::new(dir);
    if !path.exists() {
        return None;
    }

    // Try common filenames first
    for name in &[
        "HDFS.log",
        "BGL.log",
        "SSH.log",
        "OpenSSH.log",
        "hdfs.log",
        "bgl.log",
        "ssh.log",
        "HDFS_v1.log",
        "messages_2k.log",
    ] {
        let p = path.join(name);
        if p.exists() {
            return Some(p);
        }
    }

    // Walk directory for any .log file
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension()
                .map(|e| e == "log" || e == "txt")
                .unwrap_or(false)
            {
                return Some(p);
            }
        }
    }
    None
}

fn chrono_now() -> String {
    // Simple timestamp without chrono crate
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("unix timestamp {secs}")
}
