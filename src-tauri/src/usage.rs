//! Reads Claude Code session logs (<config dir>/projects/**/*.jsonl), de-duplicates
//! assistant messages, and aggregates token usage + estimated cost per period.

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use walkdir::WalkDir;

// ---------- config ----------

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Profile {
    pub name: String,
    /// Claude Code config dir, e.g. "~/.claude-work" (logs live in <path>/projects)
    pub path: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub struct Rate {
    /// USD per million input tokens
    pub input: f64,
    /// USD per million output tokens
    pub output: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub profiles: Vec<Profile>,
    /// Lower-case substring of model id -> rate. Longest matching key wins.
    /// Cache writes are billed at 1.25x input, cache reads at 0.1x input.
    pub pricing: BTreeMap<String, Rate>,
    /// Rate used when no pricing key matches the model id.
    pub fallback_rate: Rate,
}

impl Default for Config {
    fn default() -> Self {
        let mut pricing = BTreeMap::new();
        pricing.insert("opus".into(), Rate { input: 5.0, output: 25.0 });
        pricing.insert("sonnet".into(), Rate { input: 3.0, output: 15.0 });
        pricing.insert("haiku".into(), Rate { input: 1.0, output: 5.0 });

        let mut profiles = Vec::new();
        for (name, dir) in [("Personal", ".claude-personal"), ("Work", ".claude-work"), ("Default", ".claude")] {
            if dirs::home_dir().map_or(false, |h| h.join(dir).join("projects").exists()) {
                profiles.push(Profile { name: name.into(), path: format!("~/{dir}") });
            }
        }
        if profiles.is_empty() {
            profiles.push(Profile { name: "Default".into(), path: "~/.claude".into() });
        }
        // Cowork (Claude desktop app) keeps transcripts in its own session store. Listed last so
        // that if a message also appears under a Claude Code folder, it stays with that profile.
        profiles.extend(cowork_profiles());
        Config { profiles, pricing, fallback_rate: Rate { input: 3.0, output: 15.0 } }
    }
}

/// Cowork session stores inside the Claude desktop app's data folder. The app is moving from
/// `local-agent-mode-sessions` to `claude-code-sessions`, so both are included.
pub const COWORK_DIRS: [&str; 2] = [
    "~/Library/Application Support/Claude/local-agent-mode-sessions",
    "~/Library/Application Support/Claude/claude-code-sessions",
];

fn cowork_profiles() -> Vec<Profile> {
    COWORK_DIRS
        .iter()
        .filter(|d| expand(d).is_dir())
        .map(|d| Profile { name: "Cowork".into(), path: d.to_string() })
        .collect()
}

pub fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("ai-usage-tray")
        .join("config.json")
}

pub fn load_config() -> Config {
    let p = config_path();
    if let Ok(s) = std::fs::read_to_string(&p) {
        if let Ok(c) = serde_json::from_str::<Config>(&s) {
            return c;
        }
    }
    let c = Config::default();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&p, serde_json::to_string_pretty(&c).unwrap_or_default());
    c
}

fn expand(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(h) = dirs::home_dir() {
            return h.join(rest);
        }
    }
    PathBuf::from(path)
}

// ---------- records ----------

#[derive(Clone, Debug)]
pub struct Rec {
    pub profile: String,
    pub ts: DateTime<Local>,
    pub model: String,
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
}

fn u(v: &serde_json::Value, k: &str) -> u64 {
    v.get(k).and_then(|x| x.as_u64()).unwrap_or(0)
}

/// Parse one JSONL line into a record (None if not a billable assistant message).
/// `seen` de-duplicates messages that appear in several files (resumed/forked sessions).
pub fn parse_line(line: &str, profile: &str, seen: &mut HashSet<String>) -> Option<Rec> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    if v.get("type")?.as_str()? != "assistant" {
        return None;
    }
    let msg = v.get("message")?;
    let usage = msg.get("usage")?;
    let model = msg.get("model")?.as_str()?.to_string();
    if model.starts_with('<') {
        return None; // "<synthetic>" etc.
    }
    let ts = DateTime::parse_from_rfc3339(v.get("timestamp")?.as_str()?)
        .ok()?
        .with_timezone(&Local);

    if let Some(id) = msg.get("id").and_then(|x| x.as_str()) {
        let req = v.get("requestId").and_then(|x| x.as_str()).unwrap_or("");
        if !seen.insert(format!("{id}:{req}")) {
            return None;
        }
    }
    Some(Rec {
        profile: profile.to_string(),
        ts,
        model,
        input: u(usage, "input_tokens"),
        output: u(usage, "output_tokens"),
        cache_write: u(usage, "cache_creation_input_tokens"),
        cache_read: u(usage, "cache_read_input_tokens"),
    })
}

