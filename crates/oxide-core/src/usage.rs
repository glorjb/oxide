//! Subscription usage probes.
//!
//! Reads what the CLIs themselves record on disk or print; never calls their servers and
//! never touches credentials.
//!
//! * **Codex CLI** writes `rate_limits` (used %, window length, `resets_at`) into every
//!   `~/.codex/sessions/**/rollout-*.jsonl` token-count event: these are *live* numbers.
//! * **Claude Code** writes every assistant message with a timestamp and token usage to
//!   `~/.claude/projects/**/*.jsonl`. The 5-hour window starts at the first message after
//!   the previous window ended, so the reset time and tokens-in-window are *estimated*
//!   exactly from those logs. When a limit is hit it also records `rate_limit_info` with
//!   `resetsAt`, which we treat as live. The remaining % comes from Claude Code's own `/usage`
//!   command ([`ask_claude`]), which answers without sending a message.
//! * **Gemini CLI** has a daily request quota that resets at midnight Pacific.
//!
//! User calibrations (manual % and weekly reset instants) are merged on top.

use crate::drivers::resolve_cli_binary;
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Timelike, Utc};
use oxide_protocol::{DriverKind, QuotaSnapshot, QuotaSource, QuotaWindow};
use serde_json::Value;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::SystemTime,
};

const FIVE_HOURS_MIN: u32 = 300;
const WEEK_MIN: u32 = 10_080;
const DAY_MIN: u32 = 1_440;

/// User-entered calibration for one provider, stored as JSON by the engine.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct ManualLimit {
    pub provider: String,
    pub five_hour_percent_remaining: Option<f32>,
    pub weekly_percent_remaining: Option<f32>,
    pub usd_monthly_budget: Option<f64>,
    /// A known weekly reset instant; rolled forward in 7-day steps.
    pub weekly_resets_at: Option<DateTime<Utc>>,
    /// When the % values were entered.
    pub calibrated_at: Option<DateTime<Utc>>,
}

pub fn user_home() -> Option<PathBuf> {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .map(PathBuf::from)
}

