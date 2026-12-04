//! The AI cost center: every paid request is logged with the feature that
//! made it, so Settings can show what the app costs per day and per feature.
//!
//! OpenRouter reports the price of each chat completion (`usage.cost`, in
//! USD credits). Its speech endpoint reports no price, so speech is logged
//! with a NULL cost and shown as a count. kie.ai reports the Suno credits a
//! task used; those are converted at [`KIE_USD_PER_CREDIT`].

use diesel::dsl::sum;
use diesel::prelude::*;
use serde::Serialize;

#[allow(unused_imports)]
use crate::ids::*;
use crate::db::{self, Conn};
use crate::schema::ai_costs;
use crate::error::Result;

/// kie.ai sells credits at roughly $0.005 each.
// Spec: AI-9
pub const KIE_USD_PER_CREDIT: f64 = 0.005;

/// Features as they are stored and shown.
pub const TUTOR: &str = "tutor";
/// The tutor in a "Talk about it" conversation.
pub const WORD_CHAT: &str = "word chat";
pub const EXAMINER: &str = "examiner";
pub const PARTNER: &str = "writing partner";
pub const PICTURES: &str = "pictures";
/// A vision model finding the things in a scene lesson's picture.
pub const SCENE_SPOTS: &str = "scene spots";
/// A model hearing the learner speak (speaking.rs).
pub const HEARING: &str = "hearing";
pub const FACT_CHECK: &str = "fact check";
pub const SONGWRITER: &str = "songwriter";
pub const SONGS: &str = "songs";
pub const SPEECH: &str = "speech";
pub const KEY_TEST: &str = "key test";
pub const BENCHMARK: &str = "benchmark";
/// The radio's mixing agent (radio.rs).
pub const RADIO: &str = "radio";
/// A placement's items, writing task and rating (placement.rs).
pub const PLACEMENT: &str = "placement";

/// Logs one request. A failure to log must never fail the feature, so callers
/// ignore the result; it is returned for tests.
pub fn record(
    conn: &mut Conn,
    feature: &str,
    provider: &str,
    model: &str,
    cost_usd: Option<f64>,
    detail: &str,
) -> Result<()> {
    record_once(conn, feature, provider, model, cost_usd, detail, None)
}

/// [`record`], with the tokens the request took.
pub fn record_tokens(
    conn: &mut Conn,
    feature: &str,
    model: &str,
    cost_usd: Option<f64>,
    detail: &str,
    tokens: crate::ai::Tokens,
) -> Result<()> {
    let day = db::today(conn);
    diesel::insert_into(ai_costs::table)
        .values((
            ai_costs::id.eq(CostId::new()),
            ai_costs::day.eq(day),
            ai_costs::feature.eq(feature),
            ai_costs::provider.eq("openrouter"),
            ai_costs::model.eq(model),
            ai_costs::cost_usd.eq(cost_usd.filter(|c| c.is_finite() && *c >= 0.0)),
            ai_costs::detail.eq(detail),
            ai_costs::created_at.eq(db::now_secs()),
            ai_costs::tokens_in.eq(tokens.input),
            ai_costs::tokens_cached.eq(tokens.cached),
            ai_costs::tokens_out.eq(tokens.output),
        ))
        .execute(conn)?;
    Ok(())
}

/// Tokens one feature used over the last `days` days: what a month with
/// another model is estimated from.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FeatureUsage {
    pub feature: String,
    pub requests: i64,
    pub tokens_in: i64,
    pub tokens_cached: i64,
    pub tokens_out: i64,
    /// Days the counts cover (since tokens were first logged, at most `days`).
    pub days: i64,
}

