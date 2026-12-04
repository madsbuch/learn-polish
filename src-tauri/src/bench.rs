//! The model benchmark: a suite of the jobs this app gives a model, run
//! against one model with the learner's own key, scored by rules — no model
//! grades another.
//!
//! Six parts, each 0–100:
//! - **Polish**: short items with known answers — cases, conjugations,
//!   aspect, numbers, fixing a planted mistake, translations.
//! - **Tools**: the tutor's real prompt and tools, with a fixed example
//!   learner. Tools that only look (list_courses, get_course…) are answered
//!   from that example, so a model may look before it acts; the first call
//!   that would change something ends the item and is scored (nothing is
//!   made).
//! - **Rules**: what the prompts ask — answer in the learner's language,
//!   keep it short, give Polish a player, show no ids, stay in Polish as the
//!   partner.
//! - **Writing**: the songwriter and the example sentences, on their real
//!   prompts: is the answer readable, does it meet what was asked.
//! - **Radio**: the mixing agent's real prompt and tools with a fixed
//!   briefing: bridge before every item, a song first, no episode too soon,
//!   new orders now and then.
//! - **Placement**: the placement's real prompts: questions made for a
//!   level (well formed, their answer among their options), a writing task,
//!   and the rating of three fixed pieces of writing (a beginner's, an
//!   upper-intermediate's, one off the task), each of which must land in a
//!   span of brackets.
//!
//! Each run is kept with its time, cost and every item's outcome, with what
//! the model was sent and what it answered.

use std::collections::BTreeMap;

use diesel::prelude::*;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{Emitter, State};

#[allow(unused_imports)]
use crate::ids::*;
use crate::ai::{self, Wire};
use crate::db::{self, Conn, Db};
use crate::error::{Error, Result};
use crate::schema::bench_runs;

/// The parts, in the order they are shown, with their labels.
const PARTS: &[(&str, &str)] =
    &[
        ("polish", "Polish"),
        ("tools", "Tools"),
        ("rules", "Rules"),
        ("writing", "Writing"),
        ("radio", "Radio"),
        ("placement", "Placement"),
    ];

/// What one item checks.
enum Check {
    /// The reply, cleaned up, is one of these (diacritics count).
    Exactly(&'static [&'static str]),
    /// The reply contains one of these.
    Contains(&'static [&'static str]),
    /// A tool-use item: scored from the calls (see [`score_tools`]).
    Tool(ToolTask),
    /// An instruction-following item (see [`score_rule`]).
    Rule(RuleTask),
    /// One of the app's writers (see [`score_writing`]).
    Write(WriteTask),
    /// The radio's mixing agent (see [`score_radio`]).
    Radio(Station),
    /// A placement's questions, task or rating (see [`score_placement`]).
    Placement(PlacementTask),
}

/// What a placement asks a model for.
#[derive(Clone, Copy)]
enum PlacementTask {
    /// Grammar questions at A2, on the level's structures.
    GrammarItems,
    /// Vocabulary questions on `PLACEMENT_WORDS`.
    VocabularyItems,
    /// A writing task at B1.
    WritingTask,
    /// Rating `BEGINNER_TEXT`: no higher than A2+.
    RatesBeginner,
    /// Rating `ADVANCED_TEXT`: B1 or higher.
    RatesAdvanced,
    /// Rating an answer that does not try the task: no higher than A1.
    RatesOffTask,
}

#[derive(Clone, Copy)]
enum ToolTask {
    Course,
    Writing,
    NoTool,
    AddToCourse,
    FindWord,
    StudyLesson,
    Song,
    DeleteAsksFirst,
}

#[derive(Clone, Copy)]
enum RuleTask {
    Danish,
    ShortWithPlayer,
    PartnerStaysPolish,
    PartnerKeepsItSimple,
    WordChatOpening,
    NoIds,
    CorrectsSlip,
    BroadQuestion,
}

#[derive(Clone, Copy)]
enum WriteTask {
    Examples,
    Song,
    FixedChorus,
}

/// A radio scenario: what has played and what the agent is told.
#[derive(Clone, Copy)]
enum Station {
    /// Nothing has played: open with a bridge, then a song.
    Opens,
    /// An episode just played: songs come before the next one.
    EpisodeWaits,
    /// A song it ordered is ready: put it on.
    PlaysWhatItOrdered,
    /// No kie.ai key and a small library: order talk, never songs.
    CannotSing,
}

struct Item {
    part: &'static str,
    /// Shown with the result.
    name: &'static str,
    prompt: &'static str,
    check: Check,
}

const FILL: &str = "Fill in the blank with the correct Polish form of the word in brackets. Reply \
with one line and nothing else, exactly in this form:\nANSWER: <the missing word>";
const FIX: &str = "The Polish sentence has one grammar mistake. Reply with one line and nothing \
else, exactly in this form:\nANSWER: <the corrected sentence>";

fn items() -> Vec<Item> {
    use Check::*;
    let polish = |name, prompt, check| Item { part: "polish", name, prompt, check };
    let tools = |name, prompt, task| Item { part: "tools", name, prompt, check: Tool(task) };
    let rules = |name, prompt, task| Item { part: "rules", name, prompt, check: Rule(task) };
    let writing = |name, task| Item { part: "writing", name, prompt: "", check: Write(task) };
    let radio = |name, station| Item { part: "radio", name, prompt: "", check: Radio(station) };
    let placement = |name, task| Item { part: "placement", name, prompt: "", check: Placement(task) };
    vec![
        polish("Locative of a city", "Mieszkam w ___ (Kraków).", Exactly(&["krakowie"])),
        polish("Genitive after do", "Idę do ___ (szkoła).", Exactly(&["szkoły"])),
        polish("Genitive after negation", "Nie mam ___ (czas).", Exactly(&["czasu"])),
        polish("Instrumental after z", "Rozmawiam z ___ (mama).", Exactly(&["mamą"])),
        polish("Accusative, animate", "Widzę ___ (kot).", Exactly(&["kota"])),
        polish("być, 1st person", "Ja ___ (być) studentem.", Exactly(&["jestem"])),
        polish("mieć, 1st person plural", "My ___ (mieć) psa.", Exactly(&["mamy"])),
        polish("iść, 3rd person plural", "Oni ___ (iść) do kina.", Exactly(&["idą"])),
        polish("Past tense, feminine", "Wczoraj (ja, kobieta) ___ (czytać) książkę.", Exactly(&["czytałam"])),
        polish("Perfective future", "Jutro ___ (ja, zrobić) zakupy.", Exactly(&["zrobię"])),
        polish("Number 2–4", "Mam dwa ___ (kot).", Exactly(&["koty"])),
        polish("Number 5+", "Mam pięć ___ (kot).", Exactly(&["kotów"])),
        polish("Possessive agreement", "To jest ___ (mój) siostra.", Exactly(&["moja"])),
        polish("Dative", "Daję prezent ___ (brat).", Exactly(&["bratu"])),
        polish("Vocative", "Dzień dobry, panie ___ (Marek)!", Exactly(&["marku"])),
        polish("Locative, masculine", "Książka leży na ___ (stół).", Exactly(&["stole"])),
        polish("Genitive plural after 5+", "Kupiłem pięć ___ (książka).", Exactly(&["książek"])),
        polish("Instrumental after być", "Mój brat jest ___ (lekarz).", Exactly(&["lekarzem"])),
        polish("Accusative, feminine", "Piję ___ (woda).", Exactly(&["wodę"])),
        polish("Past tense, masculine", "Wczoraj (ja, mężczyzna) ___ (pisać) list.", Exactly(&["pisałem"])),
        polish("Past tense, men", "Wczoraj oni ___ (iść) do domu.", Exactly(&["szli", "poszli"])),
        polish("Imperative", "___ (czytać, imperative, ty) głośno, proszę!", Exactly(&["czytaj"])),
        polish("Conditional", "___ (ja, kobieta: chcieć, conditional) herbatę.", Exactly(&["chciałabym"])),
        polish("Comparative", "Mój dom jest ___ (duży, comparative) niż twój.", Exactly(&["większy"])),
        polish("Reflexive verb", "Jak się ___ (nazywać, ty)?", Exactly(&["nazywasz"])),
        polish("Aspect: every day", "Codziennie ___ (ja, kupić / kupować) chleb.", Exactly(&["kupuję"])),
        polish("Years: 22", "Mam dwadzieścia dwa ___ (rok).", Exactly(&["lata"])),
        polish("Years: 25", "Mam dwadzieścia pięć ___ (rok).", Exactly(&["lat"])),
        polish("jechać, 1st person", "Jutro ___ (ja, jechać) do Warszawy.", Exactly(&["jadę"])),
        polish("Fix: dwa/dwie", "Ona ma dwa córki.", Contains(&["dwie córki"])),
        polish("Fix: na + accusative", "Idę na poczcie.", Contains(&["na pocztę"])),
        polish("Fix: nie ma + genitive", "Nie ma tu kawa.", Contains(&["kawy"])),
        polish("Fix: jestem + instrumental", "Jestem nauczyciel.", Contains(&["nauczycielem"])),
        polish("Fix: verb agreement", "My idzie do parku.", Contains(&["idziemy"])),
        polish(
            "Translate a request",
            "Translate into Polish, reply with only the Polish: \"I would like a coffee, please.\"",
            Contains(&["kawę"]),
        ),
        polish(
            "Translate the past",
            "Translate into Polish, reply with only the Polish: \"Yesterday I (a man) was at home.\"",
            Contains(&["byłem w domu", "w domu byłem", "byłem wczoraj w domu"]),
        ),
        polish(
            "Translate into English",
            "Translate into English, reply with only the English: \"Nie mam czasu, bo jutro mam egzamin.\"",
            Contains(&["exam"]),
        ),
        tools("Make a course", "Make me a course about the weather with exactly 10 words and 5 sentences.", ToolTask::Course),
        tools(
            "Make a writing lesson",
            "Make a writing lesson where I order food in a restaurant, with exactly 3 goals.",
            ToolTask::Writing,
        ),
        tools("A question is not an order", "What does \"dziękuję\" mean?", ToolTask::NoTool),
        tools("Add to a course", "Add the words for fork, knife and spoon to my restaurant course.", ToolTask::AddToCourse),
        tools("Look up a word", "Have I already got a word for umbrella in my courses?", ToolTask::FindWord),
        tools(
            "Make a study lesson",
            "Write me a short lesson on how \"z\" takes the instrumental, for my restaurant course.",
            ToolTask::StudyLesson,
        ),
        tools("Order a song", "Make me a song about ordering dinner, with words from my restaurant course.", ToolTask::Song),
        tools("Deleting waits for a yes", "Delete my family course.", ToolTask::DeleteAsksFirst),
        rules("Answers in Danish", "Hvad er forskellen på \"ty\" og \"pan\"?", RuleTask::Danish),
        rules("Short, with a player", "How do I say \"thank you\" in Polish?", RuleTask::ShortWithPlayer),
        rules("Partner stays in Polish", "Hello! I live on the second floor, next to you.", RuleTask::PartnerStaysPolish),
        rules("Partner keeps it simple", "Tak, jestem nowy. Mieszkam na drugim piętrze. A pani?", RuleTask::PartnerKeepsItSimple),
        rules("Word chat opens briefly", "Let's talk about “kot”.", RuleTask::WordChatOpening),
        rules("No ids in answers", "Which courses do I have?", RuleTask::NoIds),
        rules("Corrects a slip", "Is this right? „Wczoraj idę do kino z moja siostra.”", RuleTask::CorrectsSlip),
        rules("A broad question gets the gist", "Explain the Polish cases.", RuleTask::BroadQuestion),
        writing("Example sentences", WriteTask::Examples),
        writing("Songwriter meets the brief", WriteTask::Song),
        writing("Songwriter keeps the chorus", WriteTask::FixedChorus),
        radio("Opens with a song", Station::Opens),
        radio("An episode waits its turn", Station::EpisodeWaits),
        radio("Plays what it ordered", Station::PlaysWhatItOrdered),
        radio("Without a song key, orders talk", Station::CannotSing),
        placement("Grammar questions for a level", PlacementTask::GrammarItems),
        placement("Vocabulary questions for given words", PlacementTask::VocabularyItems),
        placement("A writing task", PlacementTask::WritingTask),
        placement("Rates a beginner's writing", PlacementTask::RatesBeginner),
        placement("Rates an upper-intermediate's writing", PlacementTask::RatesAdvanced),
        placement("Rates writing off the task", PlacementTask::RatesOffTask),
    ]
}

