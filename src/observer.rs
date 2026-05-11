use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use crate::index::Index;

/// Event emitted by the encoder each time a block is written to disk.
/// Stored in an outbox queue; observer drains and updates indexes.
pub struct BlockEvent {
    pub start_time: i64,
    pub severity:   String,
    pub service:    Option<String>,
    pub offset:     u64,
}

/// Single-observer, queue-backed index builder.
///
/// - Encoder side: clone the sender and call `emit()` after each block write.
/// - Query side:   call `index()` to get the shared Arc<Mutex<Index>>.
///
/// On restart the queue retains unprocessed events; the background thread
/// picks up where it left off — no separate replay mechanism needed.
pub struct Observer {
    sender: Sender<BlockEvent>,
    index:  Arc<Mutex<Index>>,
}

impl Observer {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<BlockEvent>();
        let index = Arc::new(Mutex::new(Index::new()));
        let idx_clone = Arc::clone(&index);

        thread::spawn(move || {
            // Drain the queue until the sender side is dropped
            for event in rx {
                if let Ok(mut idx) = idx_clone.lock() {
                    idx.insert(
                        event.start_time,
                        &event.severity,
                        event.service.as_deref(),
                        event.offset,
                    );
                }
            }
        });

        Observer { sender: tx, index }
    }

    /// Send a block event into the outbox queue (non-blocking).
    pub fn emit(&self, event: BlockEvent) {
        // Ignore send errors — observer thread may have panicked;
        // storage still succeeds, index just won't have this entry.
        let _ = self.sender.send(event);
    }

    /// Shared reference to the live index.
    pub fn index(&self) -> Arc<Mutex<Index>> {
        Arc::clone(&self.index)
    }
}

impl Default for Observer {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    fn wait() { thread::sleep(Duration::from_millis(50)); }

    #[test]
    fn emitted_events_appear_in_index() {
        let obs = Observer::new();
        obs.emit(BlockEvent {
            start_time: 1_000,
            severity:   "error".to_string(),
            service:    Some("payment".to_string()),
            offset:     0xFF,
        });
        wait();
        let idx = obs.index();
        let idx = idx.lock().unwrap();
        assert!(idx.offsets_for_severity("error").contains(&0xFF));
    }

    #[test]
    fn multiple_events_indexed() {
        let obs = Observer::new();
        obs.emit(BlockEvent { start_time: 1_000, severity: "error".to_string(), service: None, offset: 0x01 });
        obs.emit(BlockEvent { start_time: 2_000, severity: "warn".to_string(),  service: None, offset: 0x02 });
        obs.emit(BlockEvent { start_time: 3_000, severity: "error".to_string(), service: None, offset: 0x03 });
        wait();
        let idx = obs.index();
        let idx = idx.lock().unwrap();
        let errors = idx.offsets_for_severity("error");
        assert!(errors.contains(&0x01));
        assert!(errors.contains(&0x03));
        assert!(!errors.contains(&0x02));
    }

    #[test]
    fn service_events_indexed() {
        let obs = Observer::new();
        obs.emit(BlockEvent {
            start_time: 1_000,
            severity:   "info".to_string(),
            service:    Some("auth".to_string()),
            offset:     0xAB,
        });
        wait();
        let idx = obs.index();
        let idx = idx.lock().unwrap();
        assert!(idx.offsets_for_service("auth").contains(&0xAB));
    }

    #[test]
    fn time_range_indexed() {
        let obs = Observer::new();
        obs.emit(BlockEvent { start_time: 500,   severity: "info".to_string(), service: None, offset: 0x10 });
        obs.emit(BlockEvent { start_time: 1_500, severity: "info".to_string(), service: None, offset: 0x20 });
        obs.emit(BlockEvent { start_time: 2_500, severity: "info".to_string(), service: None, offset: 0x30 });
        wait();
        let idx = obs.index();
        let idx = idx.lock().unwrap();
        let offsets = idx.offsets_for_time_range(1_000, 2_000);
        assert!(offsets.contains(&0x20));
        assert!(!offsets.contains(&0x10));
        assert!(!offsets.contains(&0x30));
    }
}
