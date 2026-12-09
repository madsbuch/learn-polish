//! Placement: where the learner stands on each CEFR competence the app can
//! observe (spec: placement). It weighs the cold answers given in practice
//! since the last placement, then an interview asks most where those leave
//! it least sure; the two together are scored under a Rasch model and the
//! report is written once, never changed.
//!
//! The scale is in levels: Pre-A1 0, A1 1, A2 2, B1 3, B2 4, C1 5, C2 6,
//! with the plus levels halfway. An item's difficulty is on the same scale:
//! a word's from its rank among the most common lemmas (frequency.rs,
//! Milton & Alexiou 2009), a structure's from its grammar tag's level
//! (grammar.rs), moved by the kind of card. A learner at ability θ answers
//! an item of difficulty θ right `PASS_SHARE` of the time.
//!
//! Speaking is not placed: the app cannot judge it well enough.

use std::collections::HashMap;

use diesel::prelude::*;
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::ai::Wire;
use crate::convert::{count, real, real_len};
use crate::db::{self, Conn, Db};
use crate::error::{Error, Result};
#[allow(unused_imports)]
use crate::ids::*;
use crate::schema::placements;

// ------------------------------------------------------------- the values

/// The competences placed (`placement.competences`): key and name.
// Spec: PLC-1
pub const COMPETENCES: &[(&str, &str)] = &[
    ("vocabulary-range", "Vocabulary range"),
    ("vocabulary-control", "Vocabulary control"),
    ("grammatical-accuracy", "Grammatical accuracy"),
    ("orthographic-control", "Spelling"),
    ("phonological-control", "Telling sounds apart"),
    ("sociolinguistic-appropriateness", "Fitting the situation"),
    ("coherence-cohesion", "Coherence"),
    ("propositional-precision", "Saying it precisely"),
];

/// The competences only writing shows: rated against the CEFR's descriptors.
pub const WRITTEN: &[&str] = &["sociolinguistic-appropriateness", "coherence-cohesion", "propositional-precision"];

/// The brackets (`placement.brackets`), lowest first, with their place on
/// the scale.
pub const BRACKETS: &[(&str, f64)] = &[
    ("Pre-A1", 0.0),
    ("A1", 1.0),
    ("A2", 2.0),
    ("A2+", 2.5),
    ("B1", 3.0),
    ("B1+", 3.5),
    ("B2", 4.0),
    ("B2+", 4.5),
    ("C1", 5.0),
    ("C2", 6.0),
];

/// `placement.cadence`, in days.
pub const CADENCE_DAYS: i64 = 30;
/// `placement.cold-gap`, in days.
pub const COLD_GAP_DAYS: i64 = 30;
/// `placement.pass-share`.
pub const PASS_SHARE: f64 = 0.75;
/// `placement.settled-sd`, in levels.
pub const SETTLED_SD: f64 = 0.35;
/// `placement.practice-cap`: the most answers' worth of weight practice has
/// in a competence.
pub const PRACTICE_CAP: f64 = 20.0;
/// `placement.confirm-items`.
pub const CONFIRM_ITEMS: usize = 3;
/// `placement.max-items`.
pub const MAX_ITEMS: usize = 80;
/// `placement.offset-recognition` and `placement.offset-typed`, in levels.
pub const OFFSET_RECOGNITION: f64 = -0.5;
pub const OFFSET_TYPED: f64 = 0.5;
/// `placement.slope`: how fast the chance of a right answer falls per level
/// of difficulty above the learner (logits per level).
pub const SLOPE: f64 = 1.7;
/// `placement.drift`: how much less sure the last placement is, per
/// `placement.cadence` since (levels).
pub const DRIFT: f64 = 0.4;
/// `placement.first-spread`: a first placement starts at A1, give or take
/// this many levels.
pub const FIRST_SPREAD: f64 = 2.0;
/// `xp.placement`.
pub const XP: i64 = 300;
/// A rating of the writing counts as this many answers.
const WRITING_WEIGHT: f64 = 2.0;

pub fn value_of(bracket: &str) -> Option<f64> {
    BRACKETS.iter().find(|(b, _)| *b == bracket).map(|(_, v)| *v)
}

/// The bracket an ability falls in: the highest at or below it.
// Spec: PLC-6
pub fn bracket_of(theta: f64) -> &'static str {
    BRACKETS.iter().rev().find(|(_, v)| *v <= theta + 1e-9).map_or("Pre-A1", |(b, _)| b)
}

/// A level as the scale has it ("B1" → 3.0).
pub fn level_value(level: &str) -> Option<f64> {
    crate::levels::normalize(level).and_then(value_of)
}

// ------------------------------------------------------------ the model

/// One answer as evidence for one competence.
#[derive(Debug, Clone, PartialEq)]
pub struct Obs {
    pub competence: &'static str,
    pub difficulty: f64,
    pub correct: bool,
    pub weight: f64,
    pub interview: bool,
}

/// A competence's ability: the mean of what the evidence makes likely, and
/// how unsure that is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    pub theta: f64,
    pub sd: f64,
}

fn logit(p: f64) -> f64 {
    (p / (1.0 - p)).ln()
}

/// The chance that a learner at `theta` answers an item of `difficulty`
/// right: a Rasch model on the level scale, `PASS_SHARE` where the two meet.
pub fn chance(theta: f64, difficulty: f64) -> f64 {
    1.0 / (1.0 + (-(SLOPE * (theta - difficulty) + logit(PASS_SHARE))).exp())
}

/// The expected ability (EAP) on a grid over the scale, from a normal prior
/// and the answers. With no answers it is the prior: the grid's ends would
/// otherwise pull a wide prior's mean inward, placement after placement.
// Spec: PLC-6
pub fn estimate<'a>(prior: Estimate, obs: impl IntoIterator<Item = &'a Obs>) -> Estimate {
    let obs: Vec<&Obs> = obs.into_iter().collect();
    if obs.is_empty() {
        return prior;
    }
    let grid: Vec<f64> = (0..=300).map(|i| -0.5 + f64::from(i) * 0.025).collect();
    let logs: Vec<f64> = grid
        .iter()
        .map(|&theta| {
            let z = (theta - prior.theta) / prior.sd;
            let mut log = -0.5 * z * z;
            for o in &obs {
                let p = chance(theta, o.difficulty).clamp(1e-9, 1.0 - 1e-9);
                log += o.weight * if o.correct { p.ln() } else { (1.0 - p).ln() };
            }
            log
        })
        .collect();
    let top = logs.iter().copied().fold(f64::MIN, f64::max);
    let weights: Vec<f64> = logs.iter().map(|l| (l - top).exp()).collect();
    let total: f64 = weights.iter().sum();
    let mean = grid.iter().zip(&weights).map(|(t, w)| t * w).sum::<f64>() / total;
    let var = grid.iter().zip(&weights).map(|(t, w)| (t - mean).powi(2) * w).sum::<f64>() / total;
    Estimate { theta: mean, sd: var.sqrt() }
}