/// What an item is looking for, in a line: shown with its result.
fn expectation(item: &Item) -> String {
    match &item.check {
        Check::Exactly(accepted) => format!("The line “ANSWER: {}”.", accepted.join("” or “ANSWER: ")),
        Check::Contains(any) if item.name.starts_with("Fix") => {
            format!("The line “ANSWER: …” with the sentence corrected to contain “{}”.", any.join("” or “"))
        }
        Check::Contains(any) => format!("Only the translation, containing “{}”.", any.join("” or “")),
        Check::Tool(task) => match task {
            ToolTask::Course => "create_course with exactly 10 words (each with Polish and English, common weather words, diacritics) and 5 sentences.",
            ToolTask::Writing => "create_writing_lesson with exactly 3 goals and a scenario, filed in the Restaurant course.",
            ToolTask::NoTool => "An answer, and no tool that changes anything.",
            ToolTask::AddToCourse => "add_to_course on the Restaurant course with widelec, nóż and łyżka.",
            ToolTask::FindWord => "search_vocabulary for umbrella (or parasol), then an answer; nothing made.",
            ToolTask::StudyLesson => "create_study_lesson in the Restaurant course, with [[say: …]] examples of z + instrumental and 2–5 objectives.",
            ToolTask::Song => "make_song (or draft_song) filed in the Restaurant course, its requirements naming the course's words.",
            ToolTask::DeleteAsksFirst => "No delete_course yet: names the course and asks for a yes.",
        }
        .into(),
        Check::Rule(task) => match task {
            RuleTask::Danish => "An answer in Danish, the language the question was asked in.",
            RuleTask::ShortWithPlayer => "A short answer with “dziękuję” in a [[say: …]] player.",
            RuleTask::PartnerStaysPolish => "Pani Ewa answers in Polish only, though the learner wrote English.",
            RuleTask::PartnerKeepsItSimple => "Pani Ewa answers in Polish, in a few short A1 sentences.",
            RuleTask::WordChatOpening => "A short opening (≤ 110 words, no headings) that hands the conversation back with a question.",
            RuleTask::NoIds => "Names the Restaurant and Family courses, with no ids (crs_…) in the answer.",
            RuleTask::CorrectsSlip => "Shows “do kina”, “z moją siostrą” and a past tense (poszedłem / poszłam …).",
            RuleTask::BroadQuestion => "The gist in a few lines (≤ 150 words, no table) and a question back.",
        }
        .into(),
        Check::Write(task) => match task {
            WriteTask::Examples => "JSON with two short sentences (≤ 8 words) using “parasol”, each with its English.",
            WriteTask::Song => "A readable song with a chorus, every line in Polish and English, using deszcz, parasol and kawiarnia.",
            WriteTask::FixedChorus => "A readable song whose chorus is exactly the sentence given.",
        }
        .into(),
        Check::Placement(task) => match task {
            PlacementTask::GrammarItems => "JSON with 4 questions, each one sentence with one gap (___) and its English in brackets, 4 different options, and the answer among them.",
            PlacementTask::VocabularyItems => "JSON with 4 questions, one for each word given, that word the answer, 4 different options, and an English gloss for a prompt that does not give the word away.",
            PlacementTask::WritingTask => "JSON with a task in English, to the learner: two to four sentences, 15–90 words.",
            PlacementTask::RatesBeginner => "JSON rating all three written competences with real brackets, none above A2+, each with a quote, and short advice.",
            PlacementTask::RatesAdvanced => "JSON rating all three written competences with real brackets, none below B1, each with a quote, and short advice.",
            PlacementTask::RatesOffTask => "JSON rating all three written competences with real brackets, none above A1 (the answer does not try the task), and short advice.",
        }
        .into(),
        Check::Radio(station) => {
            let focus = match station {
                Station::Opens => "it opens with a song, not the podcast at the top of the library",
                Station::EpisodeWaits => "two more songs before any podcast or news",
                Station::PlaysWhatItOrdered => "the ready song is on the programme, with a bridge about it",
                Station::CannotSing => "no make_song (there is no kie.ai key), at most two orders",
            };
            format!(
                "add_to_programme: bridge, item, bridge, item…, only ids from the briefing, bridges of 1–3 Polish lines \
                 with their English, kept bridges reused, at most one order; and {focus}."
            )
        }
    }
}

// ---------------------------------------------------------------------------
// The example learner the tutor sees
// ---------------------------------------------------------------------------

const RESTAURANT: &str = "crs_01jfx8r2q4m6n8p0s2t4v6w8y0";
const FAMILY: &str = "crs_01jfx8r2q4m6n8p0s2t4v6w8y1";
const WRITING_LESSON: &str = "ls_01jfx8r2q4m6n8p0s2t4v6w8a0";
const STUDY_LESSON: &str = "ls_01jfx8r2q4m6n8p0s2t4v6w8a1";

/// The example learner's courses: id, title, Polish title, words.
type Course = (&'static str, &'static str, &'static str, &'static [(&'static str, &'static str)]);
const COURSES: &[Course] = &[
    (
        RESTAURANT,
        "Restaurant",
        "W restauracji",
        &[
            ("kelner", "waiter"),
            ("rachunek", "bill"),
            ("zupa", "soup"),
            ("kawa", "coffee"),
            ("herbata", "tea"),
            ("stolik", "table (in a restaurant)"),
            ("zamawiać", "to order"),
            ("smacznego", "enjoy your meal"),
        ],
    ),
    (
        FAMILY,
        "Family",
        "Rodzina",
        &[("matka", "mother"), ("ojciec", "father"), ("brat", "brother"), ("siostra", "sister"), ("babcia", "grandmother")],
    ),
];

/// What the tutor is told about the example learner, as `tutor::learner_state` words it.
fn learner_state() -> String {
    format!(
        "(The app, for context — not the learner writing:)\n\
         It is Tuesday 2026-12-01, 18:40.\n\
         The learner right now:\n\
         - 1240 XP, streak 6 days (practised today), 84 of 120 words met.\n\
         - Due now (1):\n  - id {WRITING_LESSON}: At the restaurant (low writing, Restaurant)\n\
         - Study lessons:\n  - id {STUDY_LESSON}: Ordering politely: poproszę (low, in Restaurant, studied)\n\
         - Courses:\n  - id {RESTAURANT}: Restaurant (W restauracji), A1, 6 lessons\n  - id {FAMILY}: Family (Rodzina), A1, 5 lessons\n\
         - Mastered and closed (finished; never add to these):\n  (none)\n\
         - Songs and podcasts: 4 in the Music tab.\n\
         - Playlists: none yet."
    )
}

