//! Plan limits, read through the official command line tools. Login files are never opened.

use std::path::Path;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::launch::Kind;
use crate::time::{parse_utc, short};
use crate::{antigravity, claude, process};

#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub label: String,
    /// 0 to 100.
    pub used: f32,
    pub resets: Option<SystemTime>,
    /// How long it counts before it starts over.
    pub window: Option<Duration>,
}

pub const FIVE_HOURS: Duration = Duration::from_secs(5 * 3600);
pub const WEEK: Duration = Duration::from_secs(7 * 24 * 3600);

impl Limit {
    /// A limit whose reset has passed since the last check starts over.
    pub fn used_at(&self, now: SystemTime) -> f32 {
        if self.resets.is_some_and(|at| at < now) { 0.0 } else { self.used }
    }

    /// When it will be used up at the pace so far, if that is before it starts over.
    pub fn runs_out(&self, now: SystemTime) -> Option<Duration> {
        let (window, left) = (self.window?, self.resets?.duration_since(now).ok()?);
        let passed = window.checked_sub(left)?;
        // The first minutes say little about the rest.
        if passed < window / 10 || self.used < 5.0 {
            return None;
        }
        let remaining = passed.mul_f32((100.0 - self.used).max(0.0) / self.used);
        (remaining < left).then_some(remaining)
    }
}

/// A warning that was already given. Holds until that limit starts over.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Warned {
    pub what: String,
    pub resets: SystemTime,
}

/// What the user should know before it is too late. Each warning is given once until its limit starts
/// over, which `warned` remembers.
pub fn warning(name: &str, limit: &Limit, warned: &mut Vec<Warned>, now: SystemTime) -> Option<String> {
    let used = limit.used_at(now);
    let resets = limit.resets.filter(|at| *at > now)?;
    let left = short(resets.duration_since(now).unwrap_or_default());
    let label = limit.label.to_lowercase();
    // Some labels name the provider already.
    let title = if label.contains(&name.to_lowercase()) { limit.label.clone() } else { format!("{name}, {label}") };
    let (what, text) = if used >= 80.0 {
        ("full", format!("{title}: {used:.0}% is used. It starts over in {left}."))
    } else {
        let end = short(limit.runs_out(now).filter(|_| used >= 50.0)?);
        ("pace", format!("{title}: at this pace it is used up in {end}. It starts over in {left}."))
    };
    // Providers report the same time with small differences.
    let window = limit.window.unwrap_or(FIVE_HOURS) / 2;
    let what = format!("{name} {label} {what}");
    warned.retain(|known| known.resets > now);
    let close = |at: SystemTime| at.duration_since(resets).unwrap_or_else(|early| early.duration()) < window;
    if warned.iter().any(|known| known.what == what && close(known.resets)) {
        return None;
    }
    warned.push(Warned { what, resets });
    Some(text)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub limits: Vec<Limit>,
    pub at: SystemTime,
}

/// Providers that can report limits on this computer.
pub fn available(kind: Kind) -> bool {
    match kind {
        Kind::Claude => kind.program().is_some(),
        Kind::Antigravity => antigravity::is_set_up() && kind.program().is_some(),
        _ => false,
    }
}

/// The last known value, without starting anything.
pub fn cached(kind: Kind) -> Option<Usage> {
    match kind {
        Kind::Claude => parse_claude(&std::fs::read(claude::state_file()).ok()?),
        _ => None,
    }
}

/// Asks the provider. Takes a few seconds, so call it from a background thread.
pub fn refresh(kind: Kind, work_dir: &Path) -> Result<Usage, String> {
    match kind {
        Kind::Claude => refresh_claude(work_dir),
        Kind::Antigravity => {
            let output = run(kind, work_dir, &["usage", "--json"])?;
            parse_antigravity(&output).ok_or_else(|| "Antigravity sent an answer LLMDesk does not understand.".into())
        }
        _ => Err(format!("{} has no limits.", kind.label())),
    }
}

