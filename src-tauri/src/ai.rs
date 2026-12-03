//! OpenRouter access. Every request is made here, in Rust, for two reasons:
//! the webview never issues a cross-origin request (so CORS never applies), and
//! the API key never has to be handed to JavaScript.



use serde::{Deserialize, Serialize};

use crate::db::{self, Conn};
use crate::error::{Error, Result};
use crate::models::AiModel;

const BASE_URL: &str = "https://openrouter.ai/api/v1";

// ---------------------------------------------------------------------------
// Room, retries and patience
// ---------------------------------------------------------------------------

/// Callers say how much room their answer needs; a request is given this
/// many times as much (`ai.room`), so a model's thinking, which counts
/// against it, never leaves the answer without any. Only what is used is
/// paid for.
// Spec: AI-16
const ROOM: u32 = 4;
/// The waits before trying a request again, in seconds: one retry per wait
/// (`ai.retry-waits`).
// Spec: AI-17
const RETRY_WAITS: [u64; 2] = [1, 3];
/// A stream that sends nothing for this long has died (`ai.silence`).
// Spec: AI-20
const SILENCE: std::time::Duration = std::time::Duration::from_secs(60);
/// The longest an answer may take in all (`ai.longest`).
// Spec: AI-20
pub const LONGEST: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Why a request to OpenRouter failed: for a passing reason, so it may be
/// tried again, or a lasting one, which a retry would only repeat.
#[derive(Debug)]
enum Failure {
    Passing(String),
    Lasting(Error),
}

impl From<reqwest::Error> for Failure {
    /// The network: a connection refused, dropped or timed out passes.
    // Spec: counsel.AGT-4
    fn from(error: reqwest::Error) -> Self {
        if error.is_builder() {
            Failure::Lasting(Error::msg(format!("The request could not be made: {error}")))
        } else {
            Failure::Passing(format!(
                "Could not reach OpenRouter: check the internet connection, then try again. ({error})"
            ))
        }
    }
}

/// What an error status, or an error OpenRouter put in its answer with a
/// code, means for retrying, said in plain words with what to do about it:
/// a key not accepted, credit run out, a rate limit, a model not available.
// Spec: AI-17, AI-18, AI-22, counsel.AGT-4
fn failure_of(code: u16, detail: &str, model: &str) -> Failure {
    let lower = detail.to_lowercase();
    let gone = lower.contains("not a valid model")
        || lower.contains("model not found")
        || lower.contains("no longer available")
        || (code == 404 && !lower.contains("endpoint"));
    match code {
        429 => Failure::Passing(format!(
            "OpenRouter is limiting how fast requests may come: wait a minute, then try again. ({detail})"
        )),
        408 | 500..=599 => Failure::Passing(format!(
            "OpenRouter or the provider of {model} is having trouble: try again in a little while. ({detail})"
        )),
        _ if gone => Failure::Lasting(Error::msg(format!(
            "OpenRouter no longer offers {model}: pick another in Settings → AI models."
        ))),
        401 | 403 if lower.contains("key") || lower.contains("auth") || code == 401 => Failure::Lasting(Error::msg(
            "OpenRouter did not accept the API key: check it in Settings → AI.",
        )),
        402 => Failure::Lasting(Error::msg(format!(
            "Your OpenRouter credit has run out, or the key's spending limit is reached: top up at openrouter.ai, \
             or raise the key's limit there, then try again. ({detail})"
        ))),
        404 => Failure::Lasting(Error::msg(format!(
            "No provider of {model} can take this request (it may not support tools): \
             pick another model in Settings → AI models. ({detail})"
        ))),
        _ => Failure::Lasting(Error::msg(format!("OpenRouter refused the request ({code}): {detail}"))),
    }
}

/// A failure as the error the learner reads, after any retries.
fn error_of(failure: Failure) -> Error {
    match failure {
        Failure::Passing(why) => Error::msg(why),
        Failure::Lasting(error) => error,
    }
}

/// Runs `attempt` until it answers, fails for a lasting reason, or the
/// waits run out; each retry is noted in Diagnostics.
// Spec: AI-17, AI-19
async fn with_retries<T, Fut>(model: &str, mut attempt: impl FnMut() -> Fut) -> Result<T>
where
    Fut: std::future::Future<Output = std::result::Result<T, Failure>>,
{
    let mut waits = RETRY_WAITS.iter();
    loop {
        match attempt().await {
            Ok(value) => return Ok(value),
            Err(Failure::Lasting(error)) => return Err(error),
            Err(Failure::Passing(why)) => match waits.next() {
                Some(secs) => retry_after(model, &why, *secs).await,
                None => return Err(Error::msg(why)),
            },
        }
    }
}

/// Notes a retry and waits before it.
async fn retry_after(model: &str, why: &str, secs: u64) {
    crate::diagnostics::note("ai", format!("{model}: {why} Trying again in {secs} s."));
    tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
}

/// Posts a chat request once: the answer's status and body, or why not.
async fn post_once(key: &str, body: &impl Serialize) -> std::result::Result<(reqwest::StatusCode, String), Failure> {
    let response = crate::http::ai()
        .post(format!("{BASE_URL}/chat/completions"))
        .bearer_auth(key)
        // OpenRouter uses these for attribution on its dashboard.
        .header("HTTP-Referer", "https://github.com/madsbuch/learn-polish")
        .header("X-Title", "Polski")
        .json(body)
        .send()
        .await?;
    let status = response.status();
    let text = response.text().await?;
    Ok((status, text))
}

/// Reads a chat answer: its text, or why there is none. `empty` is what a
/// model that said nothing is told, after the retries.
fn reply_of(status: reqwest::StatusCode, body: &str, model: &str, empty: &str) -> std::result::Result<Reply, Failure> {
    let parsed: ChatResponse = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(_) => {
            let detail: String = body.chars().take(300).collect();
            return Err(if status.is_success() {
                Failure::Passing(format!("OpenRouter returned an unexpected response: {detail}"))
            } else {
                failure_of(status.as_u16(), &detail, model)
            });
        }
    };
    if let Some(error) = parsed.error {
        let code = error.code().unwrap_or(if status.is_success() { 502 } else { status.as_u16() });
        return Err(failure_of(code, &error.message, model));
    }
    if !status.is_success() {
        return Err(failure_of(status.as_u16(), "no reason given", model));
    }
    let tokens = parsed.usage.as_ref().map(Usage::tokens).unwrap_or_default();
    let cost = parsed.usage.and_then(|u| u.cost);
    let choice = parsed.choices.into_iter().next();
    let truncated = choice.as_ref().and_then(|c| c.finish_reason.as_deref()) == Some("length");
    match choice.and_then(|c| c.message.content).filter(|text| !text.trim().is_empty()) {
        Some(text) => Ok(Reply { text, truncated, cost, tokens }),
        None if truncated => Err(Failure::Lasting(Error::msg(
            "The model used up its room thinking and gave no answer. Try again, or pick another model in Settings.",
        ))),
        None => Err(Failure::Passing(empty.to_string())),
    }
}


pub fn api_key(conn: &mut Conn) -> Result<String> {
    db::get_setting(conn, "openrouter_api_key")?
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| {
            Error::msg("No OpenRouter API key yet. Add one in Settings to turn on the AI tutor.")
        })
}

/// The chosen chat model, or an empty string. Model ids go stale, so the app
/// never ships one — the learner loads the live catalogue and picks.
pub fn stored_model(conn: &mut Conn, key: &str) -> String {
    db::get_setting(conn, key)
        .ok()
        .flatten()
        .map(|m| m.trim().to_string())
        .unwrap_or_default()
}

pub fn require_model(conn: &mut Conn) -> Result<String> {
    let model = stored_model(conn, "ai_model");
    if model.is_empty() {
        return Err(Error::msg(
            "No AI model chosen yet. Open Settings, load the models from OpenRouter and pick one.",
        ));
    }
    Ok(model)
}

