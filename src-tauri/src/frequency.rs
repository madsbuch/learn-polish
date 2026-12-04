//! The language's most common lemmas, most common first, and made-up words
//! that look like it (scripts/make-frequency.py, from wordfreq's counts
//! folded into lemmas: data under CC BY-SA 4.0, see data/README.md). A
//! word's rank says how hard it is: Milton & Alexiou (2009) find the number
//! of the 5,000 most common words a learner knows rising level by level,
//! and a word is of the level from whose bound its rank is
//! (`placement.vocab-a2` … `placement.vocab-c2`).

use std::collections::HashMap;

use crate::convert::real_len;
use std::sync::OnceLock;

/// The language, as prompts name it.
pub const LANGUAGE: &str = "Polish";

/// `placement.vocab-a2` … `placement.vocab-c2`: the rank from which a word
/// is A2, B1, B2, C1 and C2.
// Spec: PLC-4
pub const BOUNDS: [usize; 5] = [1860, 2760, 3620, 4300, 4800];

// Spec: LRN-20
const LIST: &str = include_str!("../data/frequency.txt");
const MADE_UP: &str = include_str!("../data/pseudowords.txt");

pub fn lemmas() -> &'static [&'static str] {
    static WORDS: OnceLock<Vec<&'static str>> = OnceLock::new();
    WORDS.get_or_init(|| LIST.lines().map(str::trim).filter(|l| !l.is_empty()).collect())
}

pub fn pseudowords() -> &'static [&'static str] {
    static WORDS: OnceLock<Vec<&'static str>> = OnceLock::new();
    WORDS.get_or_init(|| MADE_UP.lines().map(str::trim).filter(|l| !l.is_empty()).collect())
}

fn ranks() -> &'static HashMap<&'static str, usize> {
    static RANKS: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();
    RANKS.get_or_init(|| lemmas().iter().enumerate().map(|(i, w)| (*w, i + 1)).collect())
}

/// A word's rank among the most common lemmas (1 is the commonest), by its
/// dictionary form. Several words: the rarest, when every one is listed.
pub fn rank_of(text: &str) -> Option<usize> {
    let lowered = text.trim().to_lowercase();
    let words: Vec<&str> = lowered
        .split(|c: char| c.is_whitespace() || c == '/')
        .map(|w| w.trim_matches(|c: char| !c.is_alphabetic()))
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return None;
    }
    words.iter().map(|w| ranks().get(w).copied()).collect::<Option<Vec<usize>>>()?.into_iter().max()
}

/// A rank's difficulty on the level scale (A1 1 … C2 6): within a level, in
/// proportion to how far its rank is between the level's bounds.
// Spec: PLC-4
pub fn difficulty(rank: usize) -> f64 {
    let mut lower = 0usize;
    for (i, bound) in BOUNDS.iter().enumerate() {
        if rank < *bound {
            return 1.0 + real_len(i) + real_len(rank - lower) / real_len(*bound - lower);
        }
        lower = *bound;
    }
    let top = lemmas().len().max(lower + 1);
    (6.0 + real_len(rank - lower) / real_len(top - lower)).min(6.99)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Spec: PLC-4
    #[test]
    fn rank_sets_the_level() {
        assert_eq!(lemmas().len(), 5000);
        assert!(pseudowords().len() >= 100);
        assert!(pseudowords().iter().all(|w| rank_of(w).is_none()), "no made-up word is a real one");
        let first = rank_of(lemmas()[0]).unwrap();
        assert_eq!(first, 1);
        assert!(difficulty(1) >= 1.0 && difficulty(1) < 2.0);
        assert!(difficulty(BOUNDS[0]) >= 2.0 && difficulty(BOUNDS[0]) < 3.0);
        assert!(difficulty(BOUNDS[1]) >= 3.0);
        assert!(difficulty(5000) < 7.0);
        let mut last = 0.0;
        for rank in (1..=5000).step_by(50) {
            assert!(difficulty(rank) >= last, "{rank}");
            last = difficulty(rank);
        }
    }

    #[test]
    fn several_words_take_the_rarest() {
        let (a, b) = (lemmas()[10], lemmas()[2000]);
        assert_eq!(rank_of(&format!("{a} {b}")), Some(2001));
        assert_eq!(rank_of("zzzz qqqq"), None);
    }
}