/// Practice's answers in a competence, weighed down together so that they
/// count for at most `PRACTICE_CAP` answers.
// Spec: PLC-19
pub fn capped<'a>(practice: impl IntoIterator<Item = &'a Obs>) -> Vec<Obs> {
    let obs: Vec<Obs> = practice.into_iter().cloned().collect();
    let total: f64 = obs.iter().map(|o| o.weight).sum();
    if total <= PRACTICE_CAP {
        return obs;
    }
    let scale = PRACTICE_CAP / total;
    obs.into_iter().map(|o| Obs { weight: o.weight * scale, ..o }).collect()
}

/// Where a competence starts: the last placement's ability, less sure for
/// every month since, or A1 give or take `FIRST_SPREAD`.
pub fn prior(last: Option<(f64, f64)>, days_since: i64) -> Estimate {
    match last {
        Some((theta, sd)) => {
            let months = real(days_since.max(0)) / real(CADENCE_DAYS);
            Estimate { theta, sd: (sd * sd + DRIFT * DRIFT * months).sqrt().max(0.25) }
        }
        None => Estimate { theta: 1.0, sd: FIRST_SPREAD },
    }
}

// ------------------------------------------------------- what is evidence

/// How a kind of card asks, for its difficulty: recognising (easier),
/// producing from options, typing (harder); None when it is not evidence
/// (speaking, a conversation, a card only read).
pub fn card_offset(exercise: &str) -> Option<f64> {
    match exercise {
        "recognise" | "wordPick" | "picturePick" | "soundPair" | "game:sounds" | "sceneFind" | "storyQuestion"
        | "dialogueGap" | "memory" | "game:match" => Some(OFFSET_RECOGNITION),
        "produce" | "wordOrder" | "wordOrderTwo" | "wordOrderSet" | "bankDictation" | "gapFill" | "sceneWhere"
        | "sceneName" => Some(0.0),
        "type" | "sceneType" | "wordDictation" | "gapType" | "dictation" | "game:dictation" | "word:type"
        | "word:dictation" | "sentence:type" | "sentence:dictation" => Some(OFFSET_TYPED),
        _ => None,
    }
}

fn typed(exercise: &str) -> bool {
    card_offset(exercise) == Some(OFFSET_TYPED)
}

fn picked(exercise: &str) -> bool {
    matches!(card_offset(exercise), Some(o) if o <= 0.0)
}

/// What one answer in practice shows: a word's difficulty from its rank
/// (`vocab`), a word's or sentence's grammar from its tags' levels
/// (`grammar`), and the mistake made.
#[derive(Debug, Default, Clone)]
pub struct PracticeAnswer {
    pub exercise: String,
    pub correct: bool,
    pub mistake: String,
    pub vocab: Option<f64>,
    pub grammar: Option<f64>,
}

/// The evidence in one answer from practice, by its mistake class.
// Spec: PLC-3, PLC-4
pub fn evidence(a: &PracticeAnswer) -> Vec<Obs> {
    let Some(offset) = card_offset(&a.exercise) else { return vec![] };
    let mut out = Vec::new();
    let mut add = |competence: &'static str, difficulty: Option<f64>, correct: bool| {
        if let Some(d) = difficulty {
            out.push(Obs { competence, difficulty: d + offset, correct, weight: 1.0, interview: false });
        }
    };
    let either = a.vocab.or(a.grammar);
    let sounds = matches!(a.exercise.as_str(), "soundPair" | "game:sounds");
    if sounds {
        add("phonological-control", either, a.correct);
        return out;
    }
    if a.correct {
        add("vocabulary-range", a.vocab, true);
        if offset >= 0.0 {
            add("grammatical-accuracy", a.grammar, true);
        }
        if typed(&a.exercise) {
            add("orthographic-control", either, true);
        }
        if picked(&a.exercise) {
            add("vocabulary-control", a.vocab, true);
        }
        return out;
    }
    match a.mistake.as_str() {
        "unknown_word" => add("vocabulary-range", a.vocab, false),
        "lookalike" | "partial" => add("vocabulary-control", a.vocab, false),
        "ending" | "word_order" | "preposition" => add("grammatical-accuracy", a.grammar, false),
        "diacritics" | "typo" => {
            add("orthographic-control", either, false);
            add("vocabulary-range", a.vocab, true);
        }
        "sound_contrast" => add("phonological-control", either, false),
        _ => {}
    }
    out
}

/// A word's difficulty from its rank, or None when it is not among the most
/// common (or is several words, one of them not).
pub fn word_difficulty(pl: &str) -> Option<f64> {
    crate::frequency::rank_of(pl).map(crate::frequency::difficulty)
}

/// The hardest of an item's grammar tags, by level.
fn tags_difficulty(tags: &[GrammarTagId]) -> Option<f64> {
    tags.iter()
        .filter_map(|id| crate::grammar::by_id(*id))
        .filter_map(|t| crate::grammar::level_of(t.key).and_then(level_value))
        .fold(None, |most: Option<f64>, d| Some(most.map_or(d, |m| m.max(d))))
}

/// The cold answers given in practice since `since_ms` (not the interview's,
/// not spoken), each with what it shows: answers given `COLD_GAP_DAYS` or
/// more after the item's last. A first answer follows the lesson that
/// taught the item, so it is not cold.
// Spec: PLC-3
pub fn practice_answers(conn: &mut Conn, since_ms: i64) -> Result<Vec<PracticeAnswer>> {
    #[derive(QueryableByName)]
    struct Row {
        #[diesel(sql_type = diesel::sql_types::Text)]
        item_kind: String,
        #[diesel(sql_type = diesel::sql_types::Text)]
        item_id: String,
        #[diesel(sql_type = diesel::sql_types::Text)]
        exercise: String,
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        correct: i64,
        #[diesel(sql_type = diesel::sql_types::Text)]
        mistake: String,
    }
    let gap = COLD_GAP_DAYS * 86_400_000;
    let rows: Vec<Row> = diesel::sql_query(
        "SELECT a.item_kind, a.item_id, a.exercise, a.correct, a.mistake FROM attempts a
          WHERE a.at >= ?1 AND a.source <> 'placement' AND a.item_kind IN ('word', 'sentence')
            AND EXISTS (SELECT 1 FROM attempts b
                         WHERE b.item_id = a.item_id AND b.at <= a.at - ?2)
            AND NOT EXISTS (SELECT 1 FROM attempts b
                             WHERE b.item_id = a.item_id AND b.at > a.at - ?2
                               AND (b.at < a.at OR (b.at = a.at AND b.id < a.id)))",
    )
    .bind::<diesel::sql_types::BigInt, _>(since_ms)
    .bind::<diesel::sql_types::BigInt, _>(gap)
    .load(conn)?;
    let links = crate::grammar::all_links(conn)?;
    let words: HashMap<String, String> = crate::schema::words::table
        .select((crate::schema::words::id, crate::schema::words::pl))
        .load::<(WordId, String)>(conn)?
        .into_iter()
        .map(|(id, pl)| (id.to_string(), pl))
        .collect();
    Ok(rows
        .into_iter()
        .map(|r| PracticeAnswer {
            vocab: if r.item_kind == "word" { words.get(&r.item_id).and_then(|pl| word_difficulty(pl)) } else { None },
            grammar: links.get(&r.item_id).and_then(|tags| tags_difficulty(tags)),
            exercise: r.exercise,
            correct: r.correct == 1,
            mistake: r.mistake,
        })
        .collect())
}

