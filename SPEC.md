# LBF — Log Bytecode Format
> A morpheme-aware, searchable, binary log encoding format designed to solve the cost + speed + completeness triangle in log storage and analysis.

---

## Problem Statement

Current log analysis tools force you to pick two of three:

```
Store everything  ✅
Search fast       ✅
Low cost          ❌  ← nobody solves all three
```

### Why Existing Tools Fail

| Tool | Problem |
|---|---|
| Elasticsearch | Indexes everything → 3x storage overhead → expensive at scale |
| Splunk | Proprietary, costs grow exponentially with data volume |
| Parquet + S3 | Cheap storage but slow search → must decompress to search |
| Gzip / Zstd | Good compression but zero searchability without full decompress |
| LogFold / LogShrink | Compression only → cannot search without decompressing first |

### The Core Gap Nobody Has Filled

> Every existing tool compresses data for storage OR indexes data for search. Nobody encodes data in a way that is simultaneously compressed AND directly searchable without decompression.

---

## Solution — Log Bytecode Format (LBF)

LBF encodes log lines into a compact integer array using a morpheme-aware dictionary. The encoded form is directly searchable — no decompression required. Human-readable output is reconstructed lazily, only for the requested range of logs.

### Pipeline

```
RAW LOG LINE
"payment service failed for user_abc at 192.168.1.105"
        ↓
   MORPHEME NORMALIZATION
   "payment" → root:pay + suffix:ment
   "failed"  → root:fail + suffix:ed
   "service" → root:serv + suffix:ice
        ↓
   DICTIONARY ENCODING
   every morpheme, symbol, unique value → integer id
        ↓
   STORED AS INTEGER ARRAY
   [2:3, 3:4, 1:2, 5, ~1, 6, ~2]
   tiny, compressed, directly searchable
        ↓
   QUERY ARRIVES
   "find failed payments 2:47pm-2:48pm"
        ↓
   ENCODE QUERY (same process)
   jump to time range via index
   scan integer arrays — pure number comparison
        ↓
   LAZY DECODE (only matched lines)
   reverse dictionary lookup
   reconstruct human readable output
        ↓
OUTPUT
"payment service failed for user_abc at 192.168.1.105"
```

---

## Specification

### 1. Token Structure

A token is a single `u16` (2 bytes). Nothing more.

```
Token = u16 = one number between 0 and 65,535

"fail"    stored as → 4
"ed"      stored as → 10000
"payment" stored as → [10, 10002]  (two tokens: root + suffix)
```

No type bits. No ranges. The dictionary lookup gives you the value directly from any id.

Previous versions used 32-bit tokens with embedded type bits — this was overengineering. The id alone is sufficient because each id maps to exactly one value, always.

---

### 2. Global Dictionary Structure

One flat dictionary. Internally organized by ID range for fast range-based filtering, but stored and accessed as a single hashmap — O(1) lookup always.

```
ID RANGE        CONTENT              COUNT
─────────────────────────────────────────────────
0001 – 9999     Word roots           ~10,000
10000 – 10199   Suffixes             ~200
10200 – 10299   Prefixes             ~100
10300 – 10799   Stopwords            ~500
10800 – 10815   Symbols              16
─────────────────────────────────────────────────
TOTAL                                ~10,816 entries
```

**Total dictionary size: ~22KB**
Fits entirely in RAM on any machine.
Ships as a static file — never changes at runtime.

#### Lookup

```
ENCODE:  word  → hashmap → O(1) → integer id
DECODE:  id    → reverse hashmap → O(1) → word
```

#### Why Dictionary Is Bounded

English has a finite vocabulary (~170,000 words). After morpheme decomposition (roots + affixes), unique entries reduce to ~10,300. Dictionary cannot grow beyond this. uint16 (max 65,536) is more than sufficient.

---

### 5. L2 Table — Per-Request Unique Values

Unique values (user IDs, IPs, UUIDs, order IDs) are infinite in variety and cannot be in the global dictionary. They are stored in a per-request-group L2 table that lives at the head of each log block.

```
BLOCK HEADER
┌─────────────────────────────────────┐
│ traceId      : raw bytes            │
│ start_time   : int64 (unix ms)      │
│ end_time     : int64 (unix ms)      │
│ L2 table:                           │
│   ~0001  →  "user_8f3a92c1"         │
│   ~0002  →  "192.168.1.105"         │
│   ~0003  →  "ord_99183746251"       │
│   ~0004  →  "a3f2-bc91-4d12-..."    │
└─────────────────────────────────────┘
```

