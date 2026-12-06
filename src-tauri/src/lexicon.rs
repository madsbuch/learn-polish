//! A word is one word wherever it is taught (progress/insights.json,
//! LOG-11). Each lesson keeps its own copy of the words it teaches — its
//! own row, id and schedule — so "bursztyn" taught by a drill, a picture
//! lesson and a story is three rows. For statistics they are one: every
//! copy with the same dictionary form (`key`) is resolved to the oldest
//! (the head, whose TypeID sorts first), and every answer, appearance and
//! event of any copy counts for it. Nothing is stored: the resolution is
//! made from the words as they are, when statistics are read.

use std::collections::HashMap;

use diesel::prelude::*;

use crate::db::Conn;
use crate::error::Result;
#[allow(unused_imports)]
use crate::ids::*;
use crate::schema::words;

/// What makes two copies one word: the dictionary form, lowercase.
pub fn key(pl: &str) -> String {
    pl.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Every word's copies, as they are now.
pub struct Lexicon {
    /// A copy's id → its head's id.
    head: HashMap<String, String>,
    /// A head's id → every copy, the head first.
    copies: HashMap<String, Vec<String>>,
}

impl Lexicon {
    // Spec: LOG-11
    pub fn load(conn: &mut Conn) -> Result<Lexicon> {
        let rows: Vec<(WordId, String)> = words::table.select((words::id, words::pl)).load(conn)?;
        Ok(Lexicon::of(rows.into_iter().map(|(id, pl)| (id.to_string(), pl))))
    }

    /// From the words (id, Polish) already loaded.
    pub fn of(words: impl IntoIterator<Item = (String, String)>) -> Lexicon {
        let mut by_key: HashMap<String, Vec<String>> = HashMap::new();
        for (id, pl) in words {
            by_key.entry(key(&pl)).or_default().push(id);
        }
        let mut head = HashMap::new();
        let mut copies = HashMap::new();
        for (_, mut ids) in by_key {
            ids.sort();
            for id in &ids {
                head.insert(id.clone(), ids[0].clone());
            }
            copies.insert(ids[0].clone(), ids);
        }
        Lexicon { head, copies }
    }

    /// The id an item's statistics are kept under: a word's head, or the
    /// item itself (a sentence, a word that is gone).
    pub fn head<'a>(&'a self, id: &'a str) -> &'a str {
        self.head.get(id).map_or(id, String::as_str)
    }

    /// Every copy of an item's word, its head first; just the item when it
    /// is not a word there is.
    pub fn copies(&self, id: &str) -> Vec<String> {
        self.copies.get(self.head(id)).cloned().unwrap_or_else(|| vec![id.to_string()])
    }

    /// Every copy of each of the items, each once.
    pub fn all_copies(&self, ids: &[String]) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        ids.iter().flat_map(|id| self.copies(id)).filter(|copy| seen.insert(copy.clone())).collect()
    }
}