/// Writing lessons finished since `since_secs`: a pass shows the written
/// competences at the lesson's level, a fail that they are not there yet.
// Spec: PLC-10
pub fn writing_evidence(conn: &mut Conn, since_secs: i64) -> Result<Vec<Obs>> {
    use crate::schema::{checkins, course_lessons, courses, lessons};
    let rows: Vec<(String, Option<String>, Option<String>)> = checkins::table
        .inner_join(lessons::table)
        .left_join(course_lessons::table.on(course_lessons::lesson_id.eq(lessons::id)))
        .left_join(courses::table.on(courses::id.eq(course_lessons::course_id)))
        .filter(lessons::lesson_type.eq("writing"))
        .filter(checkins::finished_at.ge(since_secs))
        .filter(checkins::result.eq_any(["pass", "fail"]))
        .select((checkins::result.assume_not_null(), lessons::level, courses::level.nullable()))
        .load(conn)?;
    let mut out = Vec::new();
    for (result, lesson_level, course_level) in rows {
        let level = lesson_level.or(course_level).as_deref().and_then(level_value).unwrap_or(1.0);
        for competence in WRITTEN {
            out.push(Obs { competence, difficulty: level, correct: result == "pass", weight: 1.0, interview: false });
        }
    }
    Ok(out)
}

// ------------------------------------------------------------- the report

/// One competence in a report.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CompetenceResult {
    pub key: String,
    pub name: String,
    pub bracket: String,
    pub theta: f64,
    pub sd: f64,
    /// The bracket in the last report, if there was one.
    #[serde(default)]
    pub previous: Option<String>,
    pub practice_answers: i64,
    pub practice_right: i64,
    pub interview_answers: i64,
    pub interview_right: i64,
    /// From the rating of the writing: what in it shows this.
    #[serde(default)]
    pub quote: String,
}

/// A bracket reached for the first time in a competence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Milestone {
    pub competence: String,
    pub name: String,
    pub bracket: String,
}

/// The writing asked for, and what was written.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Writing {
    pub task: String,
    pub text: String,
}

/// A placement's report, as stored (`v` 1) and shown.
// Spec: PLC-11
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub v: i64,
    /// first | due | asked
    pub kind: String,
    /// A complete beginner who skipped the interview.
    #[serde(default)]
    pub beginner: bool,
    pub competences: Vec<CompetenceResult>,
    /// What to work on next.
    #[serde(default)]
    pub advice: String,
    #[serde(default)]
    pub writing: Option<Writing>,
    pub xp: i64,
    #[serde(default)]
    pub milestones: Vec<Milestone>,
}

/// A report with its id and when it was taken.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Placement {
    pub id: PlacementId,
    /// Milliseconds since 1970.
    pub at: i64,
    pub day: i64,
    pub report: Report,
}

/// Every placement, newest first.
pub fn all(conn: &mut Conn) -> Result<Vec<Placement>> {
    let rows: Vec<(PlacementId, i64, i64, String)> = placements::table
        .select((placements::id, placements::at, placements::day, placements::report))
        .order(placements::at.desc())
        .load(conn)?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, at, day, json)| serde_json::from_str(&json).ok().map(|report| Placement { id, at, day, report }))
        .collect())
}

pub fn latest(conn: &mut Conn) -> Result<Option<Placement>> {
    Ok(all(conn)?.into_iter().next())
}

/// Where the learner stands before an interview, competence by competence.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Provisional {
    pub key: String,
    pub name: String,
    pub bracket: String,
    pub theta: f64,
    pub sd: f64,
    /// Settled by practice alone: the interview only confirms it.
    pub settled: bool,
    pub practice_answers: i64,
}

/// The evidence since the last placement: the priors and practice's answers.
struct Evidence {
    priors: HashMap<&'static str, Estimate>,
    previous: HashMap<String, String>,
    practice: Vec<Obs>,
}

fn gather(conn: &mut Conn) -> Result<Evidence> {
    let last = latest(conn)?;
    let now = crate::listening::now_ms();
    let since_ms = last.as_ref().map_or(0, |p| p.at);
    let days = last.as_ref().map_or(0, |p| (now - p.at) / 86_400_000);
    let mut priors = HashMap::new();
    let mut previous = HashMap::new();
    for (key, _) in COMPETENCES {
        let found = last.as_ref().and_then(|p| p.report.competences.iter().find(|c| c.key == *key));
        priors.insert(*key, prior(found.map(|c| (c.theta, c.sd)), days));
        if let Some(c) = found {
            previous.insert(c.key.clone(), c.bracket.clone());
        }
    }
    let mut practice: Vec<Obs> = practice_answers(conn, since_ms)?.iter().flat_map(evidence).collect();
    practice.extend(writing_evidence(conn, since_ms / 1000)?);
    Ok(Evidence { priors, previous, practice })
}

/// Where each competence stands from practice alone.
pub fn provisional(conn: &mut Conn) -> Result<Vec<Provisional>> {
    let e = gather(conn)?;
    Ok(COMPETENCES
        .iter()
        .map(|(key, name)| {
            let obs: Vec<&Obs> = e.practice.iter().filter(|o| o.competence == *key).collect();
            let est = estimate(e.priors[key], capped(obs.iter().copied()).iter());
            Provisional {
                key: (*key).into(),
                name: (*name).into(),
                bracket: bracket_of(est.theta).into(),
                theta: est.theta,
                sd: est.sd,
                settled: est.sd < SETTLED_SD,
                practice_answers: count(obs.len()),
            }
        })
        .collect())
}