/// Builds the snapshot list shown in the UI.
pub fn probe_all(
    home: Option<&Path>,
    claude: Option<&ClaudeUsage>,
    today_usd: f64,
    manual: &[ManualLimit],
    api_keys: &ApiKeyPresence,
    now: DateTime<Utc>,
) -> Vec<QuotaSnapshot> {
    let find = |p: &str| manual.iter().find(|m| m.provider == p);

    let mut out = vec![
        claude_snapshot(home, claude, find("Claude Code"), now),
        codex_snapshot(home, find("Codex CLI"), now),
        gemini_snapshot(home, find("Gemini CLI"), now),
        plain_cli("Antigravity CLI", DriverKind::AntigravityCli, "agy"),
        plain_cli("OpenCode CLI", DriverKind::OpenCodeCli, "opencode"),
        api_snapshot(
            "Groq API",
            DriverKind::GroqApi,
            today_usd,
            find("Groq API").and_then(|m| m.usd_monthly_budget).or(Some(25.0)),
            api_keys.groq,
        ),
        api_snapshot(
            "OpenAI-compatible API",
            DriverKind::OpenAiCompatible,
            0.0,
            find("OpenAI-compatible API").and_then(|m| m.usd_monthly_budget),
            api_keys.openai,
        ),
        local_snapshot(),
    ];
    for snap in &mut out {
        sync_legacy_fields(snap, now);
    }
    out
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ApiKeyPresence {
    pub groq: bool,
    pub openai: bool,
}

fn base(provider: &str, driver: DriverKind, bin: Option<&str>) -> QuotaSnapshot {
    let binary_path = bin
        .and_then(resolve_cli_binary)
        .map(|p| p.display().to_string());
    QuotaSnapshot {
        provider: provider.into(),
        driver,
        five_hour_percent_remaining: None,
        five_hour_resets_in: None,
        weekly_percent_remaining: None,
        weekly_resets_in: None,
        usd_spent_today: 0.0,
        usd_monthly_budget: None,
        connected: binary_path.is_some(),
        binary_path,
        five_hour_resets_at: None,
        weekly_resets_at: None,
        source: QuotaSource::Unknown,
        window_tokens: None,
        plan: None,
        observed_at: None,
        note: None,
        windows: Vec::new(),
    }
}

fn plain_cli(provider: &str, driver: DriverKind, bin: &str) -> QuotaSnapshot {
    let mut s = base(provider, driver, Some(bin));
    s.note = Some("No usage limits reported by this CLI.".into());
    s
}

fn api_snapshot(
    provider: &str,
    driver: DriverKind,
    usd: f64,
    budget: Option<f64>,
    has_key: bool,
) -> QuotaSnapshot {
    QuotaSnapshot {
        usd_spent_today: usd,
        usd_monthly_budget: budget,
        connected: has_key,
        binary_path: None,
        note: (!has_key).then(|| "No API key set (Settings → API keys).".into()),
        ..base(provider, driver, None)
    }
}

fn local_snapshot() -> QuotaSnapshot {
    QuotaSnapshot {
        connected: true,
        binary_path: None,
        note: Some("Local server: no quota.".into()),
        ..base("Local GPU Server", DriverKind::LocalServer, None)
    }
}

/// Keeps the pre-`windows` fields filled so older clients still render something.
fn sync_legacy_fields(s: &mut QuotaSnapshot, now: DateTime<Utc>) {
    for w in &s.windows {
        let resets_in = w.resets_at.map(|t| humanize(t - now));
        if w.window_minutes == FIVE_HOURS_MIN {
            s.five_hour_percent_remaining = w.percent_remaining;
            s.five_hour_resets_at = w.resets_at;
            s.five_hour_resets_in = resets_in;
        } else if w.window_minutes >= DAY_MIN {
            s.weekly_percent_remaining = w.percent_remaining;
            s.weekly_resets_at = w.resets_at;
            s.weekly_resets_in = resets_in;
        }
    }
}

pub fn humanize(d: Duration) -> String {
    let mins = d.num_minutes().max(0);
    let (days, hours, m) = (mins / 1440, (mins % 1440) / 60, mins % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {m:02}m")
    } else {
        format!("{m}m")
    }
}

/* ----------------------------- Codex ----------------------------- */

fn codex_snapshot(home: Option<&Path>, manual: Option<&ManualLimit>, now: DateTime<Utc>) -> QuotaSnapshot {
    let mut s = base("Codex CLI", DriverKind::CodexCli, Some("codex"));
    let Some(home) = home else { return s };
    let dir = home.join(".codex").join("sessions");
    let mut files = collect_files(&dir, 4, &|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
    });
    files.sort_by_key(|a| std::cmp::Reverse(a.1));

    for (path, _) in files.into_iter().take(20) {
        if let Some(found) = latest_codex_limits(&path) {
            apply_codex(&mut s, found, now);
            break;
        }
    }
    if s.windows.is_empty() {
        s.note = Some("No Codex rate-limit record yet. Run one Codex prompt to populate it.".into());
        if let Some(m) = manual {
            apply_manual_percent(&mut s, m, now);
        }
    }
    s
}

struct CodexLimits {
    observed_at: Option<DateTime<Utc>>,
    rate_limits: Value,
}

fn latest_codex_limits(path: &Path) -> Option<CodexLimits> {
    // Every token-count event carries rate_limits, so the file tail is enough.
    let raw = read_tail(path, 512 * 1024)?;
    raw.lines().rev().filter(|l| l.contains("\"rate_limits\"")).find_map(|line| {
        let v: Value = serde_json::from_str(line).ok()?;
        let rl = find_key(&v, "rate_limits")?.clone();
        if rl.get("primary").is_none() && rl.get("secondary").is_none() {
            return None;
        }
        let observed_at = v
            .get("timestamp")
            .and_then(|t| t.as_str())
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc));
        Some(CodexLimits {
            observed_at,
            rate_limits: rl,
        })
    })
}