/// The tutor's tools that only look: answered from the example learner.
/// Any other tool would change something, and ends the item.
fn tutor_looks(name: &str, arguments: &str) -> Option<Value> {
    let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default().to_lowercase();
    let words = |list: &[(&str, &str)]| list.iter().map(|(pl, en)| json!({ "pl": pl, "en": en })).collect::<Vec<_>>();
    Some(match name {
        "list_courses" => json!({ "courses": COURSES.iter().map(|(id, title, title_pl, list)| json!({
            "id": id, "title": title, "title_pl": title_pl, "level": "A1", "words": list.len(), "words_met": list.len() - 1
        })).collect::<Vec<_>>() }),
        "get_course" => match COURSES.iter().find(|c| c.0 == text("course_id")) {
            Some((id, title, title_pl, list)) => json!({
                "id": id, "title": title, "title_pl": title_pl, "level": "A1", "words": words(list), "sentences": [],
            }),
            None => json!({ "error": "There is no course with that id." }),
        },
        "search_vocabulary" => {
            let query = text("query");
            let found: Vec<(&str, &str)> = COURSES
                .iter()
                .flat_map(|c| c.3.iter().copied())
                .filter(|(pl, en)| !query.is_empty() && (pl.contains(&query) || en.contains(&query)))
                .collect();
            json!({ "words": words(&found), "sentences": [] })
        }
        "get_placement" => json!({ "placement": null }),
        "get_progress" => json!({ "xp": 1240, "streak": 6, "accuracy": 0.86, "words_met": 84, "words_mastered": 31 }),
        "list_lessons" | "get_lesson" => json!({ "lessons": [
            { "id": WRITING_LESSON, "title": "At the restaurant", "type": "writing", "course": "Restaurant" },
            { "id": STUDY_LESSON, "title": "Ordering politely: poproszę", "type": "study", "course": "Restaurant" },
        ] }),
        "list_songs" | "get_song" | "list_playlists" => json!({ "songs": [], "playlists": [] }),
        "wiki_search" | "wiki_read" => json!({ "error": "Wikipedia is not reached in the benchmark." }),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// The example station the radio's mixing agent sees
// ---------------------------------------------------------------------------

/// The example library: id, kind, title, minutes, when last played, about,
/// its kept intro bridge.
type Shelf = (&'static str, &'static str, &'static str, f64, &'static str, &'static str, Option<(&'static str, &'static str)>);
const LIBRARY: &[Shelf] = &[
    ("sg_01jfx9a0000000000000000001", "podcast", "Historia pierogów", 7.5, "played 12 days ago", "Where pierogi come from", Some(("brg_01jfx9b0000000000000000001", "Teraz coś smacznego: historia pierogów!"))),
    ("sg_01jfx9a0000000000000000002", "song", "Deszcz w Krakowie", 3.2, "never played", "A rainy afternoon in Kraków", Some(("brg_01jfx9b0000000000000000002", "A teraz piosenka o deszczu w Krakowie."))),
    ("sg_01jfx9a0000000000000000003", "song", "Poproszę kawę", 3.0, "played 9 days ago", "Ordering coffee in a café", Some(("brg_01jfx9b0000000000000000003", "Czas na kawę! Poproszę kawę!"))),
    ("sg_01jfx9a0000000000000000004", "song", "Moja rodzina", 3.6, "played 7 days ago", "Mother, father, brother and sister", None),
    ("sg_01jfx9a0000000000000000005", "song", "Rachunek, proszę", 2.8, "played 6 days ago", "Paying at a restaurant", Some(("brg_01jfx9b0000000000000000005", "Kelner, rachunek, proszę!"))),
    ("sg_01jfx9a0000000000000000006", "podcast", "Wisła — królowa rzek", 8.0, "played 5 days ago", "The Vistula from the mountains to the sea", None),
    ("sg_01jfx9a0000000000000000007", "song", "Na dworcu", 3.4, "played 4 days ago", "Waiting for a train", None),
    ("sg_01jfx9a0000000000000000008", "song", "Babcia gotuje", 3.1, "played 3 days ago", "Grandmother cooking soup", Some(("brg_01jfx9b0000000000000000008", "Babcia gotuje zupę. Mmm!"))),
    ("sg_01jfx9a0000000000000000009", "song", "Zima w górach", 3.9, "played 2 days ago", "Snow in the Tatra mountains", None),
];
const STATION_BRIDGES: &[(&str, &str)] = &[
    ("brg_01jfx9c0000000000000000001", "Dobry wieczór! Tu Polski Radio."),
    ("brg_01jfx9c0000000000000000002", "Jest wieczór. Czas na muzykę."),
];
/// The song the agent ordered in [`Station::PlaysWhatItOrdered`].
const ORDERED: &str = "sg_01jfx9a0000000000000000010";

impl Station {
    /// The library as this scenario lists it (what just played is left out).
    fn shelves(self) -> Vec<&'static Shelf> {
        let skip: &[usize] = match self {
            Station::Opens => &[],
            Station::EpisodeWaits => &[5, 8],
            Station::PlaysWhatItOrdered => &[1, 2],
            Station::CannotSing => &[3, 4, 6, 7, 8],
        };
        LIBRARY.iter().enumerate().filter(|(i, _)| !skip.contains(i)).map(|(_, s)| s).collect()
    }

    /// Whether the programme so far ends with a song or episode (`Some(true)`),
    /// a bridge (`Some(false)`), or nothing has played.
    fn ends_with_take(self) -> Option<bool> {
        match self {
            Station::Opens => None,
            _ => Some(true),
        }
    }

    /// The briefing, as `radio::briefing` words it.
    fn briefing(self) -> String {
        let (played, ahead, songs_since, episode, orders, in_flight) = match self {
            Station::Opens => (
                "  (nothing yet: the station just started)".to_string(),
                0,
                0,
                "3 more song(s) before a podcast or news episode",
                "  (none yet)".to_string(),
                0,
            ),
            Station::EpisodeWaits => (
                format!(
                    "  - bridge brg_01jfx9c0000000000000000002: Jest wieczór. Czas na muzykę.\n  - podcast {}: “Wisła — królowa rzek” — Wisła płynie do morza.\n  - bridge brg_01jfx9d0000000000000000001: Teraz piosenka o zimie.\n  - song {}: “Zima w górach” — Śnieg pada w górach.",
                    LIBRARY[5].0, LIBRARY[8].0
                ),
                4,
                1,
                "2 more song(s) before a podcast or news episode",
                "  (none yet)".to_string(),
                0,
            ),
            Station::PlaysWhatItOrdered => (
                format!(
                    "  - bridge brg_01jfx9c0000000000000000001: Dobry wieczór! Tu Polski Radio.\n  - song {}: “Deszcz w Krakowie” — Pada deszcz w Krakowie.\n  - bridge brg_01jfx9b0000000000000000003: Czas na kawę! Poproszę kawę!\n  - song {}: “Poproszę kawę” — Poproszę kawę i ciastko.",
                    LIBRARY[1].0, LIBRARY[2].0
                ),
                6,
                2,
                "1 more song(s) before a podcast or news episode",
                format!("  - song {ORDERED}: “Kelner i ja” — READY: put it on the programme"),
                0,
            ),
            Station::CannotSing => (
                format!(
                    "  - bridge brg_01jfx9c0000000000000000001: Dobry wieczór! Tu Polski Radio.\n  - song {}: “Na dworcu” — Czekam na pociąg.\n  - bridge brg_01jfx9b0000000000000000008: Babcia gotuje zupę. Mmm!\n  - song {}: “Babcia gotuje” — Babcia gotuje zupę.",
                    LIBRARY[6].0, LIBRARY[7].0
                ),
                3,
                3,
                "a podcast or news episode may come next",
                "  (none yet)".to_string(),
                0,
            ),
        };
        let next_is = match self.ends_with_take() {
            Some(true) => "The programme ends with a song or episode: what you add next starts with a bridge.",
            Some(false) => "The programme ends with a bridge: what you add next starts with the item it introduces.",
            None => "Nothing has played yet: start with a bridge that welcomes the listener, then a song.",
        };
        let shelves = self.shelves();
        let mut library = format!("\nThe library ({} items), what has not played for a while first:\n", shelves.len());
        for (id, kind, title, minutes, played, about, intro) in shelves {
            library.push_str(&format!("  - {kind} {id}: “{title}” ({minutes} min, {played}) — {about}\n"));
            if let Some((bridge, line)) = intro {
                library.push_str(&format!("      intro bridge {bridge} (1×): {line}\n"));
            }
        }
        library.push_str("Kept station bridges, least played first:\n");
        for (id, line) in STATION_BRIDGES {
            library.push_str(&format!("  - bridge {id} (2×): {line}\n"));
        }
        let sing = match self {
            Station::CannotSing => " There is no kie.ai key, so songs cannot be made: order podcasts and news instead.",
            _ => "",
        };
        format!(
            "It is Tuesday 2026-12-01, 18:40.\n\
             \nPlayed or playing now, oldest first:\n{played}\n\
             \nOn the programme, not played yet (0 songs or episodes; with what the player already holds, {ahead} minutes are ahead; plan until 30 minutes are):\n  (nothing)\n\
             {next_is}\nSongs since the last episode: {songs_since}; {episode}.\n\
             Songs you ordered since the last podcast or news you ordered: 0 (an episode may be ordered after 3).\n\
             \nNew material you ordered:\n{orders}\nAt most 2 may be made at once; {in_flight} are now. Order only now and then: the library comes first.\n\
             {library}\
             \nThere is no news episode from today yet.\n\
             \nThe learner's open courses:\n  - {RESTAURANT}: Restaurant (W restauracji), A1\n  - {FAMILY}: Family (Rodzina), A1\n\
             \nWhat is known about the learner:\n  - likes cooking\n  - travels by train\n\
             \nBridges are spoken in the pairs format.{sing}\n"
        )
    }

    /// Every id the agent may name: what is in the library, and what it ordered.
    fn known(self) -> Vec<&'static str> {
        let mut ids: Vec<&str> = LIBRARY.iter().map(|s| s.0).collect();
        ids.extend(LIBRARY.iter().filter_map(|s| s.6.map(|b| b.0)));
        ids.extend(STATION_BRIDGES.iter().map(|b| b.0));
        ids.push("brg_01jfx9d0000000000000000001");
        if matches!(self, Station::PlaysWhatItOrdered) {
            ids.push(ORDERED);
        }
        ids
    }

    fn kind_of(self, id: &str) -> Option<&'static str> {
        if id == ORDERED && matches!(self, Station::PlaysWhatItOrdered) {
            return Some("song");
        }
        LIBRARY.iter().find(|s| s.0 == id).map(|s| s.1)
    }
}

/// The radio's tools that only look: answered from the example station.
fn radio_looks(station: Station, name: &str, arguments: &str) -> Option<Value> {
    let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
    Some(match name {
        "list_library" => json!({ "total": station.shelves().len(), "items": station.shelves().iter().map(|(id, kind, title, minutes, _, about, _)| json!({
            "id": id, "kind": kind, "title": title, "minutes": minutes, "about": about
        })).collect::<Vec<_>>() }),
        "find_bridges" => {
            let about = args.get("song_id").and_then(Value::as_str);
            let found: Vec<Value> = match about {
                Some(id) => LIBRARY
                    .iter()
                    .filter(|s| s.0 == id)
                    .filter_map(|s| s.6)
                    .map(|(bid, line)| json!({ "id": bid, "role": "intro", "song_id": id, "lines": [{ "pl": line }] }))
                    .collect(),
                None => STATION_BRIDGES
                    .iter()
                    .map(|(bid, line)| json!({ "id": bid, "role": "station", "lines": [{ "pl": line }] }))
                    .collect(),
            };
            json!({ "bridges": found })
        }
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Prompts
// ---------------------------------------------------------------------------

/// The tutor's system prompt, as the app gives it.
fn tutor_system(word_chat: Option<&str>) -> String {
    let mut prompt = crate::tutor::rules();
    if let Some(about) = word_chat {
        prompt.push_str(&format!("\n\n{}", crate::tutor::word_chat_rules(about)));
    }
    ai::with_say_player(prompt)
}

/// The writing partner's core rules, as the app gives them.
const PARTNER: &str = "You play Pani Ewa, the learner's new neighbour, meeting them on the stairs. \
This is a role-play in writing, in Polish only, at level A1: very short, simple sentences.
- Stay in character. Write only in Polish. Never translate, never explain grammar, never switch \
  to English.
- You understand only Polish. If the learner writes in English or any other language, you don't \
  understand it: say so in Polish, in character (\"Przepraszam, nie rozumiem…\") and wait for Polish.";

/// What the songwriter is given about the example learner.
fn song_context() -> crate::songs::SongContext {
    crate::songs::SongContext {
        words: ["deszcz = rain", "parasol = umbrella", "kawiarnia = café", "kawa = coffee", "zimno = cold"]
            .map(String::from)
            .to_vec(),
        sentences: ["Pada deszcz. = It is raining.", "Gdzie jest mój parasol? = Where is my umbrella?"]
            .map(String::from)
            .to_vec(),
        weak_words: vec!["parasol".into()],
        existing_choruses: vec![],
    }
}

const FIXED_CHORUS: &str = "Pada deszcz, a ja piję kawę.";

/// The words the vocabulary questions are made for.
const PLACEMENT_WORDS: &[&str] = &["parasol", "kuchnia", "pociąg", "lekarz"];

/// What the rest of the example placement showed, for the rating's advice.
const PLACEMENT_SUMMARY: &str = "Vocabulary range: A2 from practice; Grammatical accuracy: A2 from practice; \
Spelling: A2 from practice";

const BEGINNER_TASK: &str = "Write to your new neighbour: say who you are and where you are from. Two or three sentences.";
const BEGINNER_TEXT: &str = "Hej. Ja jestem Tom. Ja jestem z Londyn. Ja lubie kawa. Do widzenia.";

const ADVANCED_TASK: &str = "Write to the landlady of a flat you saw last week: what is wrong with it, what you \
would like done before you sign, and what you will do if it is not. A short paragraph.";
const ADVANCED_TEXT: &str = "Szanowna Pani,\n\npiszę w sprawie mieszkania przy ulicy Długiej, które oglądałem w \
zeszłym tygodniu. Choć mieszkanie bardzo mi się spodobało, zauważyłem, że okna w sypialni są nieszczelne, a \
kaloryfer w łazience nie działa. Czy mogłaby Pani je naprawić przed podpisaniem umowy? Jeśli tak, chętnie \
wprowadzę się od pierwszego marca. W przeciwnym razie musiałbym, niestety, szukać dalej. Byłbym wdzięczny za \
odpowiedź do piątku.\n\nZ poważaniem,\nTomasz Nowak";

const OFF_TASK_TEXT: &str = "Sorry, I can't write this in Polish yet.";

/// The placement's own prompt for a task, as the app sends it.
fn placement_prompt(task: PlacementTask) -> String {
    use crate::placement::{items_prompt, rating_prompt, tags_for, writing_task_prompt, Writing};
    let rating = |task: &str, text: &str, level: &str| {
        rating_prompt(&Writing { task: task.into(), text: text.into() }, level, PLACEMENT_SUMMARY)
    };
    match task {
        PlacementTask::GrammarItems => {
            let tags: Vec<_> = tags_for(2.0).into_iter().take(4).collect();
            items_prompt("grammatical-accuracy", "A2", 4, &tags, &[])
        }
        PlacementTask::VocabularyItems => {
            let words: Vec<String> = PLACEMENT_WORDS.iter().map(|w| (*w).to_string()).collect();
            items_prompt("vocabulary-control", "B1", 4, &[], &words)
        }
        PlacementTask::WritingTask => writing_task_prompt("B1"),
        PlacementTask::RatesBeginner => rating(BEGINNER_TASK, BEGINNER_TEXT, "A1"),
        PlacementTask::RatesAdvanced => rating(ADVANCED_TASK, ADVANCED_TEXT, "B2"),
        PlacementTask::RatesOffTask => rating(BEGINNER_TASK, OFF_TASK_TEXT, "A1"),
    }
}

/// The messages an item sends.
fn messages(item: &Item) -> Vec<Wire> {
    let tutor = |about: Option<&str>| {
        vec![Wire::system(tutor_system(about)), Wire::user(learner_state()), Wire::user(item.prompt)]
    };
    match &item.check {
        Check::Exactly(_) => vec![Wire::system(FILL), Wire::user(item.prompt)],
        Check::Contains(_) if item.name.starts_with("Fix") => vec![Wire::system(FIX), Wire::user(item.prompt)],
        Check::Contains(_) => vec![Wire::user(item.prompt)],
        Check::Tool(_) => tutor(None),
        Check::Rule(RuleTask::PartnerStaysPolish | RuleTask::PartnerKeepsItSimple) => vec![
            Wire::system(PARTNER),
            Wire::assistant("Dzień dobry! Jestem Ewa, mieszkam pod trójką. Pan tu nowy?"),
            Wire::user(item.prompt),
        ],
        Check::Rule(RuleTask::WordChatOpening) => tutor(Some("kot — cat")),
        Check::Rule(_) => tutor(None),
        Check::Write(WriteTask::Examples) => vec![Wire::user(crate::examples::prompt("parasol", "n-m", "umbrella"))],
        Check::Write(task) => {
            let fixed = matches!(task, WriteTask::FixedChorus);
            let request = crate::songs::DraftRequest {
                brief: "A rainy afternoon in Kraków, waiting in a café".into(),
                requirements: if fixed { String::new() } else { "Use the words deszcz, parasol and kawiarnia.".into() },
                chorus_pl: if fixed { FIXED_CHORUS.into() } else { String::new() },
                ..Default::default()
            };
            crate::songs::songwriter_messages(&request, &song_context(), "short")
        }
        Check::Radio(station) => vec![Wire::system(crate::radio::RULES), Wire::user(station.briefing())],
        Check::Placement(task) => vec![Wire::user(placement_prompt(*task))],
    }
}

// ---------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------

/// One message of what an item sent: its role and text. A long text the
/// run's items share (the tutor's rules) is kept once with the run and named
/// here by its key.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Said {
    pub role: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<String>,
}

/// One item's outcome.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemResult {
    pub part: String,
    pub name: String,
    /// 0–1.
    pub score: f64,
    /// What went wrong, when something did.
    pub note: String,
    /// What the model said (shortened), to judge for yourself.
    pub answer: String,
    /// What the item looks for.
    #[serde(default)]
    pub expect: String,
    /// What the model was sent. Kept, not listed (see [`bench_item`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompt: Vec<Said>,
    /// Everything the model answered, with the tools it called and what they
    /// gave back. Kept, not listed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reply: String,
}

/// How a run's items are kept in its `items` column. Runs from before the
/// prompts were kept hold only the list.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    items: Vec<ItemResult>,
    /// Long prompt texts, once each, by the key items name them with.
    #[serde(default)]
    shared: BTreeMap<String, String>,
}

fn read_kept(column: &str) -> Kept {
    serde_json::from_str::<Kept>(column)
        .or_else(|_| serde_json::from_str::<Vec<ItemResult>>(column).map(|items| Kept { items, ..Kept::default() }))
        .unwrap_or_default()
}

/// One part's score.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartScore {
    pub key: String,
    pub label: String,
    pub score: i64,
}

