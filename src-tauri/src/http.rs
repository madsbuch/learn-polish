//! The app's HTTP clients, one per kind of peer. Each is built once and
//! reused, so connections are pooled.

use std::sync::OnceLock;
use std::time::Duration;

fn build(cell: &'static OnceLock<reqwest::Client>, make: fn() -> reqwest::ClientBuilder) -> &'static reqwest::Client {
    cell.get_or_init(|| make().build().expect("failed to build HTTP client"))
}

fn internet() -> reqwest::ClientBuilder {
    reqwest::Client::builder().user_agent(concat!("learn-polish/", env!("CARGO_PKG_VERSION")))
}

/// OpenRouter's chat answers: no limit of their own on how long an answer
/// takes (a model may think for minutes), only on reaching OpenRouter and on
/// the whole (`ai.longest`); a stream's silence is watched by ai.rs.
// Spec: AI-20
pub fn ai() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    build(&CLIENT, || internet().connect_timeout(Duration::from_secs(20)).timeout(crate::ai::LONGEST))
}

/// OpenRouter: speech and the model list.
pub fn api() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    build(&CLIENT, || internet().timeout(Duration::from_secs(90)))
}

/// kie.ai and song downloads: long enough for a five-minute MP3 on a slow
/// connection.
pub fn downloads() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    build(&CLIENT, || internet().timeout(Duration::from_secs(180)))
}

/// Speakers on the home network: quick to give up, and never through a proxy.
pub fn lan() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    build(&CLIENT, || reqwest::Client::builder().timeout(Duration::from_secs(6)).no_proxy())
}

/// Wikipedia. Wikimedia asks every client to say what it is.
pub fn wikipedia() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    build(&CLIENT, || {
        reqwest::Client::builder()
            .user_agent(concat!("Polski/", env!("CARGO_PKG_VERSION"), " (language-learning app; reads articles for lessons)"))
            .timeout(Duration::from_secs(30))
    })
}

/// News outlets' RSS feeds, and the pages their stories point to (only their
/// short summaries are read). Pages are given little time: a slow site is
/// simply left without a summary.
pub fn news() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    build(&CLIENT, || {
        reqwest::Client::builder()
            .user_agent(concat!("Polski/", env!("CARGO_PKG_VERSION"), " (language-learning app; reads news headlines)"))
            .timeout(Duration::from_secs(20))
    })
}