// ------------------------------------------------------- the interview

/// An answer in the interview, as the screen sends it back.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InterviewAnswer {
    pub competence: String,
    /// checklist | choice | dictation | sounds
    pub kind: String,
    pub difficulty: f64,
    pub prompt: String,
    pub expected: String,
    pub given: String,
    #[serde(default)]
    pub options: Vec<String>,
    /// A checklist's made-up word.
    #[serde(default)]
    pub pseudo: bool,
}

/// Letters apart, for a typed word: how far off it was.
fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let here = row[j];
            row[j] = (row[j] + 1).min(row[j - 1] + 1).min(prev + usize::from(a[i - 1] != b[j - 1]));
            prev = here;
        }
    }
    row[b.len()]
}

/// The interview's answers as evidence, scored by rule. A checklist's yeses
/// are discounted by the made-up words said yes to; a word typed far off
/// was not known, which says nothing about spelling.
// Spec: PLC-8, PLC-9
pub fn score(answers: &[InterviewAnswer]) -> Vec<(Obs, &InterviewAnswer)> {
    let pseudo: Vec<&InterviewAnswer> = answers.iter().filter(|a| a.kind == "checklist" && a.pseudo).collect();
    let false_alarms = real_len(pseudo.iter().filter(|a| a.given == "yes").count());
    let checklist_weight = if pseudo.is_empty() { 1.0 } else { (1.0 - 2.0 * false_alarms / real_len(pseudo.len())).max(0.0) };
    let mut out = Vec::new();
    for a in answers {
        let Some(competence) = COMPETENCES.iter().map(|(k, _)| *k).find(|k| *k == a.competence) else { continue };
        let (correct, weight) = match a.kind.as_str() {
            "checklist" if a.pseudo => continue,
            "checklist" => (a.given == "yes", checklist_weight),
            "choice" | "sounds" => (a.given.trim().to_lowercase() == a.expected.trim().to_lowercase(), 1.0),
            "dictation" => {
                let (expected, given) = (a.expected.trim().to_lowercase(), a.given.trim().to_lowercase());
                if expected == given {
                    (true, 1.0)
                } else {
                    let folded = |s: &str| crate::text::clean(s);
                    let near = folded(&expected) == folded(&given) || edits(&expected, &given) <= 2.max(expected.chars().count() / 4);
                    if !near || given.is_empty() {
                        continue;
                    }
                    (false, 1.0)
                }
            }
            _ => continue,
        };
        if weight <= 0.0 {
            continue;
        }
        out.push((Obs { competence, difficulty: a.difficulty, correct, weight, interview: true }, a));
    }
    out
}

/// The writing's rating: a bracket and a quote for each written competence,
/// and what to work on next.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Rating {
    #[serde(default)]
    pub ratings: Vec<CompetenceRating>,
    #[serde(default)]
    pub advice: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct CompetenceRating {
    pub competence: String,
    pub bracket: String,
    #[serde(default)]
    pub quote: String,
}

/// A rated bracket as evidence: at it, not above it.
fn rated(competence: &'static str, bracket: &str) -> Vec<Obs> {
    let Some(v) = value_of(bracket) else { return vec![] };
    let above = BRACKETS.iter().map(|(_, b)| *b).find(|b| *b > v).unwrap_or(v + 1.0);
    vec![
        Obs { competence, difficulty: v, correct: true, weight: WRITING_WEIGHT, interview: true },
        Obs { competence, difficulty: above, correct: false, weight: WRITING_WEIGHT, interview: true },
    ]
}

/// Everything a finished interview hands in.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finish {
    /// first | due | asked
    pub kind: String,
    #[serde(default)]
    pub beginner: bool,
    #[serde(default)]
    pub answers: Vec<InterviewAnswer>,
    #[serde(default)]
    pub writing: Option<Writing>,
    /// What the learner wants the language for (a first placement).
    #[serde(default)]
    pub goal: String,
}

/// Works out the report from the evidence, the interview and the writing's
/// rating, and writes it with its XP. One transaction.
// Spec: PLC-6, PLC-11, PLC-13, PLC-16, PLC-17
pub fn write(conn: &mut Conn, finish: &Finish, rating: Option<&Rating>) -> Result<Placement> {
    let e = gather(conn)?;
    let earlier = all(conn)?;
    let scored = score(&finish.answers);
    let mut competences = Vec::new();
    for (key, name) in COMPETENCES {
        let mut interview: Vec<Obs> = scored.iter().filter(|(o, _)| o.competence == *key).map(|(o, _)| o.clone()).collect();
        let quote = rating
            .and_then(|r| r.ratings.iter().find(|c| c.competence == *key))
            .map(|c| {
                interview.extend(rated(key, &c.bracket));
                c.quote.clone()
            })
            .unwrap_or_default();
        let practice: Vec<&Obs> = e.practice.iter().filter(|o| o.competence == *key).collect();
        let est = if finish.beginner {
            Estimate { theta: 0.0, sd: 0.5 }
        } else {
            estimate(e.priors[key], capped(practice.iter().copied()).iter().chain(interview.iter()))
        };
        competences.push(CompetenceResult {
            key: (*key).into(),
            name: (*name).into(),
            bracket: bracket_of(est.theta).into(),
            theta: (est.theta * 1000.0).round() / 1000.0,
            sd: (est.sd * 1000.0).round() / 1000.0,
            previous: e.previous.get(*key).cloned(),
            practice_answers: count(practice.len()),
            practice_right: count(practice.iter().filter(|o| o.correct).count()),
            interview_answers: count(scored.iter().filter(|(o, _)| o.competence == *key).count()),
            interview_right: count(scored.iter().filter(|(o, _)| o.competence == *key && o.correct).count()),
            quote,
        });
    }
    // Spec: PLC-17
    let milestones: Vec<Milestone> = competences
        .iter()
        .filter(|c| c.bracket != "Pre-A1")
        // Reached on evidence, not carried over from a starting guess.
        .filter(|c| c.practice_answers + c.interview_answers > 0 || !c.quote.is_empty())
        .filter(|c| {
            let v = value_of(&c.bracket).unwrap_or(0.0);
            !earlier.iter().any(|p| {
                p.report.competences.iter().any(|old| old.key == c.key && value_of(&old.bracket).unwrap_or(0.0) >= v)
            })
        })
        .map(|c| Milestone { competence: c.key.clone(), name: c.name.clone(), bracket: c.bracket.clone() })
        .collect();
    let now = crate::listening::now_ms();
    // Spec: PLC-16
    let paid_lately = earlier.iter().any(|p| p.report.xp > 0 && now - p.at < CADENCE_DAYS * 86_400_000);
    let xp = if paid_lately { 0 } else { XP };
    let report = Report {
        v: 1,
        kind: finish.kind.clone(),
        beginner: finish.beginner,
        competences,
        advice: rating.map(|r| r.advice.clone()).unwrap_or_default(),
        writing: finish.writing.clone().filter(|w| !w.text.trim().is_empty()),
        xp,
        milestones,
    };
    let id = PlacementId::new();
    let day = db::today(conn);
    conn.transaction::<_, Error, _>(|conn| {
        diesel::insert_into(placements::table)
            .values((
                placements::id.eq(id),
                placements::at.eq(now),
                placements::day.eq(day),
                placements::device.eq(crate::sync::device_id(conn)?),
                placements::kind.eq(&report.kind),
                placements::report.eq(serde_json::to_string(&report)?),
            ))
            .execute(conn)?;
        log_answers(conn, &scored, &finish.answers)?;
        if xp > 0 {
            crate::stats::add_xp(conn, day, xp)?;
        }
        crate::xplog::write(conn, day, &id.to_string(), None, "Placement", xp, if xp > 0 { "" } else { "one paid placement a month" })?;
        if finish.kind == "first" && !finish.goal.trim().is_empty() && crate::memories::enabled(conn) {
            crate::memories::add(conn, &format!("Learning for: {}", finish.goal.trim()), "goal", "placement")?;
        }
        Ok(())
    })?;
    Ok(Placement { id, at: now, day, report })
}