/// Where to look for transcripts. A Claude Code config dir keeps them in `<path>/projects`;
/// anything else (e.g. Cowork's session store, which nests a `.claude/projects` inside each
/// session folder) is searched recursively from `<path>` itself.
fn scan_root(path: &str) -> PathBuf {
    let base = expand(path);
    let projects = base.join("projects");
    if projects.is_dir() {
        projects
    } else {
        base
    }
}

/// `seen` is shared across profiles so a message stored in two places is only counted once.
pub fn scan_profile(p: &Profile, since: DateTime<Local>, seen: &mut HashSet<String>) -> Vec<Rec> {
    let mut out = Vec::new();
    for e in WalkDir::new(scan_root(&p.path)).into_iter().filter_map(Result::ok) {
        if !e.file_type().is_file() || e.path().extension().map_or(true, |x| x != "jsonl") {
            continue;
        }
        // Cowork's audit.jsonl uses a different schema and repeats the transcript; skip it.
        if e.file_name() == "audit.jsonl" {
            continue;
        }
        // Skip files untouched since before the window we care about.
        if let Some(mt) = e.metadata().ok().and_then(|m| m.modified().ok()) {
            if DateTime::<Local>::from(mt) < since {
                continue;
            }
        }
        let Ok(f) = File::open(e.path()) else { continue };
        for line in BufReader::new(f).lines().map_while(Result::ok) {
            if let Some(r) = parse_line(&line, &p.name, seen) {
                if r.ts >= since {
                    out.push(r);
                }
            }
        }
    }
    out
}

// ---------- aggregation ----------

#[derive(Serialize, Default, Clone, Debug)]
pub struct Bucket {
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub messages: u64,
    pub cost_input: f64,
    pub cost_output: f64,
    pub cost_cache_write: f64,
    pub cost_cache_read: f64,
    pub cost: f64,
}

impl Bucket {
    fn add(&mut self, r: &Rec, rate: Rate) {
        let m = 1_000_000.0;
        let ci = r.input as f64 * rate.input / m;
        let co = r.output as f64 * rate.output / m;
        let cw = r.cache_write as f64 * rate.input * 1.25 / m;
        let cr = r.cache_read as f64 * rate.input * 0.1 / m;
        self.input += r.input;
        self.output += r.output;
        self.cache_write += r.cache_write;
        self.cache_read += r.cache_read;
        self.messages += 1;
        self.cost_input += ci;
        self.cost_output += co;
        self.cost_cache_write += cw;
        self.cost_cache_read += cr;
        self.cost += ci + co + cw + cr;
    }
    pub fn total_tokens(&self) -> u64 {
        self.input + self.output + self.cache_write + self.cache_read
    }
}

