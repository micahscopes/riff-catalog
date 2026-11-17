//! Longest common subsequence of two token slices.
//!
//! Tokens are compared with `Eq`; `Hash` is needed for the patience anchors used
//! when a table would be too large. Nothing here recurses.

use std::collections::HashMap;
use std::hash::Hash;

/// The most cells the exact table may have. Larger problems use patience
/// anchors.
pub const TABLE_LIMIT: usize = 1 << 22;

/// A common subsequence of two token slices, and whether it is complete.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lcs {
    /// Pairs `(i, j)`, increasing in both, with `a[i] == b[j]`.
    pub pairs: Vec<(usize, usize)>,
    /// How many gaps were above the table limit with no anchor in them, so that
    /// nothing is paired there although more tokens may be common. Zero when the
    /// result is a longest common subsequence.
    pub gave_up_gaps: u32,
}

/// A common subsequence of `a` and `b`; a longest one unless `gave_up_gaps`
/// is not zero.
///
/// The common prefix and suffix are paired first. The middle is solved exactly
/// when `len(a) * len(b)` is at most [`TABLE_LIMIT`]: the table is walked back
/// from the end, and on a tie the left element is dropped. Above the limit, the
/// tokens that occur exactly once on each side are anchors, the longest
/// increasing run of them is kept, and the gaps between anchors follow the same
/// rule. A gap above the limit with no anchor yields no pairs and is counted in
/// [`Lcs::gave_up_gaps`].
pub fn lcs<T: Eq + Hash>(a: &[T], b: &[T]) -> Lcs {
    enum Work {
        Range(usize, usize, usize, usize),
        Pair(usize, usize),
    }

    let mut out = Vec::new();
    let mut gave_up_gaps = 0;
    let mut stack = vec![Work::Range(0, a.len(), 0, b.len())];
    while let Some(work) = stack.pop() {
        let (alo, ahi, blo, bhi) = match work {
            Work::Pair(i, j) => {
                out.push((i, j));
                continue;
            }
            Work::Range(alo, ahi, blo, bhi) => (alo, ahi, blo, bhi),
        };

        let mut prefix = 0;
        while alo + prefix < ahi && blo + prefix < bhi && a[alo + prefix] == b[blo + prefix] {
            out.push((alo + prefix, blo + prefix));
            prefix += 1;
        }
        let (alo, blo) = (alo + prefix, blo + prefix);
        let mut suffix = 0;
        while alo + suffix < ahi && blo + suffix < bhi && a[ahi - 1 - suffix] == b[bhi - 1 - suffix]
        {
            suffix += 1;
        }
        // The suffix pairs come after everything the middle produces, so they go
        // under it on the stack, lowest index last.
        for k in (0..suffix).rev() {
            stack.push(Work::Pair(ahi - suffix + k, bhi - suffix + k));
        }
        let (ahi, bhi) = (ahi - suffix, bhi - suffix);
        let (n, m) = (ahi - alo, bhi - blo);
        if n == 0 || m == 0 {
            continue;
        }
        if n.saturating_mul(m) <= TABLE_LIMIT {
            out.extend(
                table(&a[alo..ahi], &b[blo..bhi])
                    .into_iter()
                    .map(|(i, j)| (alo + i, blo + j)),
            );
            continue;
        }
        let anchors = patience(&a[alo..ahi], &b[blo..bhi]);
        if anchors.is_empty() {
            gave_up_gaps += 1;
            continue;
        }
        let (mut ai, mut bj) = (alo, blo);
        let mut pieces = Vec::with_capacity(anchors.len() * 2 + 1);
        for (i, j) in anchors {
            let (i, j) = (alo + i, blo + j);
            pieces.push(Work::Range(ai, i, bj, j));
            pieces.push(Work::Pair(i, j));
            (ai, bj) = (i + 1, j + 1);
        }
        pieces.push(Work::Range(ai, ahi, bj, bhi));
        stack.extend(pieces.into_iter().rev());
    }
    Lcs {
        pairs: out,
        gave_up_gaps,
    }
}

/// The exact answer by a direction table, for slices whose product of lengths
/// is small.
fn table<T: Eq>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    const DIAGONAL: u8 = 0;
    const DROP_LEFT: u8 = 1;
    const DROP_RIGHT: u8 = 2;

    let (n, m) = (a.len(), b.len());
    let mut direction = vec![DIAGONAL; n * m];
    let mut previous = vec![0u32; m + 1];
    let mut current = vec![0u32; m + 1];
    for i in 1..=n {
        current[0] = 0;
        for j in 1..=m {
            let cell = (i - 1) * m + (j - 1);
            if a[i - 1] == b[j - 1] {
                current[j] = previous[j - 1] + 1;
                direction[cell] = DIAGONAL;
            } else if previous[j] >= current[j - 1] {
                current[j] = previous[j];
                direction[cell] = DROP_LEFT;
            } else {
                current[j] = current[j - 1];
                direction[cell] = DROP_RIGHT;
            }
        }
        std::mem::swap(&mut previous, &mut current);
    }
    let mut pairs = Vec::with_capacity(previous[m] as usize);
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        match direction[(i - 1) * m + (j - 1)] {
            DIAGONAL => {
                pairs.push((i - 1, j - 1));
                i -= 1;
                j -= 1;
            }
            DROP_LEFT => i -= 1,
            _ => j -= 1,
        }
    }
    pairs.reverse();
    pairs
}

