//! Words matched by their spelling, as Kippa matches card names
//! (llmvp `tools/card_lookup.py`, "A name misspelled"). The binder's search
//! uses it when nothing is found as typed (`routes::cards`); the rules book's
//! search has the same in JavaScript (`kipukas_rules_book/js/rules-book.js`,
//! `_spelling`).
//!
//! Each word a search can find is cut into three-letter pieces, and each
//! piece weighs what it tells: -log2 of the share of the words that hold it.
//! A piece most words share counts for little; one few do counts for much.
//! Two words are as alike as the weight of the pieces they share over the
//! weight of all of theirs; for words of four letters or more, a slip of a
//! letter or two (the edit distance, two letters swapped counting as one) is
//! credited as well.
//!
//! Kippa matches whole card names, and offers any from 0.55 up. Here each
//! word is matched alone, against many more words, so the bar is higher:
//! tried on the binder's words and the rules' (2026-12-05), misspellings
//! found their word at 0.75 to 0.91, and words neither has ("unicorn",
//! "pizza", "qwerty") came no closer than 0.57.

use std::collections::HashMap;

/// A word is taken for another at or over this.
pub const CLOSE: f64 = 0.7;

/// The words of `text` as a search reads them: lower case, anything but a
/// letter, a digit or `_` a break (an apostrophe too: Kippa drops it, but a
/// word joined across one is not in the text to be found).
pub fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The three-letter pieces of a word, with a space either side.
fn pieces(word: &str) -> Vec<String> {
    let padded: Vec<char> = format!(" {} ", word).chars().collect();
    padded.windows(3).map(|three| three.iter().collect()).collect()
}

