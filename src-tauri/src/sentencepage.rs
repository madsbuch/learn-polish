//! A sentence's page (lessons/sentence.json): one course sentence practised
//! as often as the learner likes — copied, written from its meaning or from
//! hearing it, and said aloud — with the learner's words in it. Answers are
//! graded as a dictation is and logged as a word's page's are (wordpage.rs):
//! no check-in moves and no XP is paid.

use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::analytics::Ref;
use crate::db::{Conn, Db};
use crate::error::{Error, Result};
use crate::ids::{LessonId, SentenceId, WordId};
use crate::schema::{attempts, lessons, sentences, words};
use crate::wordpage::WordAnswered;

/// The prefix of the exercises answered on a sentence's page, in the log.
pub const EXERCISE_PREFIX: &str = "sentence:";

/// The ways a sentence's page asks the sentence, as the log names them.
pub const MODES: &[&str] = &["copy", "type", "dictation", "say"];

/// The modes answered from memory: logged once a visit.
const FROM_MEMORY: &[&str] = &["type", "dictation"];

/// An answer given on a sentence's page.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceAnswer {
    pub sentence_id: SentenceId,
    /// "copy" (with the sentence in view), "type" (from its meaning),
    /// "dictation" (from hearing it) or "say".
    pub mode: String,
    /// What was typed, or what was heard said.
    pub given: String,
    #[serde(default)]
    pub run: String,
    #[serde(default)]
    pub signals: Option<crate::learnlog::Signals>,
}

// Spec: SPR-3, SPR-4, SPR-6
pub fn answer(conn: &mut Conn, a: SentenceAnswer) -> Result<WordAnswered> {
    if !MODES.contains(&a.mode.as_str()) {
        return Err(Error::msg(format!("A sentence's page does not ask by '{}'.", a.mode)));
    }
    let (expected, meaning): (String, String) =
        sentences::table.find(a.sentence_id).select((sentences::pl, sentences::en)).first(conn)?;
    // Word by word, Polish letters forgiven, as a dictation is checked.
    let (correct, diff, tips) = if a.mode == "say" {
        let spoken = crate::speaking::check(&expected, &a.given);
        (spoken.correct, spoken.words, spoken.tips)
    } else {
        let checked = crate::dictation::check(&expected, &a.given);
        (checked.correct, checked.words, vec![])
    };
    let almost = !correct && crate::dictation::nearly(&diff);
    let exercise = format!("{EXERCISE_PREFIX}{}", a.mode);
    let item_id = a.sentence_id.to_string();
    // A copy is checked, not logged: the answer was in view. So is a repeat
    // from memory: the answer was shown by the go before.
    // Spec: SPR-6
    let repeat = FROM_MEMORY.contains(&a.mode.as_str())
        && !a.run.is_empty()
        && diesel::select(diesel::dsl::exists(
            attempts::table
                .filter(attempts::run.eq(&a.run))
                .filter(attempts::item_id.eq(&item_id))
                .filter(attempts::exercise.eq_any(FROM_MEMORY.iter().map(|m| format!("{EXERCISE_PREFIX}{m}")))),
        ))
        .get_result::<bool>(conn)?;
    if a.mode == "copy" || repeat {
        return Ok(WordAnswered { correct, almost, expected, words: diff, tips });
    }
    let mistake = crate::mistakes::classify(&crate::mistakes::Graded {
        exercise: &exercise,
        expected: &expected,
        given: &a.given,
        correct,
        diff: &diff,
        ..Default::default()
    });
    let signals = a.signals.clone().unwrap_or_default();
    let context = crate::learnlog::resolve(conn, None, None, "sentence")?;
    let prompt = match a.mode.as_str() {
        "type" => meaning,
        "dictation" => "Write what you hear".to_string(),
        _ => String::new(),
    };
    // Spec: LOG-1
    conn.transaction::<_, Error, _>(|conn| {
        crate::learnlog::write_attempt(
            conn,
            &crate::learnlog::NewAttempt {
                item_kind: "sentence",
                item_id: &item_id,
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

/// One of the learner's words in a sentence.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SentenceWord {
    pub word_id: WordId,
    /// As it stands in the sentence ("kawę").
    pub form: String,
    /// Its dictionary form ("kawa") and meaning.
    pub pl: String,
    pub en: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SentenceDetail {
    pub id: SentenceId,
    pub pl: String,
    pub en: String,
    pub lesson: Ref<LessonId>,
    pub words: Vec<SentenceWord>,
    /// Its answers anywhere, and how many were wrong.
    pub attempts: i64,
    pub wrong: i64,
}

pub fn detail(conn: &mut Conn, id: SentenceId) -> Result<SentenceDetail> {
    let (pl, en, lesson): (String, String, LessonId) = sentences::table
        .find(id)
        .select((sentences::pl, sentences::en, sentences::lesson_id))
        .first(conn)
        .optional()?
        .ok_or_else(|| Error::msg("That sentence is gone."))?;
    let title: String = lessons::table.find(lesson).select(lessons::title).first(conn)?;
    // Spec: SPR-8
    let mut found = Vec::new();
    for (form, word_id) in crate::wordlinks::words_of_sentence(conn, id)? {
        let (word_pl, word_en): (String, String) = words::table.find(word_id).select((words::pl, words::en)).first(conn)?;
        found.push(SentenceWord { word_id, form, pl: word_pl, en: word_en });
    }
    let results: Vec<i64> = attempts::table.filter(attempts::item_id.eq(id.to_string())).select(attempts::correct).load(conn)?;
    Ok(SentenceDetail {
        id,
        pl,
        en,
        lesson: Ref { id: lesson, title },
        words: found,
        attempts: crate::convert::count(results.len()),
        wrong: crate::convert::count(results.iter().filter(|c| **c == 0).count()),
    })
}

#[tauri::command]
pub async fn sentence_page(db: State<'_, Db>, sentence_id: SentenceId) -> Result<SentenceDetail> {
    detail(&mut db.lock(), sentence_id)
}

#[tauri::command]
pub async fn sentence_practice_answer(db: State<'_, Db>, answer: SentenceAnswer) -> Result<WordAnswered> {
    self::answer(&mut db.lock(), answer)
}