/// A job whose model, unless one is chosen, is the newest of its family in
/// OpenRouter's catalogue (`ai.default-families`): ids go stale, families
/// last.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Job {
    /// Course, word and scene pictures: Gemini Flash's image model.
    Pictures,
    /// Finding things in a scene's picture: Gemini Flash reads pictures
    /// well, boxes things in them, keeps to a JSON schema, and costs a
    /// fraction of a cent a picture.
    Vision,
    /// Hearing the learner speak: Gemini Flash takes sound in the chat API,
    /// knows Polish well and keeps to a JSON schema.
    Hearing,
}

impl Job {
    /// Its setting, and the model it falls back on with no catalogue at hand.
    fn setting(self) -> (&'static str, &'static str) {
        match self {
            Job::Pictures => ("image_model", "google/gemini-2.5-flash-image"),
            Job::Vision => ("vision_model", "google/gemini-2.5-flash"),
            Job::Hearing => ("hearing_model", "google/gemini-2.5-flash"),
        }
    }

    /// Whether a model of the catalogue is of this job's family and can do
    /// it; and whether it is a preview.
    fn fits(self, model: &AiModel) -> Option<bool> {
        let (suffixes, can): (&[&str], bool) = match self {
            Job::Pictures => (&["-flash-image"], model.images),
            Job::Vision => (&["-flash"], model.vision),
            Job::Hearing => (&["-flash"], model.hears),
        };
        let rest = model.id.strip_prefix("google/gemini-")?;
        let (rest, preview) = match rest.strip_suffix("-preview") {
            Some(rest) => (rest, true),
            None => (rest, false),
        };
        let version = suffixes.iter().find_map(|suffix| rest.strip_suffix(suffix))?;
        let versioned = !version.is_empty() && version.chars().all(|c| c.is_ascii_digit() || c == '.');
        (can && versioned).then_some(preview)
    }
}

/// The catalogue as last loaded, and when: what the defaults are chosen
/// from.
static CATALOGUE: std::sync::Mutex<Option<(std::time::Instant, Vec<AiModel>)>> = std::sync::Mutex::new(None);
/// How long a loaded catalogue is trusted.
const CATALOGUE_FRESH: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

fn catalogue() -> std::sync::MutexGuard<'static, Option<(std::time::Instant, Vec<AiModel>)>> {
    CATALOGUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The newest model of `job`'s family in `models`: released ones before
/// previews.
// Spec: AI-21
fn newest_for(job: Job, models: &[AiModel]) -> Option<&AiModel> {
    let fitting: Vec<(&AiModel, bool)> = models.iter().filter_map(|m| job.fits(m).map(|preview| (m, preview))).collect();
    let released = fitting.iter().filter(|(_, preview)| !preview).map(|(m, _)| *m).max_by_key(|m| m.created);
    released.or_else(|| fitting.iter().map(|(m, _)| *m).max_by_key(|m| m.created))
}

/// What `job` runs on when no model is chosen: the newest of its family in
/// the catalogue, else the one it falls back on.
pub fn default_model(job: Job) -> AiModel {
    let found = catalogue().as_ref().and_then(|(_, models)| newest_for(job, models).cloned());
    found.unwrap_or_else(|| {
        let id = job.setting().1.to_string();
        AiModel { name: id.clone(), id, ..AiModel::default() }
    })
}

/// The model `job` runs on: the one chosen, else its default.
// Spec: AI-4, AI-21
pub fn model_for(conn: &mut Conn, job: Job) -> String {
    let model = stored_model(conn, job.setting().0);
    if model.is_empty() { default_model(job).id } else { model }
}

pub fn image_model(conn: &mut Conn) -> String {
    model_for(conn, Job::Pictures)
}

pub fn vision_model(conn: &mut Conn) -> String {
    model_for(conn, Job::Vision)
}

pub fn hearing_model(conn: &mut Conn) -> String {
    model_for(conn, Job::Hearing)
}

/// Loads the catalogue unless one loaded within a day is at hand, so the
/// defaults follow it. A failure leaves them where they were.
pub async fn keep_catalogue() {
    let fresh = catalogue().as_ref().is_some_and(|(at, _)| at.elapsed() < CATALOGUE_FRESH);
    if !fresh {
        let _ = list_models().await;
    }
}

#[derive(Serialize)]
struct ImageRequest<'a> {
    model: &'a str,
    messages: [ImageAsk<'a>; 1],
    modalities: [&'static str; 2],
    /// The picture's shape, for the models that take one (Gemini's); the
    /// others ignore it and the prompt says it too.
    #[serde(skip_serializing_if = "Option::is_none")]
    image_config: Option<ImageConfig<'a>>,
    usage: UsageRequest,
}

#[derive(Serialize)]
struct ImageConfig<'a> {
    aspect_ratio: &'a str,
}

#[derive(Serialize)]
struct ImageAsk<'a> {
    role: &'static str,
    content: &'a str,
}

/// The work notification's text while a request to the AI runs (work.rs).
const WORKING: &str = "Working with the AI…";

/// Asks an image model for a picture. Returns its type, bytes and cost.
pub async fn generate_image(key: &str, model: &str, prompt: &str) -> Result<(String, Vec<u8>, Option<f64>)> {
    generate_image_shaped(key, model, prompt, None).await
}

/// [`generate_image`] in a given shape ("4:3"), where the model takes one.
pub async fn generate_image_shaped(
    key: &str,
    model: &str,
    prompt: &str,
    aspect_ratio: Option<&str>,
) -> Result<(String, Vec<u8>, Option<f64>)> {
    // Kept alive while it waits on the network (work.rs): the app may be
    // put in the background meanwhile.
    let _busy = crate::work::busy(WORKING);
    let request = ImageRequest {
        model,
        messages: [ImageAsk { role: "user", content: prompt }],
        modalities: ["image", "text"],
        image_config: aspect_ratio.map(|aspect_ratio| ImageConfig { aspect_ratio }),
        usage: UsageRequest { include: true },
    };
    let request = &request;
    // Spec: AI-17
    let (status, text) = with_retries(model, || async move {
        let (status, text) = post_once(key, request).await?;
        if status.is_success() {
            return Ok((status, text));
        }
        let detail = serde_json::from_str::<ChatResponse>(&text)
            .ok()
            .and_then(|parsed| parsed.error.map(|e| e.message))
            .unwrap_or_else(|| text.chars().take(300).collect());
        Err(failure_of(status.as_u16(), &detail, model))
    })
    .await?;
    /// What is read of an image reply.
    #[derive(Deserialize)]
    struct ImageReply {
        #[serde(default)]
        error: Option<ImageError>,
        #[serde(default)]
        choices: Vec<ImageChoice>,
        #[serde(default)]
        usage: Option<ImageUsage>,
    }
    #[derive(Deserialize)]
    struct ImageError {
        #[serde(default)]
        message: String,
    }
    #[derive(Deserialize)]
    struct ImageChoice {
        message: ImageMessage,
    }
    #[derive(Deserialize)]
    struct ImageMessage {
        #[serde(default)]
        images: Vec<ImagePart>,
    }
    #[derive(Deserialize)]
    struct ImagePart {
        image_url: ImageUrl,
    }
    #[derive(Deserialize)]
    struct ImageUrl {
        url: String,
    }
    #[derive(Deserialize)]
    struct ImageUsage {
        #[serde(default)]
        cost: Option<f64>,
    }
    let body: ImageReply = serde_json::from_str(&text)
        .map_err(|_| Error::msg(format!("OpenRouter returned an unexpected response ({status}).")))?;
    if let Some(error) = body.error {
        // Spec: counsel.AGT-4
        return Err(error_of(failure_of(if status.is_success() { 502 } else { status.as_u16() }, &error.message, model)));
    }
    let cost = body.usage.and_then(|u| u.cost);
    let url = body
        .choices
        .into_iter()
        .next()
        .and_then(|c| c.message.images.into_iter().next())
        .map(|image| image.image_url.url)
        .ok_or_else(|| Error::msg(format!("The model {model} sent no picture. Pick one that makes images in Settings.")))?;
    // A data URI: data:image/png;base64,....
    let (head, data) = url
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(','))
        .ok_or_else(|| Error::msg("The picture came in a form the app can't read."))?;
    let mime = head.split(';').next().unwrap_or("image/png").to_string();
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .map_err(|_| Error::msg("The picture could not be decoded."))?;
    Ok((mime, bytes, cost))
}