pub fn usage(conn: &mut Conn, days: i64) -> Result<Vec<FeatureUsage>> {
    let today = db::today(conn);
    let rows: Vec<(String, i64, i64, i64, i64)> = ai_costs::table
        .filter(ai_costs::day.gt(today - days))
        .filter(ai_costs::tokens_in.gt(0))
        .select((ai_costs::feature, ai_costs::day, ai_costs::tokens_in, ai_costs::tokens_cached, ai_costs::tokens_out))
        .load(conn)?;
    let mut out: Vec<FeatureUsage> = Vec::new();
    for (feature, day, tin, tcached, tout) in rows {
        let covered = today - day + 1;
        match out.iter_mut().find(|u| u.feature == feature) {
            Some(u) => {
                u.requests += 1;
                u.tokens_in += tin;
                u.tokens_cached += tcached;
                u.tokens_out += tout;
                u.days = u.days.max(covered);
            }
            None => out.push(FeatureUsage {
                feature,
                requests: 1,
                tokens_in: tin,
                tokens_cached: tcached,
                tokens_out: tout,
                days: covered,
            }),
        }
    }
    Ok(out)
}

#[tauri::command]
pub async fn ai_usage(db: tauri::State<'_, crate::db::Db>) -> Result<Vec<FeatureUsage>> {
    usage(&mut db.lock(), 30)
}

/// [`record`], but a second entry with the same `reference` is ignored.
pub fn record_once(
    conn: &mut Conn,
    feature: &str,
    provider: &str,
    model: &str,
    cost_usd: Option<f64>,
    detail: &str,
    reference: Option<&str>,
) -> Result<()> {
    let day = db::today(conn);
    diesel::insert_or_ignore_into(ai_costs::table)
        .values((
            ai_costs::id.eq(CostId::new()),
            ai_costs::day.eq(day),
            ai_costs::feature.eq(feature),
            ai_costs::provider.eq(provider),
            ai_costs::model.eq(model),
            ai_costs::cost_usd.eq(cost_usd.filter(|c| c.is_finite() && *c >= 0.0)),
            ai_costs::detail.eq(detail),
            ai_costs::reference.eq(reference),
            ai_costs::created_at.eq(db::now_secs()),
        ))
        .execute(conn)?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FeatureCost {
    pub feature: String,
    pub cost_usd: f64,
    pub calls: i64,
    /// Requests whose price the provider did not report.
    pub unpriced: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayCost {
    pub day: i64,
    pub cost_usd: f64,
    pub calls: i64,
    pub features: Vec<FeatureCost>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CostSummary {
    pub today: i64,
    pub days: i64,
    pub today_usd: f64,
    /// Total over the window.
    pub total_usd: f64,
    pub all_time_usd: f64,
    /// Per feature over the window, most expensive first.
    pub features: Vec<FeatureCost>,
    /// Days with any activity, newest first.
    pub per_day: Vec<DayCost>,
    /// The last 24 hours, hour by hour.
    pub hourly: Hourly,
}

/// One hour's costs.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HourCost {
    /// When the hour starts, in seconds since 1970 (on the learner's clock).
    pub start: i64,
    pub cost_usd: f64,
    pub calls: i64,
    pub features: Vec<FeatureCost>,
}

/// The last 24 hours, to see within a day what a feature costs.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hourly {
    pub total_usd: f64,
    /// Per feature, most expensive first.
    pub features: Vec<FeatureCost>,
    /// Hours with any activity, newest first.
    pub per_hour: Vec<HourCost>,
}

/// Costs grouped by a key (a day, an hour), each with its features, most
/// expensive first; the groups newest (largest key) first.
fn group(rows: Vec<(i64, String, Option<f64>)>) -> Vec<DayCost> {
    let mut groups: Vec<DayCost> = Vec::new();
    for (key, feature, cost) in rows {
        let entry = match groups.iter().position(|d| d.day == key) {
            Some(i) => &mut groups[i],
            None => {
                groups.push(DayCost { day: key, cost_usd: 0.0, calls: 0, features: Vec::new() });
                groups.last_mut().expect("just pushed")
            }
        };
        entry.cost_usd += cost.unwrap_or(0.0);
        entry.calls += 1;
        let line = match entry.features.iter_mut().position(|f| f.feature == feature) {
            Some(i) => &mut entry.features[i],
            None => {
                entry.features.push(FeatureCost { feature, cost_usd: 0.0, calls: 0, unpriced: 0 });
                entry.features.last_mut().expect("just pushed")
            }
        };
        line.cost_usd += cost.unwrap_or(0.0);
        line.calls += 1;
        line.unpriced += i64::from(cost.is_none());
    }
    groups.sort_by(|a, b| b.day.cmp(&a.day));
    for group in &mut groups {
        group.features.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd).then(a.feature.cmp(&b.feature)));
    }
    groups
}

