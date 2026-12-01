//! Native song playback on Android.
//!
//! The web view cannot reach the phone's media controls, and it pauses when
//! the app goes to the background. This plugin plays songs through Media3 in
//! a foreground service instead, which gives the lock screen, notification,
//! headphone and Bluetooth controls, and keeps playing with the screen off.
//! On desktop it does nothing and the app keeps using web audio.

use tauri::{
    plugin::{Builder, TauriPlugin},
    AppHandle, Runtime,
};

#[cfg(target_os = "android")]
struct Native<R: Runtime>(tauri::plugin::PluginHandle<R>);

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("songplayer")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                use tauri::Manager;
                let handle = _api.register_android_plugin("com.polski.songplayer", "PlayerPlugin")?;
                _app.manage(Native(handle));
            }
            Ok(())
        })
        .build()
}

/// Where taps on the work's notifications lead: addresses of the app's pages
/// (a course downloading), opened through the "open" event.
#[derive(Debug, Clone, Copy, Default)]
pub struct Work<'a> {
    /// The notification while the work goes on.
    pub address: Option<&'a str>,
    /// The notification that says how it went.
    pub result_address: Option<&'a str>,
}

/// What Android said to [`keep_working`].
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkReport {
    /// Why an earlier start could not come to the foreground (the service
    /// itself was refused, after it was asked to start).
    pub refused: Option<String>,
    /// Whether the work's notification can be seen: on Android 13 and later
    /// only once notifications are allowed (the work runs either way).
    pub notifications_allowed: bool,
}

/// Keeps the app running with the screen off while it works in the
/// background (on), or lets Android freeze it again (off). Shows a quiet
/// notification with `label` meanwhile, with a progress bar when there is
/// `progress` (done, total); asked again while on, it redraws it. A
/// `result` is said in a notification of its own that stays until seen (a
/// course ready offline); `work` says what a tap on either opens. Does
/// nothing off Android. An error is Android
/// refusing (a foreground service started while the app is in the
/// background, say), with its reason.
pub fn keep_working<R: Runtime>(
    app: &AppHandle<R>,
    on: bool,
    label: &str,
    progress: Option<(i64, i64)>,
    result: Option<&str>,
    work: Option<Work<'_>>,
) -> Result<WorkReport, String> {
    #[cfg(target_os = "android")]
    {
        use tauri::Manager;
        #[derive(serde::Serialize)]
        struct Args<'a> {
            on: bool,
            label: &'a str,
            /// No progress bar: both 0.
            done: i64,
            total: i64,
            result: Option<&'a str>,
            /// Where a tap on each notification leads (the app's addresses).
            #[serde(rename = "address")]
            address: Option<&'a str>,
            #[serde(rename = "resultAddress")]
            result_address: Option<&'a str>,
        }
        let (done, total) = progress.unwrap_or((0, 0));
        let work = work.unwrap_or_default();
        if let Some(native) = app.try_state::<Native<R>>() {
            return native
                .0
                .run_mobile_plugin::<WorkReport>(
                    "keepWorking",
                    Args { on, label, done, total, result, address: work.address, result_address: work.result_address },
                )
                .map_err(|e| e.to_string());
        }
    }
    let _ = (app, on, label, progress, result, work);
    Ok(WorkReport { refused: None, notifications_allowed: true })
}

/// The native player's state, as Android reports it.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct PlayerState {
    pub playing: bool,
    /// The item playing, by its place in the queue.
    pub index: i64,
    /// The id of the item playing.
    pub id: String,
    /// In seconds.
    pub position: f64,
    /// In seconds; 0 while not known.
    pub duration: f64,
    pub ended: bool,
    /// A Sonos speaker plays instead.
    pub remote: bool,
    /// How many items the queue holds.
    pub count: i64,
}

/// One item for the native player, as the app hands it over.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Item {
    pub id: String,
    /// The audio file on disk.
    pub path: String,
    pub title: String,
    pub artist: String,
    pub artwork: Option<String>,
}

/// What the native player is doing, asked from Rust: this works with the
/// screen off, when the web view is frozen. None off Android, or when it
/// could not say. Blocks until it answers: call it off the async runtime.
pub fn player_state<R: Runtime>(app: &AppHandle<R>) -> Option<PlayerState> {
    #[cfg(target_os = "android")]
    {
        use tauri::Manager;
        #[derive(serde::Serialize)]
        struct NoArgs {}
        if let Some(native) = app.try_state::<Native<R>>() {
            return native.0.run_mobile_plugin::<PlayerState>("getState", NoArgs {}).ok();
        }
    }
    let _ = app;
    None
}

/// Adds items to the end of the native player's queue, from Rust (the
/// radio, with the screen off); a queue that had run out goes on with them.
/// Does nothing off Android. Blocks until it is done: call it off the async
/// runtime.
pub fn add_items<R: Runtime>(app: &AppHandle<R>, items: Vec<Item>) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        use tauri::Manager;
        #[derive(serde::Serialize)]
        struct Args {
            items: Vec<Item>,
        }
        if let Some(native) = app.try_state::<Native<R>>() {
            return native
                .0
                .run_mobile_plugin::<serde::de::IgnoredAny>("addItems", Args { items })
                .map(|_| ())
                .map_err(|e| e.to_string());
        }
    }
    let _ = (app, items);
    if cfg!(target_os = "android") {
        Err("The native player is not running.".to_string())
    } else {
        Ok(())
    }
}