/// What every agent the learner writes with is told about the audio player
/// it can put in a reply: `[[say: …]]` shows the Polish with 🔊 (normal) and
/// 🐢 (slow) buttons.
pub const SAY_PLAYER: &str = "\
Audio: write [[say: rozgrzewka]] to give the learner a small player for Polish — they can hear \
it normally and slowly. Use it for the Polish words and example sentences in your reply, in \
place of italics: [[say: Siedzę przy kominku.]] (\"I'm sitting by the fireplace.\"). Polish \
only, one word, phrase or sentence per tag; keep the translation outside it. Only whole words: \
never tag syllables or pieces of a word (a voice can't say \"grzew\" on its own) — write a \
breakdown as plain text (roz-grzew-ka) and give the whole word a player; its slow version says \
every syllable clearly. For a man's voice: [[say:m: Dzień dobry]].";

/// Text with each `[[say: …]]` player reduced to its words, for places that
/// show plain text (previews, notifications).
pub fn unsay(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("[[say:") {
        let Some(end) = rest[start..].find("]]") else { break };
        out.push_str(&rest[..start]);
        let body = rest[start + 6..start + end].trim();
        let body = body
            .strip_prefix("m:")
            .or_else(|| body.strip_prefix("f:"))
            .map(str::trim)
            .unwrap_or(body);
        out.push_str(body);
        rest = &rest[start + end + 2..];
    }
    out.push_str(rest);
    out
}

/// Adds [`SAY_PLAYER`] to a system prompt.
pub fn with_say_player(prompt: String) -> String {
    format!("{prompt}\n\n{SAY_PLAYER}")
}

/// The writing partner's model: its own setting (a small, fast model suits
/// it), else the main model.
pub fn partner_model(conn: &mut Conn) -> Result<String> {
    let model = stored_model(conn, "partner_model");
    if !model.is_empty() {
        return Ok(model);
    }
    require_model(conn)
}

/// The radio's mixing agent's model: its own setting (it runs for hours, so
/// a small, fast model suits it), else the main model.
// Spec: AI-4, RADIO-2
pub fn radio_model(conn: &mut Conn) -> Result<String> {
    let model = stored_model(conn, "radio_model");
    if !model.is_empty() {
        return Ok(model);
    }
    require_model(conn)
}

/// Speech is pinned to Gemini: it handles Polish well, it is the cheapest of
/// the models that do, and pinning it means the voice list can ship with the
/// app instead of needing a network round trip to populate a dropdown.
// Spec: AI-3
pub const SPEECH_MODEL: &str = "google/gemini-3.1-flash-tts-preview";
pub const DEFAULT_FEMALE_VOICE: &str = "Kore";
pub const DEFAULT_MALE_VOICE: &str = "Puck";

/// Gemini's voices, with the gender and character Google publishes for each.
pub const GEMINI_VOICES: &[(&str, &str, &str)] = &[
    ("Achernar", "f", "soft"),
    ("Achird", "m", "friendly"),
    ("Algenib", "m", "gravelly"),
    ("Algieba", "m", "smooth"),
    ("Alnilam", "m", "firm"),
    ("Aoede", "f", "breezy"),
    ("Autonoe", "f", "bright"),
    ("Callirrhoe", "f", "easy-going"),
    ("Charon", "m", "informative"),
    ("Despina", "f", "smooth"),
    ("Enceladus", "m", "breathy"),
    ("Erinome", "f", "clear"),
    ("Fenrir", "m", "excitable"),
    ("Gacrux", "f", "mature"),
    ("Iapetus", "m", "clear"),
    ("Kore", "f", "firm"),
    ("Laomedeia", "f", "upbeat"),
    ("Leda", "f", "youthful"),
    ("Orus", "m", "firm"),
    ("Puck", "m", "upbeat"),
    ("Pulcherrima", "f", "forward"),
    ("Rasalgethi", "m", "informative"),
    ("Sadachbia", "m", "lively"),
    ("Sadaltager", "m", "knowledgeable"),
    ("Schedar", "m", "even"),
    ("Sulafat", "f", "warm"),
    ("Umbriel", "m", "easy-going"),
    ("Vindemiatrix", "f", "gentle"),
    ("Zephyr", "f", "bright"),
    ("Zubenelgenubi", "m", "casual"),
];

fn known_voice(name: &str, gender: &str) -> bool {
    GEMINI_VOICES
        .iter()
        .any(|(voice, voice_gender, _)| *voice == name && *voice_gender == gender)
}

/// The voice to read a line in. `gender` is "f" or "m"; anything else, and
/// non-dialogue text, gets the female voice.
pub fn voice_for(conn: &mut Conn, gender: &str) -> String {
    // Words and sentences have no gender ("") and read in the female voice:
    // the one chosen for it, not just the default.
    let gender = if gender == "m" { "m" } else { "f" };
    let (key, fallback) = if gender == "m" {
        ("tts_voice_male", DEFAULT_MALE_VOICE)
    } else {
        ("tts_voice_female", DEFAULT_FEMALE_VOICE)
    };
    let chosen = stored_model(conn, key);
    if known_voice(&chosen, gender) {
        chosen
    } else {
        fallback.to_string()
    }
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    /// The messages, with cache marks where the provider needs them (see
    /// [`cached_messages`]).
    messages: Vec<Outgoing<'a>>,
    temperature: f32,
    max_tokens: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    stream: bool,
    /// OpenAI-style function definitions, for the tutor.
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<&'a serde_json::Value>,
    /// `{"type": "json_object"}` when the answer must be JSON. Providers that
    /// cannot do it ignore it; the JSON is then found in the reply ([`json_in`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ResponseFormat>,
    /// Asks OpenRouter to report what the request cost, for the cost center.
    usage: UsageRequest,
}

/// What form the answer must take.
#[derive(Serialize, Clone, Copy, Debug)]
pub struct ResponseFormat {
    #[serde(rename = "type")]
    kind: &'static str,
}

/// A JSON object, please.
pub const JSON_OBJECT: ResponseFormat = ResponseFormat { kind: "json_object" };

#[derive(Serialize)]
struct UsageRequest {
    include: bool,
}

/// OpenRouter's accounting for one request. `cost` is in USD credits.
#[derive(Deserialize, Default)]
struct Usage {
    #[serde(default)]
    cost: Option<f64>,
    #[serde(default)]
    prompt_tokens: Option<i64>,
    #[serde(default)]
    completion_tokens: Option<i64>,
    #[serde(default)]
    prompt_tokens_details: Option<PromptDetails>,
}

#[derive(Deserialize, Default)]
struct PromptDetails {
    #[serde(default)]
    cached_tokens: Option<i64>,
}

/// How many tokens a request read and wrote; `cached` of the read ones came
/// from the provider's cache (billed at a fraction).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tokens {
    pub input: i64,
    pub output: i64,
    pub cached: i64,
}

impl Usage {
    fn tokens(&self) -> Tokens {
        Tokens {
            input: self.prompt_tokens.unwrap_or(0),
            output: self.completion_tokens.unwrap_or(0),
            cached: self.prompt_tokens_details.as_ref().and_then(|d| d.cached_tokens).unwrap_or(0),
        }
    }
}

/// A finished, non-streamed answer and what it cost, when reported.
#[derive(Debug)]
pub struct Reply {
    pub text: String,
    /// The model hit `max_tokens` before it finished (its thinking counts
    /// too, for reasoning models), so the text is cut off.
    pub truncated: bool,
    pub cost: Option<f64>,
    pub tokens: Tokens,
}

/// Whether a model's provider caches only what is marked (`cache_control`).
/// OpenAI, DeepSeek and others cache a repeated prefix on their own.
fn needs_cache_marks(model: &str) -> bool {
    model.starts_with("anthropic/") || model.starts_with("google/gemini")
}