/// The longest increasing run of tokens that occur exactly once on each side,
/// as pairs of indices.
fn patience<T: Eq + Hash>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    // Per token: occurrences in `a`, occurrences in `b`, and the index in `b`.
    let mut seen: HashMap<&T, (u32, u32, usize)> = HashMap::new();
    for token in a {
        seen.entry(token).or_insert((0, 0, 0)).0 += 1;
    }
    for (j, token) in b.iter().enumerate() {
        if let Some(entry) = seen.get_mut(token) {
            entry.1 += 1;
            entry.2 = j;
        }
    }
    let candidates: Vec<(usize, usize)> = a
        .iter()
        .enumerate()
        .filter_map(|(i, token)| {
            let &(in_a, in_b, j) = seen.get(token)?;
            (in_a == 1 && in_b == 1).then_some((i, j))
        })
        .collect();

    // Longest strictly increasing subsequence of the `b` indices, by patience
    // sorting with back pointers.
    let mut tails: Vec<usize> = Vec::new();
    let mut back: Vec<Option<usize>> = vec![None; candidates.len()];
    for (k, &(_, j)) in candidates.iter().enumerate() {
        let at = tails.partition_point(|&t| candidates[t].1 < j);
        back[k] = at.checked_sub(1).map(|p| tails[p]);
        if at == tails.len() {
            tails.push(k);
        } else {
            tails[at] = k;
        }
    }
    let mut chain = Vec::with_capacity(tails.len());
    let mut at = tails.last().copied();
    while let Some(k) = at {
        chain.push(candidates[k]);
        at = back[k];
    }
    chain.reverse();
    chain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_common_subsequence<T: Eq>(a: &[T], b: &[T], pairs: &[(usize, usize)]) -> bool {
        pairs.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1)
            && pairs.iter().all(|&(i, j)| a[i] == b[j])
    }

    /// Length of the longest common subsequence by the textbook recurrence.
    fn exact_length<T: Eq>(a: &[T], b: &[T]) -> usize {
        let mut row = vec![0usize; b.len() + 1];
        for x in a {
            let mut diagonal = 0;
            for (j, y) in b.iter().enumerate() {
                let up = row[j + 1];
                row[j + 1] = if x == y { diagonal + 1 } else { up.max(row[j]) };
                diagonal = up;
            }
        }
        row[b.len()]
    }

    #[test]
    fn a_swap_keeps_the_first_element_of_the_left_side() {
        assert_eq!(lcs(&['A', 'B'], &['B', 'A']).pairs, [(0, 1)]);
    }

    #[test]
    fn repeated_tokens_pair_around_an_insertion() {
        assert_eq!(lcs(&['A', 'A'], &['A', 'X', 'A']).pairs, [(0, 0), (1, 2)]);
    }

    #[test]
    fn empty_and_disjoint_inputs_have_no_pairs() {
        let none: [char; 0] = [];
        assert!(lcs(&none, &['A']).pairs.is_empty());
        assert!(lcs(&['A'], &none).pairs.is_empty());
        assert!(lcs(&['A', 'B'], &['C', 'D']).pairs.is_empty());
    }

    #[test]
    fn equal_inputs_pair_in_order() {
        assert_eq!(lcs(&[1, 2, 3], &[1, 2, 3]).pairs, [(0, 0), (1, 1), (2, 2)]);
    }

    #[test]
    fn the_prefix_is_paired_before_a_later_repeat() {
        assert_eq!(lcs(&['A', 'A'], &['A']).pairs, [(0, 0)]);
    }

    #[test]
    fn small_inputs_have_the_exact_length() {
        // A fixed pseudo-random sequence over a small alphabet, so that tokens repeat.
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |modulus: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % modulus
        };
        for _ in 0..200 {
            let a: Vec<u64> = (0..next(30)).map(|_| next(4)).collect();
            let b: Vec<u64> = (0..next(30)).map(|_| next(4)).collect();
            let pairs = lcs(&a, &b).pairs;
            assert!(
                is_common_subsequence(&a, &b, &pairs),
                "{a:?} {b:?} {pairs:?}"
            );
            assert_eq!(pairs.len(), exact_length(&a, &b), "{a:?} {b:?} {pairs:?}");
        }
    }

    #[test]
    fn large_inputs_with_unique_tokens_use_anchors_and_stay_exact() {
        // 3,000 x 3,000 is above the table limit once the ends are trimmed.
        let a: Vec<u32> = (0..3000).collect();
        let b: Vec<u32> = (0..3000)
            .map(|i| if i % 10 == 0 { 10_000 + i } else { i })
            .collect();
        assert!(a.len() * b.len() > TABLE_LIMIT);
        let pairs = lcs(&a, &b).pairs;
        assert!(is_common_subsequence(&a, &b, &pairs));
        assert_eq!(pairs.len(), 2700);
    }

    #[test]
    fn large_inputs_with_repeats_are_solved_exactly_between_anchors() {
        // Each block of 30 starts with a token that is unique to it and goes on with
        // filler drawn from a small alphabet, in a different order on the right.
        let block = |k: u32, shift: u32| -> Vec<u32> {
            let mut tokens = vec![1_000 + k];
            tokens.extend((0..29).map(|i| (i * 7 + shift) % 5));
            tokens
        };
        let a: Vec<u32> = (0..100).flat_map(|k| block(k, 0)).collect();
        let b: Vec<u32> = (0..100).flat_map(|k| block(k, 3)).collect();
        assert_eq!((a.len(), b.len()), (3000, 3000));
        // No common prefix or suffix, and above the table limit.
        assert_ne!(a[1], b[1]);
        assert!(a.len() * b.len() > TABLE_LIMIT);
        let pairs = lcs(&a, &b).pairs;
        assert!(is_common_subsequence(&a, &b, &pairs));
        assert!(pairs.len() >= 100, "all anchors are kept: {}", pairs.len());
        // The gaps are solved exactly, so the result is the sum over the blocks.
        let per_block = exact_length(&block(0, 0)[1..], &block(0, 3)[1..]) + 1;
        assert_eq!(pairs.len(), 100 * per_block);
    }

    #[test]
    fn a_large_gap_without_anchors_gives_up_without_looping() {
        let a: Vec<u32> = (0..3000).map(|i| i % 3).collect();
        let b: Vec<u32> = (0..3000).map(|i| (i + 1) % 3).collect();
        let found = lcs(&a, &b);
        assert!(is_common_subsequence(&a, &b, &found.pairs));
        assert_eq!(found.gave_up_gaps, 1);
    }

    #[test]
    fn one_repeated_token_gives_up_when_the_ends_differ() {
        // Left: one odd token, then 2,999 copies of `1`; right: the copies, then
        // another odd token. No prefix or suffix is common, no token is unique on
        // both sides, and 3,000 x 3,000 is above the table limit.
        let a: Vec<u32> = std::iter::once(0)
            .chain(std::iter::repeat_n(1, 2999))
            .collect();
        let b: Vec<u32> = std::iter::repeat_n(1, 2999)
            .chain(std::iter::once(2))
            .collect();
        assert!(a.len() * b.len() > TABLE_LIMIT);
        let found = lcs(&a, &b);
        assert!(found.pairs.is_empty());
        assert_eq!(found.gave_up_gaps, 1);

        // The same token alone is trimmed from both ends and nothing is left to give
        // up on.
        let same = vec![1u32; 3000];
        let found = lcs(&same, &same);
        assert_eq!(found.pairs.len(), 3000);
        assert_eq!(found.gave_up_gaps, 0);
    }

    #[test]
    fn exact_results_say_nothing_was_given_up() {
        assert_eq!(lcs(&['A', 'B'], &['B', 'A']).gave_up_gaps, 0);
        let a: Vec<u32> = (0..3000).collect();
        let b: Vec<u32> = (0..3000)
            .map(|i| if i % 10 == 0 { 10_000 + i } else { i })
            .collect();
        assert_eq!(lcs(&a, &b).gave_up_gaps, 0);
    }

    #[test]
    fn each_gap_without_anchors_is_counted() {
        // One unique anchor, `11`, with a gap of repeats above the limit before it
        // and another after it. Each gap starts with a token on the left and ends
        // with a token on the right that the other side does not have.
        const REPEATS: usize = 2_099;
        let gap = |first: u32, last: u32| {
            let left: Vec<u32> = std::iter::once(first)
                .chain(std::iter::repeat_n(1, REPEATS))
                .collect();
            let right: Vec<u32> = std::iter::repeat_n(1, REPEATS)
                .chain(std::iter::once(last))
                .collect();
            (left, right)
        };
        let (mut a, mut b) = gap(100, 102);
        let (after_a, after_b) = gap(101, 103);
        const { assert!((REPEATS + 1) * (REPEATS + 1) > TABLE_LIMIT) };
        a.push(11);
        b.push(11);
        a.extend(after_a);
        b.extend(after_b);
        let found = lcs(&a, &b);
        assert!(is_common_subsequence(&a, &b, &found.pairs));
        assert_eq!(found.pairs, [(REPEATS + 1, REPEATS + 1)]);
        assert_eq!(found.gave_up_gaps, 2);
    }
}