Why this works: within a single request trace, the same user ID, IP, and order ID appear across every service log. Store once in L2 header. Reference as a single integer (~0001) throughout. 

```
"user_8f3a92c1" = 15 bytes × 15 occurrences = 225 bytes raw
~0001           = 2 bytes  × 15 occurrences = 30 bytes LBF
L2 entry        = 15 bytes once

Total: 45 bytes vs 225 bytes → 80% smaller
```

---

### 6. Morpheme Normalization Rules

Before encoding, every word is decomposed into root + affixes.

```
INPUT WORD      ROOT      AFFIX(ES)     ENCODED
─────────────────────────────────────────────────────
"failed"        fail      ed            1:8001
"failing"       fail      ing           1:8002
"failure"       fail      ure           1:8003
"payment"       pay       ment          2:8004
"service"       serv      ice           3:8005
"disconnected"  connect   dis^ + ed     4:^9001:8001
"reconnecting"  connect   re^  + ing    4:^9002:8002
```

Benefits:
- Dictionary stays tiny (roots only, not every variation)
- Search on root automatically matches all variations
- "find fail" matches failed, failing, failure, fails automatically

---

### 7. Numeric Encoding — RLE Digit Pattern

Numbers are not stored raw. Repeated digits within a number are encoded as digit:count pairs. Unique digits are stored as-is. This reduces large numeric values significantly.

```
RAW NUMBER     PATTERN ANALYSIS        ENCODED
─────────────────────────────────────────────────
9984577        9×2, 8×1, 4×1, 5×1, 7×2  [9,2][8][4][5][7,2]
1000000        1×1, 0×6                  [1][0,6]
192168001      1×1,9×1,2×1,1×1,6×1,8×1  [1][9][2][1][6][8][0,2][1]
99999          9×5                        [9,5]
```

Rules:
- Digit appears once → store digit alone
- Digit appears 2+ times → store as [digit, count] pair
- Floats → split at decimal point, encode each side separately
- Timestamps → stored as raw int64 (already minimal, no pattern encoding needed)

```
"response_time: 3.14159"
→ integer part:  3        → [3]
→ decimal part:  14159    → [1][4][1][5][9]  (no repeats)
→ stored as:     [3].[1][4][1][5][9]

"order_total: 99183746251.50"
→ integer part:  99183746251  → [9,2][1][8][3][7][4][6][2][5][1]
→ decimal part:  50           → [5][0]
→ stored as:     [9,2][1][8][3][7][4][6][2][5][1].[5][0]
```

---

### 8. Log Line Encoding Format

```
Every encoded log line:

[@timestamp][#severity][field|value]...[field|value][.]

Example raw:
"2026-05-11 ERROR payment service failed for user_abc"

Encoded:
@ 1715000000        → timestamp as raw int64
# 11_00000000000010 → ERROR severity (dict id)
  00_000000000000010 | 00_000000000000011  → service|payment (root ids)
  00_000000000000011 | 00_000000000000001:01_0000000000000001 → status|fail:ed
~ 10_00000000000001  → unique ref → L2[1] = "user_abc"
. 11_00000000000011  → end of line
```

Stored as flat integer array — pure numbers, no strings.

---

### 8. Block Size — Variable Per Request Trace

Every block maps to exactly one request trace. No fixed size, no padding. Block grows naturally with trace length.

```
Simple request  → 5 services  → 5 log lines  → small block
Complex request → 50 services → 50 log lines → larger block

Each block is self-contained:
→ header carries its own L2 table
→ checksum at footer validates entire block
→ blocks are independent, corruption in one does not affect others
```

---

### 9. File Format Structure

```
LBF FILE  (.lbf)
┌──────────────────────────────────────────┐
│ MAGIC BYTES    "LBF1"        4 bytes     │  file identifier + version
│ VERSION        uint8         1 byte      │
│ DICT OFFSET    uint32        4 bytes     │  byte offset to dictionary
├──────────────────────────────────────────┤
│ BLOCK 1  (one request/trace group)       │
│   header  (traceId, times, L2 table)     │
│   log line 1  [integer array]            │
│   log line 2  [integer array]            │
│   ...                                    │
│   checksum    uint32  ← per block        │
├──────────────────────────────────────────┤
│ BLOCK 2                                  │
│ BLOCK 3                                  │
│ ...                                      │
├──────────────────────────────────────────┤
│ GLOBAL DICTIONARY                        │  static, ships with encoder
│   id → word hashmap                      │
│   word → id hashmap (for encoding)       │
└──────────────────────────────────────────┘
```

