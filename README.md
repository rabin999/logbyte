# LogByte — Implementation

Rust 2021 implementation of the LBF (Log Bytecode Format) spec. One external dependency: `rust-stemmers`.

---

## How It Works — Simple Version

Every word gets a number. Store numbers instead of words.

```
Dictionary:
4     → fail
10    → pay
10002 → ment   (suffix)
10000 → ed     (suffix)

"payment failed"  →  [10, 10002, 4, 10000]

Store 4 numbers instead of 15 characters.
To read back: look up each number → reconstruct words.
```

That's the whole idea. No type bits. No ranges. Just numbers.

---

## Token

A token is just a `u16` — a number between 0 and 65,535.

```rust
Token(u16)
```

2 bytes per token. Every word, suffix, symbol, or value is one number.

---

## Dictionary

One flat table. Number → word, word → number. Both directions, O(1).

```
Pre-seeded with:
  ~40  common log roots  (fail, auth, pay, timeout...)
  ~20  suffixes          (ed, ing, ment, ion...)
  ~13  stopwords         (the, and, for...)
  ~7   symbols           (_, :, ., |, @, #, ~)

Dynamic: unknown words added automatically, assigned next id.
No duplicates — same word always gets same id.
```

---

## Block

One block = one group of related log lines.

```
traceId present  →  logs grouped, L2 table shared across all lines
traceId absent   →  standalone log, its own block

Block on disk:
  [trace_id]         optional string
  [start_time]       i64 unix ms
  [end_time]         i64 unix ms
  [severity]         string
  [service]          optional string
  [L2 table]         unique values for this block
  [log lines]        each line = list of u16 token ids
  [checksum]         Adler-32, catches corruption
```

### Why Block Exists

Without block, repeated unique values waste space:
```
line 1: ... user_8f3a92c1 ...   ← 15 bytes
line 2: ... user_8f3a92c1 ...   ← 15 bytes
line 3: ... user_8f3a92c1 ...   ← 15 bytes
                                   45 bytes total

With L2 table in block header:
L2: { user_8f3a92c1 → id:1 }   ← 15 bytes once
line 1: ... L2:1 ...            ← 2 bytes
line 2: ... L2:1 ...            ← 2 bytes
line 3: ... L2:1 ...            ← 2 bytes
                                   21 bytes total
```

### Block Size

Variable. One block per request trace. No padding, no fixed limit.

---

## Step-by-Step: Two JSON Logs Arriving

**Input:**
```json
{"severity":"error","message":"payment failed","id":"trace-001","service":"payment"}
{"severity":"error","message":"payment timeout","id":"trace-001","service":"payment"}
```

**Step 1 — Parse JSON**
```
severity = "error"
message  = "payment failed"
id       = "trace-001"      (optional, groups logs)
service  = "payment"        (extra field)
```

**Step 2 — Morpheme encode message**
```
"payment" → stemmer → root="pay", suffix="ment"
            dict.get_or_insert("pay")  → 10
            dict.get_or_insert("ment") → 10002
"failed"  → stemmer → root="fail", suffix="ed"
            dict.get_or_insert("fail") → 4
            dict.get_or_insert("ed")   → 10000

tokens = [10, 10002, 4, 10000]
```

**Step 3 — Create/find block by id**
```
id = "trace-001" → create block
block.add_line([10, 10002, 4, 10000], timestamp)
```

**Step 4 — Write to file**
```
[block_length: u32][trace_id][timestamps][L2][lines][checksum]
written at offset 0x0005
```

**Step 5 — Observer updates index**
```
severity["error"]  → [0x0005]
service["payment"] → [0x0005]
time[timestamp]    → [0x0005]
```

**Step 6 — Query "error in payment"**
```
severity["error"]  → [0x0005]
service["payment"] → [0x0005]
intersect          → [0x0005]
jump to 0x0005, read block, decode
```

**Step 7 — Decode**
```
[10, 10002, 4, 10000]
10    → "pay"
10002 → "ment"   → combine → "payment"
4     → "fail"
10000 → "ed"     → combine → "failed"

result: "payment failed" ✅
```

---

## Project Structure

```
src/
  token.rs      Token(u16) — just a number
  rle.rs        RLE numeric encoding/decoding
  dictionary.rs flat thread-safe dict (Arc<RwLock>)
  morpheme.rs   stemmer + encode/decode words
  block.rs      Block + L2 table + Adler-32 checksum
  ingestion.rs  JSON parser + field validation
  index.rs      time/severity/service indexes + intersection
  observer.rs   mpsc queue + background index builder
  storage.rs    LBF file writer/reader
  main.rs       end-to-end demo
```

---

## Running

```bash
cargo run     # demo — writes data/logs.lbf
cargo test    # 63 tests, all pass
```

---

## Test Results

```
63 tests, 0 failures

token       5  — stores id, u16 roundtrip, equality
rle         8  — encode repeats, floats, bytes roundtrip
dictionary  7  — lookup, insert, dedup, clone sharing
morpheme    7  — decompose, encode, decode, root sharing
block       7  — roundtrip with/without traceId, L2, checksum
ingestion  10  — aliases, optional id, validation, timestamps
index       9  — time range, severity, service, intersection
observer    4  — queue delivery, indexes updated
storage     5  — write/read, offsets, observer, bad magic
```