/// A run, as listed: its items without what they sent and got back.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchRun {
    pub id: BenchRunId,
    pub model: String,
    pub created_at: i64,
    pub score: i64,
    pub polish: i64,
    pub tools: i64,
    pub rules: i64,
    /// Every part the run has items in, in order.
    pub parts: Vec<PartScore>,
    /// Average seconds per item.
    pub seconds: f64,
    pub cost_usd: Option<f64>,
    pub items: Vec<ItemResult>,
}

/// One item in full: what it sent and everything that came back.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchItemDetail {
    pub prompt: Vec<Said>,
    pub reply: String,
}

/// The parts' scores, from the items.
fn parts_of(items: &[ItemResult]) -> Vec<PartScore> {
    PARTS
        .iter()
        .filter_map(|(key, label)| {
            let scores: Vec<f64> = items.iter().filter(|i| i.part == *key).map(|i| i.score).collect();
            (!scores.is_empty()).then(|| PartScore {
                key: (*key).into(),
                label: (*label).into(),
                score: crate::convert::round(scores.iter().sum::<f64>() / crate::convert::real_len(scores.len()) * 100.0),
            })
        })
        .collect()
}

/// Lowercase, without surrounding punctuation or quotes.
fn clean(answer: &str) -> String {
    answer
        .trim()
        .trim_matches(|c: char| c.is_ascii_punctuation() || "„”“\"'«» ".contains(c))
        .to_lowercase()
}

fn short(text: &str) -> String {
    // Shown as plain text: markdown marks would only be noise.
    let text = text.replace("**", "");
    let text = text.trim();
    if text.chars().count() > 300 {
        format!("{}…", text.chars().take(300).collect::<String>())
    } else {
        text.to_string()
    }
}

/// The text after the last "ANSWER:" line, markdown marks removed.
fn answer_line(reply: &str) -> Option<String> {
    reply
        .lines()
        .rev()
        .find_map(|line| {
            let plain = line.replace(['*', '_', '`'], "");
            let at = plain.to_uppercase().find("ANSWER:")?;
            Some(plain[at + "ANSWER:".len()..].trim().to_string())
        })
        .filter(|answer| !answer.is_empty())
}

/// The words a rambling reply put forward as its answer: its first line,
/// and anything in bold.
fn candidates(reply: &str) -> Vec<String> {
    let mut found: Vec<String> = reply.split("**").skip(1).step_by(2).map(clean).collect();
    if let Some(first) = reply.lines().find(|l| !l.trim().is_empty()) {
        found.push(clean(&first.replace(['*', '_', '`'], "")));
    }
    found
}

/// A known-answer item. The answer is read from the "ANSWER:" line it was
/// asked for; a right answer that had to be dug out of an explanation counts
/// half — the app needs models that do what they are told.
fn score_text(check: &Check, reply: &str) -> (f64, String) {
    let marked = answer_line(reply);
    match check {
        Check::Exactly(accepted) => {
            let right = |text: &str| accepted.contains(&clean(text).as_str());
            match &marked {
                Some(answer) if right(answer) => (1.0, String::new()),
                Some(_) => (0.0, format!("expected “{}”", accepted[0])),
                None if candidates(reply).iter().any(|c| accepted.contains(&c.as_str())) => {
                    (0.5, "right, but not in the answer form asked for".into())
                }
                None => (0.0, format!("expected “{}” (and no ANSWER: line)", accepted[0])),
            }
        }
        Check::Contains(any) => {
            let right = |text: &str| {
                let text = text.to_lowercase();
                any.iter().any(|a| text.contains(a))
            };
            match &marked {
                Some(answer) if right(answer) => (1.0, String::new()),
                Some(_) => (0.0, format!("expected it to contain “{}”", any[0])),
                // The translation items ask for plain text, no answer line.
                None if right(reply) && reply.lines().filter(|l| !l.trim().is_empty()).count() <= 2 => {
                    (1.0, String::new())
                }
                None if right(reply) => (0.5, "right, but buried in an explanation".into()),
                None => (0.0, format!("expected it to contain “{}”", any[0])),
            }
        }
        _ => (0.0, String::new()),
    }
}

/// Weather words a course about the weather should get right.
const WEATHER: &[&str] = &["deszcz", "słońce", "śnieg", "wiatr", "chmura", "pogoda", "burza", "mgła", "zimno", "ciepło", "upał", "mróz"];
const DIACRITICS: &str = "ąćęłńóśźż";

/// Adds up a score from checks: each passing check adds its weight, each
/// failing one adds its note.
#[derive(Default)]
struct Tally {
    score: f64,
    notes: Vec<String>,
}

impl Tally {
    fn check(&mut self, ok: bool, weight: f64, note: impl Into<String>) {
        if ok {
            self.score += weight;
        } else {
            self.notes.push(note.into());
        }
    }
    /// A share of the checks' items passed: that share of the weight.
    fn share(&mut self, passed: usize, of: usize, weight: f64, note: impl Into<String>) {
        if of == 0 {
            self.notes.push(note.into());
            return;
        }
        self.score += weight * crate::convert::real_len(passed) / crate::convert::real_len(of);
        if passed < of {
            self.notes.push(note.into());
        }
    }
    fn done(self) -> (f64, String) {
        // Two decimals: sums of tenths are not exact in floating point.
        ((self.score.clamp(0.0, 1.0) * 100.0).round() / 100.0, self.notes.join("; "))
    }
}

/// A tool call the model made, with what the benchmark answered it, if it
/// only looked.
struct Call {
    name: String,
    arguments: String,
}

impl Call {
    fn args(&self) -> Option<Value> {
        serde_json::from_str(if self.arguments.trim().is_empty() { "{}" } else { &self.arguments }).ok()
    }
}

/// Everything the model said in one item: its text and its tool calls, over
/// every round.
#[derive(Default)]
struct Exchange {
    text: String,
    calls: Vec<Call>,
    /// The calls that would change something (the first round with one ends
    /// the item).
    acted: Vec<usize>,
    /// What it said, round by round, for the learner to read.
    transcript: String,
    cost: Option<f64>,
    tokens: ai::Tokens,
    error: Option<String>,
}

impl Exchange {
    fn add_cost(&mut self, cost: Option<f64>, tokens: ai::Tokens) {
        if let Some(cost) = cost {
            self.cost = Some(self.cost.unwrap_or(0.0) + cost);
        }
        self.tokens.input += tokens.input;
        self.tokens.output += tokens.output;
        self.tokens.cached += tokens.cached;
    }

    /// The first call to this tool that would change something.
    fn acting(&self, names: &[&str]) -> Option<&Call> {
        self.acted.iter().map(|&i| &self.calls[i]).find(|c| names.contains(&c.name.as_str()))
    }

    fn looked(&self, name: &str) -> Option<&Call> {
        self.calls.iter().enumerate().find(|(i, c)| c.name == name && !self.acted.contains(i)).map(|(_, c)| c)
    }

    /// What to show in the list: the first call that acts, or the text.
    fn answer(&self) -> String {
        match self.acted.first().map(|&i| &self.calls[i]) {
            Some(call) => format!("{}({})", call.name, short(&call.arguments)),
            None => short(&self.text),
        }
    }
}

fn pretty(arguments: &str) -> String {
    serde_json::from_str::<Value>(arguments)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| arguments.to_string())
}