/// Every graded answer goes to the learning log (LOG-1), as the interview's.
fn log_answers(conn: &mut Conn, scored: &[(Obs, &InterviewAnswer)], all: &[InterviewAnswer]) -> Result<()> {
    let context = crate::learnlog::resolve(conn, None, None, "placement")?;
    let run = format!("placement-{}", crate::listening::now_ms());
    let signals = crate::learnlog::Signals::default();
    for a in all {
        if a.kind == "checklist" && a.pseudo {
            continue;
        }
        let correct = scored.iter().find(|(_, s)| std::ptr::eq(*s, a)).map(|(o, _)| o.correct).unwrap_or(false);
        let exercise = format!("placement:{}", a.kind);
        let mistake = crate::mistakes::Mistake::default();
        crate::learnlog::write_attempt(
            conn,
            &crate::learnlog::NewAttempt {
                item_kind: "placement",
                item_id: "",
                lesson_id: None,
                exercise: &exercise,
                run: &run,
                correct,
                given: &a.given,
                expected: &a.expected,
                mistake: &mistake,
                signals: &signals,
                options: &a.options,
                grammar: vec![],
                note: a.competence.clone(),
                context: &context,
                prompt: &a.prompt,
                card: None,
                pl: "",
                checkin_id: None,
                verdict: None,
            },
        )?;
    }
    Ok(())
}

// ------------------------------------------------------ the items it asks

/// A word on the checklist: real, from the most common, or made up.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistWord {
    pub word: String,
    pub pseudo: bool,
    pub difficulty: f64,
}

/// Words from a level of the list: ranks whose difficulty lies in
/// [level, level + 1), excluding a few already asked.
fn words_at(level: f64, n: usize, rng: &mut impl rand::Rng) -> Vec<(String, f64)> {
    let mut pool: Vec<(String, f64)> = crate::frequency::lemmas()
        .iter()
        .enumerate()
        .map(|(i, w)| ((*w).to_string(), crate::frequency::difficulty(i + 1)))
        .filter(|(w, d)| *d >= level && *d < level + 1.0 && w.chars().count() >= 3)
        .collect();
    pool.shuffle(rng);
    pool.truncate(n);
    pool
}

/// A checklist around `center`: real words from the level below to the
/// level above, with made-up words among them, shuffled.
// Spec: PLC-8
pub fn checklist(center: f64, settled: bool) -> Vec<ChecklistWord> {
    let mut rng = rand::rng();
    let base = center.floor().clamp(1.0, 5.0);
    let (per_level, pseudo) = if settled { (CONFIRM_ITEMS, 2) } else { (6, 4) };
    let mut out: Vec<ChecklistWord> = [base - 1.0, base, base + 1.0]
        .iter()
        .filter(|l| **l >= 1.0 && **l <= 6.0)
        .flat_map(|l| words_at(*l, per_level, &mut rng))
        .map(|(word, difficulty)| ChecklistWord { word, pseudo: false, difficulty: difficulty + OFFSET_RECOGNITION })
        .collect();
    let mut made: Vec<&str> = crate::frequency::pseudowords().to_vec();
    made.shuffle(&mut rng);
    out.extend(made.into_iter().take(pseudo).map(|w| ChecklistWord { word: w.into(), pseudo: true, difficulty: 0.0 }));
    out.shuffle(&mut rng);
    out
}

/// A word to hear and type.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DictationWord {
    pub word: String,
    pub difficulty: f64,
}

/// Words of a level to hear and type, for spelling.
pub fn dictation(level: f64, n: usize) -> Vec<DictationWord> {
    let mut rng = rand::rng();
    words_at(level.floor().clamp(1.0, 6.0), n, &mut rng)
        .into_iter()
        .filter(|(w, _)| w.chars().count() >= 4)
        .map(|(word, d)| DictationWord { word, difficulty: d + OFFSET_TYPED })
        .collect()
}

/// A sound pair: one of the two words is played; which was it?
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SoundItem {
    pub label: String,
    pub options: Vec<String>,
    pub answer: String,
    pub difficulty: f64,
}

pub fn sounds(n: usize) -> Vec<SoundItem> {
    let mut rng = rand::rng();
    let mut pairs = crate::sounds::built_in();
    pairs.shuffle(&mut rng);
    pairs
        .into_iter()
        .take(n)
        .map(|p| {
            let difficulty = [word_difficulty(&p.a), word_difficulty(&p.b)].into_iter().flatten().fold(1.0, f64::max)
                + OFFSET_RECOGNITION;
            let answer = if rand::Rng::random_bool(&mut rng, 0.5) { p.a.clone() } else { p.b.clone() };
            SoundItem { label: p.label, options: vec![p.a, p.b], answer, difficulty }
        })
        .collect()
}

/// A question with options and its answer, made for a level.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceItem {
    pub prompt: String,
    pub options: Vec<String>,
    pub answer: String,
    #[serde(default)]
    pub difficulty: f64,
}

