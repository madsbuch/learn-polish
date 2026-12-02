//! Every listen (.spec/music/player.json, PLAY-11 to PLAY-13): what played,
//! when, how much of it was heard, how it ended and where it was started
//! from — kept so that what is popular, what is skipped and what has not
//! played for a while can be told.
//!
//! Each player says what it is doing to [`observe`]: the computer's web
//! player through `listen_observe` (lib/player.ts); the phone's native
//! player by being asked from here every few seconds ([`spawn_phone_watch`]),
//! since it plays on with the screen off while the web view is frozen; and a
//! Sonos speaker from cast.rs's own polling. A listen is written as soon as
//! it starts and brought up to date as it plays, so one cut short by the app
//! closing is kept as far as it got. Only the device that played a listen
//! writes it, so nothing conflicts when it syncs.

use std::sync::Mutex;
use std::time::Duration;

use diesel::prelude::*;
use serde::Deserialize;
use tauri::{AppHandle, Manager, State};

use crate::cast::Playable;
use crate::db::{self, Conn, Db};
use crate::error::Result;
#[allow(unused_imports)]
use crate::ids::*;
use crate::schema::{listens, song_tracks};

/// Where a queue was started from.
pub const SOURCES: &[&str] = &["song", "library", "playlist", "lesson", "radio"];

/// The computer's web player.
pub const COMPUTER: &str = "computer";
/// The phone's native player.
pub const PHONE: &str = "phone";
/// A Sonos speaker.
pub const SPEAKER: &str = "speaker";

/// How far in a listen must get to count as played to the end
/// (`listen.finished`).
const FINISHED: f64 = 0.9;
/// How long a listen may be left paused before it has ended, in
/// milliseconds (`listen.pause`).
const PAUSE_MS: i64 = 10 * 60 * 1000;
/// A listen's row is brought up to date at most this often while it plays.
const WRITE_EVERY_MS: i64 = 15_000;
/// Slack between two reports: a position moves a little more than the time
/// between them, and a player reports its last position a little before the
/// end.
const SLACK: f64 = 3.0;
/// Within this of the end, a listen that moved on ran to its end.
const NEAR_END: f64 = 8.0;

/// Where what plays now was started from, as the screen last said.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Source {
    /// One of [`SOURCES`]; "" when not known.
    pub source: String,
    pub playlist_id: Option<PlaylistId>,
    pub shuffled: bool,
}

/// What a player reports.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Observation {
    /// The take or bridge it is on; "" for nothing.
    pub id: String,
    /// In seconds.
    pub position: f64,
    /// In seconds; 0 while not known.
    pub duration: f64,
    pub playing: bool,
    /// The audio ran out at the end of the queue.
    pub ended: bool,
}

/// A listen going on, on one player.
#[derive(Debug, Clone)]
struct Open {
    id: ListenId,
    item: Playable,
    player: &'static str,
    /// Milliseconds since 1970: the last report, the last write.
    last_ms: i64,
    written_ms: i64,
    duration: f64,
    furthest: f64,
    last_position: f64,
    heard: f64,
    playing: bool,
    /// When it was paused, while it is.
    paused_since: Option<i64>,
}

static OPEN: Mutex<Vec<Open>> = Mutex::new(Vec::new());
static SOURCE: Mutex<Option<Source>> = Mutex::new(None);

fn open_listens() -> std::sync::MutexGuard<'static, Vec<Open>> {
    OPEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Milliseconds since 1970.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Milliseconds as seconds (for gaps between reports: small).
fn seconds(ms: i64) -> f64 {
    f64::from(i32::try_from(ms.clamp(0, i64::from(i32::MAX))).unwrap_or(i32::MAX)) / 1000.0
}

/// Where what plays from now on was started from.
// Spec: PLAY-11
pub fn set_source(source: Source) {
    let known = SOURCES.contains(&source.source.as_str());
    let source = Source {
        playlist_id: source.playlist_id.filter(|_| source.source == "playlist"),
        source: if known { source.source } else { String::new() },
        shuffled: source.shuffled,
    };
    *SOURCE.lock().unwrap_or_else(|e| e.into_inner()) = Some(source);
}