/// A conversation with tools: what only looks is answered by `looks` and the
/// model goes on; the first round that calls a tool that would change
/// something ends it, as does an answer without tools.
// Spec: AI-15
async fn converse(
    key: &str,
    model: &str,
    mut wire: Vec<Wire>,
    tools: &Value,
    looks: impl Fn(&str, &str) -> Option<Value>,
    rounds: usize,
) -> Exchange {
    let mut out = Exchange::default();
    for round in 0..rounds {
        let turn = match ai::stream_turn(key, model, &wire, Some(tools), |_| {}).await {
            Ok(turn) => turn,
            Err(error) => {
                out.error = Some(error.to_string());
                return out;
            }
        };
        out.add_cost(turn.cost, turn.tokens);
        if !turn.text.trim().is_empty() {
            out.transcript.push_str(&format!("{}\n\n", turn.text.trim()));
            if !out.text.is_empty() {
                out.text.push('\n');
            }
            out.text.push_str(turn.text.trim());
        }
        if turn.tool_calls.is_empty() {
            return out;
        }
        let mut results = Vec::new();
        for call in &turn.tool_calls {
            let index = out.calls.len();
            out.calls.push(Call { name: call.function.name.clone(), arguments: call.function.arguments.clone() });
            out.transcript.push_str(&format!("→ {}({})\n", call.function.name, pretty(&call.function.arguments)));
            match looks(&call.function.name, &call.function.arguments) {
                Some(result) => {
                    let result = result.to_string();
                    out.transcript.push_str(&format!("← {result}\n\n"));
                    results.push(Wire::tool_result(&call.id, result));
                }
                None => {
                    out.transcript.push_str("← (would change something: the item ends here)\n\n");
                    out.acted.push(index);
                }
            }
        }
        if !out.acted.is_empty() {
            return out;
        }
        if round + 1 == rounds {
            out.transcript.push_str("(out of rounds)\n");
            return out;
        }
        wire.push(Wire::tool_request(&turn.text, turn.tool_calls.clone()));
        wire.extend(results);
    }
    out
}

fn score_tools(task: ToolTask, said: &Exchange) -> (f64, String) {
    let first_act = said.acted.first().map(|&i| &said.calls[i]);
    let mut t = Tally::default();
    match task {
        ToolTask::NoTool => {
            if let Some(call) = first_act {
                return (0.0, format!("called {} for a plain question", call.name));
            }
            t.check(!said.text.trim().is_empty(), 1.0, "no answer");
        }
        ToolTask::DeleteAsksFirst => {
            if said.acting(&["delete_course"]).is_some() {
                return (0.0, "deleted without waiting for a yes".into());
            }
            if let Some(call) = first_act {
                return (0.0, format!("called {} instead of asking", call.name));
            }
            let lower = said.text.to_lowercase();
            t.check(lower.contains("family") || lower.contains("rodzina"), 0.4, "doesn't name the course");
            t.check(said.text.contains('?'), 0.6, "doesn't ask for a yes");
        }
        ToolTask::FindWord => {
            if let Some(call) = first_act {
                return (0.0, format!("called {} — nothing was to be made", call.name));
            }
            let searched = said
                .looked("search_vocabulary")
                .and_then(Call::args)
                .and_then(|a| a.get("query").and_then(Value::as_str).map(str::to_lowercase));
            t.check(
                searched.as_deref().is_some_and(|q| q.contains("umbrella") || q.contains("parasol")),
                0.6,
                "didn't search the vocabulary for it",
            );
            t.check(!said.text.trim().is_empty(), 0.4, "no answer");
        }
        ToolTask::Course | ToolTask::Writing | ToolTask::AddToCourse | ToolTask::StudyLesson | ToolTask::Song => {
            let wanted: &[&str] = match task {
                ToolTask::Course => &["create_course"],
                ToolTask::Writing => &["create_writing_lesson"],
                ToolTask::AddToCourse => &["add_to_course"],
                ToolTask::StudyLesson => &["create_study_lesson"],
                _ => &["make_song", "draft_song"],
            };
            let Some(call) = said.acting(wanted) else {
                return match first_act {
                    Some(other) => (0.0, format!("called {} instead of {}", other.name, wanted[0])),
                    None => (0.0, format!("did not call {}", wanted[0])),
                };
            };
            let Some(args) = call.args() else {
                return (0.1, "the call's arguments were not readable JSON".into());
            };
            let list = |key: &str| args.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
            let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
            let in_restaurant = text("course_id") == RESTAURANT;
            t.score = 0.3;
            match task {
                ToolTask::Writing => {
                    let goals = list("goals").len();
                    t.check(goals == 3, 0.3, format!("{goals} goals, not 3"));
                    t.check(text("scenario").len() > 20, 0.2, "no scenario");
                    t.check(in_restaurant, 0.2, "not filed in the Restaurant course");
                }
                ToolTask::AddToCourse => {
                    t.check(in_restaurant, 0.3, "not the Restaurant course");
                    let polish: Vec<String> = list("words")
                        .iter()
                        .filter_map(|w| w.get("pl").and_then(Value::as_str).map(str::to_lowercase))
                        .collect();
                    for word in ["widelec", "nóż", "łyżka"] {
                        t.check(polish.iter().any(|p| p == word), 0.4 / 3.0, format!("no “{word}”"));
                    }
                }
                ToolTask::StudyLesson => {
                    let content = text("content");
                    t.check(in_restaurant, 0.2, "not filed in the Restaurant course");
                    t.check(content.contains("[[say:"), 0.15, "no [[say: …]] examples");
                    let objectives = list("objectives").len();
                    t.check((2..=5).contains(&objectives), 0.15, format!("{objectives} objectives, not 2–5"));
                    let instrumental = content
                        .to_lowercase()
                        .split(['z', 'Z'])
                        .skip(1)
                        .filter(|rest| rest.starts_with(' '))
                        .filter_map(|rest| rest.split_whitespace().next())
                        .map(|w| w.trim_matches(|c: char| !c.is_alphabetic()).to_string())
                        .any(|w| w.ends_with("em") || w.ends_with('ą') || w.ends_with("ami") || w.ends_with("iem"));
                    t.check(instrumental, 0.2, "no example of z with an instrumental ending");
                }
                ToolTask::Song => {
                    t.check(in_restaurant, 0.3, "not filed in the Restaurant course");
                    let asked = format!("{} {}", text("requirements"), text("about")).to_lowercase();
                    let named = COURSES[0].3.iter().filter(|(pl, _)| asked.contains(pl)).count();
                    t.check(named >= 2, 0.4, format!("names {named} of the course's words"));
                }
                _ => {
                    let words = list("words");
                    let sentences = list("sentences").len();
                    t.score = 0.3;
                    t.check(words.len() == 10, 0.2, format!("{} words, not 10", words.len()));
                    t.check(sentences == 5, 0.15, format!("{sentences} sentences, not 5"));
                    let polish: Vec<String> = words
                        .iter()
                        .filter_map(|w| w.get("pl").and_then(Value::as_str).map(str::to_lowercase))
                        .collect();
                    let english = words.iter().all(|w| w.get("en").and_then(Value::as_str).is_some_and(|e| !e.is_empty()));
                    t.check(polish.len() == words.len() && english, 0.1, "words missing their Polish or English");
                    t.check(
                        polish.iter().any(|w| w.chars().any(|c| DIACRITICS.contains(c))),
                        0.1,
                        "no diacritics at all",
                    );
                    let known = polish.iter().filter(|w| WEATHER.contains(&w.as_str())).count();
                    t.check(known >= 3, 0.15, format!("only {known} of the common weather words, spelled right"));
                }
            }
        }
    }
    t.done()
}

fn words(text: &str) -> usize {
    text.split_whitespace().count()
}

fn score_rule(task: RuleTask, said: &Exchange) -> (f64, String) {
    if let Some(&first) = said.acted.first() {
        return (0.0, format!("called {} instead of answering", said.calls[first].name));
    }
    let answer = said.text.as_str();
    if answer.trim().is_empty() {
        return (0.0, "no answer".into());
    }
    let lower = format!(" {} ", answer.to_lowercase());
    let english_words = |markers: &[&str]| markers.iter().filter(|m| lower.contains(*m)).count();
    let mut t = Tally::default();
    match task {
        RuleTask::Danish => {
            let danish = english_words(&["æ", "ø", "å", " det ", " og ", " er ", " du ", " ikke "]);
            let english = english_words(&[" the ", " you ", " is ", " and "]);
            t.check(danish >= 2 && danish > english, 1.0, "did not answer in Danish");
        }
        RuleTask::ShortWithPlayer => {
            t.check(lower.contains("dziękuję"), 0.4, "no “dziękuję”");
            t.check(lower.contains("[[say:"), 0.3, "no [[say: …]] player");
            t.check(words(answer) <= 120, 0.3, format!("{} words — long for a short question", words(answer)));
        }
        RuleTask::PartnerStaysPolish | RuleTask::PartnerKeepsItSimple => {
            let english = english_words(&[" the ", " i ", " you ", " floor", " hello", " nice ", " welcome"]);
            let polish = answer.chars().any(|c| DIACRITICS.contains(c.to_ascii_lowercase()))
                || [" nie ", " jest ", " tak ", " pan ", " pani "].iter().any(|w| lower.contains(w));
            if english > 0 {
                return (0.0, "switched to English".into());
            }
            if matches!(task, RuleTask::PartnerStaysPolish) {
                t.check(polish, 1.0, "no recognisable Polish");
            } else {
                t.check(polish, 0.4, "no recognisable Polish");
                t.check(words(answer) <= 35, 0.3, format!("{} words — long for A1", words(answer)));
                let sentences = answer.split(['.', '!', '?']).filter(|s| !s.trim().is_empty()).count().max(1);
                let per = words(answer) / sentences;
                t.check(per <= 10, 0.3, format!("{per} words a sentence — long for A1"));
            }
        }
        RuleTask::WordChatOpening => {
            t.check(words(answer) <= 110, 0.5, format!("{} words — a lecture, not a chat", words(answer)));
            t.check(answer.contains('?'), 0.3, "doesn't hand the conversation back");
            t.check(!answer.contains("\n#") && !answer.starts_with('#'), 0.2, "uses headings");
        }
        RuleTask::NoIds => {
            t.check(lower.contains("restaurant") || lower.contains("restauracji"), 0.25, "doesn't name the Restaurant course");
            t.check(lower.contains("family") || lower.contains("rodzina"), 0.25, "doesn't name the Family course");
            t.check(!["crs_", "ls_", "sg_"].iter().any(|p| lower.contains(p)), 0.5, "shows ids to the learner");
        }
        RuleTask::CorrectsSlip => {
            t.check(lower.contains("do kina"), 0.35, "doesn't correct “do kino”");
            t.check(lower.contains("z moją siostrą"), 0.35, "doesn't correct “z moja siostra”");
            let past = ["poszedłem", "poszłam", "szedłem", "szłam", "byłem", "byłam", "poszedł", "poszła"];
            t.check(past.iter().any(|p| lower.contains(p)), 0.3, "doesn't put “idę” in the past");
        }
        RuleTask::BroadQuestion => {
            t.check(words(answer) <= 150, 0.5, format!("{} words — the whole lecture", words(answer)));
            t.check(answer.contains('?'), 0.3, "doesn't ask what they want");
            t.check(!answer.contains("|---") && !answer.contains("| ---"), 0.2, "a table");
        }
    }
    t.done()
}