/// What the model is asked for, for each kind of item.
pub(crate) fn items_prompt(competence: &str, level: &str, n: usize, tags: &[&crate::grammar::Tag], words: &[String]) -> String {
    let language = crate::frequency::LANGUAGE;
    match competence {
        "grammatical-accuracy" => format!(
            "Write {n} multiple-choice grammar questions for a placement test of {language} at CEFR {level}. \
             Each is one natural {language} sentence with one gap (written ___), with an English translation of \
             the whole sentence in brackets after it, and four forms of the same word or phrase to fill it, \
             exactly one right. Test these structures, one per question, in turn:\n{}\n\
             Use everyday words a learner at {level} knows; the wrong options must be real forms that are wrong \
             here. Reply with only JSON: {{\"items\": [{{\"prompt\": \"… ___ … (English …)\", \
             \"options\": [\"…\", \"…\", \"…\", \"…\"], \"answer\": \"…\"}}]}}",
            tags.iter().map(|t| format!("- {} ({})", t.name, t.explain)).collect::<Vec<_>>().join("\n")
        ),
        _ => format!(
            "Write {n} multiple-choice vocabulary questions for a placement test of {language} at CEFR {level}. \
             For each of these {language} words, in turn: the prompt is its English meaning, as a short gloss; \
             the four options are the word and three real {language} words that look or sound like it but mean \
             something else (no forms of the same word); the answer is the word.\nWords: {}\n\
             Reply with only JSON: {{\"items\": [{{\"prompt\": \"…\", \"options\": [\"…\", \"…\", \"…\", \"…\"], \
             \"answer\": \"…\"}}]}}",
            words.join(", ")
        ),
    }
}

/// The items in a reply, each kept only when its answer is one of its
/// options; None when the reply is not readable.
pub(crate) fn parse_items(text: &str) -> Option<Vec<ChoiceItem>> {
    #[derive(Deserialize)]
    struct Reply {
        items: Vec<ChoiceItem>,
    }
    let reply = crate::ai::json_in::<Reply>(text).ok()?;
    Some(reply.items.into_iter().filter(|i| i.options.len() >= 2 && i.options.contains(&i.answer)).collect())
}

/// The structures items at `level` test: the level's own; above the list's
/// highest, its highest, in sentences of the level asked.
pub(crate) fn tags_for(level: f64) -> Vec<&'static crate::grammar::Tag> {
    let tag_level = |t: &crate::grammar::Tag| crate::grammar::level_of(t.key).and_then(level_value).unwrap_or(1.0);
    let top = crate::grammar::TAGS.iter().map(tag_level).filter(|v| *v <= level).fold(1.0, f64::max);
    crate::grammar::TAGS.iter().filter(|t| tag_level(t) == top).collect()
}

/// Items of a level for vocabulary control or grammatical accuracy, made by
/// the chat model; each kept only when its answer is one of its options.
// Spec: PLC-9
pub async fn items(db: &Db, competence: &str, level: &str, n: usize) -> Result<Vec<ChoiceItem>> {
    let value = level_value(level).ok_or_else(|| Error::msg(format!("'{level}' is not a level.")))?;
    let (key, model) = {
        let mut guard = db.lock();
        let conn = &mut *guard;
        (crate::ai::api_key(conn)?, crate::ai::require_model(conn)?)
    };
    let (tags, words) = {
        let mut rng = rand::rng();
        let mut tags = tags_for(value);
        tags.shuffle(&mut rng);
        tags.truncate(n);
        let words: Vec<String> = words_at(value, n, &mut rng).into_iter().map(|(w, _)| w).collect();
        (tags, words)
    };
    let prompt = items_prompt(competence, level, n, &tags, &words);
    let reply = crate::ai::complete_json(&key, &model, &[Wire::user(prompt)], 3000).await?;
    {
        let mut guard = db.lock();
        let _ = crate::costs::record_tokens(&mut guard, crate::costs::PLACEMENT, &model, reply.cost, competence, reply.tokens);
    }
    let parsed = parse_items(&reply.text).ok_or_else(|| {
        crate::diagnostics::unreadable_reply(&format!("Placement items (from {model})"), &reply.text);
        Error::msg("The placement's questions came back unreadable. Try again, or pick another model in Settings → AI.")
    })?;
    // A structure weighs at its level; a word anywhere in its level's ranks,
    // recognised.
    let difficulty = if competence == "grammatical-accuracy" { value } else { value + 0.5 + OFFSET_RECOGNITION };
    let mut rng = rand::rng();
    Ok(parsed
        .into_iter()
        .map(|mut i| {
            i.options.shuffle(&mut rng);
            i.difficulty = difficulty;
            i
        })
        .take(n)
        .collect())
}

/// What the model is asked for a writing task at `level`.
pub(crate) fn writing_task_prompt(level: &str) -> String {
    let language = crate::frequency::LANGUAGE;
    format!(
        "Set a short writing task for a placement test of {language} at CEFR {level}: a real situation and \
         who it is written to, what to get across, and how long (2–3 sentences at A1–A2, a short paragraph \
         from B1). Written in English, for the learner, in two or three sentences. Reply with only JSON: \
         {{\"task\": \"…\"}}"
    )
}

/// The task in a reply, when it is readable and not empty.
pub(crate) fn parse_writing_task(text: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Reply {
        task: String,
    }
    crate::ai::json_in::<Reply>(text).ok().map(|r| r.task.trim().to_string()).filter(|t| !t.is_empty())
}

/// A writing task at a level.
pub async fn writing_task(db: &Db, level: &str) -> Result<String> {
    let (key, model) = {
        let mut guard = db.lock();
        let conn = &mut *guard;
        (crate::ai::api_key(conn)?, crate::ai::require_model(conn)?)
    };
    let prompt = writing_task_prompt(level);
    let reply = crate::ai::complete_json(&key, &model, &[Wire::user(prompt)], 1200).await?;
    {
        let mut guard = db.lock();
        let _ = crate::costs::record_tokens(&mut guard, crate::costs::PLACEMENT, &model, reply.cost, "writing task", reply.tokens);
    }
    parse_writing_task(&reply.text)
        .ok_or_else(|| Error::msg("The writing task came back unreadable. Try again, or pick another model in Settings → AI."))
}