/// `/usage` runs inside Claude Code without calling a model, and stores the result in its own
/// state file in a form that is easier to read than the printed text.
fn refresh_claude(work_dir: &Path) -> Result<Usage, String> {
    let args = [
        "-p",
        "/usage",
        // Should a future version ever treat this as a question, it is a cheap one.
        "--model",
        "haiku",
        "--no-session-persistence",
        // Without the user's hooks, plugins and servers, which have no part in this.
        "--safe-mode",
        "--output-format",
        "json",
    ];
    #[derive(Deserialize)]
    struct Answer {
        total_cost_usd: f64,
    }
    let output = run(Kind::Claude, work_dir, &args)?;
    let free = serde_json::from_slice::<Answer>(&output).is_ok_and(|answer| answer.total_cost_usd == 0.0);
    if !free {
        return Err("This Claude Code version cannot report usage by itself.".into());
    }
    // Not always new: Claude Code asks the server at most once in a while.
    cached(Kind::Claude).ok_or_else(|| "Claude Code did not report new numbers.".into())
}

fn run(kind: Kind, work_dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let program = kind.program().ok_or_else(|| format!("{} was not found.", kind.label()))?;
    let mut command = process::quiet(&program);
    // Otherwise Claude Code creates a memory folder for the work folder.
    command.env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1").args(args).current_dir(work_dir);
    let output = command.output().map_err(|error| error.to_string())?;
    if output.status.success() { Ok(output.stdout) } else { Err(format!("{} could not report usage.", kind.label())) }
}

/// Reads only the cached limits. The same file also holds account details, which are skipped.
fn parse_claude(json: &[u8]) -> Option<Usage> {
    #[derive(Deserialize)]
    struct State {
        #[serde(rename = "cachedUsageUtilization")]
        usage: Option<Cached>,
    }
    #[derive(Deserialize)]
    struct Cached {
        #[serde(rename = "fetchedAtMs")]
        at: u64,
        utilization: Utilization,
    }
    #[derive(Deserialize)]
    struct Utilization {
        #[serde(default)]
        limits: Vec<RawLimit>,
    }
    #[derive(Deserialize)]
    struct RawLimit {
        kind: String,
        percent: f32,
        resets_at: Option<String>,
        scope: Option<serde_json::Value>,
    }

    let cached = serde_json::from_slice::<State>(json).ok()?.usage?;
    let limits = cached.utilization.limits.into_iter().map(|raw| {
        let (label, window) = match (raw.kind.as_str(), scope_name(raw.scope.as_ref())) {
            ("session", _) => ("5 hours".to_owned(), Some(FIVE_HOURS)),
            ("weekly_all", _) => ("Week".to_owned(), Some(WEEK)),
            (kind, Some(scope)) => (format!("Week, {scope} only"), kind.starts_with("weekly").then_some(WEEK)),
            (other, None) => (other.replace('_', " "), None),
        };
        let resets = raw.resets_at.as_deref().and_then(parse_utc);
        Limit { label, used: raw.percent.clamp(0.0, 100.0), resets, window }
    });
    let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(cached.at);
    Some(Usage { limits: limits.collect(), at })
}

/// The scope's readable name, wherever it is nested.
fn scope_name(scope: Option<&serde_json::Value>) -> Option<String> {
    let scope = scope?;
    if let Some(name) = scope.as_str().or_else(|| scope.get("display_name")?.as_str()) {
        return Some(name.to_owned());
    }
    scope.as_object()?.values().find_map(|inner| scope_name(Some(inner).filter(|v| v.is_object())))
}