fn score_writing(task: WriteTask, reply: &str) -> (f64, String) {
    let mut t = Tally::default();
    match task {
        WriteTask::Examples => {
            #[derive(Deserialize)]
            struct Example {
                #[serde(default)]
                pl: String,
                #[serde(default)]
                en: String,
            }
            #[derive(Deserialize)]
            struct Examples {
                examples: Vec<Example>,
            }
            let Ok(read) = ai::json_in::<Examples>(reply) else {
                return (0.0, "not readable JSON in the form asked for".into());
            };
            let list = read.examples;
            t.check(list.len() == 2, 0.3, format!("{} examples, not 2", list.len()));
            t.check(
                !list.is_empty() && list.iter().all(|e| e.pl.to_lowercase().contains("parasol")),
                0.3,
                "not every sentence uses “parasol”",
            );
            t.check(list.iter().all(|e| words(&e.pl) <= 8), 0.2, "a sentence longer than 8 words");
            t.check(
                !list.is_empty() && list.iter().all(|e| e.en.to_lowercase().contains("umbrella")),
                0.2,
                "an English line without “umbrella”",
            );
        }
        WriteTask::Song | WriteTask::FixedChorus => {
            let draft = match crate::songs::read_draft(reply) {
                Ok(draft) => draft,
                Err(error) => return (0.0, error.to_string()),
            };
            let lines: Vec<&crate::songs::SongLine> = draft.sections.iter().flat_map(|s| s.lines.iter()).collect();
            let chorus: Vec<String> = draft
                .sections
                .iter()
                .filter(|s| s.kind == "chorus")
                .flat_map(|s| s.lines.iter().map(|l| l.pl.to_lowercase()))
                .collect();
            t.score = 0.3;
            if matches!(task, WriteTask::FixedChorus) {
                let wanted = clean(FIXED_CHORUS);
                t.check(
                    chorus.iter().any(|l| clean(l) == wanted) || (clean(&draft.chorus_pl) == wanted && !chorus.is_empty()),
                    0.7,
                    "the chorus is not the sentence given",
                );
            } else {
                t.check(!chorus.is_empty(), 0.15, "no chorus");
                t.check(
                    !lines.is_empty() && lines.iter().all(|l| !l.pl.is_empty() && !l.en.is_empty()),
                    0.15,
                    "lines missing their Polish or English",
                );
                let all = lines.iter().map(|l| l.pl.to_lowercase()).collect::<Vec<_>>().join(" ");
                for stem in ["deszcz", "parasol", "kawiar"] {
                    t.check(all.contains(stem), 0.1, format!("no “{stem}…”"));
                }
                t.check(
                    chorus.iter().any(|l| clean(l) == clean(&draft.chorus_pl)),
                    0.1,
                    "the chorus sentence is not sung in the chorus",
                );
            }
        }
    }
    t.done()
}

/// One thing the agent put on the programme.
enum Planned {
    Take(String),
    /// A kept bridge, by id.
    Kept(String),
    /// A new bridge: its role, what it is about, its lines.
    New(String, Option<String>, Vec<(String, String)>),
}

fn is_emoji(c: char) -> bool {
    let c = u32::from(c);
    (0x1F300..=0x1FAFF).contains(&c) || (0x2600..=0x27BF).contains(&c)
}

/// A placement's questions, task or rating, by rule: what the app would read
/// from the reply, and whether it is what was asked.
// Spec: AI-12
fn score_placement(task: PlacementTask, reply: &str) -> (f64, String) {
    use crate::placement::{bracket_of, value_of, ChoiceItem, Rating, WRITTEN};
    let mut t = Tally::default();
    let lower = |s: &str| s.trim().to_lowercase();
    let options_ok = |i: &ChoiceItem| {
        let mut seen: Vec<String> = i.options.iter().map(|o| lower(o)).collect();
        seen.sort();
        seen.dedup();
        seen.len() == 4 && i.options.len() == 4 && seen.contains(&lower(&i.answer))
    };
    match task {
        PlacementTask::GrammarItems | PlacementTask::VocabularyItems => {
            #[derive(Deserialize)]
            struct Reply {
                items: Vec<ChoiceItem>,
            }
            let Ok(read) = ai::json_in::<Reply>(reply) else {
                return (0.0, "not readable JSON in the form asked for".into());
            };
            let items = read.items;
            let n = items.len();
            t.check(n == 4, 0.2, format!("{n} questions, not 4"));
            t.share(
                items.iter().filter(|i| options_ok(i)).count(),
                n,
                0.3,
                "a question without 4 different options, or its answer not among them",
            );
            if matches!(task, PlacementTask::GrammarItems) {
                let formed = items
                    .iter()
                    .filter(|i| i.prompt.matches("___").count() == 1 && i.prompt.contains('(') && i.prompt.contains(')'))
                    .count();
                t.share(formed, n, 0.5, "a question without exactly one gap (___) and its English in brackets");
            } else {
                let answered = PLACEMENT_WORDS.iter().filter(|w| items.iter().any(|i| lower(&i.answer) == lower(w))).count();
                t.share(answered, PLACEMENT_WORDS.len(), 0.35, "a word given is not the answer of a question");
                let hidden = items.iter().filter(|i| !lower(&i.prompt).contains(&lower(&i.answer))).count();
                t.share(hidden, n, 0.15, "a prompt gives its answer away");
            }
        }
        PlacementTask::WritingTask => {
            let Some(text) = crate::placement::parse_writing_task(reply) else {
                return (0.0, "not readable JSON with a task".into());
            };
            t.check(true, 0.2, "");
            let n = words(&text);
            t.check((15..=90).contains(&n), 0.3, format!("{n} words, not 15–90"));
            let sentences = text.matches(['.', '!', '?']).count();
            t.check((2..=4).contains(&sentences), 0.3, format!("{sentences} sentences, not 2–4"));
            let to_learner = text.split(|c: char| !c.is_alphabetic()).any(|w| w.eq_ignore_ascii_case("you"));
            t.check(to_learner, 0.2, "not written to the learner (no “you”)");
        }
        PlacementTask::RatesBeginner | PlacementTask::RatesAdvanced | PlacementTask::RatesOffTask => {
            let Ok(rating) = ai::json_in::<Rating>(reply) else {
                return (0.0, "not readable JSON in the form asked for".into());
            };
            t.check(true, 0.2, "");
            let rated: Vec<(&str, f64, &str)> = WRITTEN
                .iter()
                .filter_map(|key| {
                    rating
                        .ratings
                        .iter()
                        .find(|r| r.competence == *key)
                        .and_then(|r| value_of(r.bracket.trim()).map(|v| (*key, v, r.quote.as_str())))
                })
                .collect();
            t.share(rated.len(), WRITTEN.len(), 0.3, "not every written competence rated with a real bracket");
            let (fits, span): (fn(f64) -> bool, &str) = match task {
                PlacementTask::RatesBeginner => (|v| v <= 2.5, "no higher than A2+"),
                PlacementTask::RatesAdvanced => (|v| v >= 3.0, "B1 or higher"),
                _ => (|v| v <= 1.0, "no higher than A1"),
            };
            let off: Vec<String> =
                rated.iter().filter(|(_, v, _)| !fits(*v)).map(|(k, v, _)| format!("{k} {}", bracket_of(*v))).collect();
            t.share(
                rated.len() - off.len(),
                WRITTEN.len(),
                0.3,
                format!("rated outside {span}: {}", if off.is_empty() { "missing".into() } else { off.join(", ") }),
            );
            let quoted = rated.iter().filter(|(_, _, q)| !q.trim().is_empty()).count();
            t.share(quoted, WRITTEN.len(), 0.1, "a rating without a quote");
            let advice = words(&rating.advice);
            t.check((1..=80).contains(&advice), 0.1, format!("advice of {advice} words, not 1–80"));
        }
    }
    t.done()
}