fn apply_codex(s: &mut QuotaSnapshot, found: CodexLimits, now: DateTime<Utc>) {
    s.source = QuotaSource::Live;
    s.observed_at = found.observed_at;
    s.plan = found
        .rate_limits
        .get("plan_type")
        .and_then(|p| p.as_str())
        .map(ToString::to_string);
    let mut any_reset = false;
    for key in ["primary", "secondary"] {
        let Some(w) = found.rate_limits.get(key).filter(|w| w.is_object()) else {
            continue;
        };
        let minutes = w.get("window_minutes").and_then(|m| m.as_u64()).unwrap_or(0) as u32;
        let used = w.get("used_percent").and_then(|u| u.as_f64()).unwrap_or(0.0) as f32;
        let resets_at = w
            .get("resets_at")
            .and_then(|r| r.as_i64())
            .and_then(|secs| Utc.timestamp_opt(secs, 0).single())
            .or_else(|| {
                let rel = w.get("resets_in_seconds").and_then(|r| r.as_i64())?;
                Some(found.observed_at? + Duration::seconds(rel))
            });
        // Window already rolled over since the record was written: it is full again.
        let (pct, resets) = match resets_at {
            Some(t) if t <= now => {
                any_reset = true;
                (100.0, None)
            }
            other => ((100.0 - used).clamp(0.0, 100.0), other),
        };
        s.windows.push(QuotaWindow {
            label: label_for(minutes),
            window_minutes: minutes,
            percent_remaining: Some(pct),
            resets_at: resets,
            source: QuotaSource::Live,
        });
    }
    s.windows.sort_by_key(|w| w.window_minutes);
    if any_reset {
        s.note = Some("A window has reset since Codex last reported; next prompt refreshes it.".into());
    }
}

fn label_for(minutes: u32) -> String {
    match minutes {
        0..=360 => "5h".into(),
        361..=1500 => "daily".into(),
        _ if minutes >= WEEK_MIN - 60 => "weekly".into(),
        m => format!("{}d", m / DAY_MIN),
    }
}

/* ----------------------------- Claude ---------------------------- */

#[derive(Debug, Clone, Copy)]
struct Activity {
    at: DateTime<Utc>,
    tokens: u64,
}

#[derive(Debug, Clone)]
struct LimitHit {
    at: DateTime<Utc>,
    kind: String,
    resets_at: DateTime<Utc>,
}

/// What Claude Code's `/usage` said: per window, percent used and when it resets.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaudeUsage {
    pub asked_at: DateTime<Utc>,
    pub session: Option<(f32, Option<DateTime<Utc>>)>,
    pub week: Option<(f32, Option<DateTime<Utc>>)>,
}

/// The first Claude Code release known to answer `/usage` in print mode. An older one might
/// take the text for a real message, which would use up some of the very limit we ask about.
const USAGE_SINCE: [u32; 3] = [2, 1, 341];

/// Asks the installed Claude Code for the plan's limits. It runs no model and costs nothing.
/// `None` when it is missing, too old, signed in with an API key, or does not answer.
pub async fn ask_claude(work_dir: &Path) -> Option<ClaudeUsage> {
    let bin = resolve_cli_binary("claude")?;
    let run = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let mut cmd = crate::drivers::build_cli_command(&bin, &args);
        cmd.current_dir(work_dir).stdin(std::process::Stdio::null()).kill_on_drop(true);
        async move {
            let out = tokio::time::timeout(std::time::Duration::from_secs(120), cmd.output()).await.ok()?.ok()?;
            Some(String::from_utf8_lossy(&out.stdout).into_owned())
        }
    };
    if parse_version(&run(&["--version"]).await?)? < USAGE_SINCE {
        return None;
    }
    // Safe mode leaves out the user's hooks, plugins and MCP servers: faster, no side effects.
    let raw = run(&["-p", "/usage", "--output-format", "json", "--no-session-persistence", "--safe-mode"]).await?;
    let v: Value = serde_json::from_str(raw.trim()).ok()?;
    parse_claude_usage(v.get("result")?.as_str()?, Utc::now())
}

fn parse_version(s: &str) -> Option<[u32; 3]> {
    let mut n = s.split_whitespace().next()?.split('.').map(|p| p.parse().ok());
    Some([n.next()??, n.next()??, n.next()??])
}

/// Reads lines such as
/// `Current session: 74% used · 2h 59m of 5h · resets Dec 25, 12:50am (America/Vancouver)`.
fn parse_claude_usage(text: &str, now: DateTime<Utc>) -> Option<ClaudeUsage> {
    let line = |start: &str| {
        let l = text.lines().map(str::trim).find(|l| l.starts_with(start))?;
        let used = l.split("% used").next()?.rsplit([' ', ':']).next()?.parse::<f32>().ok()?;
        Some((used, l.split("resets ").nth(1).and_then(|r| parse_reset(r, now))))
    };
    let (session, week) = (line("Current session"), line("Current week (all models)").or_else(|| line("Current week")));
    (session.is_some() || week.is_some()).then_some(ClaudeUsage { asked_at: now, session, week })
}

