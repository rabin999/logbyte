use std::fs::{File, OpenOptions};
use std::io::{Read, Write, Seek, SeekFrom};
use std::path::Path;
use crate::block::Block;
use crate::observer::{BlockEvent, Observer};

const MAGIC:       &[u8; 4] = b"LBF1";
const VERSION:     u8       = 1;
const HEADER_SIZE: u64      = 5;

pub struct Storage {
    file:         File,
    observer:     Observer,
    write_offset: u64,
}

impl Storage {
    pub fn create(path: &Path) -> std::io::Result<Self> {
        if let Some(p) = path.parent() { std::fs::create_dir_all(p)?; }
        let mut file = OpenOptions::new()
            .create(true).write(true).read(true).truncate(true)
            .open(path)?;
        file.write_all(MAGIC)?;
        file.write_all(&[VERSION])?;
        Ok(Storage { file, observer: Observer::new(), write_offset: HEADER_SIZE })
    }

    pub fn open(path: &Path) -> std::io::Result<Self> {
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        let mut magic = [0u8; 4];
        file.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Not an LBF file"));
        }
        let mut ver = [0u8; 1];
        file.read_exact(&mut ver)?;
        let offset = file.seek(SeekFrom::End(0))?;
        Ok(Storage { file, observer: Observer::new(), write_offset: offset })
    }

    /// Write block to file. Returns byte offset where block starts.
    /// Format: [block_length: u32][block_bytes...]
    pub fn write_block(&mut self, block: &Block) -> std::io::Result<u64> {
        let data   = block.to_bytes();
        let offset = self.write_offset;
        self.file.write_all(&(data.len() as u32).to_le_bytes())?;
        self.file.write_all(&data)?;
        self.write_offset += 4 + data.len() as u64;
        self.observer.emit(BlockEvent {
            start_time: block.start_time,
            severity:   block.severity.clone(),
            service:    block.service.clone(),
            offset,
        });
        Ok(offset)
    }

    pub fn read_block_at(&mut self, offset: u64) -> std::io::Result<Option<Block>> {
        self.file.seek(SeekFrom::Start(offset))?;
        let mut lb = [0u8; 4];
        self.file.read_exact(&mut lb)?;
        let len = u32::from_le_bytes(lb) as usize;
        let mut data = vec![0u8; len];
        self.file.read_exact(&mut data)?;
        Ok(Block::from_bytes(&data))
    }

    pub fn observer(&self) -> &Observer { &self.observer }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token::Token;
    use std::thread;
    use std::time::Duration;

    fn tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("lbf_storage_{name}.lbf"))
    }

    #[test]
    fn write_and_read_back() {
        let path = tmp("basic");
        let mut s = Storage::create(&path).unwrap();
        let mut b = Block::new(Some("t1".into()), "error".into(), Some("payment".into()), 1000);
        b.add_line(vec![Token::new(4), Token::new(10_000)], 1001);
        let off = s.write_block(&b).unwrap();
        let r   = s.read_block_at(off).unwrap().unwrap();
        assert_eq!(r.trace_id, Some("t1".to_string()));
        assert_eq!(r.lines.len(), 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn standalone_block_no_trace_id() {
        let path = tmp("standalone");
        let mut s = Storage::create(&path).unwrap();
        let b   = Block::new(None, "info".into(), None, 500);
        let off = s.write_block(&b).unwrap();
        let r   = s.read_block_at(off).unwrap().unwrap();
        assert!(r.trace_id.is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn two_blocks_different_offsets() {
        let path = tmp("two");
        let mut s  = Storage::create(&path).unwrap();
        let b1     = Block::new(Some("t1".into()), "info".into(),  None, 1000);
        let b2     = Block::new(Some("t2".into()), "error".into(), None, 2000);
        let off1   = s.write_block(&b1).unwrap();
        let off2   = s.write_block(&b2).unwrap();
        assert_ne!(off1, off2);
        assert_eq!(s.read_block_at(off1).unwrap().unwrap().trace_id, Some("t1".to_string()));
        assert_eq!(s.read_block_at(off2).unwrap().unwrap().trace_id, Some("t2".to_string()));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn observer_indexes_block() {
        let path = tmp("obs");
        let mut s = Storage::create(&path).unwrap();
        let b     = Block::new(None, "warn".into(), Some("auth".into()), 3000);
        s.write_block(&b).unwrap();
        thread::sleep(Duration::from_millis(60));
        let idx = s.observer().index();
        let idx = idx.lock().unwrap();
        assert!(!idx.offsets_for_severity("warn").is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn bad_magic_rejected() {
        let path = tmp("bad");
        std::fs::write(&path, b"XXXX\x01").unwrap();
        assert!(Storage::open(&path).is_err());
        let _ = std::fs::remove_file(&path);
    }
}