/// The groups' features added up, most expensive first.
fn per_feature(groups: &[DayCost]) -> Vec<FeatureCost> {
    let mut features: Vec<FeatureCost> = Vec::new();
    for cost in groups.iter().flat_map(|g| &g.features) {
        match features.iter_mut().find(|f| f.feature == cost.feature) {
            Some(total) => {
                total.cost_usd += cost.cost_usd;
                total.calls += cost.calls;
                total.unpriced += cost.unpriced;
            }
            None => features.push(cost.clone()),
        }
    }
    features.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd).then(b.calls.cmp(&a.calls)));
    features
}

/// The last 24 hours up to `now`, hour by hour on the learner's clock.
// Spec: AI-11
fn hourly(conn: &mut Conn, now: i64) -> Result<Hourly> {
    let offset = db::get_setting_i64(conn, "tz_offset_minutes", 0) * 60;
    let rows: Vec<(i64, String, Option<f64>)> = ai_costs::table
        .filter(ai_costs::created_at.gt(now - 24 * 3600))
        .select((ai_costs::created_at, ai_costs::feature, ai_costs::cost_usd))
        .load(conn)?;
    let rows = rows
        .into_iter()
        .map(|(at, feature, cost)| (((at + offset).div_euclid(3600)) * 3600 - offset, feature, cost))
        .collect();
    let groups = group(rows);
    let features = per_feature(&groups);
    Ok(Hourly {
        total_usd: features.iter().map(|f| f.cost_usd).sum(),
        features,
        per_hour: groups
            .into_iter()
            .map(|g| HourCost { start: g.day, cost_usd: g.cost_usd, calls: g.calls, features: g.features })
            .collect(),
    })
}

/// Costs over the last `days` days (today included).
pub fn summary(conn: &mut Conn, days: i64) -> Result<CostSummary> {
    let days = days.clamp(1, 3650);
    let today = db::today(conn);
    let from = today - days + 1;

    let rows: Vec<(i64, String, Option<f64>)> = ai_costs::table
        .filter(ai_costs::day.ge(from))
        .select((ai_costs::day, ai_costs::feature, ai_costs::cost_usd))
        .load(conn)?;

    // Per day, per feature: the cost, how many requests, how many unpriced.
    let per_day = group(rows);
    let features = per_feature(&per_day);

    let total_usd = features.iter().map(|f| f.cost_usd).sum();
    let today_usd = per_day.iter().find(|d| d.day == today).map_or(0.0, |d| d.cost_usd);
    let all_time_usd: f64 =
        ai_costs::table.select(sum(ai_costs::cost_usd)).first::<Option<f64>>(conn)?.unwrap_or(0.0);

    let hourly = hourly(conn, db::now_secs())?;

    Ok(CostSummary { today, days, today_usd, total_usd, all_time_usd, features, per_day, hourly })
}

pub mod commands {
    #[allow(unused_imports)]
    use crate::ids::*;
    use tauri::State;

    use crate::db::Db;
    use crate::error::Result;