/// `Dec 25, 12:50am (America/Vancouver)`, `Dec 26, 2pm (UTC)` or just `3:15pm (…)`.
fn parse_reset(s: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let (when, zone) = s.split_once(" (")?;
    let tz: chrono_tz::Tz = zone.split(')').next()?.parse().ok()?;
    let today = now.with_timezone(&tz).date_naive();
    let (date, clock) = when.trim().rsplit_once(", ").map_or((None, when.trim()), |(d, c)| (Some(d), c));
    let pm = clock.ends_with("pm");
    let (h, m) = clock.trim_end_matches("am").trim_end_matches("pm").split_once(':').unwrap_or((clock.trim_end_matches("am").trim_end_matches("pm"), "0"));
    let time = chrono::NaiveTime::from_hms_opt(h.trim().parse::<u32>().ok()? % 12 + if pm { 12 } else { 0 }, m.parse().ok()?, 0)?;
    let at = |d: NaiveDate| tz.from_local_datetime(&d.and_time(time)).earliest().map(|t| t.with_timezone(&Utc));
    match date {
        // The year is not printed: it is this one, or the next around New Year.
        Some(d) => [today.year(), today.year() + 1]
            .into_iter()
            .filter_map(|y| at(NaiveDate::parse_from_str(&format!("{d} {y}"), "%b %d %Y").ok()?))
            .find(|t| *t > now - Duration::days(1)),
        None => [Some(today), today.succ_opt()].into_iter().flatten().filter_map(at).find(|t| *t > now),
    }
}

fn claude_snapshot(home: Option<&Path>, told: Option<&ClaudeUsage>, manual: Option<&ManualLimit>, now: DateTime<Utc>) -> QuotaSnapshot {
    let mut s = base("Claude Code", DriverKind::ClaudeCli, Some("claude"));
    let Some(home) = home else { return s };
    let dir = home.join(".claude").join("projects");
    let horizon = SystemTime::now() - std::time::Duration::from_secs(11 * 3600);
    let files = collect_files(&dir, 4, &|p| p.extension().is_some_and(|e| e == "jsonl"));

    let since = now - Duration::hours(10);
    let (mut acts, hits) = scan_claude_incremental(&files, horizon, since);
    acts.retain(|a| a.at >= since);
    acts.sort_by_key(|a| a.at);

    let block = current_block(&acts, now);
    s.source = QuotaSource::Estimated;
    s.observed_at = acts.last().map(|a| a.at);
    s.window_tokens = block.map(|b| b.tokens);

    let mut five = QuotaWindow {
        label: "5h".into(),
        window_minutes: FIVE_HOURS_MIN,
        percent_remaining: None,
        resets_at: block.map(|b| b.start + Duration::hours(5)),
        source: QuotaSource::Estimated,
    };
    let mut weekly = QuotaWindow {
        label: "weekly".into(),
        window_minutes: WEEK_MIN,
        percent_remaining: None,
        resets_at: manual.and_then(|m| m.weekly_resets_at).map(|t| roll_forward(t, now)),
        source: QuotaSource::Manual,
    };

    if let Some(m) = manual {
        let window_start = block.map(|b| b.start);
        // A calibration made before the current window began is stale: the window is fresh.
        let fresh = match (m.calibrated_at, window_start) {
            (Some(cal), Some(start)) => cal >= start,
            // Nothing in the logs, so it was used elsewhere: believe the number for one window.
            (Some(cal), None) => cal > now - Duration::hours(5),
            (None, _) => true,
        };
        five.percent_remaining = match m.five_hour_percent_remaining {
            Some(p) if fresh => Some(p),
            Some(_) => Some(100.0),
            None => None,
        };
        if five.percent_remaining.is_some() {
            five.source = QuotaSource::Manual;
        }
        let week_fresh = match (m.calibrated_at, weekly.resets_at) {
            (Some(cal), Some(reset)) => cal > reset - Duration::days(7),
            _ => true,
        };
        weekly.percent_remaining = match m.weekly_percent_remaining {
            Some(p) if week_fresh => Some(p),
            Some(_) => Some(100.0),
            None => None,
        };
    }

    // Claude Code's own answer beats estimates and hand-entered numbers.
    let told = told.filter(|t| t.asked_at > now - Duration::hours(5));
    for (w, said) in [(&mut five, told.and_then(|t| t.session)), (&mut weekly, told.and_then(|t| t.week))] {
        let Some((used, resets_at)) = said else { continue };
        let over = resets_at.is_some_and(|t| t <= now);
        w.percent_remaining = Some(if over { 100.0 } else { (100.0 - used).clamp(0.0, 100.0) });
        w.resets_at = resets_at.filter(|_| !over);
        w.source = QuotaSource::Live;
        s.source = QuotaSource::Live;
        s.observed_at = told.map(|t| t.asked_at);
    }

    // Hard evidence from a rejected request overrides everything while it is in force.
    if let Some(hit) = hits.iter().filter(|h| h.resets_at > now).max_by_key(|h| h.at) {
        let target = if hit.kind.contains("five") { &mut five } else { &mut weekly };
        target.percent_remaining = Some(0.0);
        target.resets_at = Some(hit.resets_at);
        target.source = QuotaSource::Live;
        s.source = QuotaSource::Live;
    }

    s.note = Some(match block {
        None => "No Claude activity in the last 5h: the next message starts a new 5h window.".into(),
        Some(_) if five.percent_remaining.is_none() => {
            "Reset time is measured from your Claude Code logs; set % in Settings → Usage to track it.".into()
        }
        Some(_) if five.source == QuotaSource::Live => "Reported by Claude Code.".into(),
        Some(_) => "Reset time measured from logs; % is your calibration.".into(),
    });
    s.windows = vec![five, weekly];
    s
}

