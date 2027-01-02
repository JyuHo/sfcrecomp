//! Tampon de rembobinage : le dernier état est gardé entier, les précédents
//! sous forme de différences avec l'état suivant.

use std::collections::VecDeque;

/// Mémoire maximale des différences ; au-delà, les plus anciennes partent.
const MAX_BYTES: usize = 192 << 20;

/// Taille des blocs comparés.
const BLOCK: usize = 64;

/// Ce qu'il faut pour retrouver un état à partir du suivant.
struct Delta {
    /// Longueur de l'état à retrouver.
    len: usize,
    /// Zones différentes : position et longueur, octets dans `bytes`.
    ranges: Vec<(u32, u32)>,
    bytes: Vec<u8>,
}

impl Delta {
    fn new(old: &[u8], new: &[u8]) -> Self {
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        let mut bytes = Vec::new();
        for (i, block) in old.chunks(BLOCK).enumerate() {
            let at = i * BLOCK;
            if new.get(at..at + block.len()) == Some(block) {
                continue;
            }
            bytes.extend_from_slice(block);
            let (at, len) = (at as u32, block.len() as u32);
            match ranges.last_mut() {
                Some((start, size)) if *start + *size == at => *size += len,
                _ => ranges.push((at, len)),
            }
        }
        Self {
            len: old.len(),
            ranges,
            bytes,
        }
    }

    fn apply(&self, state: &mut Vec<u8>) {
        state.resize(self.len, 0);
        let mut from = 0;
        for &(at, len) in &self.ranges {
            let (at, len) = (at as usize, len as usize);
            state[at..at + len].copy_from_slice(&self.bytes[from..from + len]);
            from += len;
        }
    }

    fn size(&self) -> usize {
        self.bytes.len() + self.ranges.len() * size_of::<(u32, u32)>()
    }
}

#[derive(Default)]
pub(super) struct RewindBuffer {
    last: Option<(u64, Vec<u8>)>,
    older: VecDeque<(u64, Delta)>,
    bytes: usize,
}

impl RewindBuffer {
    /// Ajoute l'état de l'image `frame`, en gardant au plus `slots` états.
    pub(super) fn push(&mut self, frame: u64, state: Vec<u8>, slots: usize) {
        if let Some((old_frame, old)) = self.last.take() {
            let delta = Delta::new(&old, &state);
            self.bytes += delta.size();
            self.older.push_back((old_frame, delta));
        }
        self.last = Some((frame, state));
        while self.older.len() >= slots.max(1) || self.bytes > MAX_BYTES {
            let Some((_, delta)) = self.older.pop_front() else {
                break;
            };
            self.bytes -= delta.size();
        }
    }

    /// Retire et renvoie l'état le plus récent.
    pub(super) fn pop(&mut self) -> Option<(u64, Vec<u8>)> {
        let (frame, state) = self.last.take()?;
        if let Some((old_frame, delta)) = self.older.pop_back() {
            self.bytes -= delta.size();
            let mut old = state.clone();
            delta.apply(&mut old);
            self.last = Some((old_frame, old));
        }
        Some((frame, state))
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// États de longueur variable, dont une petite partie change.
    fn states() -> Vec<Vec<u8>> {
        let mut state = vec![7u8; 10_000];
        (0..20u32)
            .map(|i| {
                let at = (i as usize * 997) % 9_000;
                state[at..at + 40].fill(i as u8);
                state.resize(10_000 + (i as usize % 3) * 50, i as u8);
                state.clone()
            })
            .collect()
    }

    #[test]
    fn states_come_back_in_reverse_order() {
        let states = states();
        let mut buffer = RewindBuffer::default();
        for (i, state) in states.iter().enumerate() {
            buffer.push(i as u64, state.clone(), 100);
        }
        assert!(buffer.bytes < 20 * 1_000, "{}", buffer.bytes);
        for (i, state) in states.iter().enumerate().rev() {
            assert_eq!(buffer.pop(), Some((i as u64, state.clone())));
        }
        assert_eq!(buffer.pop(), None);
        assert_eq!(buffer.bytes, 0);
    }

    #[test]
    fn only_the_newest_states_are_kept() {
        let states = states();
        let mut buffer = RewindBuffer::default();
        for (i, state) in states.iter().enumerate() {
            buffer.push(i as u64, state.clone(), 5);
        }
        let frames: Vec<u64> = std::iter::from_fn(|| buffer.pop())
            .map(|(f, _)| f)
            .collect();
        assert_eq!(frames, [19, 18, 17, 16, 15]);
        // Un nouvel état après un retour en arrière reste cohérent.
        buffer.push(1, states[1].clone(), 5);
        buffer.push(2, states[4].clone(), 5);
        assert_eq!(buffer.pop(), Some((2, states[4].clone())));
        assert_eq!(buffer.pop(), Some((1, states[1].clone())));
        buffer.push(3, states[2].clone(), 5);
        buffer.clear();
        assert_eq!(buffer.pop(), None);
    }
}