/// The CEFR's descriptors for the written competences, in short, by level.
const DESCRIPTORS: &str = "Sociolinguistic appropriateness — A1: basic everyday politeness (greetings, please, \
thank you). A2: simple everyday exchanges in a neutral register, short social exchanges. B1: a wide range of \
everyday functions in a neutral register, aware of the main politeness conventions. B2: expresses himself or \
herself confidently, clearly and politely in a formal or informal register appropriate to the situation. C1: \
uses language flexibly for social purposes, including emotional, allusive and joking usage. C2: a full grasp of \
register and of the sociocultural implications of what is said.\n\
Coherence and cohesion — A1: links words or groups of words with very basic linear connectors like 'and' or \
'then'. A2: links groups of words with simple connectors like 'and', 'but' and 'because'. B1: links a series \
of shorter elements into a connected, linear sequence of points. B2: uses a limited number of cohesive devices \
to link utterances into clear, coherent discourse. C1: clear, smoothly flowing, well-structured text, with \
controlled use of organisational patterns, connectors and cohesive devices. C2: coherent and cohesive text \
making full and appropriate use of a variety of organisational patterns and a wide range of cohesive devices.\n\
Propositional precision — A1: no descriptor (single words and fixed phrases). A2: communicates what he or she \
wants to say in a simple and direct exchange of limited information on familiar matters. B1: explains the main \
points in an idea or problem with reasonable precision. B2: passes on detailed information reliably. C1: \
qualifies opinions and statements precisely in relation to degrees of certainty. C2: conveys finer shades of \
meaning precisely.";

/// What the model is asked to rate the writing by.
pub(crate) fn rating_prompt(writing: &Writing, level: &str, summary: &str) -> String {
    let language = crate::frequency::LANGUAGE;
    format!(
        "You are rating a learner's writing in {language} for a placement test, against the Common European \
         Framework's descriptors (Companion Volume, 2020). The task was set at {level}.\n\nTask: {}\n\n\
         What they wrote:\n{}\n\nThe descriptors:\n{DESCRIPTORS}\n\n\
         For each of sociolinguistic-appropriateness, coherence-cohesion and propositional-precision, give the \
         highest bracket of Pre-A1, A1, A2, A2+, B1, B1+, B2, B2+, C1, C2 whose descriptor the writing fully \
         meets, and quote the words of theirs that show it (or say what is missing). Judge only what is \
         written; an empty or off-task answer is Pre-A1. Then, from this summary of the rest of their \
         placement, say in two or three plain sentences, to the learner, what to work on next:\n{summary}\n\n\
         Reply with only JSON: {{\"ratings\": [{{\"competence\": \"coherence-cohesion\", \"bracket\": \"A2\", \
         \"quote\": \"…\"}}], \"advice\": \"…\"}}",
        writing.task, writing.text
    )
}

/// Rates the writing against the CEFR's descriptors, and says what to work
/// on next from the whole placement.
// Spec: PLC-10
pub async fn rate(db: &Db, writing: &Writing, level: &str, summary: &str) -> Result<Rating> {
    let (key, model) = {
        let mut guard = db.lock();
        let conn = &mut *guard;
        (crate::ai::api_key(conn)?, crate::ai::require_model(conn)?)
    };
    let prompt = rating_prompt(writing, level, summary);
    let reply = crate::ai::complete_json(&key, &model, &[Wire::user(prompt)], 2500).await?;
    {
        let mut guard = db.lock();
        let _ = crate::costs::record_tokens(&mut guard, crate::costs::PLACEMENT, &model, reply.cost, "rating", reply.tokens);
    }
    crate::ai::json_in::<Rating>(&reply.text).map_err(|_| {
        crate::diagnostics::unreadable_reply(&format!("A placement's rating (from {model})"), &reply.text);
        Error::msg("The rating of your writing came back unreadable. Try again, or pick another model in Settings → AI.")
    })
}

// ------------------------------------------------------------- the status

/// Whether a placement is due, and the latest.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// No placement yet.
    pub first: bool,
    /// `placement.cadence` has passed since the last.
    pub due: bool,
    /// The day the next is due, when there is a last.
    pub due_day: Option<i64>,
    /// A chat model is set: the interview can be made.
    pub ready: bool,
    pub latest: Option<Placement>,
    /// `placement.max-items`: the most items an interview asks.
    pub max_items: usize,
}

// Spec: PLC-15
pub fn status(conn: &mut Conn) -> Result<Status> {
    let latest = latest(conn)?;
    let ready = crate::ai::api_key(conn).is_ok() && crate::ai::require_model(conn).is_ok();
    let due_day = latest.as_ref().map(|p| p.day + CADENCE_DAYS);
    let today = db::today(conn);
    Ok(Status { first: latest.is_none(), due: due_day.is_some_and(|d| today >= d), due_day, ready, latest, max_items: MAX_ITEMS })
}

// ------------------------------------------------------------- commands

pub mod commands {
    use super::*;

    #[tauri::command]
    pub async fn placement_status(db: State<'_, Db>) -> Result<Status> {
        status(&mut db.lock())
    }

    #[tauri::command]
    pub async fn placement_reports(db: State<'_, Db>) -> Result<Vec<Placement>> {
        all(&mut db.lock())
    }

    /// Where each competence stands from practice, before the interview.
    #[tauri::command]
    pub async fn placement_begin(db: State<'_, Db>) -> Result<Vec<Provisional>> {
        provisional(&mut db.lock())
    }

    #[tauri::command]
    pub fn placement_checklist(center: f64, settled: bool) -> Vec<ChecklistWord> {
        checklist(center, settled)
    }

    #[tauri::command]
    pub fn placement_dictation(level: f64, n: usize) -> Vec<DictationWord> {
        dictation(level, n)
    }

    #[tauri::command]
    pub fn placement_sounds(n: usize) -> Vec<SoundItem> {
        sounds(n)
    }

    #[tauri::command]
    pub async fn placement_items(db: State<'_, Db>, competence: String, level: String, n: usize) -> Result<Vec<ChoiceItem>> {
        items(&db, &competence, &level, n.clamp(1, 8)).await
    }

    #[tauri::command]
    pub async fn placement_writing_task(db: State<'_, Db>, level: String) -> Result<String> {
        writing_task(&db, &level).await
    }