No time index embedded in file. Index is built and maintained externally by observers (see section 10).

---

### 10. Observer — Single Queue Based

One observer. One queue. Managed speed. No complexity.

```
ENCODER writes block
       ↓
emits event → QUEUE
       ↓
OBSERVER reads from queue at controlled rate
       ↓
updates indexes:
  time     → block offset
  severity → block offset
  service  → block offset
  (all updated by same single observer)
```

Queue guarantees:
```
→ events never lost if observer crashes (replay from queue)
→ observer never overwhelmed (backpressure built in)
→ encoder never blocked waiting for index update
→ managed, predictable indexing speed
```

If parallel indexing is needed at extreme scale — multiple workers can be added later reading from same queue. Out of scope for now.

---

```
### 11. Query Algorithm

```
QUERY: "find failed payments between 14:47 and 14:48"

Step 1 — Encode query
  "failed"  → normalize → fail(id:1):ed(id:8001)
  "payment" → normalize → pay(id:2):ment(id:8003)
  "14:47"   → int64 timestamp

Step 2 — Hit observer index
  Observer index → 14:47-14:48 → list of byte offsets
  No file scanning required ✅

Step 3 — Jump to each offset, scan block
  Compare integer arrays for [1:8001] and [2:8003]
  Pure integer comparison, no string matching
  No decompression required ✅

Step 4 — Collect matching blocks

Step 5 — Lazy decode matched lines only
  Reverse dictionary lookup per token
  Reconstruct morphemes → full words
  Return human readable output

Step 6 — Discard, nothing cached
```

---

### 12. Size Comparison

```
1 log line:
Raw JSON        →  ~500 bytes
Parquet         →  ~60 bytes  (columnar + compression)
Gzip            →  ~40 bytes  (but unsearchable)
LBF             →  ~15 bytes  (encoded + searchable) ✅

1 million logs/day:
Raw JSON        →  500MB/day   →  15GB/month
Parquet         →  60MB/day    →  1.8GB/month
LBF             →  15MB/day    →  450MB/month

At 1 billion logs/day:
Elasticsearch   →  ~$2000/month (storage + compute)
LBF on S3       →  ~$10/month   (storage only, no index infra)
```

---

## Problems Solved

| Problem | Status | How |
|---|---|---|
| Cost + Speed + Completeness triangle | ✅ Solved | Encoded form is searchable directly — no index needed |
| Storage bloat | ✅ Solved | Morpheme encoding → 3.5x smaller than JSON |
| Slow search on compressed data | ✅ Solved | Search on integers, never decompress to search |
| Repeated unique values | ✅ Solved | L2 per-group table, referenced by integer |
| Dictionary growth | ✅ Solved | English morphemes are finite ~10,300 entries |
| Classification complexity | ✅ Solved | Single flat dict, type embedded in ID bits |
| Range queries | ✅ Solved | Observer pattern builds offset index per block automatically |
| Time index granularity | ✅ Solved | Observer per block — no fixed granularity needed |
| Dictionary deduplication | ✅ Solved | Hashmap guarantees uniqueness, lock only on new words |
| Numeric bloat | ✅ Solved | RLE digit pattern encoding on all numeric values |
| Block size decision | ✅ Solved | Variable, one block per request trace, self-contained |
| Checksum | ✅ Solved | uint32 per block footer, corrupt block discarded in isolation |
| Lazy output | ✅ Solved | Decode only requested range, never full file |

---

## Ingestion Protocol

Clients send logs to LBF as JSON. LBF receives, processes, encodes, and stores everything internally. Client does zero encoding work.

### Required Fields

```json
{
  "severity": "ERROR",
  "message":  "payment service failed for user_abc",
  "id":       "trace-abc-123"
}
```

| Field | Aliases | Type | Required | Description |
|---|---|---|---|---|
| `severity` | `level`, `log_type` | string | ✅ Yes | INFO, WARN, ERROR, DEBUG |
| `message` | `msg` | string | ✅ Yes | the log content |
| `id` | `trace_id`, `group_id` | string | ✅ Yes | groups related logs into one block. unique per request. if log is standalone, generate a uuid |

### Optional Fields

Any additional key-value pairs are accepted and encoded:

```json
{
  "severity":  "ERROR",
  "message":   "payment service failed for user_abc",
  "id":        "trace-abc-123",
  "service":   "payment",
  "host":      "192.168.1.105",
  "duration":  3014,
  "order_id":  "ord_99183746251"
}
```

All optional fields are encoded using the same morpheme + RLE pipeline. Keys go through dictionary encoding. Values are encoded as word, numeric, or L2 unique reference depending on type.

### Rules

```
severity    → must be one of: INFO, WARN, ERROR, DEBUG
              anything else rejected at ingestion

