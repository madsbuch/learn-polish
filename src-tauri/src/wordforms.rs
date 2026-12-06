//! A verb's forms (lessons/word.json): the tables its page asks to be
//! written — `VERB_TABLES` — kept with the verb once the tutor has made
//! them (`set_word_forms`), as JSON versioned by its `v`.

use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::{Conn, Db};
use crate::error::{Error, Result};
use crate::ids::WordId;
use crate::schema::{word_forms, words};

/// The tables of a verb's forms its page asks, in this order.
// Spec: WPR-8
pub const VERB_TABLES: &[&str] = &["present", "past"];

/// The most forms a table holds (the past by person and gender has 11).
pub const MAX_FORMS: usize = 16;

const VERSION: i64 = 1;

/// One form: whose it is, what it means, and the form itself.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Form {
    /// The person as the language says it, with the gender where it
    /// matters: "ja", "on", "ja (f)".
    pub person: String,
    /// The meaning: "I can".
    pub en: String,
    pub form: String,
}

/// A table of forms: one of [`VERB_TABLES`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    pub name: String,
    pub forms: Vec<Form>,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    v: i64,
    tables: Vec<Table>,
}

/// A verb's forms, in the order of [`VERB_TABLES`]; None until made.
pub fn get(conn: &mut Conn, word_id: WordId) -> Result<Option<Vec<Table>>> {
    // A verb's forms, written to any copy of it, are the verb's.
    // Spec: LOG-11
    let copies: Vec<WordId> = crate::lexicon::Lexicon::load(conn)?.copies(&word_id.to_string()).iter().filter_map(|c| WordId::parse(c).ok()).collect();
    let stored: Vec<(WordId, String)> = word_forms::table.filter(word_forms::word_id.eq_any(&copies)).select((word_forms::word_id, word_forms::forms)).load(conn)?;
    // The copy asked about first, then the oldest.
    let pick = stored.iter().find(|(id, _)| *id == word_id).or_else(|| stored.iter().min_by_key(|(id, _)| id.to_string()));
    Ok(pick.and_then(|(_, text)| serde_json::from_str::<Stored>(text).ok()).map(|s| s.tables))
}

/// Keeps a verb's forms, replacing any it had: only for a verb, only the
/// tables of [`VERB_TABLES`], each with its forms filled in.
// Spec: WPR-9
pub fn set(conn: &mut Conn, word_id: WordId, tables: Vec<Table>) -> Result<usize> {
    let (pl, pos): (String, String) = words::table.find(word_id).select((words::pl, words::pos)).first(conn)?;
    if pos != "v" {
        return Err(Error::msg(format!("“{pl}” is not a verb (it is '{pos}'): only verbs are given forms.")));
    }
    let mut cleaned = Vec::new();
    for name in VERB_TABLES {
        let Some(table) = tables.iter().find(|t| t.name.trim() == *name) else {
            return Err(Error::msg(format!("The '{name}' table is missing: give {}.", VERB_TABLES.join(" and "))));
        };
        let forms: Vec<Form> = table
            .forms
            .iter()
            .map(|f| Form { person: f.person.trim().into(), en: f.en.trim().into(), form: f.form.trim().into() })
            .collect();
        if forms.is_empty() || forms.len() > MAX_FORMS {
            return Err(Error::msg(format!("The '{name}' table needs 1 to {MAX_FORMS} forms.")));
        }
        if forms.iter().any(|f| f.person.is_empty() || f.form.is_empty()) {
            return Err(Error::msg(format!("Every form in '{name}' needs its person and the form.")));
        }
        cleaned.push(Table { name: (*name).into(), forms });
    }
    if let Some(other) = tables.iter().find(|t| !VERB_TABLES.contains(&t.name.trim())) {
        return Err(Error::msg(format!("Unknown table '{}': only {}.", other.name, VERB_TABLES.join(" and "))));
    }
    let count = cleaned.iter().map(|t| t.forms.len()).sum();
    let text = serde_json::to_string(&Stored { v: VERSION, tables: cleaned })?;
    diesel::replace_into(word_forms::table)
        .values((word_forms::word_id.eq(word_id), word_forms::forms.eq(text), word_forms::created_at.eq(crate::listening::now_ms())))
        .execute(conn)?;
    Ok(count)
}

#[tauri::command]
pub async fn word_forms(db: State<'_, Db>, word_id: WordId) -> Result<Option<Vec<Table>>> {
    get(&mut db.lock(), word_id)
}