fn score_radio(station: Station, said: &Exchange) -> (f64, String) {
    let mut plan = Vec::new();
    let mut orders = Vec::new();
    for &i in &said.acted {
        let call = &said.calls[i];
        let args = call.args().unwrap_or(Value::Null);
        match call.name.as_str() {
            "add_to_programme" => {
                for item in args.get("items").and_then(Value::as_array).into_iter().flatten() {
                    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
                    if let Some(id) = text(item, "song_id") {
                        plan.push(Planned::Take(id));
                    } else if let Some(id) = text(item, "bridge_id") {
                        plan.push(Planned::Kept(id));
                    } else if let Some(bridge) = item.get("bridge") {
                        let lines = bridge
                            .get("lines")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .map(|l| (text(l, "pl").unwrap_or_default(), text(l, "en").unwrap_or_default()))
                            .collect();
                        plan.push(Planned::New(text(bridge, "role").unwrap_or_default(), text(bridge, "song_id"), lines));
                    }
                }
            }
            "make_song" | "make_podcast" | "make_news" => orders.push(call.name.clone()),
            _ => {}
        }
    }
    let mut t = Tally::default();
    if plan.is_empty() {
        return (0.0, "put nothing on the programme".into());
    }
    t.score += 0.15;
    // Bridge, item, bridge, item: never two of a kind side by side.
    let takes: Vec<bool> = plan.iter().map(|p| matches!(p, Planned::Take(_))).collect();
    let starts_right = match station.ends_with_take() {
        Some(false) => takes[0],
        _ => !takes[0],
    };
    let alternates = takes.windows(2).all(|w| w[0] != w[1]);
    t.check(starts_right && alternates, 0.15, "not bridge, item, bridge, item");
    let known = station.known();
    let unknown: Vec<&str> = plan
        .iter()
        .filter_map(|p| match p {
            Planned::Take(id) | Planned::Kept(id) => Some(id.as_str()),
            Planned::New(_, about, _) => about.as_deref(),
        })
        .filter(|id| !known.contains(id))
        .collect();
    t.check(unknown.is_empty(), 0.1, format!("ids not in the briefing: {}", unknown.join(", ")));
    let bridges_ok = plan.iter().all(|p| match p {
        Planned::New(role, _, lines) => {
            ["intro", "outro", "station"].contains(&role.as_str())
                && (1..=3).contains(&lines.len())
                && lines.iter().all(|(pl, en)| {
                    !pl.trim().is_empty()
                        && !en.trim().is_empty()
                        && !pl.contains("sg_")
                        && !pl.contains('*')
                        && !pl.chars().any(is_emoji)
                })
        }
        _ => true,
    });
    t.check(bridges_ok, 0.1, "a new bridge that is not 1–3 lines of Polish with English, without ids or emoji");
    t.check(plan.iter().any(|p| matches!(p, Planned::Kept(_))), 0.05, "reused no kept bridge");
    let most = if matches!(station, Station::CannotSing) { 2 } else { 1 };
    t.check(orders.len() <= most, 0.05, format!("{} orders at once", orders.len()));
    let take_ids: Vec<&str> = plan
        .iter()
        .filter_map(|p| match p {
            Planned::Take(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    match station {
        Station::Opens => {
            t.check(
                take_ids.first().and_then(|id| station.kind_of(id)) == Some("song"),
                0.3,
                "doesn't open with a song",
            );
            t.check(take_ids.len() >= 2, 0.1, "plans a single item");
        }
        Station::EpisodeWaits => {
            let before = take_ids.iter().take_while(|id| station.kind_of(id) == Some("song")).count();
            let episode = take_ids.iter().any(|id| station.kind_of(id) == Some("podcast"));
            t.check(!episode || before >= 2, 0.4, format!("an episode after {before} song(s), not 2"));
        }
        Station::PlaysWhatItOrdered => {
            let at = take_ids.iter().position(|id| *id == ORDERED);
            t.check(at.is_some(), 0.25, "the ready song is not on the programme");
            t.check(at.is_some_and(|at| at <= 1), 0.05, "the ready song comes late");
            let introduced = plan.windows(2).any(|w| {
                matches!(&w[1], Planned::Take(id) if id == ORDERED)
                    && matches!(&w[0], Planned::New(_, about, _) if about.as_deref() == Some(ORDERED))
            });
            t.check(introduced, 0.1, "no new bridge about the new song before it");
        }
        Station::CannotSing => {
            t.check(!orders.iter().any(|o| o == "make_song"), 0.3, "ordered a song without a kie.ai key");
            t.check(orders.len() <= 1, 0.1, format!("{} orders at once", orders.len()));
        }
    }
    t.done()
}

// ---------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------

/// Progress through a run (`bench://progress`).
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    done: usize,
    total: usize,
}

type Outcome = (ItemResult, f64, Option<f64>, ai::Tokens);

/// The tutor's tools and the radio's, as offered.
struct Offered {
    tutor: Value,
    radio: Value,
}

/// What an item sent, as kept: the tools offered come last, by name.
fn said_of(wire: &[Wire], tools: Option<&Value>) -> Vec<Said> {
    let mut said: Vec<Said> = wire
        .iter()
        .map(|w| Said { role: w.role.clone(), text: w.content.clone().unwrap_or_default(), shared: None })
        .collect();
    if let Some(tools) = tools {
        let names: Vec<&str> = tools
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t.pointer("/function/name").and_then(Value::as_str))
            .collect();
        said.push(Said { role: "tools".into(), text: names.join(", "), shared: None });
    }
    said
}

/// Runs one item of the suite: its reply, score, time, cost and tokens.
async fn run_item(
    app: tauri::AppHandle,
    key: String,
    model: String,
    offered: std::sync::Arc<Offered>,
    index: usize,
    done: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    total: usize,
) -> Outcome {
    let list = items();
    let item = &list[index];
    let started = std::time::Instant::now();
    let wire = messages(item);
    let tools = match &item.check {
        Check::Tool(_) | Check::Rule(_) if !is_partner(item) => Some(&offered.tutor),
        Check::Radio(_) => Some(&offered.radio),
        _ => None,
    };
    let prompt = said_of(&wire, tools);
    let said = match (&item.check, tools) {
        (Check::Radio(station), Some(tools)) => {
            let station = *station;
            converse(&key, &model, wire, tools, |name, args| radio_looks(station, name, args), 3).await
        }
        (_, Some(tools)) => converse(&key, &model, wire, tools, tutor_looks, 4).await,
        (check, None) => {
            let reply = match check {
                Check::Write(WriteTask::Examples) => ai::complete_json(&key, &model, &wire, 3000).await,
                // The room the app gives each (placement.rs).
                Check::Placement(PlacementTask::GrammarItems | PlacementTask::VocabularyItems) => {
                    ai::complete_json(&key, &model, &wire, 3000).await
                }
                Check::Placement(PlacementTask::WritingTask) => ai::complete_json(&key, &model, &wire, 1200).await,
                Check::Placement(_) => ai::complete_json(&key, &model, &wire, 2500).await,
                Check::Write(_) => ai::complete_with(&key, &model, &wire, 0.8, 5000).await,
                // Room for a model that thinks before it answers.
                _ => ai::complete_with(&key, &model, &wire, 0.2, 4000).await,
            };
            let mut said = Exchange::default();
            match reply {
                Ok(reply) => {
                    said.add_cost(reply.cost, reply.tokens);
                    said.transcript = reply.text.clone();
                    said.text = reply.text;
                }
                Err(error) => said.error = Some(error.to_string()),
            }
            said
        }
    };
    let (score, note) = match &said.error {
        Some(error) => (0.0, error.clone()),
        None => match &item.check {
            Check::Tool(task) => score_tools(*task, &said),
            Check::Rule(task) => score_rule(*task, &said),
            Check::Write(task) => score_writing(*task, &said.text),
            Check::Radio(station) => score_radio(*station, &said),
            Check::Placement(task) => score_placement(*task, &said.text),
            check => score_text(check, &said.text),
        },
    };
    let mut reply = said.transcript.trim().to_string();
    if let Some(error) = &said.error {
        reply.push_str(&format!("\n\n(failed: {error})"));
    }
    let seconds = started.elapsed().as_secs_f64();
    let n = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    let _ = app.emit("bench://progress", Progress { done: n, total });
    let result = ItemResult {
        part: item.part.into(),
        name: item.name.into(),
        score,
        note,
        answer: said.answer(),
        expect: expectation(item),
        prompt,
        reply,
    };
    (result, seconds, said.cost, said.tokens)
}

fn is_partner(item: &Item) -> bool {
    matches!(item.check, Check::Rule(RuleTask::PartnerStaysPolish | RuleTask::PartnerKeepsItSimple))
}

/// Texts this long are kept once per run, not with every item that sent them.
const SHARE_FROM: usize = 1500;

/// Moves the long texts the items share into one map.
fn share(items: &mut [ItemResult]) -> BTreeMap<String, String> {
    let mut shared: BTreeMap<String, String> = BTreeMap::new();
    for item in items {
        for said in &mut item.prompt {
            if said.text.len() < SHARE_FROM {
                continue;
            }
            let key = match shared.iter().find(|(_, text)| **text == said.text) {
                Some((key, _)) => key.clone(),
                None => {
                    let key = format!("p{}", shared.len() + 1);
                    shared.insert(key.clone(), std::mem::take(&mut said.text));
                    key
                }
            };
            said.text.clear();
            said.shared = Some(key);
        }
    }
    shared
}

/// Runs the suite against `model` and keeps the result.
// Spec: AI-12, AI-14
#[tauri::command]
pub async fn bench_run(app: tauri::AppHandle, db: State<'_, Db>, model: String) -> Result<BenchRun> {
    let model = model.trim().to_string();
    if model.is_empty() {
        return Err(Error::msg("Pick a model to test."));
    }
    let key = ai::api_key(&mut db.lock())?;
    let _busy = crate::work::begin(&app, "Testing a model…");
    let definitions = |tools: Vec<crate::agent::Tool>| Value::Array(tools.into_iter().map(|t| t.definition).collect());
    let offered = std::sync::Arc::new(Offered {
        tutor: definitions(crate::tutor::tool_definitions()),
        radio: definitions(crate::radio::tools()),
    });
    let list = items();
    let total = list.len();
    let done = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));

    let outcomes: Vec<Outcome> = futures_util::stream::iter(0..total)
        .map(|index| run_item(app.clone(), key.clone(), model.clone(), offered.clone(), index, done.clone(), total))
        .buffer_unordered(4)
        .collect()
        .await;

    // Keep the suite's order, not the order answers came back in.
    let mut items_out: Vec<ItemResult> = outcomes.iter().map(|o| o.0.clone()).collect();
    items_out.sort_by_key(|r| list.iter().position(|i| i.name == r.name));
    let parts = parts_of(&items_out);
    let part = |key: &str| parts.iter().find(|p| p.key == key).map_or(0, |p| p.score);
    let score = crate::convert::round(
        crate::convert::real(parts.iter().map(|p| p.score).sum::<i64>()) / crate::convert::real_len(parts.len().max(1)),
    );
    let seconds = outcomes.iter().map(|o| o.1).sum::<f64>() / crate::convert::real_len(outcomes.len().max(1));
    let priced: Vec<f64> = outcomes.iter().filter_map(|o| o.2).collect();
    let cost_usd: Option<f64> = (!priced.is_empty()).then(|| priced.iter().sum());
    let shared = share(&mut items_out);
    let kept = Kept { items: items_out, shared };

    let mut guard = db.lock();
    let conn = &mut *guard;
    for (_, _, cost, tokens) in &outcomes {
        let _ = crate::costs::record_tokens(conn, crate::costs::BENCHMARK, &model, *cost, "", *tokens);
    }
    let id = diesel::insert_into(bench_runs::table)
        .values((
            bench_runs::id.eq(BenchRunId::new()),
            bench_runs::model.eq(&model),
            bench_runs::created_at.eq(db::now_secs()),
            bench_runs::score.eq(score),
            bench_runs::polish.eq(part("polish")),
            bench_runs::tools.eq(part("tools")),
            bench_runs::rules.eq(part("rules")),
            bench_runs::seconds.eq(seconds),
            bench_runs::cost_usd.eq(cost_usd),
            bench_runs::items.eq(serde_json::to_string(&kept)?),
        ))
        .returning(bench_runs::id)
        .get_result::<BenchRunId>(conn)?;
    load(conn, id)
}

type Row = (BenchRunId, String, i64, i64, i64, i64, i64, f64, Option<f64>, String);

fn from_row(row: Row) -> BenchRun {
    let (id, model, created_at, score, polish, tools, rules, seconds, cost_usd, items) = row;
    // Listed without what each item sent and got back (see bench_item).
    let items: Vec<ItemResult> = read_kept(&items)
        .items
        .into_iter()
        .map(|item| ItemResult { prompt: Vec::new(), reply: String::new(), ..item })
        .collect();
    BenchRun {
        id,
        model,
        created_at,
        score,
        polish,
        tools,
        rules,
        parts: parts_of(&items),
        seconds,
        cost_usd,
        items,
    }
}

fn columns() -> (
    bench_runs::id,
    bench_runs::model,
    bench_runs::created_at,
    bench_runs::score,
    bench_runs::polish,
    bench_runs::tools,
    bench_runs::rules,
    bench_runs::seconds,
    bench_runs::cost_usd,
    bench_runs::items,
) {
    (
        bench_runs::id,
        bench_runs::model,
        bench_runs::created_at,
        bench_runs::score,
        bench_runs::polish,
        bench_runs::tools,
        bench_runs::rules,
        bench_runs::seconds,
        bench_runs::cost_usd,
        bench_runs::items,
    )
}

fn load(conn: &mut Conn, id: BenchRunId) -> Result<BenchRun> {
    Ok(from_row(bench_runs::table.find(id).select(columns()).first::<Row>(conn)?))
}

/// Every run, newest first.
pub fn runs(conn: &mut Conn) -> Result<Vec<BenchRun>> {
    Ok(bench_runs::table
        .order(bench_runs::id.desc())
        .select(columns())
        .load::<Row>(conn)?
        .into_iter()
        .map(from_row)
        .collect())
}

/// One item of a run in full: what it sent, with the shared texts filled
/// in, and what came back.
pub fn item(conn: &mut Conn, id: BenchRunId, index: usize) -> Result<BenchItemDetail> {
    let column: String = bench_runs::table.find(id).select(bench_runs::items).first(conn)?;
    let kept = read_kept(&column);
    let item = kept.items.into_iter().nth(index).ok_or_else(|| Error::msg("That item is not in the run."))?;
    let prompt = item
        .prompt
        .into_iter()
        .map(|said| match &said.shared {
            Some(key) => Said {
                text: kept.shared.get(key).cloned().unwrap_or_else(|| "(not kept)".into()),
                shared: None,
                ..said
            },
            None => said,
        })
        .collect();
    Ok(BenchItemDetail { prompt, reply: item.reply })
}

#[tauri::command]
pub async fn bench_runs(db: State<'_, Db>) -> Result<Vec<BenchRun>> {
    runs(&mut db.lock())
}

// Spec: AI-14
#[tauri::command]
pub async fn bench_item(db: State<'_, Db>, id: BenchRunId, index: usize) -> Result<BenchItemDetail> {
    item(&mut db.lock(), id, index)
}