#[derive(Serialize, Default, Clone, Debug)]
pub struct PeriodStats {
    pub total: Bucket,
    pub by_model: BTreeMap<String, Bucket>,
    pub by_profile: BTreeMap<String, Bucket>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Usage {
    pub selected: String,
    pub profiles: Vec<String>,
    pub today: PeriodStats,
    pub week: PeriodStats,
    pub month: PeriodStats,
    /// Models that matched no pricing key and used `fallback_rate`.
    pub fallback_models: Vec<String>,
    pub updated: String,
}

fn rate_for(model: &str, cfg: &Config, fallback: &mut BTreeSet<String>) -> Rate {
    let m = model.to_lowercase();
    let best = cfg
        .pricing
        .iter()
        .filter(|(k, _)| m.contains(&k.to_lowercase()))
        .max_by_key(|(k, _)| k.len());
    match best {
        Some((_, r)) => *r,
        None => {
            fallback.insert(model.to_string());
            cfg.fallback_rate
        }
    }
}

fn start_of_day(d: NaiveDate) -> DateTime<Local> {
    Local
        .from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .unwrap_or_else(Local::now)
}

pub fn compute(selected: &str) -> Usage {
    let cfg = load_config();
    let now = Local::now();
    let today_d = now.date_naive();
    let today = start_of_day(today_d);
    let week = start_of_day(today_d - Duration::days(today_d.weekday().num_days_from_monday() as i64));
    // Rolling 30 days: today plus the 29 days before it.
    let month = start_of_day(today_d - Duration::days(29));
    let since = week.min(month);

    let mut recs: Vec<Rec> = Vec::new();
    let mut seen = HashSet::new();
    for p in &cfg.profiles {
        recs.extend(scan_profile(p, since, &mut seen));
    }

    let mut fallback = BTreeSet::new();
    let (mut t, mut w, mut m) = (PeriodStats::default(), PeriodStats::default(), PeriodStats::default());
    for r in recs.iter().filter(|r| selected == "All" || r.profile == selected) {
        let rate = rate_for(&r.model, &cfg, &mut fallback);
        for (stats, start) in [(&mut t, today), (&mut w, week), (&mut m, month)] {
            if r.ts >= start {
                stats.total.add(r, rate);
                stats.by_model.entry(r.model.clone()).or_default().add(r, rate);
                stats.by_profile.entry(r.profile.clone()).or_default().add(r, rate);
            }
        }
    }

    Usage {
        selected: selected.to_string(),
        // Several folders can share one profile name (e.g. ~/.claude and ~/.claude-personal);
        // their usage merges, so list each name once, in config order.
        profiles: cfg.profiles.iter().fold(Vec::new(), |mut v: Vec<String>, p| {
            if !v.contains(&p.name) {
                v.push(p.name.clone());
            }
            v
        }),
        today: t,
        week: w,
        month: m,
        fallback_models: fallback.into_iter().collect(),
        updated: now.format("%H:%M:%S").to_string(),
    }
}

pub fn short_tokens(n: u64) -> String {
    let f = n as f64;
    if f >= 1e9 {
        format!("{:.1}B", f / 1e9)
    } else if f >= 1e6 {
        format!("{:.1}M", f / 1e6)
    } else if f >= 1e3 {
        format!("{:.0}K", f / 1e3)
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = r#"{"type":"assistant","timestamp":"2026-12-01T15:00:00.000Z","requestId":"r1","message":{"id":"m1","model":"claude-sonnet-5-5","usage":{"input_tokens":100,"output_tokens":50,"cache_creation_input_tokens":1000,"cache_read_input_tokens":10000}}}"#;

    #[test]
    fn parses_and_dedupes() {
        let mut seen = HashSet::new();
        let r = parse_line(LINE, "Work", &mut seen).expect("parsed");
        assert_eq!((r.input, r.output, r.cache_write, r.cache_read), (100, 50, 1000, 10000));
        assert!(parse_line(LINE, "Work", &mut seen).is_none(), "duplicate must be skipped");
    }

    #[test]
    fn ignores_non_assistant_and_synthetic() {
        let mut seen = HashSet::new();
        assert!(parse_line(r#"{"type":"user"}"#, "p", &mut seen).is_none());
        let syn = LINE.replace("claude-sonnet-5-5", "<synthetic>");
        assert!(parse_line(&syn, "p", &mut seen).is_none());
    }

    #[test]
    fn scans_cowork_layout_and_skips_audit() {
        let root = std::env::temp_dir().join(format!("aiut-cowork-{}", std::process::id()));
        let proj = root.join("org/user/local_abc/.claude/projects/-sessions-x");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("s1.jsonl"), format!("{LINE}\n")).unwrap();
        let audit = LINE.replace("\"m1\"", "\"m2\"");
        std::fs::write(root.join("org/user/local_abc/audit.jsonl"), format!("{audit}\n")).unwrap();

        let p = Profile { name: "Cowork".into(), path: root.to_string_lossy().into() };
        let since = DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z").unwrap().with_timezone(&Local);
        let mut seen = HashSet::new();
        let recs = scan_profile(&p, since, &mut seen);
        assert_eq!(recs.len(), 1, "transcript counted once, audit.jsonl ignored");
        assert_eq!(recs[0].profile, "Cowork");

        // A second source holding the same message must not count it again.
        assert!(scan_profile(&p, since, &mut seen).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cost_math() {
        let mut seen = HashSet::new();
        let r = parse_line(LINE, "p", &mut seen).unwrap();
        let mut b = Bucket::default();
        b.add(&r, Rate { input: 3.0, output: 15.0 });
        // 100*3 + 50*15 + 1000*3*1.25 + 10000*3*0.1 = 300+750+3750+3000 = 7800 per 1e6
        assert!((b.cost - 0.0078).abs() < 1e-9, "{}", b.cost);
    }
}