message     → free text, any length
              LBF morpheme encodes internally

id          → string, any format
              logs sharing same id → grouped into one block
              logs with unique id  → standalone single-line block
              LBF handles grouping automatically

timestamp   → if not provided, LBF assigns server receive time
              if provided, must be unix milliseconds (int64)

extra fields→ fully dynamic, any key any value
              unknown keys auto added to dictionary
              unknown values encoded or L2 referenced automatically
```

### What LBF Does Internally After Receiving

```
1. Validate required fields present
2. Assign server timestamp if not provided
3. Morpheme normalize all string values
4. RLE encode all numeric values
5. Resolve id → find existing block or create new block
6. Encode full line as integer array
7. Append to block
8. Emit event to observer queue
9. Observer updates indexes
```

Client sends JSON. Gets back nothing except acknowledgement. All complexity is internal.

---

## Problems Out of Scope (Not Tech Problems)

| Problem | Reason Excluded |
|---|---|
| Unstructured log formats | Requires developer discipline — people problem |
| Cross-service traceId consistency | Requires developer instrumentation — people problem |
| Multilingual logs | 99% of logs are English — negligible in practice |

---

## What Makes LBF Novel

Existing tools either compress OR index. LBF does both simultaneously by making the encoded form itself the searchable unit.

```
Existing approach:
raw text → compress (store) → decompress → search → compress

LBF approach:
raw text → encode → store encoded → search encoded → decode only result
```

No prior tool applies morpheme-level encoding to log storage with direct searchability. Closest academic work (LogFold, LogShrink) achieves compression but not searchability on encoded form.

---

## Build Phases

```
Phase 1  Dictionary Builder
         Extract English morphemes
         Assign typed IDs
         Build encode/decode hashmaps
         Ship as static ~22KB file

Phase 2  Encoder
         Morpheme normalizer (stemmer)
         RLE numeric encoder
         Token generator
         L2 table builder
         Binary block writer
         Outbox event emitter (per block written)

Phase 3  Observer (code, not separate system)
         Reads from outbox queue
         Updates time index
         Updates severity index
         Updates service index
         Handles dictionary deduplication
         On restart → replays from queue → catches up

Phase 4  Query Engine
         Query encoder (same morpheme pipeline)
         Index lookup per condition
         Common offset intersection
         Block jumper
         Integer array scanner
         Result collector

Phase 5  Decoder
         Reverse hashmap lookup
         RLE numeric decoder
         Morpheme reconstructor
         Human readable output
```

---

## Resolved Design Decisions

| Question | Decision |
|---|---|
| Block size | Variable — one block per request trace |
| Numeric encoding | RLE digit pattern — repeated digits as digit:count pairs |
| Time index | Single observer with queue — event driven, per block |
| Dictionary deduplication | Single hashmap, lock-free reads, write lock only on new words |
| Unknown words | Dynamic addition — auto assign next id, return existing if found |
| Checksum | Per block footer — uint32, corrupt block discarded in isolation |
| Observer | Not a separate system — just code, outbox pattern for queue reliability |
| Observer crash recovery | Queue is the recovery — restarts read from queue and catch up |
| Client ingestion | JSON with required fields — LBF handles all encoding internally |
| TraceId | Optional — present means grouped block, absent means standalone block |
| L2 compression | Same encoding rules — morpheme + RLE applied to L2 values too |
| Log type | Covered by severity field — INFO, WARN, ERROR, DEBUG |
| Multi-field query intersection | Indexes pre-built per field — find common offsets, jump, decode, return |

---

*LBF is an original format specification. Not yet implemented.*

*LBF is an original format specification. Not yet implemented.*