fn parse_antigravity(json: &[u8]) -> Option<Usage> {
    #[derive(Deserialize)]
    struct Answer {
        command: Inner,
    }
    #[derive(Deserialize)]
    struct Inner {
        data: Data,
    }
    #[derive(Deserialize)]
    struct Data {
        groups: Vec<Group>,
    }
    #[derive(Deserialize)]
    struct Group {
        name: String,
        buckets: Vec<Bucket>,
    }
    #[derive(Deserialize)]
    struct Bucket {
        window: String,
        remaining_fraction: f32,
        reset_time: Option<String>,
    }

    let groups = serde_json::from_slice::<Answer>(json).ok()?.command.data.groups;
    let limits = groups.into_iter().flat_map(|group| {
        let name = group.name.trim_end_matches(" Models").to_owned();
        group.buckets.into_iter().map(move |bucket| {
            let (label, window) = match bucket.window.as_str() {
                "weekly" => ("week", Some(WEEK)),
                "5h" => ("5 hours", Some(FIVE_HOURS)),
                other => (other, None),
            };
            Limit {
                label: format!("{name}, {label}"),
                used: ((1.0 - bucket.remaining_fraction) * 100.0).clamp(0.0, 100.0),
                resets: bucket.reset_time.as_deref().and_then(parse_utc),
                window,
            }
        })
    });
    Some(Usage { limits: limits.collect(), at: SystemTime::now() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_once_until_the_limit_starts_over() {
        let now = SystemTime::UNIX_EPOCH + WEEK * 100;
        let limit = |used, left: Duration| {
            let (resets, window) = (Some(now + left), Some(FIVE_HOURS));
            Limit { label: "5 hours".into(), used, resets, window }
        };
        let hour = Duration::from_secs(3600);
        let mut warned = Vec::new();
        assert_eq!(warning("Claude", &limit(40.0, hour), &mut warned, now), None);
        // Half of it in the first hour.
        let text = warning("Claude", &limit(60.0, hour * 4), &mut warned, now).unwrap();
        assert!(text.starts_with("Claude, 5 hours: at this pace it is used up in"), "{text}");
        let text = warning("Claude", &limit(81.0, hour * 4), &mut warned, now).unwrap();
        assert!(text.starts_with("Claude, 5 hours: 81% is used."), "{text}");
        assert_eq!(warning("Claude", &limit(95.0, hour * 4 + hour / 60), &mut warned, now), None);
        let named = Limit { label: "Gemini, week".into(), ..limit(95.0, hour * 4) };
        assert!(warning("Gemini", &named, &mut warned, now).unwrap().starts_with("Gemini, week: 95%"));
        let later = now + hour * 5;
        let next = Limit { resets: Some(later + hour * 4), ..limit(85.0, hour) };
        assert!(warning("Claude", &next, &mut warned, later).is_some());
        assert_eq!(warned.len(), 1);
    }

    #[test]
    fn reads_claude_limits_including_scoped_ones() {
        let json = br#"{"oauthAccount": {"emailAddress": "someone@example.com"}, "cachedUsageUtilization": {
            "fetchedAtMs": 1000, "utilization": {"five_hour": {"utilization": 44}, "limits": [
                {"kind": "session", "percent": 44, "resets_at": "2026-12-13T03:49:59.819428+00:00", "scope": null},
                {"kind": "weekly_all", "percent": 10, "resets_at": null, "scope": null},
                {"kind": "weekly_scoped", "percent": 120, "scope": {"model": {"display_name": "Opus"}}}]}}}"#;
        let usage = parse_claude(json).unwrap();
        let brief: Vec<_> = usage.limits.iter().map(|l| (l.label.as_str(), l.used, l.resets.is_some())).collect();
        assert_eq!(brief, [("5 hours", 44.0, true), ("Week", 10.0, false), ("Week, Opus only", 100.0, false)]);
    }

    #[test]
    fn reads_antigravity_limits_as_used() {
        let json = br#"{"command": {"data": {"groups": [{"name": "Gemini Models", "buckets": [
            {"window": "weekly", "remaining_fraction": 0.75, "reset_time": "2026-12-20T01:20:07Z"}]}]}}}"#;
        let usage = parse_antigravity(json).unwrap();
        assert_eq!((usage.limits[0].label.as_str(), usage.limits[0].used), ("Gemini, week", 25.0));
    }

    #[test]
    fn warns_only_when_the_pace_is_too_quick() {
        let now = SystemTime::now();
        let hours = |hours: u64| Duration::from_secs(hours * 3600);
        let limit = |used: f32, left: u64| {
            let resets = Some(now + hours(left));
            Limit { label: String::new(), used, resets, window: Some(FIVE_HOURS) }
        };
        // Two hours for 80% leave half an hour for the rest.
        let left = limit(80.0, 3).runs_out(now).unwrap();
        assert!((left.as_secs_f32() - 1800.0).abs() < 2.0, "{left:?}");
        assert_eq!(limit(30.0, 3).runs_out(now), None);
        assert_eq!(limit(90.0, 5).runs_out(now), None);
        assert_eq!(limit(100.0, 2).runs_out(now), Some(Duration::ZERO));
        assert_eq!(limit(60.0, 3).used_at(now + hours(4)), 0.0);
    }

    #[test]
    fn unknown_formats_give_nothing() {
        assert_eq!(parse_claude(b"{}"), None);
        assert_eq!(parse_claude(b"not json"), None);
        assert_eq!(parse_antigravity(br#"{"error": "signed out"}"#), None);
    }
}