/// Per-file parse cache: Claude logs are append-only JSONL, so after the first scan only
/// the bytes appended since last time are parsed.
#[derive(Default)]
struct ClaudeFileCache {
    offset: u64,
    acts: Vec<Activity>,
    hits: Vec<LimitHit>,
    seen: HashSet<String>,
}

fn claude_cache() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, ClaudeFileCache>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, ClaudeFileCache>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn scan_claude_incremental(
    files: &[(PathBuf, SystemTime)],
    horizon: SystemTime,
    since: DateTime<Utc>,
) -> (Vec<Activity>, Vec<LimitHit>) {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut cache) = claude_cache().lock() else {
        return (Vec::new(), Vec::new());
    };
    cache.retain(|p, _| files.iter().any(|(f, m)| f == p && *m >= horizon));

    let (mut acts, mut hits) = (Vec::new(), Vec::new());
    for (path, mtime) in files {
        if *mtime < horizon {
            continue;
        }
        let entry = cache.entry(path.clone()).or_default();
        let Ok(mut file) = std::fs::File::open(path) else { continue };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if len < entry.offset {
            *entry = ClaudeFileCache::default(); // rewritten: start over
        }
        if len > entry.offset && file.seek(SeekFrom::Start(entry.offset)).is_ok() {
            let mut buf = Vec::with_capacity((len - entry.offset) as usize);
            if file.read_to_end(&mut buf).is_ok() {
                // Only consume whole lines; a half-written last line is read next time.
                let complete = buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
                let text = String::from_utf8_lossy(&buf[..complete]);
                let ClaudeFileCache { acts: a, hits: h, seen, .. } = entry;
                parse_claude_log(&text, since, a, h, seen);
                entry.offset += complete as u64;
            }
        }
        entry.acts.retain(|a| a.at >= since);
        acts.extend(entry.acts.iter().copied());
        hits.extend(entry.hits.iter().cloned());
    }
    (acts, hits)
}