    /// What the AI features cost, per day and per feature, over the last `days`.
    #[tauri::command]
    pub async fn costs_summary(db: State<'_, Db>, days: i64) -> Result<super::CostSummary> {
        super::summary(&mut db.lock(), days)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_per_day_and_per_feature() {
        let path = std::env::temp_dir()
            .join("learn-polish-tests")
            .join(format!("costs-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let conn = &mut db::open(&path).unwrap();
        record(conn, TUTOR, "openrouter", "m", Some(0.01), "").unwrap();
        record(conn, TUTOR, "openrouter", "m", Some(0.02), "").unwrap();
        record(conn, SPEECH, "openrouter", "tts", None, "12 characters").unwrap();
        record_once(conn, SONGS, "kie.ai", "V5", Some(0.06), "12 credits", Some("kie:t1")).unwrap();
        // Polled again after a failed download: not charged twice.
        record_once(conn, SONGS, "kie.ai", "V5", Some(0.06), "12 credits", Some("kie:t1")).unwrap();
        let today = db::today(conn);
        let earlier = |day: i64, cost: f64| {
            (
                ai_costs::id.eq(CostId::new()),
                ai_costs::day.eq(day),
                ai_costs::feature.eq(TUTOR),
                ai_costs::provider.eq("openrouter"),
                ai_costs::cost_usd.eq(Some(cost)),
                ai_costs::created_at.eq(0),
            )
        };
        // The second is outside a 7-day window, but counted all-time.
        diesel::insert_into(ai_costs::table)
            .values(&vec![earlier(today - 3, 0.5), earlier(today - 30, 1.0)])
            .execute(conn)
            .unwrap();

        let s = summary(conn, 7).unwrap();
        assert!((s.today_usd - 0.09).abs() < 1e-9);
        assert!((s.total_usd - 0.59).abs() < 1e-9);
        assert!((s.all_time_usd - 1.59).abs() < 1e-9);
        assert_eq!(s.per_day.len(), 2);
        assert_eq!(s.per_day[0].day, today, "newest first");
        assert_eq!(s.per_day[0].calls, 4);
        assert_eq!(s.features[0].feature, TUTOR);
        assert_eq!(s.features[0].calls, 3);
        let speech = s.features.iter().find(|f| f.feature == SPEECH).unwrap();
        assert_eq!((speech.calls, speech.unpriced), (1, 1));
    }

    // Spec: AI-11
    #[test]
    fn sums_hour_by_hour_over_a_day() {
        let path = std::env::temp_dir()
            .join("learn-polish-tests")
            .join(format!("costs-hourly-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let conn = &mut db::open(&path).unwrap();
        // Half an hour ahead of UTC, so hours start at :30 UTC.
        db::set_setting(conn, "tz_offset_minutes", "30").unwrap();
        let now = 1_000_000 * 3600 + 1800 + 600; // 10 minutes past a local hour
        let at = |secs: i64, feature: &str, cost: Option<f64>| {
            (
                ai_costs::id.eq(CostId::new()),
                ai_costs::day.eq(0),
                ai_costs::feature.eq(feature.to_string()),
                ai_costs::provider.eq("openrouter"),
                ai_costs::cost_usd.eq(cost),
                ai_costs::created_at.eq(secs),
            )
        };
        diesel::insert_into(ai_costs::table)
            .values(&vec![
                at(now - 60, RADIO, Some(0.01)),
                at(now - 500, RADIO, Some(0.02)),
                at(now - 700, RADIO, Some(0.04)),
                at(now - 2 * 3600, TUTOR, Some(0.1)),
                at(now - 2 * 3600, SPEECH, None),
                // Longer ago than a day: left out.
                at(now - 25 * 3600, RADIO, Some(1.0)),
            ])
            .execute(conn)
            .unwrap();

        let h = hourly(conn, now).unwrap();
        assert!((h.total_usd - 0.17).abs() < 1e-9);
        let hour = now - 600;
        let starts: Vec<i64> = h.per_hour.iter().map(|p| p.start).collect();
        assert_eq!(starts, vec![hour, hour - 3600, hour - 2 * 3600], "newest first");
        assert_eq!(h.per_hour[0].calls, 2);
        assert!((h.per_hour[1].cost_usd - 0.04).abs() < 1e-9);
        assert_eq!(h.features[0].feature, TUTOR);
        let radio = h.features.iter().find(|f| f.feature == RADIO).unwrap();
        assert_eq!(radio.calls, 3);
    }
}