fn source() -> Source {
    SOURCE.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

/// Takes in what `player` is doing at `now` (milliseconds): a listen starts
/// when something plays, grows while it plays on, and ends when the player
/// moves on, stops, starts it over, or is left paused.
// Spec: PLAY-11, PLAY-12, PLAY-13
pub fn observe(conn: &mut Conn, player: &'static str, now: i64, seen: &Observation) -> Result<()> {
    let item = Playable::parse(&seen.id);
    let mut open = open_listens();
    if let Some(at) = open.iter().position(|o| o.player == player) {
        let listen = &mut open[at];
        let same = Some(listen.item) == item;
        // Back near its start from further on: played again (repeat one, or
        // started over).
        let again = same && seen.position < 5.0 && seen.position + SLACK < listen.last_position;
        let silent_ms = now - listen.paused_since.unwrap_or(listen.last_ms);
        let left = silent_ms > PAUSE_MS;
        if !same || again || left {
            let near_end = listen.duration > 0.0 && listen.furthest >= listen.duration - NEAR_END;
            let ended_by = if left {
                if listen.playing { "stopped" } else { "paused" }
            } else if near_end || (item.is_none() && seen.ended) {
                "end"
            } else if item.is_none() {
                "stopped"
            } else {
                "next"
            };
            let done = open.remove(at);
            write(conn, &done, ended_by)?;
        } else {
            let gap = seconds(now - listen.last_ms);
            let moved = seen.position - listen.last_position;
            // Playing on, not skipping ahead.
            if listen.playing && moved > 0.0 && moved <= gap + SLACK {
                listen.heard += moved;
            }
            if seen.duration > 0.0 {
                listen.duration = seen.duration;
            }
            listen.furthest = listen.furthest.max(seen.position);
            listen.last_position = seen.position;
            listen.last_ms = now;
            let paused = listen.playing && !seen.playing;
            listen.playing = seen.playing;
            listen.paused_since = if seen.playing { None } else { listen.paused_since.or(Some(now)) };
            if seen.ended {
                let done = open.remove(at);
                return write(conn, &done, "end");
            }
            if paused || now - listen.written_ms >= WRITE_EVERY_MS {
                listen.written_ms = now;
                let listen = listen.clone();
                return write(conn, &listen, "");
            }
            return Ok(());
        }
    }
    // Something new plays: a listen starts. Paused on it, nothing does yet.
    let Some(item) = item.filter(|_| seen.playing) else { return Ok(()) };
    let listen = Open {
        id: ListenId::new(),
        item,
        player,
        last_ms: now,
        written_ms: now,
        duration: seen.duration.max(0.0),
        furthest: seen.position.max(0.0),
        last_position: seen.position.max(0.0),
        heard: 0.0,
        playing: true,
        paused_since: None,
    };
    start(conn, &listen, now)?;
    open.push(listen);
    Ok(())
}

/// Writes a listen that has just started.
fn start(conn: &mut Conn, listen: &Open, now: i64) -> Result<()> {
    let (kind, item_id, song_id) = match listen.item {
        Playable::Take(track) => {
            let song: Option<SongId> = song_tracks::table.find(track).select(song_tracks::song_id).first(conn).optional()?;
            ("take", track.to_string(), song)
        }
        Playable::Bridge(bridge) => ("bridge", bridge.to_string(), None),
    };
    let from = source();
    diesel::insert_into(listens::table)
        .values((
            listens::id.eq(listen.id),
            listens::started_at.eq(now),
            listens::ended_at.eq(now),
            listens::day.eq(db::today(conn)),
            listens::device.eq(crate::sync::device_id(conn)?),
            listens::item_kind.eq(kind),
            listens::item_id.eq(item_id),
            listens::song_id.eq(song_id),
            listens::source.eq(from.source),
            listens::playlist_id.eq(from.playlist_id),
            listens::shuffled.eq(i64::from(from.shuffled)),
            listens::player.eq(listen.player),
            listens::duration.eq(listen.duration),
            listens::from_position.eq(listen.last_position),
            listens::furthest.eq(listen.furthest),
        ))
        .execute(conn)?;
    Ok(())
}

/// Brings a listen's row up to date; with `ended_by`, it has ended.
fn write(conn: &mut Conn, listen: &Open, ended_by: &str) -> Result<()> {
    let finished = listen.duration > 0.0 && listen.furthest >= listen.duration * FINISHED;
    diesel::update(listens::table.find(listen.id))
        .set((
            listens::ended_at.eq(listen.last_ms),
            listens::duration.eq(listen.duration),
            listens::furthest.eq(listen.furthest),
            listens::heard.eq(listen.heard),
            listens::ended_by.eq(ended_by),
            listens::finished.eq(i64::from(finished)),
        ))
        .execute(conn)?;
    Ok(())
}

/// Ends what `player` was playing (the speaker went away).
pub fn stopped(conn: &mut Conn, player: &'static str) -> Result<()> {
    observe(conn, player, now_ms(), &Observation::default())
}

/// The computer's web player says what it is doing.
#[tauri::command]
pub async fn listen_observe(db: State<'_, Db>, observation: Observation) -> Result<()> {
    observe(&mut db.lock(), COMPUTER, now_ms(), &observation)
}

/// The screen started a queue: where from.
#[tauri::command]
pub async fn listen_source(source: Source) -> Result<()> {
    set_source(source);
    Ok(())
}

/// On Android, asks the phone's native player what it is doing, every few
/// seconds while it plays and now and then while it does not, for as long as
/// the app runs: it plays on with the screen off, when the screen's code is
/// frozen. A speaker playing in its place is followed by cast.rs.
// Spec: PLAY-13
pub fn spawn_phone_watch(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut playing = false;
        loop {
            tokio::time::sleep(Duration::from_secs(if playing { 5 } else { 15 })).await;
            let asked = {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || tauri_plugin_songplayer::player_state(&app)).await
            };
            let Ok(Some(state)) = asked else { continue };
            if state.remote {
                continue;
            }
            playing = state.playing;
            let seen = Observation {
                id: if state.count > 0 { state.id } else { String::new() },
                position: state.position,
                duration: state.duration,
                playing: state.playing,
                ended: state.ended,
            };
            let kept = {
                let db = app.state::<Db>();
                let mut conn = db.lock();
                observe(&mut conn, PHONE, now_ms(), &seen)
            };
            if let Err(error) = kept {
                crate::diagnostics::note("listening", format!("Could not keep a listen: {error}"));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> Conn {
        let path = std::env::temp_dir()
            .join("learn-polish-tests")
            .join(format!("listening-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        db::open(&path).expect("open")
    }

    /// A take of a new song, `seconds` long.
    fn take(conn: &mut Conn, title: &str, seconds: f64) -> (SongId, TrackId) {
        let draft = crate::songs::SongDraft { title: title.into(), ..Default::default() };
        let song = crate::songs::insert_song(conn, &draft, "V6").unwrap();
        let track = TrackId::new();
        diesel::insert_into(song_tracks::table)
            .values((
                song_tracks::id.eq(track),
                song_tracks::song_id.eq(song),
                song_tracks::ord.eq(0),
                song_tracks::remote_id.eq(format!("take-{title}")),
                song_tracks::duration.eq(seconds),
            ))
            .execute(conn)
            .unwrap();
        (song, track)
    }

    fn seen(id: impl ToString, position: f64, playing: bool) -> Observation {
        Observation { id: id.to_string(), position, duration: 200.0, playing, ended: false }
    }

    type Row = (String, Option<SongId>, String, String, f64, f64, f64, String, i64, i64, i64);

    fn rows(conn: &mut Conn, item: impl ToString) -> Vec<Row> {
        listens::table
            .filter(listens::item_id.eq(item.to_string()))
            .order(listens::started_at)
            .select((
                listens::item_kind,
                listens::song_id,
                listens::source,
                listens::player,
                listens::from_position,
                listens::furthest,
                listens::heard,
                listens::ended_by,
                listens::finished,
                listens::started_at,
                listens::ended_at,
            ))
            .load(conn)
            .unwrap()
    }

    // Each test plays on a player of its own: the open listens are shared.
    // Spec: PLAY-11, PLAY-12
    #[test]
    fn a_listen_is_kept_with_how_much_was_heard() {
        let mut conn = scratch("heard");
        let (song, a) = take(&mut conn, "A", 200.0);
        let (_, b) = take(&mut conn, "B", 200.0);
        set_source(Source { source: "playlist".into(), playlist_id: Some(PlaylistId::new()), shuffled: true });
        let t = 1_000_000;
        observe(&mut conn, "test-heard", t, &seen(a, 0.0, true)).unwrap();
        // It plays 30 seconds, is skipped ahead to 150 (not heard), plays
        // to 185 and pauses a while, then plays to the end.
        observe(&mut conn, "test-heard", t + 30_000, &seen(a, 30.0, true)).unwrap();
        observe(&mut conn, "test-heard", t + 32_000, &seen(a, 150.0, true)).unwrap();
        observe(&mut conn, "test-heard", t + 67_000, &seen(a, 185.0, false)).unwrap();
        observe(&mut conn, "test-heard", t + 300_000, &seen(a, 185.0, true)).unwrap();
        observe(&mut conn, "test-heard", t + 312_000, &seen(a, 197.0, true)).unwrap();
        // The player moves on by itself.
        observe(&mut conn, "test-heard", t + 316_000, &seen(b, 1.0, true)).unwrap();

        let got = rows(&mut conn, a);
        assert_eq!(got.len(), 1);
        let (kind, song_id, source, player, from, furthest, heard, ended_by, finished, started, ended) = got[0].clone();
        assert_eq!((kind.as_str(), song_id, source.as_str(), player.as_str()), ("take", Some(song), "playlist", "test-heard"));
        assert_eq!((from, furthest), (0.0, 197.0));
        assert!((heard - 77.0).abs() < 1e-9, "30 + 35 + 12 heard, the skip not: {heard}");
        assert_eq!((ended_by.as_str(), finished), ("end", 1));
        assert_eq!((started, ended), (t, t + 312_000));
        // B's listen has begun.
        assert_eq!(rows(&mut conn, b)[0].7, "");
    }

    // Spec: PLAY-11, PLAY-12
    #[test]
    fn skips_stops_and_long_pauses_end_a_listen() {
        let mut conn = scratch("ends");
        let (_, a) = take(&mut conn, "A", 200.0);
        let (_, b) = take(&mut conn, "B", 200.0);
        let t = 5_000_000;
        // Skipped after 20 seconds.
        observe(&mut conn, "test-ends", t, &seen(a, 0.0, true)).unwrap();
        observe(&mut conn, "test-ends", t + 20_000, &seen(a, 20.0, true)).unwrap();
        observe(&mut conn, "test-ends", t + 21_000, &seen(b, 0.0, true)).unwrap();
        assert_eq!((rows(&mut conn, a)[0].7.as_str(), rows(&mut conn, a)[0].8), ("next", 0));
        // B is paused, and left paused past listen.pause: that listen ended,
        // and playing on is a new one.
        observe(&mut conn, "test-ends", t + 40_000, &seen(b, 19.0, false)).unwrap();
        observe(&mut conn, "test-ends", t + 40_000 + PAUSE_MS + 1, &seen(b, 19.0, true)).unwrap();
        let listens_of_b = rows(&mut conn, b);
        assert_eq!(listens_of_b.len(), 2);
        assert_eq!(listens_of_b[0].7, "paused");
        assert_eq!(listens_of_b[1].4, 19.0, "the new one starts where it was");
        // Stopped.
        observe(&mut conn, "test-ends", t + PAUSE_MS + 60_000, &Observation::default()).unwrap();
        assert_eq!(rows(&mut conn, b)[1].7, "stopped");
        // Paused on something that never played: no listen.
        observe(&mut conn, "test-ends", t + PAUSE_MS + 70_000, &seen(a, 0.0, false)).unwrap();
        assert_eq!(rows(&mut conn, a).len(), 1);
    }

    // Spec: PLAY-11
    #[test]
    fn played_again_is_another_listen_and_bridges_count_too() {
        let mut conn = scratch("again");
        let (_, a) = take(&mut conn, "A", 200.0);
        let t = 9_000_000;
        observe(&mut conn, "test-again", t, &seen(a, 0.0, true)).unwrap();
        observe(&mut conn, "test-again", t + 196_000, &seen(a, 196.0, true)).unwrap();
        // Repeat one: back at the start.
        observe(&mut conn, "test-again", t + 200_000, &seen(a, 1.0, true)).unwrap();
        let got = rows(&mut conn, a);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].7.as_str(), got[0].8), ("end", 1));
        // The queue ran out on a bridge.
        let bridge = BridgeId::new();
        observe(&mut conn, "test-again", t + 300_000, &seen(bridge, 0.0, true)).unwrap();
        let end = Observation { id: bridge.to_string(), position: 6.0, duration: 6.0, playing: false, ended: true };
        observe(&mut conn, "test-again", t + 306_000, &end).unwrap();
        let got = rows(&mut conn, bridge);
        assert_eq!((got[0].0.as_str(), got[0].1, got[0].7.as_str(), got[0].8), ("bridge", None, "end", 1));
    }
}