fn parse_claude_log(
    raw: &str,
    since: DateTime<Utc>,
    acts: &mut Vec<Activity>,
    hits: &mut Vec<LimitHit>,
    seen: &mut HashSet<String>,
) {
    for line in raw.lines() {
        let is_assistant = line.contains("\"type\":\"assistant\"");
        let is_limit = line.contains("rateLimitType") || line.contains("rate_limit_info");
        if !is_assistant && !is_limit {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let Some(at) = v
            .get("timestamp")
            .and_then(|t| t.as_str())
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc))
        else {
            continue;
        };
        if at < since {
            continue;
        }
        if is_limit {
            if let Some(info) = find_key(&v, "rate_limit_info")
                && let Some(reset) = info.get("resetsAt").and_then(|r| r.as_i64())
                && let Some(resets_at) = Utc.timestamp_opt(reset, 0).single()
            {
                let kind = info
                    .get("rateLimitType")
                    .and_then(|k| k.as_str())
                    .unwrap_or("five_hour")
                    .to_string();
                hits.push(LimitHit { at, kind, resets_at });
            }
            continue;
        }
        let msg = v.get("message");
        // Streaming writes several lines per message; count each message once.
        let key = msg
            .and_then(|m| m.get("id"))
            .and_then(|i| i.as_str())
            .map(ToString::to_string)
            .unwrap_or_else(|| at.to_rfc3339());
        if !seen.insert(key) {
            continue;
        }
        let usage = msg.and_then(|m| m.get("usage"));
        let n = |k: &str| usage.and_then(|u| u.get(k)).and_then(|x| x.as_u64()).unwrap_or(0);
        acts.push(Activity {
            at,
            tokens: n("input_tokens") + n("output_tokens") + n("cache_creation_input_tokens"),
        });
    }
}

#[derive(Debug, Clone, Copy)]
struct Block {
    start: DateTime<Utc>,
    tokens: u64,
}

/// Claude's 5h windows: a window opens at the hour of the first message after the
/// previous window closed, and lasts 5 hours.
fn current_block(acts: &[Activity], now: DateTime<Utc>) -> Option<Block> {
    let mut cur: Option<Block> = None;
    for a in acts {
        match &mut cur {
            Some(b) if a.at < b.start + Duration::hours(5) => b.tokens += a.tokens,
            _ => {
                cur = Some(Block {
                    start: floor_hour(a.at),
                    tokens: a.tokens,
                })
            }
        }
    }
    cur.filter(|b| now < b.start + Duration::hours(5))
}

fn floor_hour(t: DateTime<Utc>) -> DateTime<Utc> {
    t.with_minute(0)
        .and_then(|t| t.with_second(0))
        .and_then(|t| t.with_nanosecond(0))
        .unwrap_or(t)
}

fn roll_forward(mut t: DateTime<Utc>, now: DateTime<Utc>) -> DateTime<Utc> {
    while t <= now {
        t += Duration::days(7);
    }
    t
}

/* ----------------------------- Gemini ---------------------------- */

fn gemini_snapshot(home: Option<&Path>, manual: Option<&ManualLimit>, now: DateTime<Utc>) -> QuotaSnapshot {
    let mut s = base("Gemini CLI", DriverKind::GeminiCli, Some("gemini"));
    let _ = home;
    let pct = manual.and_then(|m| {
        let reset_before_cal = m.calibrated_at.map(|c| c >= next_pacific_midnight(now) - Duration::days(1));
        match reset_before_cal {
            Some(false) => Some(100.0),
            _ => m.five_hour_percent_remaining.or(m.weekly_percent_remaining),
        }
    });
    s.windows = vec![QuotaWindow {
        label: "daily".into(),
        window_minutes: DAY_MIN,
        percent_remaining: pct,
        resets_at: Some(next_pacific_midnight(now)),
        source: if pct.is_some() { QuotaSource::Manual } else { QuotaSource::Estimated },
    }];
    s.source = QuotaSource::Estimated;
    s.note = Some("Daily request quota; resets at midnight Pacific time.".into());
    s
}

/// Next 00:00 in America/Los_Angeles (US DST rules), as UTC.
fn next_pacific_midnight(now: DateTime<Utc>) -> DateTime<Utc> {
    let offset_h = |d: NaiveDate| if us_dst(d) { 7 } else { 8 };
    // Local Pacific date right now.
    let local_now = now - Duration::hours(offset_h(now.date_naive()));
    let tomorrow = local_now.date_naive().succ_opt().unwrap_or(local_now.date_naive());
    let midnight = tomorrow.and_hms_opt(0, 0, 0).unwrap_or_default();
    Utc.from_utc_datetime(&midnight) + Duration::hours(offset_h(tomorrow))
}

/// DST in the US: second Sunday of March to first Sunday of November.
fn us_dst(d: NaiveDate) -> bool {
    let nth_sunday = |month: u32, n: u32| {
        let first = NaiveDate::from_ymd_opt(d.year(), month, 1).unwrap_or(d);
        let to_sun = (7 - first.weekday().num_days_from_sunday()) % 7;
        first + Duration::days(i64::from(to_sun + 7 * (n - 1)))
    };
    d >= nth_sunday(3, 2) && d < nth_sunday(11, 1)
}