/// The edit distance between two words, two letters swapped counting as one.
pub fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows: Vec<Vec<usize>> = vec![(0..=b.len()).collect()];
    for i in 1..=a.len() {
        let mut row = vec![0; b.len() + 1];
        row[0] = i;
        for j in 1..=b.len() {
            let last = &rows[i - 1];
            row[j] = (last[j] + 1).min(row[j - 1] + 1).min(last[j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(rows[i - 2][j - 2] + 1);
            }
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

/// The words a search can find, and what each three-letter piece weighs.
pub struct Index {
    /// In order, each once.
    words: Vec<String>,
    weight: HashMap<String, f64>,
    /// The weight of a piece no word has.
    unseen: f64,
}

impl Index {
    pub fn new(words: impl IntoIterator<Item = String>) -> Self {
        let mut words: Vec<String> = words.into_iter().filter(|w| !w.is_empty()).collect();
        words.sort();
        words.dedup();
        let mut held: HashMap<String, usize> = HashMap::new();
        for word in &words {
            let mut own = pieces(word);
            own.sort();
            own.dedup();
            for piece in own {
                *held.entry(piece).or_insert(0) += 1;
            }
        }
        let total = words.len() as f64;
        let weight = held.into_iter().map(|(piece, n)| (piece, (total / n as f64).log2())).collect();
        let unseen = if words.len() > 1 { total.log2() } else { 1.0 };
        Index { words, weight, unseen }
    }

    /// Whether a search finds `word` as it is: a word that is it or starts
    /// with it (one still being typed).
    pub fn knows(&self, word: &str) -> bool {
        let at = self.words.partition_point(|w| w.as_str() < word);
        self.words.get(at).is_some_and(|w| w.starts_with(word))
    }

    /// How alike two words are by their spelling, 0 to 1.
    pub fn alike(&self, a: &str, b: &str) -> f64 {
        let counts = |word: &str| {
            let mut out: HashMap<String, usize> = HashMap::new();
            for piece in pieces(word) {
                *out.entry(piece).or_insert(0) += 1;
            }
            out
        };
        let (ca, cb) = (counts(a), counts(b));
        let weigh = |piece: &String| *self.weight.get(piece).unwrap_or(&self.unseen);
        let shared: f64 = ca.iter().map(|(p, n)| weigh(p) * (*n).min(*cb.get(p).unwrap_or(&0)) as f64).sum();
        let whole: f64 = ca.iter().chain(cb.iter()).map(|(p, n)| weigh(p) * *n as f64).sum();
        let mut alike = if whole > 0.0 { 2.0 * shared / whole } else { 0.0 };
        let (la, lb) = (a.chars().count(), b.chars().count());
        if la.min(lb) >= 4 {
            alike = alike.max(1.0 - edits(a, b) as f64 / la.max(lb) as f64);
        }
        alike
    }

    /// The word closest to `word` by spelling, and how close; of words as
    /// close, the first in order.
    pub fn closest(&self, word: &str) -> Option<(&str, f64)> {
        let mut best: Option<(&str, f64)> = None;
        for known in &self.words {
            let score = self.alike(word, known);
            if best.is_none_or(|(_, b)| score > b) {
                best = Some((known, score));
            }
        }
        best
    }

    /// What is typed, with each word a search does not know put as the word
    /// closest to it by spelling, where one is [`CLOSE`]: `xboi` as `sboi`.
    /// None when no word was changed.
    pub fn respell(&self, typed: &str) -> Option<String> {
        let mut changed = false;
        let respelled: Vec<String> = words(typed)
            .into_iter()
            .map(|word| {
                let close = (!self.knows(&word))
                    .then(|| self.closest(&word))
                    .flatten()
                    .filter(|(_, score)| *score >= CLOSE);
                match close {
                    Some((known, _)) => {
                        changed = true;
                        known.to_string()
                    }
                    None => word,
                }
            })
            .collect();
        changed.then(|| respelled.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(text: &str) -> Index {
        Index::new(words(text))
    }

    #[test]
    fn words_are_read_as_the_search_reads_them() {
        assert_eq!(words("Sboi: Threat++"), ["sboi", "threat"]);
        assert_eq!(words("frost tipped  arctic-otter"), ["frost", "tipped", "arctic", "otter"]);
        assert_eq!(words("player's turn"), ["player", "s", "turn"]);
        assert_eq!(words("Pokémon"), ["pokémon"]);
        assert_eq!(words("2+2 = fish 🐟"), ["2", "2", "fish"]);
    }

    #[test]
    fn the_edit_distance_counts_two_letters_swapped_as_one() {
        assert_eq!(edits("xboi", "sboi"), 1);
        assert_eq!(edits("initiaitve", "initiative"), 1);
        assert_eq!(edits("dargon", "dragon"), 1);
        assert_eq!(edits("mihla", "mihela"), 1);
        assert_eq!(edits("", "abc"), 3);
        assert_eq!(edits("pokemon", "pokémon"), 1);
    }

    #[test]
    fn a_word_is_known_as_it_is_or_as_the_start_of_one() {
        let idx = index("dragon smoke otter");
        assert!(idx.knows("dragon") && idx.knows("drag") && idx.knows("smo"));
        assert!(!idx.knows("dragn") && !idx.knows("ragon") && !idx.knows("otters"));
    }

    #[test]
    fn a_word_not_known_is_respelled_as_the_closest_where_it_is_close() {
        let idx = index("sboi threat dragon fire city otter frost tipped arctic mihela");
        assert_eq!(idx.respell("xboi").as_deref(), Some("sboi"));
        assert_eq!(idx.respell("fire dargon").as_deref(), Some("fire dragon"));
        assert_eq!(idx.respell("frost tiped otter").as_deref(), Some("frost tipped otter"));
        assert_eq!(idx.respell("Milela").as_deref(), Some("mihela"));
        // Known words, or none close: nothing to change.
        assert_eq!(idx.respell("dragon"), None);
        assert_eq!(idx.respell("drag"), None);
        assert_eq!(idx.respell("unicorn"), None);
        assert_eq!(idx.respell(""), None);
    }
}