/// A message as it is sent: as stored, or — for a provider that caches only
/// what is marked — with its text as one part carrying a cache mark.
#[derive(Serialize, Debug)]
pub struct Outgoing<'a> {
    role: &'a str,
    content: Option<Content<'a>>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    tool_calls: &'a [ToolCall],
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<&'a str>,
}

#[derive(Serialize, Debug)]
#[serde(untagged)]
enum Content<'a> {
    Text(&'a str),
    Marked([MarkedText<'a>; 1]),
}

#[derive(Serialize, Debug)]
struct MarkedText<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    text: &'a str,
    cache_control: CacheControl,
}

#[derive(Serialize, Debug)]
struct CacheControl {
    #[serde(rename = "type")]
    kind: &'static str,
}

/// The messages to send, with cache marks for providers that need them: on
/// the system prompt (the same every turn) and on the newest text message
/// (so the next request — the next tool round or the next turn — reads
/// everything up to it from the cache). Repeated input then costs a fraction.
pub fn cached_messages<'a>(model: &str, messages: &'a [Wire]) -> Vec<Outgoing<'a>> {
    let mut marked = vec![false; messages.len()];
    if needs_cache_marks(model) {
        if messages.first().is_some_and(|m| m.role == "system" && m.content.is_some()) {
            marked[0] = true;
        }
        // The newest plain user or assistant message (tool results and tool
        // requests carry no plain text to mark).
        if let Some(last) = (1..messages.len())
            .rev()
            .find(|&i| (messages[i].role == "user" || messages[i].role == "assistant") && messages[i].content.is_some())
        {
            marked[last] = true;
        }
    }
    messages
        .iter()
        .zip(marked)
        .map(|(m, mark)| Outgoing {
            role: &m.role,
            content: m.content.as_deref().map(|text| {
                if mark {
                    Content::Marked([MarkedText { kind: "text", text, cache_control: CacheControl { kind: "ephemeral" } }])
                } else {
                    Content::Text(text)
                }
            }),
            tool_calls: &m.tool_calls,
            tool_call_id: m.tool_call_id.as_deref(),
        })
        .collect()
}

/// One message on the wire. `content` is null on an assistant turn that only
/// calls tools; `tool_call_id` marks the answer to one of those calls.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Wire {
    pub role: String,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type", default = "function_type")]
    pub kind: String,
    pub function: FunctionCall,
}