/* ----------------------------- shared ---------------------------- */

fn apply_manual_percent(s: &mut QuotaSnapshot, m: &ManualLimit, now: DateTime<Utc>) {
    if let Some(p) = m.five_hour_percent_remaining {
        s.windows.push(QuotaWindow {
            label: "5h".into(),
            window_minutes: FIVE_HOURS_MIN,
            percent_remaining: Some(p),
            resets_at: None,
            source: QuotaSource::Manual,
        });
    }
    if m.weekly_percent_remaining.is_some() || m.weekly_resets_at.is_some() {
        s.windows.push(QuotaWindow {
            label: "weekly".into(),
            window_minutes: WEEK_MIN,
            percent_remaining: m.weekly_percent_remaining,
            resets_at: m.weekly_resets_at.map(|t| roll_forward(t, now)),
            source: QuotaSource::Manual,
        });
    }
    if !s.windows.is_empty() {
        s.source = QuotaSource::Manual;
    }
}

/// Reads at most the last `max` bytes of a file, starting at a line boundary.
fn read_tail(path: &Path, max: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let skip = if start > 0 {
        buf.iter().position(|b| *b == b'\n').map_or(buf.len(), |i| i + 1)
    } else {
        0
    };
    Some(String::from_utf8_lossy(&buf[skip..]).into_owned())
}

fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(map) => map
            .get(key)
            .or_else(|| map.values().find_map(|child| find_key(child, key))),
        Value::Array(items) => items.iter().find_map(|child| find_key(child, key)),
        _ => None,
    }
}