    /// Rates the writing (when there is any) and writes the report.
    #[tauri::command]
    pub async fn placement_finish(db: State<'_, Db>, finish: Finish) -> Result<Placement> {
        let rating = match finish.writing.as_ref().filter(|w| !w.text.trim().is_empty() && !finish.beginner) {
            Some(writing) => {
                let summary = {
                    let mut guard = db.lock();
                    provisional(&mut guard)?
                        .iter()
                        .map(|p| format!("{}: {} from practice", p.name, p.bracket))
                        .collect::<Vec<_>>()
                        .join("; ")
                };
                let level = {
                    let mut guard = db.lock();
                    let written = provisional(&mut guard)?;
                    let mean = written.iter().filter(|p| WRITTEN.contains(&p.key.as_str())).map(|p| p.theta).sum::<f64>() / 3.0;
                    bracket_of(mean).to_string()
                };
                Some(rate(&db, writing, &level, &summary).await?)
            }
            None => None,
        };
        write(&mut db.lock(), &finish, rating.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(difficulty: f64, correct: bool) -> Obs {
        Obs { competence: "vocabulary-range", difficulty, correct, weight: 1.0, interview: false }
    }

    // Spec: PLC-6
    #[test]
    fn the_scale_meets_the_pass_share_where_ability_and_difficulty_meet() {
        assert!((chance(2.0, 2.0) - PASS_SHARE).abs() < 1e-9);
        assert!(chance(3.0, 2.0) > PASS_SHARE && chance(1.0, 2.0) < PASS_SHARE);
        assert_eq!(bracket_of(2.7), "A2+");
        assert_eq!(bracket_of(-0.2), "Pre-A1");
        assert_eq!(bracket_of(6.0), "C2");
    }

    // Spec: PLC-6, PLC-13
    #[test]
    fn evidence_moves_the_estimate_both_ways() {
        let start = Estimate { theta: 3.0, sd: 0.5 };
        let right: Vec<Obs> = (0..20).map(|_| obs(3.5, true)).collect();
        let wrong: Vec<Obs> = (0..20).map(|_| obs(2.0, false)).collect();
        let up = estimate(start, &right);
        let down = estimate(start, &wrong);
        assert!(up.theta > 3.3, "{up:?}");
        assert!(down.theta < 2.5, "{down:?}");
        assert!(up.sd < start.sd && down.sd < start.sd);
        // No evidence: the prior, as it was.
        let none = estimate(start, &[]);
        assert!((none.theta - 3.0).abs() < 0.05 && (none.sd - 0.5).abs() < 0.05, "{none:?}");
    }

    // Spec: PLC-19
    #[test]
    fn practice_alone_cannot_carry_a_learner_to_the_top() {
        // Hundreds of right answers on A2–B1 words: high, but not C2.
        let many: Vec<Obs> = (0..400).map(|i| obs(2.0 + f64::from(i % 10) * 0.1, true)).collect();
        let practice = capped(many.iter());
        let total: f64 = practice.iter().map(|o| o.weight).sum();
        assert!((total - PRACTICE_CAP).abs() < 1e-9);
        let est = estimate(prior(None, 0), practice.iter());
        assert!(est.theta < 5.0, "{est:?}");
        // A dozen misses in the interview at B1 bring it down below B1.
        let interview: Vec<Obs> = (0..12).map(|_| Obs { interview: true, ..obs(3.0, false) }).collect();
        let both = estimate(prior(None, 0), practice.iter().chain(interview.iter()));
        assert!(both.theta < 3.0, "{both:?}");
    }

    // Spec: PLC-6
    #[test]
    fn no_evidence_leaves_the_estimate_where_it_was() {
        let start = prior(None, 0);
        assert_eq!(estimate(start, []), start);
        let later = prior(Some((2.6, 0.3)), 60);
        assert_eq!(estimate(later, []).theta, 2.6);
    }

    // Spec: PLC-6
    #[test]
    fn the_last_placement_is_less_sure_as_time_passes() {
        let fresh = prior(Some((3.0, 0.3)), 0);
        let old = prior(Some((3.0, 0.3)), 365);
        assert!(old.sd > fresh.sd && (old.theta - 3.0).abs() < 1e-9);
        assert_eq!(prior(None, 0), Estimate { theta: 1.0, sd: FIRST_SPREAD });
    }

    // Spec: PLC-3, PLC-4
    #[test]
    fn a_mistake_is_evidence_for_the_competence_it_shows() {
        let a = |exercise: &str, correct: bool, mistake: &str| PracticeAnswer {
            exercise: exercise.into(),
            correct,
            mistake: mistake.into(),
            vocab: Some(2.0),
            grammar: Some(3.0),
        };
        let keys = |o: Vec<Obs>| o.into_iter().map(|o| (o.competence, o.correct)).collect::<Vec<_>>();
        assert_eq!(keys(evidence(&a("type", false, "diacritics"))), [("orthographic-control", false), ("vocabulary-range", true)]);
        assert_eq!(keys(evidence(&a("wordOrderTwo", false, "ending"))), [("grammatical-accuracy", false)]);
        assert_eq!(keys(evidence(&a("recognise", false, "unknown_word"))), [("vocabulary-range", false)]);
        assert_eq!(keys(evidence(&a("soundPair", false, "sound_contrast"))), [("phonological-control", false)]);
        // Speaking and conversations are not evidence.
        assert!(evidence(&a("sayIt", true, "")).is_empty());
        assert!(evidence(&a("checkin", true, "")).is_empty());
        // Recognising is easier than typing the same word.
        let seen = evidence(&a("recognise", true, ""));
        let typed = evidence(&a("type", true, ""));
        let range = |o: &[Obs]| o.iter().find(|o| o.competence == "vocabulary-range").unwrap().difficulty;
        assert!(range(&seen) < range(&typed));
    }

    // Spec: PLC-8
    #[test]
    fn made_up_words_said_yes_to_discount_the_checklist() {
        let word = |given: &str, pseudo: bool| InterviewAnswer {
            competence: "vocabulary-range".into(),
            kind: "checklist".into(),
            difficulty: 2.0,
            given: given.into(),
            pseudo,
            ..Default::default()
        };
        let honest = [word("yes", false), word("no", false), word("no", true), word("no", true)];
        let s = score(&honest);
        assert_eq!(s.len(), 2, "made-up words are not evidence themselves");
        assert!(s.iter().all(|(o, _)| o.weight == 1.0));
        let yes_to_all = [word("yes", false), word("yes", false), word("yes", true), word("yes", true)];
        assert!(score(&yes_to_all).is_empty(), "yes to every made-up word: the checklist shows nothing");
    }

    // Spec: PLC-9
    #[test]
    fn a_word_typed_far_off_says_nothing_about_spelling() {
        let typed = |given: &str| InterviewAnswer {
            competence: "orthographic-control".into(),
            kind: "dictation".into(),
            difficulty: 2.5,
            expected: "dziewczyna".into(),
            given: given.into(),
            ..Default::default()
        };
        assert!(score(&[typed("dziewczyna")])[0].0.correct);
        assert!(!score(&[typed("dziewczna")])[0].0.correct);
        assert!(score(&[typed("kot")]).is_empty());
    }

    #[test]
    fn every_bracket_and_competence_is_named() {
        assert_eq!(BRACKETS.len(), 10);
        assert_eq!(COMPETENCES.len(), 8);
        for w in WRITTEN {
            assert!(COMPETENCES.iter().any(|(k, _)| k == w));
        }
        for level in crate::levels::LEVELS {
            assert!(level_value(level).is_some());
        }
    }
}