fn function_type() -> String {
    "function".into()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct FunctionCall {
    pub name: String,
    /// JSON, as a string — exactly what the model produced.
    #[serde(default)]
    pub arguments: String,
}

impl Wire {
    fn text(role: &str, content: impl Into<String>) -> Self {
        Wire {
            role: role.into(),
            content: Some(content.into()),
            tool_calls: vec![],
            tool_call_id: None,
        }
    }
    pub fn system(content: impl Into<String>) -> Self {
        Wire::text("system", content)
    }
    pub fn user(content: impl Into<String>) -> Self {
        Wire::text("user", content)
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Wire::text("assistant", content)
    }
    /// An assistant turn that asked for tools to run.
    pub fn tool_request(content: &str, tool_calls: Vec<ToolCall>) -> Self {
        Wire {
            role: "assistant".into(),
            content: if content.trim().is_empty() { None } else { Some(content.to_string()) },
            tool_calls,
            tool_call_id: None,
        }
    }
    /// The result of one tool call, handed back to the model.
    pub fn tool_result(call_id: &str, content: impl Into<String>) -> Self {
        Wire {
            role: "tool".into(),
            content: Some(content.into()),
            tool_calls: vec![],
            tool_call_id: Some(call_id.to_string()),
        }
    }
}

#[derive(Deserialize)]
struct ChatResponse {
    #[serde(default)]
    choices: Vec<Choice>,
    #[serde(default)]
    error: Option<ApiError>,
    #[serde(default)]
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Choice {
    message: Wire,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct ApiError {
    message: String,
    /// OpenRouter's code for it: an HTTP status, as a number or text.
    #[serde(default)]
    code: Option<serde_json::Value>,
}

impl ApiError {
    fn code(&self) -> Option<u16> {
        match self.code.as_ref()? {
            serde_json::Value::Number(n) => n.as_u64().and_then(|n| u16::try_from(n).ok()),
            serde_json::Value::String(text) => text.parse().ok(),
            _ => None,
        }
    }
}

/// Sends a completion request and returns the assistant's text.
pub async fn complete(key: &str, model: &str, messages: &[Wire]) -> Result<Reply> {
    complete_with(key, model, messages, 0.4, 1200).await
}

/// `complete` with explicit sampling: songs want more creativity and room.
pub async fn complete_with(
    key: &str,
    model: &str,
    messages: &[Wire],
    temperature: f32,
    max_tokens: u32,
) -> Result<Reply> {
    request(key, model, messages, temperature, max_tokens, None).await
}

/// A completion whose answer must be a JSON object: JSON mode where the
/// provider has it, and room to spare — reasoning models (Gemini Flash and
/// others) spend part of `max_tokens` thinking, and a JSON answer cut off
/// halfway is useless. Read the reply with [`json_in`].
pub async fn complete_json(key: &str, model: &str, messages: &[Wire], max_tokens: u32) -> Result<Reply> {
    let format = JSON_OBJECT;
    request(key, model, messages, 0.3, max_tokens, Some(format)).await
}

async fn request(
    key: &str,
    model: &str,
    messages: &[Wire],
    temperature: f32,
    max_tokens: u32,
    response_format: Option<ResponseFormat>,
) -> Result<Reply> {
    // Kept alive while it waits on the network (work.rs): the app may be
    // put in the background meanwhile.
    let _busy = crate::work::busy(WORKING);
    let body = ChatRequest {
        model,
        messages: cached_messages(model, messages),
        temperature,
        max_tokens: max_tokens * ROOM,
        stream: false,
        tools: None,
        response_format,
        usage: UsageRequest { include: true },
    };
    let body = &body;
    with_retries(model, || async move {
        let (status, text) = post_once(key, body).await?;
        reply_of(status, &text, model, &format!(
            "{model} sent an empty answer: try again, or pick another model in Settings → AI models."
        ))
    })
    .await
}

/// The JSON in a model's reply, which may be wrapped in prose or a code
/// fence: the text of the first complete object or array, from its opening
/// bracket (so braces in prose after it do no harm). It is only located
/// here; read it into a struct with [`json_in`].
pub fn json_text(text: &str) -> Option<&str> {
    let mut from = 0;
    while let Some(at) = text[from..].find(['{', '[']) {
        let start = from + at;
        let mut values = serde_json::Deserializer::from_str(&text[start..]).into_iter::<serde::de::IgnoredAny>();
        match values.next() {
            Some(Ok(_)) => return Some(&text[start..start + values.byte_offset()]),
            // Cut off: an object inside it would only be a fragment.
            Some(Err(error)) if error.is_eof() => return None,
            _ => from = start + 1,
        }
    }
    None
}

/// The JSON in a model's reply, read as `T`: an error when there is none,
/// or it has another shape.
pub fn json_in<T: serde::de::DeserializeOwned>(text: &str) -> std::result::Result<T, String> {
    let json = json_text(text).ok_or_else(|| "no JSON in the reply".to_string())?;
    serde_json::from_str(json).map_err(|e| e.to_string())
}

/// Shows a vision model a picture and asks about it; the answer must follow
/// `schema` (a JSON Schema, sent as a strict structured output where the
/// provider has it: elsewhere it is still asked for in the prompt and read
/// out of the reply with [`json_in`]).
pub async fn look_at_image(
    key: &str,
    model: &str,
    prompt: &str,
    mime: &str,
    image: &[u8],
    schema_name: &str,
    schema: &serde_json::Value,
) -> Result<Reply> {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(image);
    let body = serde_json::json!({
        "model": model,
        "messages": [{
            "role": "user",
            "content": [
                { "type": "text", "text": prompt },
                { "type": "image_url", "image_url": { "url": format!("data:{mime};base64,{data}") } },
            ],
        }],
        "temperature": 0.1,
        // Room for a reasoning model's thinking as well as the boxes.
        "max_tokens": 6000 * ROOM,
        "response_format": {
            "type": "json_schema",
            "json_schema": { "name": schema_name, "strict": true, "schema": schema },
        },
        "usage": { "include": true },
    });
    let empty = format!("The model {model} said nothing about the picture. Pick one that reads images in Settings.");
    post_for_reply(key, model, &body, &empty).await
}

/// Posts a ready-made chat request (pictures, sound) and reads its reply:
/// the text, whether it was cut off, and what it cost. `empty` is the error
/// when the model says nothing.
async fn post_for_reply(key: &str, model: &str, body: &serde_json::Value, empty: &str) -> Result<Reply> {
    // Kept alive while it waits on the network (work.rs): the app may be
    // put in the background meanwhile.
    let _busy = crate::work::busy(WORKING);
    with_retries(model, || async move {
        let (status, text) = post_once(key, body).await?;
        reply_of(status, &text, model, empty)
    })
    .await
}

/// Lets a model that hears listen to a recording (base64, in `format`:
/// "wav", "mp3", "m4a", …, sent as an `input_audio` part) and answer
/// `prompt`; the answer must follow `schema`, as with pictures. The
/// recording goes no further than this request: nothing keeps it.
pub async fn listen_to_audio(
    key: &str,
    model: &str,
    prompt: &str,
    format: &str,
    audio_base64: &str,
    schema_name: &str,
    schema: &serde_json::Value,
) -> Result<Reply> {
    let body = serde_json::json!({
        "model": model,
        "messages": [{
            "role": "user",
            "content": [
                { "type": "text", "text": prompt },
                { "type": "input_audio", "input_audio": { "data": audio_base64, "format": format } },
            ],
        }],
        "temperature": 0.0,
        // A transcript is short; the room is for a reasoning model's
        // thinking, kept low so the answer comes quickly.
        "max_tokens": 2000 * ROOM,
        "reasoning": { "effort": "low" },
        "response_format": {
            "type": "json_schema",
            "json_schema": { "name": schema_name, "strict": true, "schema": schema },
        },
        "usage": { "include": true },
    });
    let empty = format!("The model {model} heard nothing. Pick one that takes sound in Settings → AI.");
    post_for_reply(key, model, &body, &empty).await
}

// ---------------------------------------------------------------------------
// Streaming
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct StreamChunk {
    #[serde(default)]
    choices: Vec<StreamChoice>,
    #[serde(default)]
    error: Option<ApiError>,
    /// Sent on the last chunk, before `[DONE]`.
    #[serde(default)]
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: Delta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize, Default)]
struct Delta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<ToolCallDelta>,
}

/// A fragment of a tool call. The id and name come in the first fragment for
/// an index; the JSON arguments arrive in pieces after it.
#[derive(Deserialize, Default)]
struct ToolCallDelta {
    #[serde(default)]
    index: usize,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<FunctionDelta>,
}

#[derive(Deserialize, Default)]
struct FunctionDelta {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

/// What a server-sent-event line turned out to mean.
#[derive(Debug, PartialEq)]
pub enum SseItem {
    Delta(String),
    ToolCall {
        index: usize,
        id: Option<String>,
        name: Option<String>,
        arguments: String,
    },
    /// What the whole request cost (USD credits, when reported) and how
    /// many tokens it took.
    Usage { cost: Option<f64>, tokens: Tokens },
    /// The answer was cut off: it ran out of room.
    Truncated,
    Done,
    Failed(String),
}

/// Incremental parser for the server-sent-event body of a streaming
/// completion.
///
/// TCP reads split wherever they like — mid-line, mid-UTF-8, between `data:`
/// and its payload — so bytes are buffered until a line is complete. Keeping
/// this separate from the HTTP call is what makes it testable.
#[derive(Default)]
pub struct SseParser {
    buffer: String,
}

impl SseParser {
    pub fn push(&mut self, chunk: &str) -> Vec<SseItem> {
        self.buffer.push_str(chunk);
        let mut items = Vec::new();

        while let Some(newline) = self.buffer.find('\n') {
            let line = self.buffer[..newline].trim().to_string();
            self.buffer.drain(..=newline);

            // Comment lines (": OPENROUTER PROCESSING") keep the socket warm.
            let Some(payload) = line.strip_prefix("data:") else {
                continue;
            };
            let payload = payload.trim();
            if payload == "[DONE]" {
                items.push(SseItem::Done);
                continue;
            }

            let parsed: StreamChunk = match serde_json::from_str(payload) {
                Ok(parsed) => parsed,
                // A fragment we cannot read is not worth aborting the answer for.
                Err(_) => continue,
            };
            if let Some(error) = parsed.error {
                items.push(SseItem::Failed(error.message));
                continue;
            }
            if let Some(usage) = parsed.usage {
                let tokens = usage.tokens();
                if usage.cost.is_some() || tokens != Tokens::default() {
                    items.push(SseItem::Usage { cost: usage.cost, tokens });
                }
            }
            for choice in parsed.choices {
                if choice.finish_reason.as_deref() == Some("length") {
                    items.push(SseItem::Truncated);
                }
                match choice.delta.content {
                    Some(text) if !text.is_empty() => items.push(SseItem::Delta(text)),
                    _ => {}
                }
                for call in choice.delta.tool_calls {
                    let (name, arguments) = match call.function {
                        Some(f) => (f.name, f.arguments.unwrap_or_default()),
                        None => (None, String::new()),
                    };
                    items.push(SseItem::ToolCall { index: call.index, id: call.id, name, arguments });
                }
            }
        }
        items
    }
}

/// One streamed assistant turn: whatever text it wrote, and the tools it
/// asked to run.
#[derive(Debug, Default)]
pub struct Turn {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    /// What the request cost, when OpenRouter reported it.
    pub cost: Option<f64>,
    pub tokens: Tokens,
}

/// Collects tool-call fragments, keyed by the index the model gives them.
#[derive(Default)]
pub struct ToolCallAssembler {
    calls: Vec<ToolCall>,
}

impl ToolCallAssembler {
    pub fn push(&mut self, index: usize, id: Option<String>, name: Option<String>, arguments: &str) {
        while self.calls.len() <= index {
            self.calls.push(ToolCall { kind: function_type(), ..Default::default() });
        }
        let call = &mut self.calls[index];
        if let Some(id) = id.filter(|id| !id.is_empty()) {
            call.id = id;
        }
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            call.function.name = name;
        }
        call.function.arguments.push_str(arguments);
    }

    pub fn finish(self) -> Vec<ToolCall> {
        self.calls
            .into_iter()
            .enumerate()
            .filter(|(_, call)| !call.function.name.is_empty())
            .map(|(i, mut call)| {
                // A few providers leave the id out; the model only needs it to
                // pair each result with its call.
                if call.id.is_empty() {
                    call.id = format!("call_{i}");
                }
                if call.function.arguments.trim().is_empty() {
                    call.function.arguments = "{}".into();
                }
                call
            })
            .collect()
    }
}

/// Streams one turn, optionally offering tools. Text fragments go to
/// `on_delta` as they arrive; tool calls are assembled and returned whole.
/// A turn that fails for a passing reason before any of its text was shown
/// is tried again (AI-17); once text has been shown, it is not, so nothing
/// is said twice.
// Spec: AI-17, AI-19
pub async fn stream_turn<F>(
    key: &str,
    model: &str,
    messages: &[Wire],
    tools: Option<&serde_json::Value>,
    mut on_delta: F,
) -> Result<Turn>
where
    F: FnMut(&str),
{
    // Kept alive while it waits on the network (work.rs): the app may be
    // put in the background meanwhile.
    let _busy = crate::work::busy(WORKING);
    let mut waits = RETRY_WAITS.iter();
    loop {
        let mut shown = false;
        let attempt = stream_once(key, model, messages, tools, &mut |delta: &str| {
            shown = true;
            on_delta(delta);
        })
        .await;
        match attempt {
            Ok(turn) => return Ok(turn),
            Err(Failure::Lasting(error)) => return Err(error),
            Err(Failure::Passing(why)) if shown => {
                return Err(Error::msg(format!("{why} The answer broke off.")));
            }
            Err(Failure::Passing(why)) => match waits.next() {
                Some(secs) => retry_after(model, &why, *secs).await,
                None => return Err(Error::msg(why)),
            },
        }
    }
}

/// One go at streaming a turn.
async fn stream_once(
    key: &str,
    model: &str,
    messages: &[Wire],
    tools: Option<&serde_json::Value>,
    on_delta: &mut impl FnMut(&str),
) -> std::result::Result<Turn, Failure> {
    use futures_util::StreamExt;

    let response = crate::http::ai()
        .post(format!("{BASE_URL}/chat/completions"))
        .bearer_auth(key)
        .header("HTTP-Referer", "https://github.com/madsbuch/learn-polish")
        .header("X-Title", "Polski")
        .header("Accept", "text/event-stream")
        .json(&ChatRequest {
            model,
            messages: cached_messages(model, messages),
            temperature: 0.4,
            // Room for a whole course's worth of tool arguments.
            max_tokens: if tools.is_some() { 8000 } else { 1200 } * ROOM,
            stream: true,
            tools,
            response_format: None,
            usage: UsageRequest { include: true },
        })
        .send()
        .await?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let detail = serde_json::from_str::<ChatResponse>(&body)
            .ok()
            .and_then(|parsed| parsed.error.map(|e| e.message))
            .unwrap_or_else(|| body.chars().take(300).collect());
        return Err(failure_of(status.as_u16(), &detail, model));
    }

    let mut stream = response.bytes_stream();
    let mut parser = SseParser::default();
    let mut text = String::new();
    let mut calls = ToolCallAssembler::default();
    let mut cost = None;
    let mut tokens = Tokens::default();
    let mut truncated = false;
    let mut done = false;

    'read: loop {
        // OpenRouter keeps a stream warm with comments while the model
        // thinks: silence this long means it has died.
        // Spec: AI-20
        let chunk = match tokio::time::timeout(SILENCE, stream.next()).await {
            Err(_) => return Err(Failure::Passing(format!("OpenRouter sent nothing for {} s.", SILENCE.as_secs()))),
            Ok(None) => break 'read,
            Ok(Some(chunk)) => chunk?,
        };
        for item in parser.push(&String::from_utf8_lossy(&chunk)) {
            match item {
                SseItem::Delta(delta) => {
                    text.push_str(&delta);
                    on_delta(&delta);
                }
                SseItem::ToolCall { index, id, name, arguments } => calls.push(index, id, name, &arguments),
                SseItem::Usage { cost: value, tokens: used } => {
                    cost = value.or(cost);
                    tokens = used;
                }
                SseItem::Truncated => truncated = true,
                SseItem::Done => {
                    done = true;
                    break 'read;
                }
                // An upstream provider failed partway: it passes.
                SseItem::Failed(message) => return Err(Failure::Passing(format!("OpenRouter: {message}"))),
            }
        }
    }

    let tool_calls = calls.finish();
    if text.trim().is_empty() && tool_calls.is_empty() {
        return Err(if truncated {
            Failure::Lasting(Error::msg(
                "The model used up its room thinking and gave no answer. Try again, or pick another model in Settings.",
            ))
        } else if done {
            Failure::Passing(format!(
                "{model} sent an empty answer: try again, or pick another model in Settings → AI models."
            ))
        } else {
            Failure::Passing("The connection to OpenRouter closed before an answer came.".into())
        });
    }
    Ok(Turn { text, tool_calls, cost, tokens })
}

