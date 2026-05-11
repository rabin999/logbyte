use logbyte::{
    block::Block,
    dictionary::Dictionary,
    index::Index,
    ingestion::parse_entry,
    morpheme::Morpheme,
    storage::Storage,
};
use std::path::Path;
use std::thread;
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().collect();

    match args.get(1).map(|s| s.as_str()) {
        Some("dump") => {
            let file = args.get(2).map(|s| s.as_str()).unwrap_or("data/logs.lbf");
            dump(file);
        }
        Some("ingest") | None => {
            ingest();
        }
        Some(cmd) => {
            eprintln!("Unknown command: {cmd}");
            eprintln!("Usage:");
            eprintln!("  logbyte              — run demo ingestion");
            eprintln!("  logbyte dump [file]  — dump .lbf file contents");
        }
    }
}

// ── Dump ──────────────────────────────────────────────────────────────────────

fn dump(path: &str) {
    let dict     = Dictionary::new();
    let morpheme = Morpheme::new();
    let mut storage = match Storage::open(Path::new(path)) {
        Ok(s)  => s,
        Err(e) => { eprintln!("Cannot open {path}: {e}"); return; }
    };

    println!("╔══════════════════════════════════════╗");
    println!("║   LogByte Dump: {:<21}║", path);
    println!("╚══════════════════════════════════════╝\n");

    // Read blocks sequentially from start
    let header_size: u64 = 5; // magic(4) + version(1)
    let mut offset = header_size;
    let mut block_num = 0;

    loop {
        match storage.read_block_at(offset) {
            Ok(Some(block)) => {
                block_num += 1;
                let block_bytes = block.to_bytes();
                let block_size  = 4 + block_bytes.len(); // length prefix + data

                println!("── Block #{block_num} ──────────────────────────────");
                println!("  offset    : {offset:#010x}");
                println!("  size      : {} bytes", block_size);
                println!("  trace_id  : {}", block.trace_id.as_deref().unwrap_or("(standalone)"));
                println!("  severity  : {}", block.severity);
                println!("  service   : {}", block.service.as_deref().unwrap_or("(none)"));
                println!("  start     : {}", block.start_time);
                println!("  end       : {}", block.end_time);

                if !block.l2_table.is_empty() {
                    println!("  l2 table  :");
                    let mut l2_sorted: Vec<_> = block.l2_table.iter().collect();
                    l2_sorted.sort_by_key(|(_, &id)| id);
                    for (val, id) in l2_sorted {
                        println!("    id:{id:<4} → \"{val}\"");
                    }
                }

                println!("  lines     : {}", block.lines.len());
                let l2_rev = block.l2_reverse();
                for (i, line) in block.lines.iter().enumerate() {
                    let decoded = morpheme.decode_tokens(line, &dict, &l2_rev);
                    let raw_ids: Vec<String> = line.iter().map(|t| t.id().to_string()).collect();
                    println!("    line {} (raw ids): [{}]", i + 1, raw_ids.join(", "));
                    println!("    line {} (decoded) : \"{}\"", i + 1, decoded);
                }
                println!();

                offset += block_size as u64;
            }
            Ok(None) => {
                println!("── Block at {offset:#010x} failed checksum (corrupted) ──");
                break;
            }
            Err(_) => break, // end of file
        }
    }

    println!("── Summary ─────────────────────────────");
    println!("  total blocks : {block_num}");
    println!("  file         : {path}");
}

// ── Ingest demo ───────────────────────────────────────────────────────────────

fn ingest() {
    println!("╔══════════════════════════════════════╗");
    println!("║   LogByte — Log Bytecode Format      ║");
    println!("╚══════════════════════════════════════╝\n");

    let dict     = Dictionary::new();
    let morpheme = Morpheme::new();
    let path     = Path::new("data/logs.lbf");
    let mut storage = Storage::create(path).expect("cannot create storage");

    let raw_logs = [
        r#"{"severity":"error","message":"payment service failed for user_abc","id":"trace-001","service":"payment"}"#,
        r#"{"severity":"info", "message":"auth service connected successfully", "id":"trace-001","service":"auth"}"#,
        r#"{"severity":"warn", "message":"timeout connecting to database",      "id":"trace-002","service":"db"}"#,
        r#"{"severity":"error","message":"payment processing failed timeout",   "id":"trace-002","service":"payment"}"#,
        r#"{"level":"info","msg":"user session created","group_id":"trace-003","service":"auth"}"#,
        r#"{"severity":"info","message":"standalone log no trace id","service":"monitor"}"#,
    ];

    println!("── Ingesting {} entries ──\n", raw_logs.len());

    for raw in &raw_logs {
        match parse_entry(raw) {
            Err(e) => eprintln!("  ✗ {e}"),
            Ok(entry) => {
                let tokens  = morpheme.encode_message(&entry.message, &dict);
                let service = entry.extra.get("service").map(|s| s.clone());
                let mut block = Block::new(entry.id, entry.severity.clone(), service, entry.timestamp);
                block.add_line(tokens, entry.timestamp);
                let offset = storage.write_block(&block).expect("write failed");
                println!("  ✓ [{:>5}]  offset={:#06x}  trace={:?}  \"{}\"",
                    entry.severity.to_uppercase(), offset, block.trace_id, entry.message);
            }
        }
    }

    thread::sleep(Duration::from_millis(100));

    println!("\n── Queries ──\n");

    let idx_arc = storage.observer().index();
    let idx     = idx_arc.lock().unwrap();

    let errors  = idx.offsets_for_severity("error");
    let warns   = idx.offsets_for_severity("warn");
    let payment = idx.offsets_for_service("payment");
    let both    = Index::intersect(&errors, &payment);

    println!("  Q1  all ERROR     → {} block(s) at {:?}", errors.len(),  errors);
    println!("  Q2  all WARN      → {} block(s) at {:?}", warns.len(),   warns);
    println!("  Q3  payment svc   → {} block(s) at {:?}", payment.len(), payment);
    println!("  Q4  ERROR∩payment → {} block(s) at {:?}", both.len(),    both);

    drop(idx);

    println!("\n── Decoded Q4 ──\n");
    for &off in &both {
        if let Ok(Some(block)) = storage.read_block_at(off) {
            let l2_rev = block.l2_reverse();
            println!("  trace={:?}  severity={}  service={:?}",
                block.trace_id, block.severity, block.service);
            for (i, line) in block.lines.iter().enumerate() {
                println!("  line {:>2}: {}", i + 1,
                    morpheme.decode_tokens(line, &dict, &l2_rev));
            }
            println!();
        }
    }

    println!("LBF file written → {}", path.display());
    println!("\nTip: run  'cargo run -- dump data/logs.lbf'  to inspect the file");
}
