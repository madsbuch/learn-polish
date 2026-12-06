-- The schema, version 8 (db.rs SCHEMA_VERSION): every id is a tagged
-- TypeID as text (DATA.md), made by the app (src-tauri/src/ids.rs). A new
-- database is made from this; an older one is converted to it first
-- (upgrade_v7.rs, then upgrade_v8.rs). Every statement is "IF NOT EXISTS":
-- it runs at every start.
--
-- Every table syncs between the learner's devices (docs/SYNC.md) except the
-- ones marked local below; the sync triggers on the others are made from
-- this schema in Rust (sync/triggers.rs), not written here.

-- Columns added by later versions go at the end, as ALTER TABLE puts them:
-- level and level_checked_at, its CEFR level (levels.rs); picture_wanted_at,
-- when the tutor made it and asked for its picture, until the picture is
-- drawn or the learner deletes it (pictures.rs): work to resume.
CREATE TABLE IF NOT EXISTS courses (
    id         TEXT PRIMARY KEY NOT NULL,
    slug       TEXT    NOT NULL UNIQUE,
    ord        INTEGER NOT NULL,
    kind       TEXT    NOT NULL DEFAULT 'course',
    title_pl   TEXT    NOT NULL,
    title_en   TEXT    NOT NULL,
    summary_en TEXT    NOT NULL,
    created_at INTEGER NOT NULL DEFAULT 0,
    -- A picture of what the course is about (pictures.rs).
    image_file_id TEXT REFERENCES files(id) ON DELETE SET NULL,
    -- When it was first completed and first mastered (courses::milestones),
    -- so each is celebrated once.
    completed_at INTEGER,
    mastered_at  INTEGER,
    -- When the learner closed it as mastered: it is kept as a trophy and its
    -- lessons leave the check-ins (courses::close).
    closed_at    INTEGER
, level TEXT, level_checked_at INTEGER, picture_wanted_at INTEGER,
    -- When the learner asked for it to be kept ready for use without a
    -- connection (offline.rs): its audio and pictures are downloaded, and
    -- kept downloaded as it grows. NULL: not asked for.
    offline_at INTEGER);

CREATE TABLE IF NOT EXISTS words (
    id       TEXT PRIMARY KEY NOT NULL,
    lesson_id TEXT NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
    ord      INTEGER NOT NULL,
    pl       TEXT    NOT NULL,
    en       TEXT    NOT NULL,
    pos      TEXT    NOT NULL,
    -- A picture of it (picture lessons, or added to a word drill).
    image_file_id TEXT REFERENCES files(id) ON DELETE SET NULL,
    -- A real word an English ear hears it as ("prosię" for "proszę"), with
    -- its gloss, from the tutor: a sound-pair card (sounds.rs). Empty for
    -- words made without (schema 10): their lessons use the built-in pairs.
    near_pl  TEXT    NOT NULL DEFAULT '',
    near_en  TEXT    NOT NULL DEFAULT '',
    UNIQUE (lesson_id, pl)
);

CREATE TABLE IF NOT EXISTS sentences (
    id       TEXT PRIMARY KEY NOT NULL,
    lesson_id TEXT NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
    ord      INTEGER NOT NULL,
    pl       TEXT    NOT NULL,
    en       TEXT    NOT NULL,
    -- Its words in another form than their dictionary one, from the tutor
    -- (a JSON list of {form, base, wrong}: tiles.rs). '[]' for sentences
    -- made without (schema 9): they are built by plain ordering.
    endings  TEXT    NOT NULL DEFAULT '[]',
    UNIQUE (lesson_id, pl)
);

CREATE TABLE IF NOT EXISTS conversation_lines (
    id       TEXT PRIMARY KEY NOT NULL,
    lesson_id TEXT NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
    ord      INTEGER NOT NULL,
    speaker  TEXT    NOT NULL,
    gender   TEXT    NOT NULL DEFAULT 'f',
    pl       TEXT    NOT NULL,
    en       TEXT    NOT NULL
);

CREATE TABLE IF NOT EXISTS reviews (
    kind      TEXT    NOT NULL,          -- 'word' | 'sentence'
    item_id   TEXT NOT NULL,
    due_day   INTEGER NOT NULL,
    interval  INTEGER NOT NULL,
    ease      REAL    NOT NULL,
    reps      INTEGER NOT NULL,
    lapses    INTEGER NOT NULL,
    last_day  INTEGER NOT NULL,
    PRIMARY KEY (kind, item_id)
);

CREATE TABLE IF NOT EXISTS xp_log (
    id        TEXT PRIMARY KEY NOT NULL,
    day       INTEGER NOT NULL,
    at        INTEGER NOT NULL,
    run       TEXT    NOT NULL DEFAULT '',
    lesson_id TEXT,
    label     TEXT    NOT NULL,
    xp        INTEGER NOT NULL,
    note      TEXT    NOT NULL DEFAULT ''
);