#[derive(Deserialize)]
struct ModelList {
    data: Vec<ModelEntry>,
}

#[derive(Deserialize)]
struct ModelEntry {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    context_length: Option<i64>,
    #[serde(default)]
    pricing: Option<Pricing>,
    /// Present on speech models; the set of voices the model accepts.
    #[serde(default)]
    supported_voices: Option<Vec<String>>,
    #[serde(default)]
    supported_parameters: Option<Vec<String>>,
    #[serde(default)]
    architecture: Option<Architecture>,
    /// When it was added to OpenRouter (seconds): newest models first.
    #[serde(default)]
    created: Option<i64>,
}

#[derive(Deserialize)]
struct Architecture {
    #[serde(default)]
    input_modalities: Vec<String>,
    #[serde(default)]
    output_modalities: Vec<String>,
}

#[derive(Deserialize)]
struct Pricing {
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    completion: Option<String>,
    #[serde(default)]
    input_cache_read: Option<String>,
}

async fn fetch_catalogue(query: &str) -> Result<Vec<AiModel>> {
    // The catalogue is public, so this works before a key is entered.
    let response = crate::http::api().get(format!("{BASE_URL}/models{query}")).send().await?;
    if !response.status().is_success() {
        return Err(Error::msg(format!(
            "Could not load the model list (HTTP {}).",
            response.status()
        )));
    }
    let list: ModelList = response.json().await?;
    let mut models: Vec<AiModel> = list
        .data
        .into_iter()
        .map(|m| AiModel {
            name: m.name.clone().unwrap_or_else(|| m.id.clone()),
            context_length: m.context_length.unwrap_or(0),
            prompt_price: m.pricing.as_ref().and_then(|p| p.prompt.clone()).unwrap_or_default(),
            completion_price: m.pricing.as_ref().and_then(|p| p.completion.clone()).unwrap_or_default(),
            cache_read_price: m.pricing.and_then(|p| p.input_cache_read).unwrap_or_default(),
            created: m.created.unwrap_or(0),
            voices: m.supported_voices.unwrap_or_default(),
            tools: m
                .supported_parameters
                .is_some_and(|params| params.iter().any(|p| p == "tools")),
            images: m.architecture.as_ref().is_some_and(|a| a.output_modalities.iter().any(|o| o == "image")),
            vision: m.architecture.as_ref().is_some_and(|a| a.input_modalities.iter().any(|i| i == "image")),
            hears: m.architecture.as_ref().is_some_and(|a| a.input_modalities.iter().any(|i| i == "audio")),
            id: m.id,
        })
        .collect();
    models.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(models)
}

pub async fn list_models() -> Result<Vec<AiModel>> {
    let models = fetch_catalogue("").await?;
    *catalogue() = Some((std::time::Instant::now(), models.clone()));
    Ok(models)
}

#[derive(Serialize)]
struct SpeechRequest<'a> {
    model: &'a str,
    input: &'a str,
    response_format: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    voice: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed: Option<f32>,
}

/// A clip and the MIME type the webview needs to play it.
pub type Clip = (String, Vec<u8>);

/// Turns Polish text into playable audio bytes.
///
/// Providers disagree about what they accept, and the endpoint only tells you
/// by rejecting the request, so this walks a short ladder of fallbacks:
/// MP3 first (smallest, universally playable), then PCM for models that only
/// speak PCM (Gemini), and finally without `speed`, which not every model
/// honours. The original error is what surfaces if none of it works.
pub async fn synthesize(key: &str, model: &str, voice: &str, text: &str, slow: bool) -> Result<Clip> {
    let prompt = speech_prompt(text, slow);
    let first = speech_request(key, model, voice, &prompt, "mp3").await;
    let error = match first {
        Ok(clip) => return Ok(clip),
        Err(error) => error,
    };
    // Some providers only speak PCM, and say so when asked for MP3.
    if error.to_string().to_lowercase().contains("pcm") {
        if let Ok(clip) = speech_request(key, model, voice, &prompt, "pcm").await {
            return Ok(clip);
        }
    }
    Err(error)
}

/// Gemini's speech model takes a prompt, not only a transcript: bare text
/// that is also English ("transport") gets an American accent, and a lone
/// word ("prom") can be taken as a cue to say something else entirely.
/// Saying what the text is, and that nothing else is wanted, fixes both.
pub fn speech_prompt(text: &str, slow: bool) -> String {
    if slow {
        // The slow version: for a line the learner needs to hear clearly.
        format!(
            "Read the following Polish text aloud slowly and very clearly, as a teacher does for a \
             learner: native Polish pronunciation, every syllable distinct, a short pause between \
             words. It is Polish, not English. Say exactly this and nothing else: {text}"
        )
    } else {
        format!(
            "Read the following Polish text aloud with native Polish pronunciation. It is Polish, \
             not English. Say exactly this and nothing else: {text}"
        )
    }
}

