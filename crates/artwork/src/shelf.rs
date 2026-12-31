use std::collections::HashMap;
use std::hash::Hash;

/// A memory budget. What was asked for the longest ago leaves first, and nothing asked for in the current frame ever
/// leaves, so a screen that needs more than the budget still shows everything.
pub struct Shelf<K, V> {
    entries: HashMap<K, Entry<V>>,
    budget: usize,
    used: usize,
    frame: u64,
}

struct Entry<V> {
    value: V,
    bytes: usize,
    asked: u64,
}

impl<K: Hash + Eq + Clone, V> Shelf<K, V> {
    pub fn new(budget: usize) -> Self {
        Self { entries: HashMap::new(), budget, used: 0, frame: 0 }
    }

    /// The value, marked as used in this frame.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        let entry = self.entries.get_mut(key)?;
        entry.asked = self.frame;
        Some(&entry.value)
    }

    /// Stores a value and returns the one it replaces.
    pub fn insert(&mut self, key: K, value: V, bytes: usize) -> Option<V> {
        self.used += bytes;
        let old = self.entries.insert(key, Entry { value, bytes, asked: self.frame })?;
        self.used -= old.bytes;
        Some(old.value)
    }

    /// What does not fit any more leaves at the end of the frame.
    pub fn set_budget(&mut self, budget: usize) {
        self.budget = budget;
    }

    /// Ends the frame and returns what has to be freed to fit the budget.
    pub fn end_frame(&mut self) -> Vec<V> {
        let frame = self.frame;
        self.frame += 1;
        if self.used <= self.budget {
            return Vec::new();
        }
        let mut oldest: Vec<(u64, K)> =
            self.entries.iter().filter(|(_, e)| e.asked < frame).map(|(k, e)| (e.asked, k.clone())).collect();
        oldest.sort_unstable_by_key(|(asked, _)| *asked);
        let mut freed = Vec::new();
        for (_, key) in oldest {
            if self.used <= self.budget {
                break;
            }
            if let Some(entry) = self.entries.remove(&key) {
                self.used -= entry.bytes;
                freed.push(entry.value);
            }
        }
        freed
    }

    pub fn used(&self) -> usize {
        self.used
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frees_the_oldest_and_keeps_the_frame() {
        let mut shelf = Shelf::new(20);
        shelf.insert(1, 'a', 10);
        shelf.end_frame();
        shelf.insert(2, 'b', 10);
        shelf.end_frame();
        assert_eq!(shelf.get(&1), Some(&'a'));
        shelf.insert(3, 'c', 10);
        assert_eq!(shelf.end_frame(), ['b'], "2 was asked for before 1");
        (4..8).for_each(|k| _ = shelf.insert(k, 'x', 10));
        assert_eq!(shelf.end_frame().len(), 2, "only what this frame did not use");
        assert_eq!(shelf.used(), 40);
    }

    #[test]
    fn replacing_counts_once() {
        let mut shelf = Shelf::new(20);
        shelf.insert(1, 'a', 10);
        assert_eq!(shelf.insert(1, 'b', 15), Some('a'));
        assert_eq!(shelf.used(), 15);
    }
}
