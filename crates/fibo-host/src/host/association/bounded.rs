//! Bounded FIFO set and map for long-lived association caches.
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;

pub(super) const MAX_ENTRIES: usize = 4096;

pub(super) struct BoundedSet<T> {
    set: HashSet<T>,
    order: VecDeque<T>,
    cap: usize,
}

impl<T> Default for BoundedSet<T> {
    fn default() -> Self {
        Self::with_cap(MAX_ENTRIES)
    }
}

impl<T> BoundedSet<T> {
    pub(super) fn with_cap(cap: usize) -> Self {
        Self {
            set: HashSet::new(),
            order: VecDeque::new(),
            cap: cap.max(1),
        }
    }
}

impl<T: Eq + Hash + Clone> BoundedSet<T> {
    pub(super) fn contains(&self, value: &T) -> bool {
        self.set.contains(value)
    }

    pub(super) fn insert(&mut self, value: T) -> bool {
        if !self.set.insert(value.clone()) {
            return false;
        }
        self.order.push_back(value);
        while self.set.len() > self.cap {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            } else {
                break;
            }
        }
        true
    }
}

pub(super) struct BoundedMap<K, V> {
    map: HashMap<K, V>,
    order: VecDeque<K>,
    cap: usize,
}

impl<K, V> Default for BoundedMap<K, V> {
    fn default() -> Self {
        Self::with_cap(MAX_ENTRIES)
    }
}

impl<K, V> BoundedMap<K, V> {
    pub(super) fn with_cap(cap: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            cap: cap.max(1),
        }
    }
}

impl<K: Eq + Hash + Clone, V: Default> BoundedMap<K, V> {
    pub(super) fn entry_or_default(&mut self, key: K) -> &mut V {
        if !self.map.contains_key(&key) {
            while self.map.len() >= self.cap {
                if let Some(old) = self.order.pop_front() {
                    self.map.remove(&old);
                } else {
                    break;
                }
            }
            self.order.push_back(key.clone());
            self.map.insert(key.clone(), V::default());
        }
        self.map.get_mut(&key).expect("just inserted or existed")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_set_and_map_evict_oldest_entries_at_capacity() {
        let mut set = BoundedSet::with_cap(3);
        for i in 0..5 {
            assert!(set.insert(i));
        }
        assert!(!set.contains(&0) && !set.contains(&1));
        assert!(set.contains(&2) && set.contains(&3) && set.contains(&4));
        // Duplicate insert does not evict anything.
        assert!(!set.insert(2));
        assert!(set.contains(&2) && set.contains(&3) && set.contains(&4));

        let mut map = BoundedMap::<u32, u8>::with_cap(2);
        *map.entry_or_default(1) += 1;
        *map.entry_or_default(2) += 2;
        *map.entry_or_default(1) += 1;
        assert_eq!(*map.entry_or_default(1), 2);
        *map.entry_or_default(3) += 3;
        assert_eq!(map.map.len(), 2);
        assert!(!map.map.contains_key(&1));
        assert_eq!(map.map.get(&2), Some(&2));
        assert_eq!(map.map.get(&3), Some(&3));
    }
}