/// Speech as raw audio (a WAV clip), never MP3: a podcast episode is clips
/// joined end to end with silence between them, which only works on samples.
/// `prompt` is the whole instruction: see `speech_prompt` and
/// `english_speech_prompt`.
pub async fn synthesize_pcm(key: &str, model: &str, voice: &str, prompt: &str) -> Result<Clip> {
    let clip = speech_request(key, model, voice, prompt, "pcm").await?;
    if clip.0 != "audio/wav" {
        return Err(Error::msg(format!(
            "The speech model sent {} instead of raw audio, so the clips cannot be joined.",
            clip.0
        )));
    }
    Ok(clip)
}

/// English read aloud, for the English half of a podcast's sentence pairs.
pub fn english_speech_prompt(text: &str) -> String {
    format!(
        "Read the following English text aloud in a calm, friendly narrator's voice, clearly and \
         at a relaxed pace. Say exactly this and nothing else: {text}"
    )
}

async fn speech_request(key: &str, model: &str, voice: &str, prompt: &str, format: &str) -> Result<Clip> {
    // No foreground work here: a single clip is fetched while the learner
    // taps a speaker button, and a "working" notification flashing up for
    // every word would be noise. Bulk downloads in the background hold
    // their own (speech.rs).
    let response = crate::http::api()
        .post(format!("{BASE_URL}/audio/speech"))
        .bearer_auth(key)
        .header("HTTP-Referer", "https://github.com/madsbuch/learn-polish")
        .header("X-Title", "Polski")
        .json(&SpeechRequest {
            model,
            input: prompt,
            response_format: format,
            voice,
            // Playback sets the speed (the app's speaking-speed setting);
            // clips are made at the voice's own pace.
            speed: None,
        })
        .send()
        .await?;

    let status = response.status();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();

    let bytes = response.bytes().await?;

    if !status.is_success() || content_type.starts_with("application/json") {
        let body = String::from_utf8_lossy(&bytes);
        let detail = serde_json::from_str::<ChatResponse>(&body)
            .ok()
            .and_then(|parsed| parsed.error.map(|e| e.message))
            .unwrap_or_else(|| body.chars().take(300).collect());
        // Spec: counsel.AGT-4
        return Err(error_of(failure_of(if status.is_success() { 502 } else { status.as_u16() }, &detail, model)));
    }

    if bytes.is_empty() {
        return Err(Error::msg("OpenRouter returned no audio for that text."));
    }

    // Raw PCM has no container, so no player will touch it. The response
    // header carries the rate and channel count, e.g.
    // `audio/pcm;rate=24000;channels=1`.
    if content_type.starts_with("audio/pcm") || content_type.starts_with("audio/l16") {
        let rate = content_type_param(&content_type, "rate").unwrap_or(24_000);
        let channels = content_type_param(&content_type, "channels").and_then(|c| u16::try_from(c).ok()).unwrap_or(1);
        return Ok(("audio/wav".to_string(), wav_from_pcm(&bytes, rate, channels)));
    }

    let mime = if content_type.is_empty() {
        "audio/mpeg".to_string()
    } else {
        // Strip any parameters; the webview only needs the type itself.
        content_type
            .split(';')
            .next()
            .unwrap_or("audio/mpeg")
            .trim()
            .to_string()
    };
    Ok((mime, bytes.to_vec()))
}

fn content_type_param(content_type: &str, name: &str) -> Option<u32> {
    content_type
        .split(';')
        .skip(1)
        .filter_map(|part| part.split_once('='))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
        .and_then(|(_, value)| value.trim().trim_matches('"').parse().ok())
}

