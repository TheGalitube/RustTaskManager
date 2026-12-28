//! Multi-selection with the usual Ctrl/Shift behaviour, keyed by identity so that it
//! survives re-sorting and refreshes.
use egui::Modifiers;

#[derive(Clone, Debug)]
pub struct Selection<K> {
    keys: Vec<K>,
    anchor: Option<K>,
    /// Keyboard cursor.
    pub cursor: Option<K>,
}

impl<K> Default for Selection<K> {
    fn default() -> Self {
        Self { keys: Vec::new(), anchor: None, cursor: None }
    }
}

impl<K: Clone + PartialEq> Selection<K> {
    pub fn contains(&self, k: &K) -> bool {
        self.keys.contains(k)
    }
    pub fn keys(&self) -> &[K] {
        &self.keys
    }
    pub fn len(&self) -> usize {
        self.keys.len()
    }
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
    pub fn single(&self) -> Option<&K> {
        if let [k] = self.keys.as_slice() { Some(k) } else { None }
    }
    pub fn clear(&mut self) {
        self.keys.clear();
        self.anchor = None;
        self.cursor = None;
    }
    pub fn select(&mut self, k: K) {
        self.anchor = Some(k.clone());
        self.cursor = Some(k.clone());
        self.keys = vec![k];
    }
    pub fn retain(&mut self, f: impl Fn(&K) -> bool) {
        self.keys.retain(&f);
        self.anchor.take_if(|k| !f(k));
        self.cursor.take_if(|k| !f(k));
    }

    /// `rows` are the keys in display order; headings are `None`.
    pub fn click(&mut self, rows: &[Option<K>], i: usize, m: Modifiers) {
        let Some(Some(k)) = rows.get(i) else { return };
        if m.shift
            && let Some(a) = &self.anchor
            && let Some(from) = rows.iter().position(|r| r.as_ref() == Some(a))
        {
            let (lo, hi) = (from.min(i), from.max(i));
            self.keys = rows[lo..=hi].iter().flatten().cloned().collect();
            self.cursor = Some(k.clone());
        } else if m.command {
            match self.keys.iter().position(|x| x == k) {
                Some(p) => {
                    self.keys.remove(p);
                }
                None => self.keys.push(k.clone()),
            }
            self.anchor = Some(k.clone());
            self.cursor = Some(k.clone());
        } else {
            self.select(k.clone());
        }
    }

    /// Moves the cursor by `delta` selectable rows; returns the row to scroll to.
    pub fn step(&mut self, rows: &[Option<K>], delta: isize, m: Modifiers) -> Option<usize> {
        let n = rows.len() as isize;
        let cur = self.cursor.as_ref().and_then(|c| rows.iter().position(|r| r.as_ref() == Some(c)));
        let dir = if delta < 0 { -1 } else { 1 };
        let mut i = cur.map_or(if delta < 0 { n } else { -1 }, |c| c as isize);
        let mut left = delta.abs();
        let mut hit = None;
        while left > 0 {
            i += dir;
            if i < 0 || i >= n {
                break;
            }
            if rows[i as usize].is_some() {
                hit = Some(i as usize);
                left -= 1;
            }
        }
        let i = hit?;
        self.click(rows, i, Modifiers { shift: m.shift, ..Default::default() });
        Some(i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: [Option<u32>; 6] = [None, Some(1), Some(2), None, Some(3), Some(4)];
    const NONE: Modifiers = Modifiers::NONE;

    #[test]
    fn click_modes() {
        let mut s = Selection::default();
        s.click(&ROWS, 1, NONE);
        s.click(&ROWS, 5, Modifiers { shift: true, ..NONE });
        assert_eq!(s.keys(), [1, 2, 3, 4], "headings are skipped");
        s.click(&ROWS, 2, Modifiers { command: true, ..NONE });
        assert_eq!(s.keys(), [1, 3, 4]);
        s.click(&ROWS, 0, NONE);
        assert_eq!(s.len(), 3, "clicking a heading changes nothing");
        s.click(&ROWS, 4, NONE);
        assert_eq!(s.single(), Some(&3));
    }

    #[test]
    fn survives_reordering_and_exit() {
        let mut s = Selection::default();
        s.select(3);
        let reordered = [Some(4), Some(3), Some(1)];
        s.click(&reordered, 2, Modifiers { shift: true, ..NONE });
        assert_eq!(s.keys(), [3, 1]);
        s.retain(|k| *k != 3);
        assert_eq!(s.keys(), [1]);
    }

    #[test]
    fn keyboard_skips_headings_and_stops_at_edges() {
        let mut s = Selection::default();
        assert_eq!(s.step(&ROWS, 1, NONE), Some(1));
        assert_eq!(s.step(&ROWS, 2, NONE), Some(4));
        assert_eq!(s.step(&ROWS, 100, NONE), Some(5));
        assert_eq!(s.step(&ROWS, 1, NONE), None);
        assert_eq!(s.keys(), [4]);
        assert_eq!(s.step(&ROWS, -100, NONE), Some(1));
        assert_eq!(s.step(&[], 1, NONE), None);
    }
}