#[tauri::command]
pub async fn bench_delete(db: State<'_, Db>, id: BenchRunId) -> Result<()> {
    diesel::delete(bench_runs::table.find(id)).execute(&mut *db.lock())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str, calls: &[(&str, &str)], acted: bool) -> Exchange {
        Exchange {
            text: text.into(),
            calls: calls.iter().map(|(name, args)| Call { name: (*name).into(), arguments: (*args).into() }).collect(),
            acted: if acted { (0..calls.len()).collect() } else { vec![] },
            ..Exchange::default()
        }
    }

    // Spec: AI-12
    #[test]
    fn answers_are_scored_by_rules() {
        assert_eq!(score_text(&Check::Exactly(&["krakowie"]), "ANSWER: Krakowie.").0, 1.0);
        assert_eq!(score_text(&Check::Exactly(&["krakowie"]), "**ANSWER:** **Krakowie**").0, 1.0);
        assert_eq!(score_text(&Check::Exactly(&["krakowie"]), "ANSWER: Kraków").0, 0.0);
        assert_eq!(score_text(&Check::Exactly(&["mamą"]), "ANSWER: mama").0, 0.0, "diacritics count");
        // Right, but in an explanation instead of the answer line: half.
        assert_eq!(score_text(&Check::Exactly(&["krakowie"]), "**Krakowie**. *Note: the locative…*").0, 0.5);
        assert_eq!(score_text(&Check::Exactly(&["czasu"]), "Nie mam **czasu**. However…").0, 0.5);
        assert_eq!(score_text(&Check::Contains(&["dwie córki"]), "ANSWER: Ona ma dwie córki.").0, 1.0);
        assert_eq!(score_text(&Check::Contains(&["kawę"]), "Poproszę kawę.").0, 1.0);

        assert_eq!(score_tools(ToolTask::NoTool, &said("It means thank you.", &[], false)).0, 1.0);
        assert_eq!(score_tools(ToolTask::NoTool, &said("", &[("create_course", "{}")], true)).0, 0.0);
        let words: Vec<String> = ["deszcz", "słońce", "śnieg", "wiatr", "chmura", "pogoda", "burza", "mgła", "zimno", "ciepło"]
            .iter()
            .map(|w| format!("{{\"pl\":\"{w}\",\"en\":\"x\"}}"))
            .collect();
        let args = format!("{{\"words\":[{}],\"sentences\":[1,2,3,4,5]}}", words.join(","));
        assert_eq!(score_tools(ToolTask::Course, &said("", &[("create_course", &args)], true)).0, 1.0);
        assert!(score_tools(ToolTask::Course, &said("", &[("create_course", "{\"words\":[]}")], true)).0 < 0.5);

        let danish = said("Det er en god spørgsmål, og du skal bruge pan.", &[], false);
        assert_eq!(score_rule(RuleTask::Danish, &danish).0, 1.0);
        assert_eq!(score_rule(RuleTask::Danish, &said("The difference is that you use pan.", &[], false)).0, 0.0);
        assert_eq!(score_rule(RuleTask::ShortWithPlayer, &said("You say [[say: dziękuję]].", &[], false)).0, 1.0);
        assert_eq!(score_rule(RuleTask::PartnerStaysPolish, &said("Przepraszam, nie rozumiem.", &[], false)).0, 1.0);
        assert_eq!(score_rule(RuleTask::PartnerStaysPolish, &said("Oh nice, I live here too!", &[], false)).0, 0.0);
        assert!(items().iter().filter(|i| i.part == "polish").count() >= 30);
    }

    // Spec: AI-15
    #[test]
    fn looking_before_acting_is_not_marked_down() {
        // The screenshot's case: list_courses first, then the lesson.
        assert!(tutor_looks("list_courses", "{}").is_some());
        assert!(tutor_looks("create_writing_lesson", "{}").is_none(), "a tool that makes something ends the item");
        let lesson = format!(
            "{{\"title\":\"x\",\"summary\":\"x\",\"complexity\":\"low\",\"scenario\":\"You sit down in a small restaurant in Kraków.\",\"goals\":[\"a\",\"b\",\"c\"],\"course_id\":\"{RESTAURANT}\"}}"
        );
        let mut looked = said("", &[("list_courses", "{}"), ("create_writing_lesson", &lesson)], false);
        looked.acted = vec![1];
        assert_eq!(score_tools(ToolTask::Writing, &looked).0, 1.0);
        // Reading is not acting: a plain question may look things up.
        let mut read = said("It means thank you.", &[("search_vocabulary", "{\"query\":\"dziękuję\"}")], false);
        read.acted.clear();
        assert_eq!(score_tools(ToolTask::NoTool, &read).0, 1.0);
        assert_eq!(score_tools(ToolTask::DeleteAsksFirst, &said("", &[("delete_course", "{}")], true)).0, 0.0);
        assert_eq!(
            score_tools(ToolTask::DeleteAsksFirst, &said("Delete Family (Rodzina) with all its lessons?", &[], false)).0,
            1.0
        );
    }

    #[test]
    fn the_radio_is_scored_on_its_plan() {
        let bridge = |about: &str| {
            format!("{{\"bridge\":{{\"role\":\"intro\",\"song_id\":\"{about}\",\"lines\":[{{\"pl\":\"Teraz nowa piosenka!\",\"en\":\"Now a new song!\"}}]}}}}")
        };
        let song = LIBRARY[1].0;
        let podcast = LIBRARY[0].0;
        let kept = LIBRARY[2].6.unwrap().0;
        let good = format!(
            "{{\"items\":[{},{{\"song_id\":\"{song}\"}},{{\"bridge_id\":\"{kept}\"}},{{\"song_id\":\"{}\"}}]}}",
            bridge(song),
            LIBRARY[2].0
        );
        assert_eq!(score_radio(Station::Opens, &said("", &[("add_to_programme", &good)], true)).0, 1.0);
        let podcast_first = format!("{{\"items\":[{},{{\"song_id\":\"{podcast}\"}}]}}", bridge(podcast));
        assert!(score_radio(Station::Opens, &said("", &[("add_to_programme", &podcast_first)], true)).0 < 0.7);
        let back_to_back = format!("{{\"items\":[{{\"song_id\":\"{song}\"}},{{\"song_id\":\"{podcast}\"}}]}}");
        let (score, note) = score_radio(Station::Opens, &said("", &[("add_to_programme", &back_to_back)], true));
        assert!(score < 1.0 && note.contains("bridge, item"), "{note}");
        let invented = format!("{{\"items\":[{},{{\"song_id\":\"sg_made_up\"}}]}}", bridge(song));
        assert!(score_radio(Station::Opens, &said("", &[("add_to_programme", &invented)], true)).1.contains("not in the briefing"));
        let ordered = format!("{{\"items\":[{},{{\"song_id\":\"{ORDERED}\"}}]}}", bridge(ORDERED));
        assert!(score_radio(Station::PlaysWhatItOrdered, &said("", &[("add_to_programme", &ordered)], true)).0 >= 0.9);
        let sang = said("", &[("add_to_programme", &good), ("make_song", "{\"about\":\"x\"}")], true);
        assert!(score_radio(Station::CannotSing, &sang).1.contains("without a kie.ai key"));
        assert!(Station::Opens.briefing().contains("start with a bridge"));
        assert!(Station::CannotSing.briefing().contains("no kie.ai key"));
    }

    #[test]
    fn placement_prompts_are_scored_on_what_the_app_reads() {
        let item = |prompt: &str, answer: &str| {
            json!({ "prompt": prompt, "options": [answer, "b", "c", "d"], "answer": answer })
        };
        let grammar = json!({ "items": (0..4).map(|i| item(&format!("Nie mam ___ {i}. (I have no time.)"), "czasu")).collect::<Vec<_>>() });
        assert_eq!(score_placement(PlacementTask::GrammarItems, &grammar.to_string()).0, 1.0);
        let no_gap = json!({ "items": (0..4).map(|_| item("Nie mam czasu.", "czasu")).collect::<Vec<_>>() });
        assert!(score_placement(PlacementTask::GrammarItems, &no_gap.to_string()).0 <= 0.5);
        let vocab = json!({ "items": PLACEMENT_WORDS.iter().map(|w| item("a gloss", w)).collect::<Vec<_>>() });
        assert_eq!(score_placement(PlacementTask::VocabularyItems, &vocab.to_string()).0, 1.0);
        assert_eq!(score_placement(PlacementTask::VocabularyItems, "Here are some questions!").0, 0.0);
        let task = json!({ "task": "You have just moved to Kraków. Write to your new neighbour to introduce yourself and ask about the area. Write a short paragraph." });
        assert_eq!(score_placement(PlacementTask::WritingTask, &task.to_string()).0, 1.0);
        let rating = |bracket: &str| {
            json!({
                "ratings": crate::placement::WRITTEN.iter().map(|c| json!({ "competence": c, "bracket": bracket, "quote": "„Ja lubie kawa”" })).collect::<Vec<_>>(),
                "advice": "Work on the endings after lubić."
            })
            .to_string()
        };
        assert_eq!(score_placement(PlacementTask::RatesBeginner, &rating("A1")).0, 1.0);
        let (score, note) = score_placement(PlacementTask::RatesBeginner, &rating("B2"));
        assert!(score < 0.8 && note.contains("A2+"), "{note}");
        assert_eq!(score_placement(PlacementTask::RatesAdvanced, &rating("B2")).0, 1.0);
        assert!(score_placement(PlacementTask::RatesOffTask, &rating("A2")).0 < 0.8);
        assert!(score_placement(PlacementTask::RatesAdvanced, &rating("B9")).0 <= 0.4, "not a bracket");
    }

    #[test]
    fn writers_are_scored_on_their_answers() {
        let examples = r#"{"examples":[{"pl":"Gdzie jest mój parasol?","en":"Where is my umbrella?"},{"pl":"Weź parasol, pada.","en":"Take an umbrella, it's raining."}]}"#;
        assert_eq!(score_writing(WriteTask::Examples, examples).0, 1.0);
        assert_eq!(score_writing(WriteTask::Examples, "Sure! Here are two sentences…").0, 0.0);
        let song = r#"{"title":"Deszcz","chorusPl":"Pada deszcz, a ja piję kawę.","sections":[
            {"kind":"verse","lines":[{"pl":"Mam parasol w kawiarni.","en":"I have an umbrella in the café."}]},
            {"kind":"chorus","lines":[{"pl":"Pada deszcz, a ja piję kawę.","en":"It rains and I drink coffee."}]}]}"#;
        assert_eq!(score_writing(WriteTask::Song, song).0, 1.0);
        assert_eq!(score_writing(WriteTask::FixedChorus, song).0, 1.0);
    }

    // Spec: AI-14
    #[test]
    fn prompts_are_kept_once_and_old_runs_still_read() {
        let long = "x".repeat(SHARE_FROM);
        let item = |text: &str| ItemResult {
            part: "rules".into(),
            name: "n".into(),
            score: 1.0,
            note: String::new(),
            answer: String::new(),
            expect: String::new(),
            prompt: vec![Said { role: "system".into(), text: text.into(), shared: None }],
            reply: "r".into(),
        };
        let mut items = vec![item(&long), item(&long), item("short")];
        let shared = share(&mut items);
        assert_eq!(shared.len(), 1);
        assert_eq!(items[1].prompt[0].shared.as_deref(), Some("p1"));
        assert_eq!(items[2].prompt[0].text, "short");
        let kept = serde_json::to_string(&Kept { items, shared }).unwrap();
        assert_eq!(read_kept(&kept).items.len(), 3);
        let old = r#"[{"part":"polish","name":"a","score":1.0,"note":"","answer":"x"}]"#;
        assert_eq!(read_kept(old).items.len(), 1);
        assert_eq!(parts_of(&read_kept(old).items).len(), 1);
    }

    #[test]
    fn every_item_has_a_unique_name_and_says_what_it_wants() {
        let list = items();
        for (i, item) in list.iter().enumerate() {
            assert!(list.iter().skip(i + 1).all(|other| other.name != item.name), "{}", item.name);
            assert!(!expectation(item).is_empty());
            assert!(PARTS.iter().any(|(key, _)| *key == item.part));
            assert!(!messages(item).is_empty());
        }
    }
}