/// Wraps signed 16-bit little-endian PCM in a minimal WAV container.
pub(crate) fn wav_from_pcm(pcm: &[u8], sample_rate: u32, channels: u16) -> Vec<u8> {
    const BITS: u16 = 16;
    let lesson_align = channels * BITS / 8;
    let byte_rate = sample_rate * u32::from(lesson_align);

    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&36u32.saturating_add(u32::try_from(pcm.len()).unwrap_or(u32::MAX)).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM header size
    out.extend_from_slice(&1u16.to_le_bytes()); // format: PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&lesson_align.to_le_bytes());
    out.extend_from_slice(&BITS.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&u32::try_from(pcm.len()).unwrap_or(u32::MAX).to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn json_is_found_in_whatever_wraps_it() {
        assert_eq!(json_text("{\"a\": 1}"), Some("{\"a\": 1}"));
        assert_eq!(json_text("Sure! ```json\n{\"a\": [1, 2]}\n``` Hope it helps {x}"), Some("{\"a\": [1, 2]}"));
        assert_eq!(json_text("[{\"a\": 1}]"), Some("[{\"a\": 1}]"));
        // Prose in brackets before the JSON is skipped.
        assert_eq!(json_text("[note] {\"a\": 1}"), Some("{\"a\": 1}"));
        // A cut-off answer gives nothing, not a fragment of it.
        assert_eq!(json_text("{\"goals\": [{\"goal\": \"x\"}, {\"goal\": "), None);
        assert_eq!(json_text("no json here"), None);
        #[derive(serde::Deserialize, Debug, PartialEq)]
        struct A {
            a: Vec<i64>,
        }
        assert_eq!(json_in::<A>("Here: {\"a\": [1, 2]}"), Ok(A { a: vec![1, 2] }));
        assert!(json_in::<A>("{\"b\": 1}").is_err(), "the wrong shape is an error");
    }

    use super::*;

    fn passes(failure: &Failure) -> bool {
        matches!(failure, Failure::Passing(_))
    }

    // Spec: AI-17, AI-18, AI-22
    #[test]
    fn passing_failures_are_told_from_lasting_ones() {
        for code in [408, 429, 500, 502, 503, 504] {
            assert!(passes(&failure_of(code, "busy", "m")), "{code}");
        }
        for code in [400, 401, 402, 403] {
            assert!(!passes(&failure_of(code, "no", "m")), "{code}");
        }
        let gone = failure_of(400, "google/old is not a valid model ID", "google/old");
        let Failure::Lasting(error) = gone else { panic!("a model that is gone is lasting") };
        assert!(error.to_string().contains("no longer offers google/old"));
        // No provider can take the request (tools): not "gone".
        let Failure::Lasting(error) = failure_of(404, "No endpoints found that support tool use", "m") else {
            panic!("lasting")
        };
        assert!(error.to_string().contains("No endpoints"));
        // Spec: counsel.AGT-4
        let Failure::Lasting(error) = failure_of(402, "would exceed your available credits", "m") else {
            panic!("credit is lasting")
        };
        assert!(error.to_string().contains("credit has run out"));
        assert!(error.to_string().contains("top up"));
    }

    // Spec: AI-17
    #[test]
    fn an_empty_answer_passes_but_one_cut_off_does_not() {
        let ok = reqwest::StatusCode::OK;
        let empty = r#"{"choices":[{"message":{"role":"assistant","content":""},"finish_reason":"stop"}]}"#;
        assert!(passes(&reply_of(ok, empty, "m", "empty").unwrap_err()));
        let cut = r#"{"choices":[{"message":{"role":"assistant","content":""},"finish_reason":"length"}]}"#;
        assert!(!passes(&reply_of(ok, cut, "m", "empty").unwrap_err()));
        let upstream = r#"{"error":{"message":"Provider returned error","code":502}}"#;
        assert!(passes(&reply_of(ok, upstream, "m", "empty").unwrap_err()));
        let key = r#"{"error":{"message":"No auth credentials found","code":401}}"#;
        assert!(!passes(&reply_of(reqwest::StatusCode::UNAUTHORIZED, key, "m", "empty").unwrap_err()));
        let answer = r#"{"choices":[{"message":{"role":"assistant","content":"Cześć"},"finish_reason":"stop"}]}"#;
        assert_eq!(reply_of(ok, answer, "m", "empty").unwrap().text, "Cześć");
    }

    // Spec: AI-17
    #[tokio::test]
    async fn passing_failures_are_tried_again_and_lasting_ones_not() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let tries = AtomicUsize::new(0);
        let answered: Result<u8> = with_retries("m", || async {
            if tries.fetch_add(1, Ordering::SeqCst) < 2 {
                Err(Failure::Passing("empty".into()))
            } else {
                Ok(7)
            }
        })
        .await;
        assert_eq!((answered.unwrap(), tries.load(Ordering::SeqCst)), (7, 1 + RETRY_WAITS.len()));
        let tries = AtomicUsize::new(0);
        let refused: Result<u8> = with_retries("m", || async {
            tries.fetch_add(1, Ordering::SeqCst);
            Err(Failure::Lasting(Error::msg("no key")))
        })
        .await;
        assert!(refused.is_err());
        assert_eq!(tries.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_stream_cut_off_says_so() {
        let mut parser = SseParser::default();
        let items = parser.push("data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\n");
        assert_eq!(items, vec![SseItem::Truncated]);
    }

    // Spec: AI-21
    #[test]
    fn defaults_are_the_newest_of_their_family() {
        let model = |id: &str, created: i64, vision: bool, hears: bool, images: bool| AiModel {
            id: id.into(),
            name: id.into(),
            created,
            vision,
            hears,
            images,
            ..AiModel::default()
        };
        let catalogue = vec![
            model("google/gemini-2.5-flash", 1, true, true, false),
            model("google/gemini-3-flash", 2, true, true, false),
            model("google/gemini-3.5-flash-preview", 3, true, true, false),
            model("google/gemini-3-flash-lite", 4, true, true, false),
            model("google/gemini-3-pro", 5, true, true, false),
            model("google/gemini-3-flash-image-preview", 6, true, false, true),
            model("google/gemini-2.5-flash-image", 1, true, false, true),
            model("openai/gpt-5-mini", 9, true, false, false),
        ];
        let id = |job| newest_for(job, &catalogue).map(|m| m.id.clone());
        // Released before preview; not lite, not pro.
        assert_eq!(id(Job::Vision).as_deref(), Some("google/gemini-3-flash"));
        assert_eq!(id(Job::Hearing).as_deref(), Some("google/gemini-3-flash"));
        assert_eq!(id(Job::Pictures).as_deref(), Some("google/gemini-2.5-flash-image"));
        // With only a preview of the family, the preview.
        let previews = vec![model("google/gemini-3-flash-image-preview", 6, true, false, true)];
        assert_eq!(
            newest_for(Job::Pictures, &previews).map(|m| m.id.as_str()),
            Some("google/gemini-3-flash-image-preview")
        );
        assert!(newest_for(Job::Hearing, &previews).is_none());
    }

    #[test]
    fn wav_header_describes_the_payload() {
        let pcm = vec![0u8; 480];
        let wav = wav_from_pcm(&pcm, 24_000, 1);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 44 + pcm.len());
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 36 + 480);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 24_000);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 480);
        // 24 kHz mono 16-bit is 48 000 bytes per second.
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 48_000);
    }

    fn delta(payload: &str) -> String {
        format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{payload}\"}}}}]}}\n")
    }

    #[test]
    fn sse_reassembles_text_across_chunk_boundaries() {
        let body = format!("{}{}data: [DONE]\n", delta("Dzień "), delta("dobry"));
        // Split the body at every possible byte boundary; the parser must
        // produce the same answer whatever the network hands it.
        for split in 1..body.len() {
            if !body.is_char_boundary(split) {
                continue;
            }
            let mut parser = SseParser::default();
            let mut items = parser.push(&body[..split]);
            items.extend(parser.push(&body[split..]));
            assert_eq!(
                items,
                vec![
                    SseItem::Delta("Dzień ".into()),
                    SseItem::Delta("dobry".into()),
                    SseItem::Done,
                ],
                "split at {split}"
            );
        }
    }

    #[test]
    fn sse_ignores_keepalives_and_surfaces_errors() {
        let mut parser = SseParser::default();
        // OpenRouter sends comment lines to hold the connection open.
        assert!(parser.push(": OPENROUTER PROCESSING\n\n").is_empty());
        // Empty deltas (role-only first chunk) produce nothing.
        assert!(parser
            .push("data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n")
            .is_empty());
        // Malformed JSON is skipped rather than aborting the answer.
        assert!(parser.push("data: {not json\n").is_empty());

        assert_eq!(
            parser.push("data: {\"error\":{\"message\":\"rate limited\"}}\n"),
            vec![SseItem::Failed("rate limited".into())]
        );
    }

    #[test]
    fn sse_reports_the_cost_from_the_usage_chunk() {
        let mut parser = SseParser::default();
        assert_eq!(
            parser.push(
                "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"cost\":0.00042}}\n"
            ),
            vec![SseItem::Usage { cost: Some(0.00042), tokens: Tokens { input: 10, output: 0, cached: 0 } }]
        );
        // Tokens without a price still count.
        assert_eq!(
            parser.push("data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":3,\"prompt_tokens_details\":{\"cached_tokens\":8}}}\n"),
            vec![SseItem::Usage { cost: None, tokens: Tokens { input: 10, output: 3, cached: 8 } }]
        );
    }

    #[test]
    fn cache_marks_go_on_the_system_prompt_and_the_newest_message() {
        let messages = vec![
            Wire::system("rules"),
            Wire::user("first"),
            Wire::assistant("answer"),
            Wire::user("second"),
            Wire::tool_result("call_1", "{}"),
        ];
        let marked = serde_json::to_value(cached_messages("anthropic/claude-x", &messages)).unwrap();
        assert_eq!(marked[0]["content"][0]["cache_control"]["type"], "ephemeral");
        assert!(marked[1]["content"].is_string());
        assert_eq!(marked[3]["content"][0]["text"], "second");
        assert!(marked[4]["content"].is_string(), "tool results stay as they are");
        // Providers that cache on their own get the messages untouched.
        assert!(serde_json::to_value(cached_messages("openai/gpt-x", &messages)).unwrap()[0]["content"].is_string());
    }

    #[test]
    fn sse_assembles_tool_calls_from_fragments() {
        let mut parser = SseParser::default();
        let mut items = parser.push(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"create_course\",\"arguments\":\"\"}}]}}]}\n",
        );
        items.extend(parser.push(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"title\\\":\"}}]}}]}\n",
        ));
        items.extend(parser.push(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"Colours\\\"}\"}}]}}]}\ndata: [DONE]\n",
        ));

        let mut calls = ToolCallAssembler::default();
        for item in items {
            if let SseItem::ToolCall { index, id, name, arguments } = item {
                calls.push(index, id, name, &arguments);
            }
        }
        let calls = calls.finish();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_1");
        assert_eq!(calls[0].function.name, "create_course");
        assert_eq!(calls[0].function.arguments, "{\"title\":\"Colours\"}");
    }

    #[test]
    fn tool_turns_serialise_the_way_openai_expects() {
        let request = Wire::tool_request(
            "",
            vec![ToolCall {
                id: "c1".into(),
                kind: "function".into(),
                function: FunctionCall { name: "list_courses".into(), arguments: "{}".into() },
            }],
        );
        let json = serde_json::to_value(&request).unwrap();
        assert!(json["content"].is_null(), "a tool-only turn has null content");
        assert_eq!(json["tool_calls"][0]["type"], "function");
        assert!(json.get("tool_call_id").is_none());

        let result = serde_json::to_value(Wire::tool_result("c1", "[]")).unwrap();
        assert_eq!(result["role"], "tool");
        assert_eq!(result["tool_call_id"], "c1");
        assert!(result.get("tool_calls").is_none());
    }

    #[test]
    fn pcm_parameters_come_from_the_content_type() {
        let header = "audio/pcm;rate=24000;channels=1";
        assert_eq!(content_type_param(header, "rate"), Some(24_000));
        assert_eq!(content_type_param(header, "channels"), Some(1));
        assert_eq!(content_type_param(header, "missing"), None);
        assert_eq!(content_type_param("audio/mpeg", "rate"), None);
    }
}

// ---------------------------------------------------------------------------
// Prompts
// ---------------------------------------------------------------------------