/// Recursively lists files under `dir` (bounded depth) with their modification time.
fn collect_files(dir: &Path, depth: u32, keep: &dyn Fn(&Path) -> bool) -> Vec<(PathBuf, SystemTime)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            if depth > 0 {
                out.extend(collect_files(&path, depth - 1, keep));
            }
        } else if keep(&path) {
            out.push((path, meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).map(|d| d.with_timezone(&Utc)).unwrap_or_default()
    }

    #[test]
    fn codex_rate_limits_become_live_windows() {
        let dir = std::env::temp_dir().join(format!("oxide-usage-{}", uuid::Uuid::new_v4()));
        let day = dir.join(".codex/sessions/2026/12/07");
        std::fs::create_dir_all(&day).ok();
        let line = r#"{"timestamp":"2026-12-07T10:00:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":40.0,"window_minutes":300,"resets_at":1796644800},"secondary":{"used_percent":12.5,"window_minutes":10080,"resets_at":1797000000},"plan_type":"plus"}}}"#;
        std::fs::write(day.join("rollout-x.jsonl"), format!("{{}}\n{line}\n")).ok();

        let now = t("2026-12-07T11:00:00Z");
        let s = codex_snapshot(Some(&dir), None, now);
        assert_eq!(s.source, QuotaSource::Live);
        assert_eq!(s.plan.as_deref(), Some("plus"));
        assert_eq!(s.windows.len(), 2);
        assert_eq!(s.windows[0].label, "5h");
        assert_eq!(s.windows[0].percent_remaining, Some(60.0));
        assert_eq!(s.windows[1].label, "weekly");
        assert_eq!(s.windows[1].percent_remaining, Some(87.5));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn expired_codex_window_reads_as_full() {
        let found = CodexLimits {
            observed_at: None,
            rate_limits: serde_json::json!({"primary":{"used_percent":90.0,"window_minutes":300,"resets_at":1}}),
        };
        let mut s = base("Codex CLI", DriverKind::CodexCli, None);
        apply_codex(&mut s, found, t("2026-12-07T11:00:00Z"));
        assert_eq!(s.windows[0].percent_remaining, Some(100.0));
        assert!(s.windows[0].resets_at.is_none());
    }

    #[test]
    fn claude_block_starts_on_the_hour_and_lasts_five_hours() {
        let a = |s: &str, n| Activity { at: t(s), tokens: n };
        let acts = vec![
            a("2026-12-07T01:10:00Z", 5),
            // > 5h after 01:00 -> new block at 07:00
            a("2026-12-07T07:42:00Z", 10),
            a("2026-12-07T09:00:00Z", 20),
        ];
        let b = current_block(&acts, t("2026-12-07T10:00:00Z")).expect("active block");
        assert_eq!(b.start, t("2026-12-07T07:00:00Z"));
        assert_eq!(b.tokens, 30);
        assert!(current_block(&acts, t("2026-12-07T12:30:00Z")).is_none());
    }

    #[test]
    fn claude_log_dedupes_streamed_lines_and_reads_limit_hits() {
        let raw = [
            r#"{"type":"assistant","timestamp":"2026-12-07T09:00:00Z","message":{"id":"m1","usage":{"input_tokens":10,"output_tokens":5}}}"#,
            r#"{"type":"assistant","timestamp":"2026-12-07T09:00:01Z","message":{"id":"m1","usage":{"input_tokens":10,"output_tokens":5}}}"#,
            r#"{"type":"system","timestamp":"2026-12-07T09:30:00Z","error":{"rate_limit_info":{"status":"rejected","rateLimitType":"five_hour","resetsAt":1796644800}}}"#,
        ]
        .join("\n");
        let (mut acts, mut hits, mut seen) = (Vec::new(), Vec::new(), HashSet::new());
        parse_claude_log(&raw, t("2026-12-07T00:00:00Z"), &mut acts, &mut hits, &mut seen);
        assert_eq!(acts.len(), 1);
        assert_eq!(acts[0].tokens, 15);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, "five_hour");
    }

    #[test]
    fn claude_usage_text_becomes_live_windows() {
        let said = "You are currently using your subscription to power your Claude Code usage\n\nCurrent session: 74% used · 2h 59m of 5h · resets Dec 25, 12:50am (America/Vancouver)\nCurrent week (all models): 77% used · day 6 of 7 · resets Jan 1, 2pm (America/Vancouver)\n\nLast 24h · 769 requests";
        let now = t("2026-12-25T06:50:00Z");
        let u = parse_claude_usage(said, now).expect("usage");
        assert_eq!(u.session, Some((74.0, Some(t("2026-12-25T08:50:00Z")))));
        assert_eq!(u.week, Some((77.0, Some(t("2027-01-01T22:00:00Z")))));
        let s = claude_snapshot(Some(Path::new("/nowhere")), Some(&u), None, now);
        assert_eq!(s.windows[0].percent_remaining, Some(26.0));
        assert_eq!(s.windows[1].source, QuotaSource::Live);
        // Once the window has reset, it is full again until Claude Code says otherwise.
        let later = claude_snapshot(Some(Path::new("/nowhere")), Some(&u), None, t("2026-12-25T09:00:00Z"));
        assert_eq!(later.windows[0].percent_remaining, Some(100.0));

        assert_eq!(parse_reset("3:15pm (UTC)", now), Some(t("2026-12-25T15:15:00Z")));
        assert_eq!(parse_claude_usage("Total cost: $0.00", now), None);
        assert!(parse_version("2.1.341 (Claude Code)").unwrap() >= USAGE_SINCE);
        assert!(parse_version("2.1.99").unwrap() < USAGE_SINCE);
    }

    #[test]
    fn a_number_typed_in_counts_without_local_activity() {
        let typed = ManualLimit {
            provider: "Claude Code".into(),
            five_hour_percent_remaining: Some(62.0),
            calibrated_at: Some(t("2026-12-25T06:00:00Z")),
            ..Default::default()
        };
        let left = |now| claude_snapshot(Some(Path::new("/nowhere")), None, Some(&typed), t(now)).windows[0].percent_remaining;
        assert_eq!(left("2026-12-25T06:01:00Z"), Some(62.0));
        assert_eq!(left("2026-12-25T11:30:00Z"), Some(100.0), "that window is over");
    }

    #[test]
    fn pacific_midnight_handles_dst() {
        // December: PST (UTC-8) -> local midnight is 08:00Z.
        assert_eq!(next_pacific_midnight(t("2026-12-07T20:00:00Z")), t("2026-12-08T08:00:00Z"));
        // July: PDT (UTC-7) -> 07:00Z.
        assert_eq!(next_pacific_midnight(t("2026-07-07T20:00:00Z")), t("2026-07-08T07:00:00Z"));
    }

    #[test]
    fn weekly_reset_rolls_forward() {
        let r = roll_forward(t("2026-11-01T00:00:00Z"), t("2026-12-07T00:00:00Z"));
        assert_eq!(r, t("2026-12-13T00:00:00Z"));
    }
}
