//! Exact subset-sum by meet-in-the-middle, used by Stage 4 (DOCUMENTATION §7.3).
//!
//! Question: which subset of `amounts` adds up to `target`, and is it the only one?
//! Plain enumeration is O(2^n). Meet-in-the-middle splits the list in two halves,
//! enumerates each half's 2^(n/2) subset sums, sorts one half, and for every sum `r` of the
//! other half binary-searches for `target - r`. That is O(2^(n/2) · n) time and
//! O(2^(n/2)) memory: at the cap of 30 items, two lists of 32,768 sums instead of a
//! billion subsets.

/// Outcome of a search. Subsets are bitmasks over the input slice (bit i = `amounts[i]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubsetSearch {
    NoSolution,
    Unique(u32),
    /// Two or more different subsets add up to the target. The search stops at the second.
    Ambiguous,
}

/// Largest input `find_unique_subset` accepts (masks are `u32`).
pub const MAX_ITEMS: usize = 32;

/// Finds the non-empty subsets of `amounts` that sum to exactly `target`.
///
/// Subsets are told apart by position, not value: two equal amounts give two different
/// subsets, so a duplicate amount makes the answer ambiguous, as it should (the bank row
/// can't say which of the two batches it paid).
///
/// # Panics
/// If `amounts.len() > MAX_ITEMS`. Callers cap the input well below that.
pub fn find_unique_subset(amounts: &[i64], target: i64) -> SubsetSearch {
    assert!(amounts.len() <= MAX_ITEMS, "too many items for a u32 mask");
    let mid = amounts.len() / 2;
    let mut left = subset_sums(&amounts[..mid]);
    let right = subset_sums(&amounts[mid..]);
    left.sort_unstable();

    let mut found = None;
    for &(right_sum, right_mask) in &right {
        let Some(need) = target.checked_sub(right_sum) else {
            continue;
        };
        let start = left.partition_point(|&(sum, _)| sum < need);
        for &(sum, left_mask) in &left[start..] {
            if sum != need {
                break;
            }
            let mask = left_mask | (right_mask << mid);
            if mask == 0 {
                continue; // the empty subset is not an answer
            }
            if found.is_some() {
                return SubsetSearch::Ambiguous;
            }
            found = Some(mask);
        }
    }
    found.map_or(SubsetSearch::NoSolution, SubsetSearch::Unique)
}

/// Every subset sum of `items` with its mask: 2^len entries, built by doubling.
fn subset_sums(items: &[i64]) -> Vec<(i64, u32)> {
    let mut sums = Vec::with_capacity(1 << items.len());
    sums.push((0i64, 0u32));
    for (i, &x) in items.iter().enumerate() {
        for j in 0..sums.len() {
            let (s, m) = sums[j];
            sums.push((s.saturating_add(x), m | (1 << i)));
        }
    }
    sums
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_one_subset() {
        // 300 + 500 = 800 and nothing else adds up to 800.
        let r = find_unique_subset(&[100, 300, 250, 500, 1_000], 800);
        assert_eq!(r, SubsetSearch::Unique(0b01010));
    }

    #[test]
    fn two_subsets_are_ambiguous() {
        // 100 + 400 and 200 + 300.
        let r = find_unique_subset(&[100, 200, 300, 400], 500);
        assert_eq!(r, SubsetSearch::Ambiguous);
    }

    #[test]
    fn equal_amounts_are_ambiguous() {
        assert_eq!(
            find_unique_subset(&[700, 300, 300], 1_000),
            SubsetSearch::Ambiguous
        );
    }

    #[test]
    fn no_subset_and_no_empty_answer() {
        assert_eq!(
            find_unique_subset(&[100, 200], 50),
            SubsetSearch::NoSolution
        );
        assert_eq!(find_unique_subset(&[], 0), SubsetSearch::NoSolution);
        assert_eq!(find_unique_subset(&[5, -5], 0), SubsetSearch::Unique(0b11));
    }

    #[test]
    fn handles_the_full_cap() {
        // 30 distinct powers of two: every target has exactly one subset.
        let amounts: Vec<i64> = (0..30).map(|i| 1i64 << i).collect();
        let target = (1 << 3) + (1 << 17) + (1 << 29);
        assert_eq!(
            find_unique_subset(&amounts, target),
            SubsetSearch::Unique((1 << 3) | (1 << 17) | (1 << 29))
        );
    }
}