-- A day's numbers, one row per device that practised that day: two devices
-- adding to one row would each overwrite the other's totals when they sync.
-- Every read sums the devices' rows (the day_totals view).
CREATE TABLE IF NOT EXISTS day_log (
    day       INTEGER NOT NULL,
    -- The device that practised (sync_state.device_id).
    device    TEXT    NOT NULL,
    xp        INTEGER NOT NULL DEFAULT 0,
    answered  INTEGER NOT NULL DEFAULT 0,
    correct   INTEGER NOT NULL DEFAULT 0,
    course_id  TEXT,                    -- unused: the old daily session's course
    -- The day is done: the daily goal reached, or nothing left due.
    completed INTEGER NOT NULL DEFAULT 0,
    -- Missed, but a streak freeze kept the run going.
    frozen    INTEGER NOT NULL DEFAULT 0,
    -- Minutes of scheduled check-ins done (by the lessons' size), and how
    -- many of them were done before their day — the daily budget learns
    -- from the first, the "ahead" balance shows the second.
    minutes   INTEGER NOT NULL DEFAULT 0,
    early_minutes INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (day, device)
);

CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS achievements (
    code         TEXT PRIMARY KEY,
    unlocked_day INTEGER NOT NULL,
    unlocked_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS files (
    id         TEXT PRIMARY KEY NOT NULL,
    kind       TEXT    NOT NULL,          -- speech | song_audio | song_image
    name       TEXT    NOT NULL,          -- e.g. "song-3-0.mp3"
    mime       TEXT    NOT NULL,
    size       INTEGER NOT NULL,          -- bytes
    sha256     TEXT    NOT NULL,          -- hex
    bytes      BLOB    NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS speech_clips (
    cache_key  TEXT PRIMARY KEY,
    model      TEXT    NOT NULL,
    voice      TEXT    NOT NULL,
    text       TEXT    NOT NULL,
    file_id    TEXT NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS lessons (
    id            TEXT PRIMARY KEY NOT NULL,
    slug          TEXT    UNIQUE,                -- starter lessons: lesson/<slug>
    -- What it is and how it is practised: one of lesson_types::REGISTRY
    -- (words | pictures | scene | story | typing | memory | sentences | gaps | dialogue |
    -- study | listening | writing).
    lesson_type   TEXT    NOT NULL DEFAULT '',
    ord           INTEGER NOT NULL DEFAULT 0,
    title         TEXT    NOT NULL,
    summary       TEXT    NOT NULL DEFAULT '',
    complexity    TEXT    NOT NULL,              -- low | medium | high
    content       TEXT    NOT NULL DEFAULT '',
    objectives    TEXT    NOT NULL DEFAULT '[]',
    period_days   INTEGER NOT NULL,
    interval_days INTEGER NOT NULL DEFAULT 0,
    due_day       INTEGER,                       -- NULL until first done
    last_day      INTEGER,
    last_result   TEXT,                          -- pass | partial | fail
    reps          INTEGER NOT NULL DEFAULT 0,
    origin        TEXT    NOT NULL DEFAULT 'tutor', -- starter | tutor | you
    created_at    INTEGER NOT NULL,
    song_id       TEXT REFERENCES songs(id) ON DELETE CASCADE, -- listening lessons
    -- What the last fact check against the lesson's sources changed, and when.
    fact_note       TEXT,
    fact_checked_at INTEGER,
    -- How fast its gaps grow: up when check-ins go easily, down when they
    -- don't (see plan.rs).
    ease          REAL NOT NULL DEFAULT 2.5,
    -- Writing lessons: how much help the learner gets — 0 guided (word bank,
    -- hints, simple questions), 1 supported (hints), 2 free. Moves with
    -- their results.
    support_level INTEGER NOT NULL DEFAULT 0,
    -- Writing lessons: the word bank, made once (JSON).
    scaffold      TEXT,
    -- Beyond the course's level: not needed to complete the course, only to
    -- master it.
    challenge     INTEGER NOT NULL DEFAULT 0,
    -- Passed at least once.
    passed        INTEGER NOT NULL DEFAULT 0,
    -- Mastery points, 0–100, earned by passing it (see lessons::mastery_gain).
    mastery       INTEGER NOT NULL DEFAULT 0
, level TEXT, mastered_at INTEGER);

CREATE TABLE IF NOT EXISTS course_lessons (
    course_id TEXT NOT NULL REFERENCES courses(id) ON DELETE CASCADE,
    lesson_id TEXT NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
    ord      INTEGER NOT NULL,
    PRIMARY KEY (course_id, lesson_id)
);

CREATE TABLE IF NOT EXISTS checkins (
    id          TEXT PRIMARY KEY NOT NULL,
    lesson_id    TEXT NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER,
    result      TEXT,
    feedback    TEXT
);

CREATE TABLE IF NOT EXISTS checkin_messages (
    id         TEXT PRIMARY KEY NOT NULL,
    checkin_id TEXT NOT NULL REFERENCES checkins(id) ON DELETE CASCADE,
    role       TEXT    NOT NULL,
    content    TEXT    NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS tutor_conversations (
    id         TEXT PRIMARY KEY NOT NULL,
    title      TEXT    NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    -- The tutor answers in the background: set while it works on a reply.
    job_started_at INTEGER,
    -- Why the last reply failed, until the next one is asked for.
    job_error  TEXT,
    -- What kind of conversation: NULL for an ordinary one, 'word' for a
    -- chat about one word or sentence ("Talk about it").
    tag        TEXT,
    -- What it is about, for a tagged one: "gratulacje — congratulations".
    about      TEXT
);

CREATE TABLE IF NOT EXISTS tutor_messages (
    id         TEXT PRIMARY KEY NOT NULL,
    role       TEXT    NOT NULL,
    content    TEXT    NOT NULL,
    actions    TEXT,
    created_at INTEGER NOT NULL,
    conversation_id TEXT REFERENCES tutor_conversations(id) ON DELETE CASCADE,
    -- The model that wrote an answer.
    model      TEXT,
    -- An answer's tool calls, in order, with what each gave back:
    -- JSON [{name, arguments, result}].
    tool_calls TEXT
);

CREATE TABLE IF NOT EXISTS songs (
    id           TEXT PRIMARY KEY NOT NULL,
    title        TEXT    NOT NULL,
    chorus_pl    TEXT    NOT NULL,
    chorus_en    TEXT    NOT NULL,
    style        TEXT    NOT NULL,
    vocal_gender TEXT    NOT NULL DEFAULT '',
    sections     TEXT    NOT NULL,
    lyrics       TEXT    NOT NULL,
    suno_model   TEXT    NOT NULL,
    task_id      TEXT,
    status       TEXT    NOT NULL,          -- generating | ready | failed
    error        TEXT,
    created_at   INTEGER NOT NULL,
    -- The course whose words it uses, where its listening lesson goes.
    course_id     TEXT REFERENCES courses(id) ON DELETE SET NULL,
    -- JSON: what was asked for and with what (brief, requested style,
    -- length, songwriter model, revisions).
    origin       TEXT    NOT NULL DEFAULT '{}'
, kind TEXT NOT NULL DEFAULT 'song', podcast TEXT NOT NULL DEFAULT '{}');

CREATE TABLE IF NOT EXISTS song_tracks (
    id             TEXT PRIMARY KEY NOT NULL,
    song_id        TEXT NOT NULL REFERENCES songs(id) ON DELETE CASCADE,
    ord            INTEGER NOT NULL,
    remote_id      TEXT    NOT NULL,
    duration       REAL    NOT NULL DEFAULT 0,
    play_count     INTEGER NOT NULL DEFAULT 0,
    last_played_at INTEGER,
    aligned_words  TEXT,                -- Suno's word timings (JSON)
    audio_file_id  TEXT REFERENCES files(id),
    image_file_id  TEXT REFERENCES files(id) ON DELETE SET NULL, timed_lines TEXT,
    UNIQUE (song_id, remote_id)
);

-- The radio's bridges (radio.rs): short spoken lines between the items of
-- its programme, kept with their audio so they can be played again.
CREATE TABLE IF NOT EXISTS bridges (
    id             TEXT PRIMARY KEY NOT NULL,
    -- The song or episode it is about; NULL: about the station.
    song_id        TEXT REFERENCES songs(id) ON DELETE CASCADE,
    role           TEXT    NOT NULL,          -- intro | outro | station
    lines          TEXT    NOT NULL,          -- JSON: [{pl, en}]
    format         TEXT    NOT NULL,          -- pairs | immersion
    voice          TEXT    NOT NULL DEFAULT '',
    audio_file_id  TEXT NOT NULL REFERENCES files(id),
    duration       REAL    NOT NULL DEFAULT 0,
    timed_lines    TEXT    NOT NULL DEFAULT '[]',
    play_count     INTEGER NOT NULL DEFAULT 0,
    last_played_at INTEGER,
    created_at     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS bridges_song ON bridges(song_id);

-- Every listen to a take or a radio bridge (listening.rs, schema 21):
-- written when it starts by the device that plays it, brought up to date as
-- it plays and finished when it ends. Only that device ever writes it, so
-- nothing conflicts when it syncs. No foreign keys: a listen outlives the
-- take it was of.
CREATE TABLE IF NOT EXISTS listens (
    id            TEXT PRIMARY KEY NOT NULL,
    -- When it started and when it last played (milliseconds since 1970),
    -- the learner's day it started on, and the device.
    started_at    INTEGER NOT NULL,
    ended_at      INTEGER NOT NULL,
    day           INTEGER NOT NULL,
    device        TEXT    NOT NULL,
    -- take | bridge, its id, and a take's song.
    item_kind     TEXT    NOT NULL,
    item_id       TEXT    NOT NULL,
    song_id       TEXT,
    -- Where it was started from (listening::SOURCES: song, library,
    -- playlist, lesson, radio), the playlist, and whether it was shuffled.
    source        TEXT    NOT NULL DEFAULT '',
    playlist_id   TEXT,
    shuffled      INTEGER NOT NULL DEFAULT 0,
    -- What played it: computer | phone | speaker.
    player        TEXT    NOT NULL,
    -- In seconds: its length, where the listen began in it, how far into it
    -- it got, and how much of it was heard (skipping ahead is not hearing).
    duration      REAL    NOT NULL DEFAULT 0,
    from_position REAL    NOT NULL DEFAULT 0,
    furthest      REAL    NOT NULL DEFAULT 0,
    heard         REAL    NOT NULL DEFAULT 0,
    -- How it ended: end (the audio ran out) | next (another item) | stopped
    -- | paused (left paused past listen.pause); '' while it plays, or when
    -- the app was closed while it played.
    ended_by      TEXT    NOT NULL DEFAULT '',
    -- Whether it got listen.finished of the way in.
    finished      INTEGER NOT NULL DEFAULT 0
);

-- Every placement (placement.rs, schema 22): where the learner stood on each
-- CEFR competence, the evidence and the rating of their writing, as one
-- report (JSON, versioned by its `v`). Written once, by the device that took
-- it, never changed; no foreign keys.
CREATE TABLE IF NOT EXISTS placements (
    id      TEXT PRIMARY KEY NOT NULL,
    -- When it was taken (milliseconds since 1970), the learner's day, and
    -- the device.
    at      INTEGER NOT NULL,
    day     INTEGER NOT NULL,
    device  TEXT    NOT NULL,
    -- first | due | asked
    kind    TEXT    NOT NULL,
    report  TEXT    NOT NULL
);

CREATE INDEX IF NOT EXISTS placements_at ON placements(at);

-- A verb's forms (wordforms.rs, schema 23): the tables its page asks to be
-- written, made by the tutor when the learner asks, as JSON versioned by its
-- `v`. Keyed by the verb; goes with it.
CREATE TABLE IF NOT EXISTS word_forms (
    word_id    TEXT PRIMARY KEY NOT NULL REFERENCES words(id) ON DELETE CASCADE,
    forms      TEXT    NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS listens_item ON listens(item_id, started_at);
CREATE INDEX IF NOT EXISTS listens_song ON listens(song_id, started_at);
CREATE INDEX IF NOT EXISTS listens_day ON listens(day);

CREATE TABLE IF NOT EXISTS playlists (
    id         TEXT PRIMARY KEY NOT NULL,
    name       TEXT    NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS playlist_tracks (
    id          TEXT PRIMARY KEY NOT NULL,
    playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    track_id    TEXT NOT NULL REFERENCES song_tracks(id) ON DELETE CASCADE,
    ord         INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS ai_costs (
    id         TEXT PRIMARY KEY NOT NULL,
    day        INTEGER NOT NULL,
    feature    TEXT NOT NULL,
    provider   TEXT NOT NULL,
    model      TEXT NOT NULL DEFAULT '',
    cost_usd   REAL,
    detail     TEXT NOT NULL DEFAULT '',
    ref        TEXT,
    created_at INTEGER NOT NULL,
    -- Tokens read (of them, from the provider's cache) and written, when
    -- reported: what the model picker estimates a month with another model from.
    tokens_in     INTEGER NOT NULL DEFAULT 0,
    tokens_cached INTEGER NOT NULL DEFAULT 0,
    tokens_out    INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS bench_runs (
    id         TEXT PRIMARY KEY NOT NULL,
    model      TEXT    NOT NULL,
    created_at INTEGER NOT NULL,
    score      INTEGER NOT NULL,
    polish     INTEGER NOT NULL,
    tools      INTEGER NOT NULL,
    rules      INTEGER NOT NULL,
    seconds    REAL    NOT NULL,
    cost_usd   REAL,
    items      TEXT    NOT NULL   -- every item's outcome (JSON)
);

CREATE TABLE IF NOT EXISTS wiki_sources (
    id            TEXT PRIMARY KEY NOT NULL,
    -- Whose source it is: a study lesson's or a podcast episode's.
    lesson_id     TEXT REFERENCES lessons(id) ON DELETE CASCADE,
    song_id       TEXT REFERENCES songs(id) ON DELETE CASCADE,
    ord           INTEGER NOT NULL DEFAULT 0,
    lang          TEXT    NOT NULL,     -- the article's Wikipedia: en, pl, …
    title         TEXT    NOT NULL,
    url           TEXT    NOT NULL,
    pageid        INTEGER NOT NULL,
    revid         INTEGER NOT NULL,
    summary       TEXT    NOT NULL,     -- the lead section
    content       TEXT    NOT NULL,     -- the whole article, as markdown
    image_file_id TEXT REFERENCES files(id) ON DELETE SET NULL,
    pl_title      TEXT,                 -- the same article on Polish Wikipedia
    pl_url        TEXT,
    pl_content    TEXT,
    html          TEXT,                 -- the article as Wikipedia lays it out, for the reader
    pl_html       TEXT,
    fetched_at    INTEGER NOT NULL,
    checked_at    INTEGER NOT NULL,     -- last compared with Wikipedia
    UNIQUE (lesson_id, lang, pageid),
    UNIQUE (song_id, lang, pageid)
);

CREATE TABLE IF NOT EXISTS memories (
    id         TEXT PRIMARY KEY NOT NULL,
    content    TEXT NOT NULL,
    category   TEXT NOT NULL DEFAULT 'context',
    source     TEXT NOT NULL DEFAULT 'tutor',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS word_examples (
    word_id    TEXT PRIMARY KEY NOT NULL REFERENCES words(id) ON DELETE CASCADE,
    examples   TEXT    NOT NULL,
    created_at INTEGER NOT NULL
);

-- A scene lesson's picture (scenes.rs): one illustrated scene holding the
-- lesson's words as things, made in the background — drawn by an image
-- model, then each thing found in it by a vision model. Keyed by its lesson.
CREATE TABLE IF NOT EXISTS scenes (
    lesson_id     TEXT PRIMARY KEY NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
    -- The scene as the tutor described it, in English: what the picture
    -- prompt is made from, with the lesson's words (recreatable).
    description   TEXT    NOT NULL,
    -- "Where is it?" sentences about the scene (JSON: pl, en, subject and
    -- object word ids, preposition, phrase, wrong phrases).
    statements    TEXT    NOT NULL DEFAULT '[]',
    -- What the image model was last asked, exactly.
    prompt        TEXT    NOT NULL DEFAULT '',
    image_file_id TEXT REFERENCES files(id) ON DELETE SET NULL,
    -- The picture's size in pixels, so the screens lay it out before it loads.
    width         INTEGER NOT NULL DEFAULT 0,
    height        INTEGER NOT NULL DEFAULT 0,
    -- drawing | locating | ready | failed
    status        TEXT    NOT NULL,
    -- Why it failed, for the learner (empty otherwise).
    error         TEXT    NOT NULL DEFAULT '',
    image_model   TEXT    NOT NULL DEFAULT '',
    vision_model  TEXT    NOT NULL DEFAULT '',
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);

-- Where each thing is in its scene: a box in fractions of the picture's
-- width and height (0–1, from the top left), found by a vision model.
CREATE TABLE IF NOT EXISTS scene_spots (
    id        TEXT PRIMARY KEY NOT NULL,
    lesson_id TEXT NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
    word_id   TEXT NOT NULL REFERENCES words(id) ON DELETE CASCADE,
    x         REAL NOT NULL,
    y         REAL NOT NULL,
    w         REAL NOT NULL,
    h         REAL NOT NULL
);

CREATE INDEX IF NOT EXISTS scene_spots_lesson ON scene_spots(lesson_id);

-- A story lesson's story (stories.rs): what it is about and who is in it,
-- told panel by panel (story_panels). Keyed by its lesson.
CREATE TABLE IF NOT EXISTS stories (
    lesson_id   TEXT PRIMARY KEY NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
    -- What the story is about, in English, as the tutor wrote it.
    theme       TEXT    NOT NULL,
    -- Where it happens, for the pictures (may be empty).
    setting     TEXT    NOT NULL DEFAULT '',
    -- Who is in it (JSON: name, look — a short description of how they look,
    -- put in every panel's picture prompt so they stay the same — gender).
    characters  TEXT    NOT NULL DEFAULT '[]',
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

-- One panel of a story: a picture and 1–3 sentences under it, and a
-- question asked after it. Its picture is drawn in the background, panel by
-- panel; the story is readable before (a drawing placeholder shows).
CREATE TABLE IF NOT EXISTS story_panels (
    id            TEXT PRIMARY KEY NOT NULL,
    lesson_id     TEXT    NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
    ord           INTEGER NOT NULL,
    -- What the picture shows, in English (the prompt is made from this, the
    -- characters and the story's one style: recreatable).
    picture       TEXT    NOT NULL,
    -- Its sentences (JSON: pl, en, speaker — a character's name for a line
    -- they say, empty for narration).
    lines         TEXT    NOT NULL DEFAULT '[]',
    -- The question after it (JSON: prompt, answer, wrong answers).
    question      TEXT    NOT NULL DEFAULT '{}',
    -- What the image model was last asked, exactly.
    prompt        TEXT    NOT NULL DEFAULT '',
    image_file_id TEXT REFERENCES files(id) ON DELETE SET NULL,
    width         INTEGER NOT NULL DEFAULT 0,
    height        INTEGER NOT NULL DEFAULT 0,
    -- waiting | drawing | ready | failed
    status        TEXT    NOT NULL,
    -- Why its picture failed, for the learner (empty otherwise).
    error         TEXT    NOT NULL DEFAULT '',
    image_model   TEXT    NOT NULL DEFAULT '',
    updated_at    INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS story_panels_lesson ON story_panels(lesson_id, ord);

-- The learning log (learnlog.rs, schema 14): every graded answer, anywhere
-- in the app, written in the same transaction as its grade. Append-only and
-- per device (the device that graded it), so two devices never write the
-- same row: nothing to conflict when it syncs. Kept after the word or lesson
-- it was about goes (no foreign keys): it is history. Screens and the tutor
-- read it through analytics.rs.
CREATE TABLE IF NOT EXISTS attempts (
    id         TEXT PRIMARY KEY NOT NULL,
    -- When it was answered (milliseconds since 1970) and the learner's day.
    at         INTEGER NOT NULL,
    day        INTEGER NOT NULL,
    device     TEXT    NOT NULL,
    -- What was asked about: word | sentence | line | lesson | set, and its
    -- TypeID (a lesson's for a card about the whole lesson).
    item_kind  TEXT    NOT NULL,
    item_id    TEXT    NOT NULL,
    lesson_id  TEXT,
    -- The exercise kind ("type", "wordOrder"), a quick game ("game:sounds")
    -- or a check-in ("checkin", "checkinMistake").
    exercise   TEXT    NOT NULL,
    -- This go at it (a drill's run key, a game's, a check-in's id).
    run        TEXT    NOT NULL DEFAULT '',
    correct    INTEGER NOT NULL,
    -- What was given and what was expected, cut short (a transcript for
    -- speech).
    given      TEXT    NOT NULL,
    expected   TEXT    NOT NULL,
    -- The mistake's class (mistakes.rs; '' when right), what exactly
    -- ("kawę→kawą", "pod→na", per word "rrwm"), and a sound contrast
    -- ("sz or ś") for sound pairs and speech.
    mistake    TEXT    NOT NULL DEFAULT '',
    detail     TEXT    NOT NULL DEFAULT '',
    contrast   TEXT    NOT NULL DEFAULT '',
    -- How it was answered (the screen's signals): time to the first input
    -- and to the answer, tries before checking, hints, plays of the audio
    -- (slow ones too), translations shown, and whether the first pick was
    -- changed.
    ms_first   INTEGER,
    ms_answer  INTEGER,
    tries      INTEGER NOT NULL DEFAULT 0,
    hints      INTEGER NOT NULL DEFAULT 0,
    plays      INTEGER NOT NULL DEFAULT 0,
    slow_plays INTEGER NOT NULL DEFAULT 0,
    reveals    INTEGER NOT NULL DEFAULT 0,
    changed    INTEGER NOT NULL DEFAULT 0,
    -- Everything else, small and typed (learnlog::AttemptDetails, versioned
    -- by its "v"): word-by-word results, the options shown, the first pick.
    details    TEXT    NOT NULL DEFAULT '{}'
-- Schema 15: where it was practised and exactly which card. The course it
-- was practised from and how it was reached (learnlog::SOURCES: course,
-- daily, other, game, …); the card's key in its run, the way it asked
-- (pl→en, en→pl, audio→pl…: learnlog::direction), the prompt as shown, its
-- place in the run, and the check-in a verdict or slip belongs to. The
-- rest of what was shown (every option in order, tiles, hint, picture)
-- is in details. Indexed in db.rs, after the columns exist.
, course_id TEXT, source TEXT NOT NULL DEFAULT '', card_key TEXT NOT NULL DEFAULT '', direction TEXT NOT NULL DEFAULT '', prompt TEXT NOT NULL DEFAULT '', position INTEGER, checkin_id TEXT);

CREATE INDEX IF NOT EXISTS attempts_item ON attempts(item_id, at);
CREATE INDEX IF NOT EXISTS attempts_day ON attempts(day);
CREATE INDEX IF NOT EXISTS attempts_mistake ON attempts(mistake, day);

-- What the learner did that is not an answer: a lesson opened, started,
-- left early; a word viewed or its meaning tapped; "Talk about it"; a card
-- skipped and why (learnlog::EVENT_KINDS). Append-only, per device, like
-- attempts.
CREATE TABLE IF NOT EXISTS learning_events (
    id         TEXT PRIMARY KEY NOT NULL,
    at         INTEGER NOT NULL,
    day        INTEGER NOT NULL,
    device     TEXT    NOT NULL,
    kind       TEXT    NOT NULL,
    item_kind  TEXT    NOT NULL DEFAULT '',
    item_id    TEXT    NOT NULL DEFAULT '',
    lesson_id  TEXT,
    run        TEXT    NOT NULL DEFAULT '',
    -- learnlog::EventDetails, versioned by its "v".
    details    TEXT    NOT NULL DEFAULT '{}'
-- Schema 15: the course it happened in and how it was reached, as attempts.
, course_id TEXT, source TEXT NOT NULL DEFAULT '');

CREATE INDEX IF NOT EXISTS learning_events_day ON learning_events(day, kind);
CREATE INDEX IF NOT EXISTS learning_events_item ON learning_events(item_id);

-- The mastery ledger (masterylog.rs, schema 16): every change to a lesson's
-- mastery points, and every go that left them as they were, with why —
-- written in the same transaction as the change, on the device that made
-- it, and never changed after. Append-only and per device like attempts:
-- nothing to conflict when it syncs. No foreign key: it is history. A
-- lesson's points from before it began are not explained by it (no
-- backfill): its page says "before the log began".
CREATE TABLE IF NOT EXISTS mastery_log (
    id            TEXT PRIMARY KEY NOT NULL,
    -- When (milliseconds since 1970), the learner's day, and the device.
    at            INTEGER NOT NULL,
    day           INTEGER NOT NULL,
    device        TEXT    NOT NULL,
    lesson_id     TEXT    NOT NULL,
    -- The change, and the points before and after it (0 to 100).
    delta         INTEGER NOT NULL,
    points_before INTEGER NOT NULL,
    points_after  INTEGER NOT NULL,
    -- How the go went: fail | partial | pass | ace ('' for the mastered stamp).
    grade         TEXT    NOT NULL DEFAULT '',
    -- A drill's score (right, almost, scored cards); NULL for a check-in.
    correct       INTEGER,
    almost        INTEGER,
    total         INTEGER,
    -- Days since the lesson's last go (NULL for the first), whether it was
    -- extra practice, and whether it was a drill or a check-in.
    days_since    INTEGER,
    extra         INTEGER NOT NULL DEFAULT 0,
    via           TEXT    NOT NULL DEFAULT '',
    -- The go it belongs to: a drill's run key, a check-in's id.
    run           TEXT    NOT NULL DEFAULT '',
    -- Why, as a key (masterylog::REASONS), and the numbers behind it
    -- (masterylog::Details, versioned by its "v").
    reason        TEXT    NOT NULL,
    details       TEXT    NOT NULL DEFAULT '{}'
);

CREATE INDEX IF NOT EXISTS mastery_log_lesson ON mastery_log(lesson_id, at);

-- The grammar a word or sentence shows (grammar.rs: a curated list kept in
-- the code, its ids derived from their keys). The tutor tags what it makes;
-- older items are tagged only when the learner asks it to (no backfill).
CREATE TABLE IF NOT EXISTS word_grammar (
    word_id TEXT NOT NULL REFERENCES words(id) ON DELETE CASCADE,
    tag_id  TEXT NOT NULL,
    PRIMARY KEY (word_id, tag_id)
);

CREATE TABLE IF NOT EXISTS sentence_grammar (
    sentence_id TEXT NOT NULL REFERENCES sentences(id) ON DELETE CASCADE,
    tag_id      TEXT NOT NULL,
    PRIMARY KEY (sentence_id, tag_id)
);

CREATE INDEX IF NOT EXISTS word_grammar_tag ON word_grammar(tag_id);

-- Every known word an answer involved (wordlinks.rs, schema 15), written
-- with the answer: the card's own word or sentence (target), each word of
-- a sentence, dialogue line, story or song line it was in, and the wrong
-- options shown beside it (distractor) — with the form it had there
-- ("kawą" for kawa), its place in the sentence (the token's position, as
-- sentence_tokens numbers them) and, where the exercise grades word by
-- word, whether that word was right. Append-only, per device, like the
-- answer; no foreign keys (history outlives its words).
CREATE TABLE IF NOT EXISTS attempt_items (
    attempt_id TEXT    NOT NULL,
    item_id    TEXT    NOT NULL,
    -- word | sentence | line
    item_kind  TEXT    NOT NULL,
    -- target | in_sentence | in_line | in_story | in_song | distractor
    role       TEXT    NOT NULL,
    form       TEXT    NOT NULL DEFAULT '',
    position   INTEGER NOT NULL DEFAULT 0,
    -- 1 right, 0 wrong, NULL not graded word by word.
    correct    INTEGER,
    PRIMARY KEY (attempt_id, item_id, role, position)
);

CREATE INDEX IF NOT EXISTS attempt_items_item ON attempt_items(item_id, role);

-- A sentence word by word, as the tutor annotated it (grammar.rs: a
-- curated vocabulary, checked): its form, dictionary form and the word it
-- is when the learner has it, part of speech, case, number, gender,
-- person, tense, aspect, mood, and why it has that form ("z-instrumental":
-- after z; "direct-object"; "negation-genitive"). Made with new
-- sentences; older ones only when the learner asks the tutor.
CREATE TABLE IF NOT EXISTS sentence_tokens (
    sentence_id TEXT    NOT NULL REFERENCES sentences(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    form        TEXT    NOT NULL,
    lemma       TEXT    NOT NULL DEFAULT '',
    word_id     TEXT,
    pos         TEXT    NOT NULL DEFAULT '',
    gram_case   TEXT    NOT NULL DEFAULT '',
    number      TEXT    NOT NULL DEFAULT '',
    gender      TEXT    NOT NULL DEFAULT '',
    person      TEXT    NOT NULL DEFAULT '',
    tense       TEXT    NOT NULL DEFAULT '',
    aspect      TEXT    NOT NULL DEFAULT '',
    mood        TEXT    NOT NULL DEFAULT '',
    reason      TEXT    NOT NULL DEFAULT '',
    PRIMARY KEY (sentence_id, position)
);

CREATE INDEX IF NOT EXISTS sentence_tokens_word ON sentence_tokens(word_id);

-- What words, sentences and lessons are about (topics.rs: a curated
-- ontology of domains and topics kept in the code, ids derived from their
-- keys). The tutor tags what it makes; older content only when asked. The
-- column is `topic`, not `topic_id`: courses were once called topics, and
-- the upgrade checks that no `topic_id` is left.
CREATE TABLE IF NOT EXISTS word_topics (
    word_id  TEXT NOT NULL REFERENCES words(id) ON DELETE CASCADE,
    topic TEXT NOT NULL,
    PRIMARY KEY (word_id, topic)
);

CREATE TABLE IF NOT EXISTS sentence_topics (
    sentence_id TEXT NOT NULL REFERENCES sentences(id) ON DELETE CASCADE,
    topic    TEXT NOT NULL,
    PRIMARY KEY (sentence_id, topic)
);

CREATE TABLE IF NOT EXISTS lesson_topics (
    lesson_id TEXT NOT NULL REFERENCES lessons(id) ON DELETE CASCADE,
    topic  TEXT NOT NULL,
    PRIMARY KEY (lesson_id, topic)
);

CREATE INDEX IF NOT EXISTS word_topics_topic ON word_topics(topic);
CREATE INDEX IF NOT EXISTS sentence_topics_topic ON sentence_topics(topic);
CREATE INDEX IF NOT EXISTS lesson_topics_topic ON lesson_topics(topic);
CREATE INDEX IF NOT EXISTS sentence_grammar_tag ON sentence_grammar(tag_id);

CREATE INDEX IF NOT EXISTS words_lesson ON words(lesson_id, ord);

CREATE INDEX IF NOT EXISTS sentences_lesson ON sentences(lesson_id, ord);

CREATE INDEX IF NOT EXISTS conversation_lesson ON conversation_lines(lesson_id, ord);

CREATE INDEX IF NOT EXISTS reviews_due ON reviews(kind, due_day);

CREATE INDEX IF NOT EXISTS xp_log_day ON xp_log(day);

CREATE INDEX IF NOT EXISTS files_kind ON files(kind);

CREATE INDEX IF NOT EXISTS files_meta ON files(id, kind, name, mime, size);

CREATE INDEX IF NOT EXISTS lessons_due ON lessons(due_day);

CREATE INDEX IF NOT EXISTS course_lessons_lesson ON course_lessons(lesson_id);

CREATE INDEX IF NOT EXISTS playlist_tracks_order ON playlist_tracks(playlist_id, ord);

CREATE INDEX IF NOT EXISTS ai_costs_day ON ai_costs(day, feature);

CREATE UNIQUE INDEX IF NOT EXISTS ai_costs_ref ON ai_costs(ref) WHERE ref IS NOT NULL;

-- A day's numbers over every device that practised it (day_log).
CREATE VIEW IF NOT EXISTS day_totals AS
    SELECT day, sum(xp) AS xp, sum(answered) AS answered, sum(correct) AS correct,
           max(completed) AS completed, max(frozen) AS frozen,
           sum(minutes) AS minutes, sum(early_minutes) AS early_minutes
    FROM day_log GROUP BY day;

CREATE VIEW IF NOT EXISTS course_words AS
    SELECT c.course_id, w.id, w.lesson_id, c.ord * 1000 + w.ord AS ord, w.pl, w.en, w.pos
    FROM words w JOIN course_lessons c ON c.lesson_id = w.lesson_id;

CREATE VIEW IF NOT EXISTS course_sentences AS
    SELECT c.course_id, s.id, s.lesson_id, c.ord * 1000 + s.ord AS ord, s.pl, s.en
    FROM sentences s JOIN course_lessons c ON c.lesson_id = s.lesson_id;

CREATE VIEW IF NOT EXISTS course_lines AS
    SELECT c.course_id, l.id, l.lesson_id, c.ord * 1000 + l.ord AS ord, l.speaker, l.gender, l.pl, l.en
    FROM conversation_lines l JOIN course_lessons c ON c.lesson_id = l.lesson_id;

CREATE TRIGGER IF NOT EXISTS words_forget AFTER DELETE ON words BEGIN
    DELETE FROM reviews WHERE kind = 'word' AND item_id = OLD.id;
END;

CREATE TRIGGER IF NOT EXISTS sentences_forget AFTER DELETE ON sentences BEGIN
    DELETE FROM reviews WHERE kind = 'sentence' AND item_id = OLD.id;
END;

CREATE TRIGGER IF NOT EXISTS words_take_their_reviews AFTER DELETE ON words
BEGIN DELETE FROM reviews WHERE kind = 'word' AND item_id = OLD.id; END;

CREATE TRIGGER IF NOT EXISTS sentences_take_their_reviews AFTER DELETE ON sentences
BEGIN DELETE FROM reviews WHERE kind = 'sentence' AND item_id = OLD.id; END;


-- ---------------------------------------------------------------------------
-- Local: about this device only, never synced
-- ---------------------------------------------------------------------------

-- Settings about the device rather than the learner (theme, reminders, time
-- zone, playback): db.rs DEVICE_SETTINGS routes their keys here.
CREATE TABLE IF NOT EXISTS device_settings (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);

-- Where this device wrote a file's bytes out, for the players that need a
-- real file (files.rs). Only a cache: written from the bytes when missing.
CREATE TABLE IF NOT EXISTS file_paths (
    file_id TEXT PRIMARY KEY NOT NULL,
    path    TEXT NOT NULL
);

-- ---------------------------------------------------------------------------
-- Sync (docs/SYNC.md, sync/engine.rs): local bookkeeping
-- ---------------------------------------------------------------------------

-- This device: its id, its hybrid logical clock (milliseconds and a counter
-- within one), the last local sequence number given out, and whether a
-- sync is writing right now (`applying`: the triggers then stand aside).
CREATE TABLE IF NOT EXISTS sync_state (
    id          INTEGER PRIMARY KEY NOT NULL,
    device_id   TEXT    NOT NULL,
    hlc_ms      INTEGER NOT NULL DEFAULT 0,
    hlc_counter INTEGER NOT NULL DEFAULT 0,
    seq         INTEGER NOT NULL DEFAULT 0,
    applying    INTEGER NOT NULL DEFAULT 0,
    vault_id    TEXT,
    secret_key  BLOB,
    public_key  BLOB
);

-- Every synced row's current version (tombstones kept): its clock value,
-- the device that wrote it, and the local sequence number it was recorded
-- at, which is what peers pull by. `pk` is the row's key as text, its
-- columns joined by U+001F when there are several.
CREATE TABLE IF NOT EXISTS sync_rows (
    tbl       TEXT    NOT NULL,
    pk        TEXT    NOT NULL,
    hlc       TEXT    NOT NULL,
    origin    TEXT    NOT NULL,
    deleted   INTEGER NOT NULL DEFAULT 0,
    seq       INTEGER NOT NULL,
    -- The peer this version came from, so it is not sent back to it.
    from_peer TEXT,
    PRIMARY KEY (tbl, pk)
);

CREATE INDEX IF NOT EXISTS sync_rows_seq ON sync_rows(seq);

-- Each row's version vector: per device, the clock value (as one integer)
-- of that device's latest change to it.
CREATE TABLE IF NOT EXISTS sync_vv (
    tbl     TEXT    NOT NULL,
    pk      TEXT    NOT NULL,
    device  TEXT    NOT NULL,
    counter INTEGER NOT NULL,
    PRIMARY KEY (tbl, pk, device)
);

-- What this device has pulled from each peer, and how the last sync went.
CREATE TABLE IF NOT EXISTS sync_peers (
    device_id        TEXT    PRIMARY KEY NOT NULL,
    last_pulled_seq  INTEGER NOT NULL DEFAULT 0,
    last_addr        TEXT,
    last_sync_at     TEXT,
    last_complete_at TEXT,
    complete         INTEGER NOT NULL DEFAULT 0,
    last_epoch       TEXT
);

-- Marks in this device's history that peers remember: a copy of this
-- database restored from before one never had it, and the first peer to
-- meet that copy tells it so (it then takes a new device id).
CREATE TABLE IF NOT EXISTS sync_epochs (
    epoch      TEXT    PRIMARY KEY NOT NULL,
    seq        INTEGER NOT NULL,
    created_at TEXT    NOT NULL
);

-- ---------------------------------------------------------------------------
-- Sync: the vault, synced like everything else
-- ---------------------------------------------------------------------------

-- The devices that hold the learner's data, each with its public key.
CREATE TABLE IF NOT EXISTS vault_devices (
    id         TEXT PRIMARY KEY NOT NULL,
    name       TEXT NOT NULL,
    public_key TEXT NOT NULL,
    platform   TEXT NOT NULL,
    added_at   TEXT NOT NULL
);

-- Keys of devices removed from the vault: never accepted again.
CREATE TABLE IF NOT EXISTS vault_revocations (
    public_key TEXT PRIMARY KEY NOT NULL,
    device_id  TEXT NOT NULL,
    revoked_at TEXT NOT NULL
);
