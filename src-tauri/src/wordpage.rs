//! A word's page (lessons/word.json): one word practised as often as the
//! learner likes — written from its meaning or from hearing it, and said
//! aloud. Each answer is graded as the matching card is and written to the
//! learning log, but, like a game, moves no check-in and pays no XP.

use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::db::{Conn, Db};
use crate::error::{Error, Result};
use crate::ids::WordId;
use crate::schema::{attempts, words};

/// The prefix of the exercises answered on a word's page, in the log.
pub const EXERCISE_PREFIX: &str = "word:";

/// The ways a word's page asks the word, as the log names them.
pub const MODES: &[&str] = &["copy", "type", "dictation", "say", "form", "form-copy"];

/// The modes answered from memory: logged once a visit for each thing
/// asked (the word, or one of its forms).
const FROM_MEMORY: &[&str] = &["type", "dictation", "form"];

/// An answer given on a word's page.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WordAnswer {
    pub word_id: WordId,
    /// "copy" (with the word in view), "type" (from its meaning),
    /// "dictation" (from hearing it), "say", or one of a verb's forms:
    /// "form" (hidden) or "form-copy" (in view).
    pub mode: String,
    /// A form: its table (in the order of `wordforms::VERB_TABLES`) and row.
    #[serde(default)]
    pub table: Option<usize>,
    #[serde(default)]
    pub row: Option<usize>,
    /// What was typed, or what was heard said.
    pub given: String,
    #[serde(default)]
    pub run: String,
    #[serde(default)]
    pub signals: Option<crate::learnlog::Signals>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WordAnswered {
    pub correct: bool,
    /// Wrong, but one letter off (typed) or nearly heard (said).
    pub almost: bool,
    pub expected: String,
    /// The answer word by word, with Polish letters left off marked.
    pub words: Vec<crate::dictation::DiffWord>,
    /// Said: the sounds to try.
    pub tips: Vec<crate::sounds::SoundTip>,
}

// Spec: WPR-3, WPR-4, WPR-6
pub fn answer(conn: &mut Conn, a: WordAnswer) -> Result<WordAnswered> {
    if !MODES.contains(&a.mode.as_str()) {
        return Err(Error::msg(format!("A word's page does not ask by '{}'.", a.mode)));
    }
    let (mut expected, mut meaning): (String, String) =
        words::table.find(a.word_id).select((words::pl, words::en)).first(conn)?;
    let form = a.mode.starts_with("form");
    if form {
        let tables = crate::wordforms::get(conn, a.word_id)?.ok_or_else(|| Error::msg("This word has no forms yet."))?;
        let asked = tables
            .get(a.table.unwrap_or(usize::MAX))
            .and_then(|t| t.forms.get(a.row.unwrap_or(usize::MAX)))
            .ok_or_else(|| Error::msg("No such form."))?;
        expected = asked.form.clone();
        meaning = format!("{} — {}", asked.person, asked.en);
    }
    let (correct, almost, diff, tips) = if a.mode == "say" {
        let spoken = crate::speaking::check(&expected, &a.given);
        let almost = !spoken.correct && crate::dictation::nearly(&spoken.words);
        (spoken.correct, almost, spoken.words, spoken.tips)
    } else {
        let right = crate::practice::answers_match(&expected, &a.given);
        let almost = !right && crate::practice::almost_matches(&expected, &a.given);
        (right, almost, crate::dictation::check(&expected, &a.given).words, vec![])
    };
    let exercise = format!("{EXERCISE_PREFIX}{}", a.mode);
    // A copy is checked, not logged: the answer was in view. So is a repeat
    // from memory: the answer was shown by the go before.
    // Spec: WPR-6
    let repeat = FROM_MEMORY.contains(&a.mode.as_str())
        && !a.run.is_empty()
        && diesel::select(diesel::dsl::exists(
            attempts::table
                .filter(attempts::run.eq(&a.run))
                .filter(attempts::item_id.eq(a.word_id.to_string()))
                .filter(attempts::expected.eq(&expected))
                .filter(attempts::exercise.eq_any(FROM_MEMORY.iter().map(|m| format!("{EXERCISE_PREFIX}{m}")))),
        ))
        .get_result::<bool>(conn)?;
    if a.mode == "copy" || a.mode == "form-copy" || repeat {
        return Ok(WordAnswered { correct, almost, expected, words: diff, tips });
    }
    let mistake = crate::mistakes::classify(&crate::mistakes::Graded {
        exercise: &exercise,
        expected: &expected,
        given: &a.given,
        correct,
        // Typed, it is one word, classed as a typing card's is.
        diff: if a.mode == "say" { &diff } else { &[] },
        ..Default::default()
    });
    let signals = a.signals.clone().unwrap_or_default();
    let context = crate::learnlog::resolve(conn, None, None, "word")?;
    let prompt = match a.mode.as_str() {
        "type" | "form" => meaning,
        "dictation" => "Write what you hear".to_string(),
        _ => String::new(),
    };
    let word_id = a.word_id.to_string();
    // Spec: LOG-1
    conn.transaction::<_, Error, _>(|conn| {
        crate::learnlog::write_attempt(
            conn,
            &crate::learnlog::NewAttempt {
                item_kind: "word",
                item_id: &word_id,
                lesson_id: None,
                exercise: &exercise,
                run: &a.run,
                correct,
                given: &a.given,
                expected: &expected,
                mistake: &mistake,
                signals: &signals,
                options: &[],
                grammar: vec![],
                note: String::new(),
                context: &context,
                prompt: &prompt,
                card: None,
                pl: "",
                checkin_id: None,
                verdict: None,
            },
        )
    })?;
    Ok(WordAnswered { correct, almost, expected, words: diff, tips })
}

#[tauri::command]
pub async fn word_practice_answer(db: State<'_, Db>, answer: WordAnswer) -> Result<WordAnswered> {
    self::answer(&mut db.lock(), answer)
}
