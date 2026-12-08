//! The order songs play in when shuffle is on, as a list of queue indices.
//!
//! A Fisher–Yates shuffle driven by the system's cryptographic random source, so every order
//! of the queue is equally likely and nothing about it is predictable. Each song plays once
//! before any song repeats. The song you start from always plays first, and every other song
//! in the queue comes after it in random order. Songs added later line up after the ones
//! already waiting. (The same rules as the phone's.)

use crate::data::api::random_bytes;

/// A uniform random number in 0..bound (bound > 0), without modulo bias.
fn next_int(bound: u32) -> u32 {
    let zone = u32::MAX - (u32::MAX % bound);
    loop {
        let mut bytes = [0u8; 4];
        random_bytes(&mut bytes);
        let value = u32::from_le_bytes(bytes);
        if value < zone {
            return value % bound;
        }
    }
}

/// A fresh random order of [length] songs. [start_index], if in range, plays first.
pub fn create(length: usize, start_index: i32) -> Vec<i32> {
    let mut indices: Vec<i32> = (0..length as i32).collect();
    // Pin the starting song to the front, then shuffle everything after it.
    let first = if start_index >= 0 && (start_index as usize) < length {
        indices[start_index as usize] = 0;
        indices[0] = start_index;
        1
    } else {
        0
    };
    shuffle(&mut indices, first);
    indices
}

/// [order] with [count] songs added at the end of the queue (from index [from]), in random
/// order after the rest.
pub fn with_added(order: &[i32], from: i32, count: usize) -> Vec<i32> {
    let mut added: Vec<i32> = (0..count as i32).map(|i| from + i).collect();
    shuffle(&mut added, 0);
    let mut out = order.to_vec();
    out.extend(added);
    out
}

/// A random index in 0 until [size], or 0 for an empty list.
pub fn random_index(size: usize) -> i32 {
    if size > 0 { next_int(size as u32) as i32 } else { 0 }
}

/// Fisher–Yates over values[from..].
fn shuffle(values: &mut [i32], from: usize) {
    let len = values.len();
    if len < 2 {
        return;
    }
    let mut i = len - 1;
    while i > from {
        let j = from + next_int((i - from + 1) as u32) as usize;
        values.swap(i, j);
        i -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_stays_first_and_all_present() {
        for _ in 0..200 {
            let order = create(10, 7);
            assert_eq!(order[0], 7);
            let mut sorted = order.clone();
            sorted.sort();
            assert_eq!(sorted, (0..10).collect::<Vec<_>>());
        }
        let order = create(5, -1);
        let mut sorted = order.clone();
        sorted.sort();
        assert_eq!(sorted, vec![0, 1, 2, 3, 4]);
        assert!(create(0, 0).is_empty());
    }

    #[test]
    fn added_songs_come_after() {
        let order = vec![2, 0, 1];
        let more = with_added(&order, 3, 4);
        assert_eq!(&more[..3], &[2, 0, 1]);
        let mut tail = more[3..].to_vec();
        tail.sort();
        assert_eq!(tail, vec![3, 4, 5, 6]);
    }

    #[test]
    fn uniform_enough() {
        // Every song lands in every place after the first roughly equally often.
        let mut counts = [[0u32; 4]; 4];
        for _ in 0..40_000 {
            let order = create(4, -1);
            for (place, item) in order.iter().enumerate() {
                counts[place][*item as usize] += 1;
            }
        }
        for row in counts {
            for c in row {
                assert!((9_000..11_000).contains(&c), "{c}");
            }
        }
        for _ in 0..1000 {
            let r = random_index(3);
            assert!((0..3).contains(&r));
        }
        assert_eq!(random_index(0), 0);
    }
}
