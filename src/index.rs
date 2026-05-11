use std::collections::{HashMap, HashSet};

/// In-memory index built by the observer from block events.
/// Maps field values → file byte offsets.
#[derive(Default)]
pub struct Index {
    /// Sorted list of (start_time_ms, file_offset) for range queries
    pub time_index:     Vec<(i64, u64)>,
    /// severity (lowercase) → file offsets
    pub severity_index: HashMap<String, Vec<u64>>,
    /// service name (lowercase) → file offsets
    pub service_index:  HashMap<String, Vec<u64>>,
}

impl Index {
    pub fn new() -> Self { Index::default() }

    /// Record a new block in all indexes.
    pub fn insert(
        &mut self,
        start_time: i64,
        severity:   &str,
        service:    Option<&str>,
        offset:     u64,
    ) {
        // Keep time_index sorted by inserting at the right position
        let pos = self.time_index.partition_point(|&(t, _)| t <= start_time);
        self.time_index.insert(pos, (start_time, offset));

        self.severity_index
            .entry(severity.to_lowercase())
            .or_default()
            .push(offset);

        if let Some(svc) = service {
            self.service_index
                .entry(svc.to_lowercase())
                .or_default()
                .push(offset);
        }
    }

    /// Return all file offsets whose block started within [from_ms, to_ms]
    pub fn offsets_for_time_range(&self, from_ms: i64, to_ms: i64) -> Vec<u64> {
        self.time_index
            .iter()
            .filter(|&&(t, _)| t >= from_ms && t <= to_ms)
            .map(|&(_, o)| o)
            .collect()
    }

    /// Return all file offsets for a given severity level
    pub fn offsets_for_severity(&self, severity: &str) -> Vec<u64> {
        self.severity_index
            .get(&severity.to_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    /// Return all file offsets for a given service
    pub fn offsets_for_service(&self, service: &str) -> Vec<u64> {
        self.service_index
            .get(&service.to_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    /// Intersect two offset lists — returns offsets present in BOTH
    pub fn intersect(a: &[u64], b: &[u64]) -> Vec<u64> {
        let set: HashSet<u64> = a.iter().copied().collect();
        b.iter().filter(|x| set.contains(x)).copied().collect()
    }

    /// Intersect an arbitrary number of offset lists
    pub fn intersect_all(lists: &[Vec<u64>]) -> Vec<u64> {
        match lists.len() {
            0 => vec![],
            1 => lists[0].clone(),
            _ => {
                let mut result = lists[0].clone();
                for list in &lists[1..] {
                    result = Self::intersect(&result, list);
                    if result.is_empty() { break; }
                }
                result
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn populated() -> Index {
        let mut idx = Index::new();
        idx.insert(1_000, "error", Some("payment"), 0x100);
        idx.insert(2_000, "warn",  Some("auth"),    0x200);
        idx.insert(3_000, "error", Some("payment"), 0x300);
        idx.insert(4_000, "info",  None,             0x400);
        idx
    }

    #[test]
    fn time_range_inclusive() {
        let idx = populated();
        let offsets = idx.offsets_for_time_range(1_000, 2_000);
        assert!(offsets.contains(&0x100));
        assert!(offsets.contains(&0x200));
        assert!(!offsets.contains(&0x300));
    }

    #[test]
    fn severity_lookup() {
        let idx = populated();
        let offsets = idx.offsets_for_severity("error");
        assert!(offsets.contains(&0x100));
        assert!(offsets.contains(&0x300));
        assert!(!offsets.contains(&0x200));
    }

    #[test]
    fn severity_case_insensitive() {
        let idx = populated();
        assert_eq!(
            idx.offsets_for_severity("ERROR"),
            idx.offsets_for_severity("error")
        );
    }

    #[test]
    fn service_lookup() {
        let idx = populated();
        let offsets = idx.offsets_for_service("payment");
        assert!(offsets.contains(&0x100));
        assert!(offsets.contains(&0x300));
        assert!(!offsets.contains(&0x200));
    }

    #[test]
    fn intersect_two_lists() {
        let a = vec![1u64, 2, 3, 4];
        let b = vec![2u64, 4, 6];
        let mut result = Index::intersect(&a, &b);
        result.sort();
        assert_eq!(result, vec![2, 4]);
    }

    #[test]
    fn intersect_no_overlap() {
        let a = vec![1u64, 2];
        let b = vec![3u64, 4];
        assert!(Index::intersect(&a, &b).is_empty());
    }

    #[test]
    fn intersect_all_three() {
        let lists = vec![
            vec![1u64, 2, 3],
            vec![2u64, 3, 4],
            vec![3u64, 4, 5],
        ];
        let result = Index::intersect_all(&lists);
        assert_eq!(result, vec![3]);
    }

    #[test]
    fn intersect_all_empty_input() {
        let result = Index::intersect_all(&[]);
        assert!(result.is_empty());
    }

    #[test]
    fn severity_error_and_time_range_intersection() {
        let idx = populated();
        let by_sev  = idx.offsets_for_severity("error");
        let by_time = idx.offsets_for_time_range(1_000, 2_000);
        let mut result = Index::intersect(&by_sev, &by_time);
        result.sort();
        assert_eq!(result, vec![0x100]);
    }
}
