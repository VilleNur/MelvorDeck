//! Melvor Idle 2 timers for OpenDeck (Keypad 144×144 + Stream Deck+ Dial 200×100).
//! Strictly read-only consumer of local MelvorDeck JSON snapshots.
use deck_sdk::{Deck, EventExt, svg_data_uri, xml_escape};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const ACTION: &str = "dev.deckplugins.melvor2.monitor";
const STRIP_LAYOUT: &str = "layouts/melvor-strip.json";
const OFFLINE: &str = "Offline";
const NAME: &str = "melvor-deck-v1.json";
const GAME: &str = "MelvorIdle2.x86_64";
const STEAM_URL: &str = "steam://rungameid/3218350";
const HOLD: Duration = Duration::from_millis(500);
const STALE_MS: u64 = 6000;
/// How long the game may take to appear before holding the key starts it again.
const START_AGAIN: Duration = Duration::from_secs(30);
/// How far ahead of our clock reading a snapshot may be: the game can publish between
/// the two, and that must not count as "no signal".
const AHEAD_MS: u64 = 2000;
const BG_DARK: &str = "#080c12";

fn read_file(path: &Path) -> Option<Value> {
    let file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).ok()?;
    let meta = file.metadata().ok()?;
    // SAFETY: getuid has no preconditions.
    if !meta.is_file() || meta.uid() != unsafe { libc::getuid() } || meta.len() > 16384 {
        return None;
    }
    let mut bytes = vec![];
    file.take(16385).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 16384 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// The mod's file as the game with this process number sees it: Steam may give the game a runtime folder of its own.
fn game_file(pid: u32, exe: &str) -> Option<PathBuf> {
    let process = PathBuf::from(format!("/proc/{pid}"));
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    if process.metadata().ok()?.uid() != uid || std::fs::read_link(process.join("exe")).ok()?.file_name()? != exe {
        return None;
    }
    Some(process.join(format!("root/run/user/{uid}/{NAME}")))
}

fn game_running() -> bool {
    std::fs::read_dir("/proc").is_ok_and(|dir| {
        dir.flatten().filter_map(|e| e.file_name().to_string_lossy().parse().ok()).any(|pid| game_file(pid, GAME).is_some())
    })
}

/// Ask Steam to start the game, with the launch options set there. Steam starts too if it isn't running.
fn start_game() -> std::io::Result<()> {
    let mut cmd = deck_sdk::separate_command("steam");
    let mut child = cmd.arg(STEAM_URL).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[derive(Default)]
struct Feed {
    game: Option<u32>,
    last_scan: Option<Instant>,
}

/// The last readings from before the game was closed, see `LastSeen`.
fn away(data: &Value) -> bool {
    data["away"] == true
}

fn fresh(data: &Value, now: u64) -> bool {
    if away(data) {
        return true;
    }
    data["version"] == 1 && data["at"].as_u64().is_some_and(|at| at <= now + AHEAD_MS && now.saturating_sub(at) < STALE_MS)
}

impl Feed {
    fn read(&mut self, now: u64) -> Option<Value> {
        let local = deck_sdk::runtime_dir()?.join(NAME);
        if let Some(data) = read_file(&local).filter(|v| fresh(v, now)) {
            return Some(data);
        }
        if let Some(pid) = self.game {
            if let Some(path) = game_file(pid, GAME) {
                return read_file(&path);
            }
            self.game = None;
        }
        if self.last_scan.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return None;
        }
        self.last_scan = Some(Instant::now());
        for entry in std::fs::read_dir("/proc").ok()?.flatten() {
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else { continue };
            if let Some(path) = game_file(pid, GAME) {
                self.game = Some(pid);
                return read_file(&path);
            }
        }
        None
    }
}

/// The game goes on while it is closed, so its timers do too: this keeps the last readings
/// of the character that was played, also over a restart of OpenDeck or the computer.
struct LastSeen {
    file: Option<PathBuf>,
    data: Value,
    /// The time of the readings that are in the file.
    saved: u64,
}

impl LastSeen {
    /// After this long the timers say nothing any more.
    const FORGET_MS: u64 = 7 * 86_400_000;
    const SAVE_EVERY_MS: u64 = 60_000;

    fn load(file: Option<PathBuf>) -> Self {
        let data = file.as_deref().and_then(read_file).filter(|d| d["version"] == 1 && d["at"].is_u64()).unwrap_or(Value::Null);
        let saved = data["at"].as_u64().unwrap_or(0);
        Self { file, data, saved }
    }

    fn default_file() -> Option<PathBuf> {
        let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        let state = state.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/state")))?;
        Some(state.join("melvordeck/last-reading.json"))
    }

    /// Remember live readings, or answer with the last ones when there are none.
    fn follow(&mut self, live: Option<Value>, now: u64) -> Value {
        // In the menu no character is open: the timers of the last one go on, as while the game is closed.
        let (menu, live) = match live.filter(|d| fresh(d, now)) {
            Some(live) if live["reading"]["State"] == "menu" => (live, None),
            live => (Value::Null, live),
        };
        if let Some(live) = live {
            self.data = live.clone();
            // Banners belong to the time they appeared.
            self.data.as_object_mut().map(|d| d.remove("notices"));
            if live["at"].as_u64().is_some_and(|at| at >= self.saved + Self::SAVE_EVERY_MS) {
                self.save();
            }
            return live;
        }
        let Some(at) = self.data["at"].as_u64().filter(|at| *at <= now + AHEAD_MS && now.saturating_sub(*at) < Self::FORGET_MS) else {
            return menu;
        };
        if at != self.saved {
            self.save();
        }
        let mut data = self.data.clone();
        data["away"] = json!(true);
        data
    }

    fn save(&mut self) {
        self.saved = self.data["at"].as_u64().unwrap_or(0);
        if let Some(file) = &self.file
            && let Err(e) = write_file(file, &self.data)
        {
            eprintln!("couldn't save the last readings: {e}");
        }
    }
}

fn write_file(file: &Path, data: &Value) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    }
    let new = file.with_extension("new");
    std::fs::write(&new, data.to_string())?;
    std::fs::rename(&new, file)
}

/// When a closed game stops making progress: it only makes up for a limited time, 24 hours or more.
fn away_until(data: &Value) -> f64 {
    data["at"].as_f64().unwrap_or(0.0) + num(data, "offlineMax").filter(|s| *s > 0.0).unwrap_or(86400.0) * 1000.0
}

/// The plots of one type with the same crop. Without a name: empty plots, or ready ones from a mod before 0.16.
#[derive(Clone, Debug)]
struct Crop {
    kind: String,
    name: String,
    ready: u64,
    /// More may be ready than is known, because the game is closed.
    at_least: bool,
    /// Until the next one is ready, as the game told it.
    secs: Option<f64>,
    empty: u64,
}

impl Crop {
    fn key(&self) -> String {
        format!("{}:{}", self.kind, self.name)
    }
}

fn crops(data: &Value, now: u64) -> Vec<Crop> {
    let farm = &data["farming"];
    let read = |c: &Value, name: &str, ready: &str, secs: &str, empty: &str| Crop {
        kind: c["Type"].as_str().unwrap_or("").into(),
        name: c[name].as_str().unwrap_or("").into(),
        ready: c[ready].as_u64().unwrap_or(0),
        at_least: false,
        secs: num(c, secs),
        empty: c[empty].as_u64().unwrap_or(0),
    };
    let mut crops: Vec<Crop> = match farm["Crops"].as_array() {
        Some(list) => list.iter().map(|c| read(c, "Crop", "Ready", "Seconds", "Empty")).collect(),
        None => vec![read(farm, "", "ReadyCount", "", "EmptyCount"), read(farm, "NextCrop", "", "NextSeconds", "")],
    };
    if away(data) {
        // A crop that has had its time is ready. Its other plots may be too, which isn't known here.
        let at = data["at"].as_f64().unwrap_or(0.0);
        let until = (now as f64).min(away_until(data));
        for c in crops.iter_mut().filter(|c| c.secs.is_some_and(|s| at + s * 1000.0 <= until)) {
            (c.ready, c.at_least, c.secs) = (c.ready + 1, true, None);
        }
    }
    crops
}

/// For the settings page: the names of the crops of each type, the ready and then the soonest first.
fn growing(data: &Value, now: u64) -> Value {
    let mut crops = crops(data, now);
    crops.retain(|c| !c.kind.is_empty() && !c.name.is_empty());
    crops.sort_by(|a, b| (a.ready == 0).cmp(&(b.ready == 0)).then(a.secs.unwrap_or(0.0).total_cmp(&b.secs.unwrap_or(0.0))));
    let mut types = serde_json::Map::new();
    for c in crops {
        let name = if c.ready > 0 { format!("{} (ready)", c.name) } else { c.name };
        match types.get_mut(&c.kind) {
            Some(Value::String(names)) => *names += &format!(", {name}"),
            _ => drop(types.insert(c.kind, json!(name))),
        }
    }
    Value::Object(types)
}

/// The crops that are wanted, those with a higher priority first.
fn wanted_crops(data: &Value, now: u64, cfg: &Config) -> Vec<Crop> {
    let mut crops: Vec<(u8, Crop)> = crops(data, now).into_iter().filter_map(|c| Some((cfg.crop_rank(&c.kind)?, c))).collect();
    crops.sort_by_key(|(rank, _)| *rank);
    crops.into_iter().map(|(_, c)| c).collect()
}

/// How many wanted plots are ready, a name for them, and whether there may be more.
fn ready_crops(crops: &[Crop]) -> Option<(u64, String, bool)> {
    let ready: Vec<&Crop> = crops.iter().filter(|c| c.ready > 0).collect();
    let name = match &ready[..] {
        [] => return None,
        [c, ..] if c.name.is_empty() => "Farm".into(),
        [c] => c.name.clone(),
        [c, ..] => format!("{}+", c.name),
    };
    Some((ready.iter().map(|c| c.ready).sum(), name, ready.iter().any(|c| c.at_least)))
}

#[derive(Clone, Debug)]
struct Anchor {
    tag: String,
    raw_secs: f64,
    deadline_ms: f64,
    /// Where the deadline is going: a changed estimate is approached over a few seconds.
    target_ms: f64,
}

#[derive(Default)]
struct CountdownTrack {
    last_at: u64,
    anchors: HashMap<&'static str, Anchor>,
    active_drains: HashMap<String, Anchor>,
    /// By `Crop::key`.
    crops: HashMap<String, Anchor>,
    /// Which of the drains are potions. The activity goes on without those.
    potions: HashSet<String>,
    /// Those the activity can do without, such as bait.
    optional: HashSet<String>,
    /// Where the player told the game to stop, such as "Iron Bar" for a number of them. Its time is the channel "limit".
    limit: String,
    /// There is a limit, but it isn't known yet whether it comes before the materials run out.
    limit_unsure: bool,
    /// Timers stand still from here on, because a closed game does.
    until: Option<f64>,
}

fn update_anchor_entry(slot: Option<&mut Anchor>, tag: &str, raw_secs: f64, at: u64, now: u64, analytical: bool) -> Option<Anchor> {
    let target_deadline = at as f64 + raw_secs * 1000.0;
    let now_f = now as f64;
    if let Some(a) = slot
        && a.tag == tag
    {
        if (raw_secs - a.raw_secs).abs() < 1e-6 {
            // The same estimate again: go on towards it, also when the game's value stays the same for minutes.
            a.deadline_ms += (a.target_ms - a.deadline_ms) * 0.35;
            let rem = (a.deadline_ms - now_f) / 1000.0;
            if rem < 0.0 && raw_secs > 5.0 {
                a.deadline_ms = now_f + 1000.0;
                a.target_ms = a.deadline_ms;
            }
            return None;
        }
        a.raw_secs = raw_secs;
        let cur_rem = ((a.deadline_ms - now_f) / 1000.0).max(0.0);
        let new_rem = ((target_deadline - now_f) / 1000.0).max(0.0);
        let delta = new_rem - cur_rem;
        if analytical {
            if delta > 0.0 && delta < 2.0 {
                a.target_ms = a.deadline_ms;
                return None;
            }
            a.deadline_ms = target_deadline;
            a.target_ms = target_deadline;
        } else {
            if delta > 0.0 && delta < 4.0 {
                a.target_ms = a.deadline_ms;
                return None;
            }
            a.target_ms = target_deadline;
            let rel = delta.abs() / cur_rem.max(1.0);
            let alpha = if rel > 0.35 || delta.abs() > 1800.0 { 0.55 } else { 0.35 };
            a.deadline_ms = a.deadline_ms * (1.0 - alpha) + target_deadline * alpha;
        }
        return None;
    }
    Some(Anchor { tag: tag.to_string(), raw_secs, deadline_ms: target_deadline, target_ms: target_deadline })
}

impl CountdownTrack {
    fn clear(&mut self) {
        self.anchors.clear();
        self.active_drains.clear();
        self.crops.clear();
        self.last_at = 0;
        self.until = None;
    }

    fn left(&self, a: &Anchor, now: u64) -> f64 {
        ((a.deadline_ms - self.until.map_or(now as f64, |u| u.min(now as f64))) / 1000.0).max(0.0)
    }

    fn ingest(&mut self, data: &Value, now: u64) {
        let Some(at) = data["at"].as_u64() else {
            self.clear();
            return;
        };
        if !fresh(data, now) {
            self.clear();
            return;
        }
        self.until = away(data).then(|| away_until(data));
        if at == self.last_at {
            if self.until.is_some() {
                // No more readings come, so nothing is left to approach step by step.
                let all = self.anchors.values_mut().chain(self.active_drains.values_mut()).chain(self.crops.values_mut());
                all.for_each(|a| a.deadline_ms = a.target_ms);
            }
            return;
        }
        self.last_at = at;

        let r = &data["reading"];
        if r["State"].as_str() == Some("active") {
            let skill = r["Skill"].as_str().unwrap_or("");
            let res = r["Resource"].as_str().unwrap_or("");
            let active_tag = format!("{skill}:{res}");
            self.update_channel("active", &active_tag, num(r, "Seconds"), at, now, false);

            let lvl_skill = r["LevelSkill"].as_str().unwrap_or(skill);
            let target = r["Target"].as_u64().unwrap_or(0);
            let lvl_tag = format!("{lvl_skill}:{target}");
            self.update_channel("level", &lvl_tag, num(r, "LevelSeconds"), at, now, false);

            if let Some(arr) = data["activeDrains"].as_array() {
                let mut seen: HashSet<String> = HashSet::new();
                for item in arr {
                    let Some(name) = item["Name"].as_str().filter(|s| !s.is_empty()) else { continue };
                    let Some(secs) = num(item, "Seconds") else { continue };
                    if !seen.insert(name.to_string()) {
                        continue; // soonest first, so the first of a name is the one to show
                    }
                    let tag = format!("{skill}:{name}");
                    if let Some(fresh_anchor) = update_anchor_entry(self.active_drains.get_mut(name), &tag, secs, at, now, false) {
                        self.active_drains.insert(name.to_string(), fresh_anchor);
                    }
                }
                self.active_drains.retain(|k, _| seen.contains(k));
                let marked =
                    |mark: &str| arr.iter().filter(|d| d[mark] == true).filter_map(|d| d["Name"].as_str()).map(String::from).collect();
                self.potions = marked("Potion");
                self.optional = marked("Optional");
            } else {
                self.active_drains.clear();
            }
        } else {
            self.anchors.remove("active");
            self.anchors.remove("level");
            self.active_drains.clear();
        }

        // Known before the use of materials is.
        let limit = if matches!(r["State"].as_str(), Some("active" | "waiting")) { &data["limit"] } else { &Value::Null };
        self.limit = limit["Name"].as_str().unwrap_or("").to_string();
        self.limit_unsure = limit.is_object() && num(limit, "Seconds").is_none();
        let limit_tag = format!("{}:{}", r["Skill"].as_str().unwrap_or(""), self.limit);
        self.update_channel("limit", &limit_tag, num(limit, "Seconds"), at, now, false);

        let wine = &data["wine"];
        self.update_channel("wine", wine["Item"].as_str().unwrap_or(""), num(wine, "Seconds"), at, now, true);

        let growing: Vec<(String, f64)> = crops(data, now).iter().filter_map(|c| Some((c.key(), c.secs?))).collect();
        self.crops.retain(|key, _| growing.iter().any(|(k, _)| k == key));
        for (key, secs) in growing {
            if let Some(anchor) = update_anchor_entry(self.crops.get_mut(&key), &key, secs, at, now, true) {
                self.crops.insert(key, anchor);
            }
        }

        let ranch = &data["ranching"];
        self.update_channel("food", ranch["FoodItem"].as_str().unwrap_or(""), num(ranch, "FoodSeconds"), at, now, true);

        let money = &data["money"];
        self.update_channel("money", money["Currency"].as_str().unwrap_or(""), num(money, "Seconds"), at, now, true);

        let astro = &data["astrology"];
        let c_name = astro["Constellation"].as_str().unwrap_or("");
        self.update_channel("astro_max", c_name, num(astro, "MaxSeconds"), at, now, true);
        self.update_channel("astro_next", c_name, num(astro, "NextNodeSeconds"), at, now, true);
    }

    fn update_channel(&mut self, channel: &'static str, tag: &str, raw: Option<f64>, at: u64, now: u64, analytical: bool) {
        let Some(raw_secs) = raw else {
            self.anchors.remove(channel);
            return;
        };
        if let Some(fresh_anchor) = update_anchor_entry(self.anchors.get_mut(channel), tag, raw_secs, at, now, analytical) {
            self.anchors.insert(channel, fresh_anchor);
        }
    }

    fn remaining(&self, channel: &str, now: u64) -> Option<f64> {
        self.anchors.get(channel).map(|a| self.left(a, now))
    }

    /// The activity stops before the next level, for lack of a material or because it was told to.
    fn level_out_of_reach(&self, data: &Value) -> bool {
        let r = &data["reading"];
        let Some(level) = self.ends("level") else { return false };
        let limit = self.ends("limit");
        // Told to stop at that very level: the limit's own row says it.
        if limit.is_some() && self.limit == format!("{} {}", r["LevelSkill"].as_str().unwrap_or(""), r["Target"]) {
            return true;
        }
        let needed = self.active_drains.iter().filter(|(name, _)| !self.is_potion(name) && !self.optional.contains(*name));
        let out =
            if self.active_drains.is_empty() { self.ends("active") } else { needed.map(|(_, a)| a.deadline_ms).min_by(f64::total_cmp) };
        out.into_iter().chain(limit).any(|stop| stop < level)
    }

    /// When a timer ends. Long after that, this still tells which of two came first.
    fn ends(&self, channel: &str) -> Option<f64> {
        self.anchors.get(channel).map(|a| a.deadline_ms)
    }

    /// Something for the activity is about to run out.
    fn runs_low(&self, t: f64, cfg: &Config) -> bool {
        cfg.active_warn_sec > 0.0 && t <= cfg.active_warn_sec && !self.limit_unsure
    }

    /// When a timer ends, for those that end within a day and are still running.
    fn end(&self, t: f64, now: u64, cfg: &Config) -> Option<String> {
        let runs = self.until.is_none_or(|u| u > now as f64);
        (cfg.finish_times && runs && t > 0.0 && t < 86_400.0).then(|| clock(now / 1000 + t.ceil() as u64))?
    }

    fn eta(&self, t: f64, now: u64, cfg: &Config) -> String {
        self.end(t, now, cfg).unwrap_or_else(|| format_eta(t))
    }

    /// For something that runs out.
    fn stock(&self, t: f64, now: u64, cfg: &Config) -> String {
        if t > 0.0 { self.eta(t, now, cfg) } else { "Out".into() }
    }

    fn stock_compact(&self, t: f64, now: u64, cfg: &Config) -> String {
        if t > 0.0 { self.eta_compact(t, now, cfg) } else { "Out".into() }
    }

    fn eta_compact(&self, t: f64, now: u64, cfg: &Config) -> String {
        self.end(t, now, cfg).unwrap_or_else(|| format_eta_compact(t))
    }

    fn is_potion(&self, name: &str) -> bool {
        self.potions.contains(name)
    }

    /// What runs out first: a material, or a potion if those are wanted and it is sooner.
    fn supply(&self, data: &Value, now: u64, cfg: &Config) -> Option<(String, f64)> {
        self.active_drains_list(data, now).into_iter().find(|(name, _)| cfg.potions || !self.is_potion(name))
    }

    /// Returns all currently draining active items sorted soonest-first, potions included.
    /// Without those that last until the activity stops at its limit.
    /// Falls back cleanly to single `reading.Resource` when connected to MelvorDeck <= 0.6.0.
    fn active_drains_list(&self, data: &Value, now: u64) -> Vec<(String, f64)> {
        let limit = self.ends("limit");
        let before_limit = |a: &Anchor| limit.is_none_or(|l| a.deadline_ms < l);
        if !self.active_drains.is_empty() {
            let mut out: Vec<(String, f64)> =
                self.active_drains.iter().filter(|(_, a)| before_limit(a)).map(|(name, a)| (name.clone(), self.left(a, now))).collect();
            out.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
            return out;
        }
        if let Some(t) = self.anchors.get("active").filter(|a| before_limit(a)).map(|a| self.left(a, now)) {
            let name = data["reading"]["Resource"].as_str().filter(|s| !s.is_empty()).unwrap_or("Supply");
            return vec![(name.to_string(), t)];
        }
        Vec::new()
    }
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v[key].as_f64().filter(|n| n.is_finite() && *n >= 0.0)
}

fn valid_hex(s: &str) -> Option<String> {
    (s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())).then(|| s.to_string())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OverviewMode {
    Pin,
    Auto,
    Off,
}

impl OverviewMode {
    fn from_setting(s: &Value, key: &str, legacy_bool_key: &str, default: Self) -> Self {
        match s[key].as_str() {
            Some("pin") => Self::Pin,
            Some("auto") => Self::Auto,
            Some("off") => Self::Off,
            _ => match s[legacy_bool_key].as_bool() {
                Some(false) => Self::Off,
                Some(true) => Self::Auto,
                None => default,
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NewItems {
    All,
    Found,
    Off,
}

impl NewItems {
    fn from_settings(s: &Value) -> Self {
        match s["newItems"].as_str() {
            Some("auto") => Self::All,
            Some("found") => Self::Found,
            Some("off") => Self::Off,
            // Until 0.17 this was a checkbox.
            _ if s["notifyNewItems"] == false => Self::Off,
            _ => Self::All,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OverviewRows {
    Auto,
    Two,
    Three,
    Four,
}

impl OverviewRows {
    fn parse(s: Option<&str>) -> Self {
        match s {
            Some("2") => Self::Two,
            Some("3") => Self::Three,
            Some("4") => Self::Four,
            _ => Self::Auto,
        }
    }

    fn resolve(self, encoder: bool) -> usize {
        match self {
            Self::Auto => {
                if encoder {
                    4
                } else {
                    3
                }
            }
            Self::Two => 2,
            Self::Three => 3,
            Self::Four => 4,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AlertStyle {
    BlinkBorder,
    SolidBorder,
    Takeover,
    Off,
}

impl AlertStyle {
    fn from_settings(s: &Value) -> Self {
        match s["alertStyle"].as_str() {
            Some("blink_border") => Self::BlinkBorder,
            Some("takeover") => Self::Takeover,
            Some("off") => Self::Off,
            _ => Self::SolidBorder,
        }
    }

    fn blinks(self) -> bool {
        matches!(self, Self::BlinkBorder | Self::Takeover)
    }
}

#[derive(Clone)]
struct Config {
    overview_rows: OverviewRows,
    /// Timers with longer to go than this stay off the overview.
    overview_max_sec: f64,
    /// Not a setting: list what comes after the timers of the usual list.
    later: bool,
    potions: bool,
    /// Show when timers end instead of how long is left.
    finish_times: bool,
    hold_starts: bool,
    ov_active: OverviewMode,
    ov_level: OverviewMode,
    ov_farming: OverviewMode,
    ov_wine: OverviewMode,
    ov_ranching: OverviewMode,
    ov_money: OverviewMode,
    alert_style: AlertStyle,
    crit_color: String,
    attn_color: String,
    alert_sound: String,
    sound_on_banner: bool,
    alert_farming_ready: bool,
    empty_plots: bool,
    alert_ranch_attention: bool,
    /// Types of crops with another priority than the usual, by the game's name for them.
    crop_ranks: HashMap<String, Option<u8>>,
    ranch_petting: bool,
    /// Maintenance at or below this many percent needs a repair. 0: never mind.
    ranch_maint_pct: f64,
    new_items: NewItems,
    notify_pets: bool,
    rare_drop_max_chance: f64,
    notify_milestones: bool,
    notify_stops: bool,
    notify_astro_max: bool,
    pulse_notices: bool,
    active_warn_sec: f64,
    wine_warn_sec: f64,
    food_warn_sec: f64,
    money_warn_sec: f64,
}

impl Config {
    fn from(s: &Value) -> Self {
        let b = |k: &str, d: bool| s[k].as_bool().unwrap_or(d);
        let f = |k: &str, default: f64, max: f64| -> f64 {
            let v = &s[k];
            v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).unwrap_or(default).clamp(0.0, max)
        };
        Self {
            overview_rows: OverviewRows::parse(s["overviewRows"].as_str()),
            overview_max_sec: Some(f("overviewMaxHours", 12.0, 720.0) * 3600.0).filter(|s| *s > 0.0).unwrap_or(f64::INFINITY),
            later: false,
            potions: b("trackPotions", false),
            finish_times: s["timeStyle"] == "clock",
            hold_starts: b("holdStarts", true),
            ov_active: OverviewMode::from_setting(s, "ovActive", "n4Active", OverviewMode::Auto),
            ov_level: OverviewMode::from_setting(s, "ovLevel", "n4Level", OverviewMode::Off),
            ov_farming: OverviewMode::from_setting(s, "ovFarming", "n4Farming", OverviewMode::Auto),
            ov_wine: OverviewMode::from_setting(s, "ovWine", "n4Wine", OverviewMode::Auto),
            ov_ranching: OverviewMode::from_setting(s, "ovRanching", "n4Ranching", OverviewMode::Auto),
            ov_money: OverviewMode::from_setting(s, "ovMoney", "n4Money", OverviewMode::Auto),
            alert_style: AlertStyle::from_settings(s),
            crit_color: s["critColor"].as_str().and_then(valid_hex).map(shared_colour).unwrap_or_else(|| "#ff5e68".into()),
            attn_color: s["attnColor"].as_str().and_then(valid_hex).map(shared_colour).unwrap_or_else(|| "#ff983e".into()),
            alert_sound: s["alertSound"].as_str().unwrap_or("off").to_string(),
            sound_on_banner: b("soundOnBanner", false),
            alert_farming_ready: b("alertFarmingReady", true),
            empty_plots: b("emptyPlots", false),
            alert_ranch_attention: b("alertRanchAttention", true),
            crop_ranks: (s.as_object().into_iter().flatten())
                .filter_map(|(k, v)| {
                    let rank = match v.as_str()? {
                        "high" => Some(0),
                        "low" => Some(2),
                        "ignore" => None,
                        _ => return None,
                    };
                    Some((k.strip_prefix("farm")?.to_string(), rank))
                })
                .collect(),
            ranch_petting: b("ranchPetting", false),
            ranch_maint_pct: f("ranchMaintPct", 0.0, 100.0),
            new_items: NewItems::from_settings(s),
            notify_pets: b("notifyPets", true),
            rare_drop_max_chance: f("rareDropMaxPct", 0.0, 100.0) / 100.0,
            notify_milestones: b("notifyMilestones", false),
            notify_stops: b("notifyStops", true),
            notify_astro_max: b("notifyAstroMax", true),
            pulse_notices: b("pulseNotices", true),
            active_warn_sec: f("activeWarnMin", 15.0, 1440.0) * 60.0,
            wine_warn_sec: f("wineWarnHours", 6.0, 168.0) * 3600.0,
            food_warn_sec: f("foodWarnHours", 6.0, 168.0) * 3600.0,
            money_warn_sec: f("moneyWarnHours", 12.0, 168.0) * 3600.0,
        }
    }

    /// The place of a type of crop, the first being 0. None: it is ignored.
    fn crop_rank(&self, kind: &str) -> Option<u8> {
        self.crop_ranks.get(kind).copied().unwrap_or(Some(1))
    }

    fn alert_color(&self, sev: Severity) -> &str {
        match sev {
            Severity::Critical => &self.crit_color,
            Severity::Attention => &self.attn_color,
        }
    }
}

fn sound_path(name: &str) -> Option<&'static str> {
    match name {
        "bell" => Some("/usr/share/sounds/freedesktop/stereo/bell.oga"),
        "chime" => Some("/usr/share/sounds/freedesktop/stereo/complete.oga"),
        "ping" => Some("/usr/share/sounds/freedesktop/stereo/message-new-instant.oga"),
        "warn" => Some("/usr/share/sounds/freedesktop/stereo/dialog-warning.oga"),
        _ => None,
    }
}

fn play_sound(name: &str) {
    let Some(path) = sound_path(name) else { return };
    if !Path::new(path).is_file() {
        return;
    }
    let player = if Path::new("/usr/bin/paplay").is_file() {
        "/usr/bin/paplay"
    } else if Path::new("/usr/bin/pw-play").is_file() {
        "/usr/bin/pw-play"
    } else {
        return;
    };
    let mut cmd = Command::new(player);
    cmd.arg(path);
    run_and_reap(cmd);
}

/// Run a short program to its end on a thread of its own, so that it leaves no zombie behind.
fn run_and_reap(mut cmd: Command) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Severity {
    Attention,
    Critical,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Glyph {
    Gem,
    Chevron,
    Wine,
    Leaf,
    Paw,
    Coin,
    Alert,
    Star,
    Flag,
}

/// A notice's number and time. The numbers start from 1 again when the game restarts.
type NoticeId = (u64, u64);

fn notice_id(item: &Value) -> Option<NoticeId> {
    Some((item["Id"].as_u64()?, item["At"].as_u64().unwrap_or(0)))
}

#[derive(Clone, Debug)]
struct Notice {
    id: NoticeId,
    kind: String,
    title: String,
    detail: String,
    priority: u8,
}

#[derive(Clone, Debug)]
struct Alert {
    kind: &'static str,
    /// Clearing the warning about one thing doesn't clear it for another.
    about: String,
    severity: Severity,
    eta_sec: f64,
    header: String,
    value: String,
    detail: String,
    glyph: Glyph,
}

#[derive(Clone, Debug)]
struct AlertOverlay {
    color: String,
    style: AlertStyle,
    blink_on: bool,
}

#[derive(Clone, Debug)]
struct OverviewRow {
    pinned: bool,
    pin_order: usize,
    sort_key: f64,
    label: String,
    value: String,
    value_wide: String,
    color: String,
    highlight: bool,
    /// The player's own stop condition. It gets a flag.
    goal: bool,
}

enum Scene {
    Single {
        header: String,
        value: String,
        detail: String,
        detail_color: String,
        color: String,
        glyph: Glyph,
        overlay: Option<AlertOverlay>,
    },
    Overview {
        rows: Vec<OverviewRow>,
        max_rows: usize,
        overlay: Option<AlertOverlay>,
    },
    Banner {
        notice: Notice,
        extra: usize,
        bright: bool,
    },
}

/// The local time of day, from seconds since 1970.
fn clock(at: u64) -> Option<String> {
    let at = libc::time_t::try_from(at).ok()?;
    // SAFETY: tm is plain numbers and a pointer, all fine as zero; both pointers are valid for the call.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        (!libc::localtime_r(&at, &mut tm).is_null()).then_some(tm)
    }?;
    Some(format!("{:02}:{:02}", tm.tm_hour, tm.tm_min))
}

fn format_eta(seconds: f64) -> String {
    let s = seconds.max(0.0).ceil() as u64;
    if s < 3600 {
        format!("{}:{:02}", s / 60, s % 60)
    } else if s < 86_400 {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    } else if s < 999 * 86_400 {
        format!("{}d {:02}h", s / 86_400, (s % 86_400) / 3600)
    } else {
        ">999d".into()
    }
}

fn format_eta_compact(seconds: f64) -> String {
    let s = seconds.max(0.0).ceil() as u64;
    if s < 3600 {
        format!("{}:{:02}", s / 60, s % 60)
    } else if s < 86_400 {
        format!("{}h{:02}m", s / 3600, (s % 3600) / 60)
    } else if s < 999 * 86_400 {
        format!("{}d{:02}h", s / 86_400, (s % 86_400) / 3600)
    } else {
        ">999d".into()
    }
}

fn format_rate(per_hour: f64) -> String {
    let sign = if per_hour >= 0.0 { "+" } else { "-" };
    let abs = per_hour.abs();
    if abs >= 1_000_000.0 {
        format!("{sign}{:.1}M/h", abs / 1_000_000.0)
    } else if abs >= 1_000.0 {
        format!("{sign}{:.0}k/h", abs / 1_000.0)
    } else {
        format!("{sign}{:.0}/h", abs)
    }
}

fn truncate_plain(s: &str, max: usize) -> String {
    let mut it = s.chars().filter(|c| !c.is_control());
    let mut out: String = it.by_ref().take(max).collect();
    if it.next().is_some() {
        out.pop();
        out.push('…');
    }
    out
}

fn label(s: &str, max: usize) -> String {
    // The plus of "Wheat+" says that there are more, so it stays.
    match s.strip_suffix('+') {
        Some(name) => xml_escape(&truncate_plain(name, max.saturating_sub(1))) + "+",
        None => xml_escape(&truncate_plain(s, max)),
    }
}

/// How many letters of a row's label fit before its value, which is right-aligned in a fixed-width font.
fn label_room(left: f64, right: f64, label_size: f64, value: &str, value_size: f64) -> usize {
    let value_width = value.chars().count() as f64 * value_size * 0.6;
    ((right - left - value_width - 4.0) / (label_size * 0.62)).max(3.0) as usize
}

fn wrap_two_lines_plain(s: &str, max_per_line: usize) -> (String, Option<String>) {
    let clean: String = s.chars().filter(|c| !c.is_control()).collect();
    let trimmed = clean.trim();
    if trimmed.chars().count() <= max_per_line {
        return (trimmed.to_string(), None);
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() >= 2 {
        let mut line1 = String::new();
        let mut idx = 0;
        for (i, w) in words.iter().enumerate() {
            let cand = if line1.is_empty() { (*w).to_string() } else { format!("{line1} {w}") };
            if cand.chars().count() <= max_per_line || line1.is_empty() {
                line1 = cand;
                idx = i + 1;
            } else {
                break;
            }
        }
        if idx < words.len() {
            let rest = words[idx..].join(" ");
            return (truncate_plain(&line1, max_per_line), Some(truncate_plain(&rest, max_per_line)));
        }
    }
    (truncate_plain(trimmed, max_per_line), None)
}

fn glyph_svg(glyph: Glyph) -> &'static str {
    match glyph {
        Glyph::Gem => {
            r#"<path d="M-10-2L-5-8H5L10-2 0 9Z M-10-2H10M-5-8L0-2 5-8M0-2V9" fill="none" stroke-width="2.2" stroke-linejoin="round"/>"#
        }
        Glyph::Chevron => r#"<path d="M-8 3L0-4 8 3M-8 10L0 3 8 10" fill="none" stroke-width="3.4" stroke-linejoin="round"/>"#,
        Glyph::Wine => {
            r#"<path d="M-6-8H6L5 0Q0 5-5 0ZM0 3V10M-5 10H5" fill="none" stroke-width="2.2" stroke-linejoin="round" stroke-linecap="round"/>"#
        }
        Glyph::Leaf => {
            r#"<path d="M-7 8Q-7-6 8-8Q6 7-7 8ZM-7 8L2-1" fill="none" stroke-width="2.2" stroke-linejoin="round" stroke-linecap="round"/>"#
        }
        Glyph::Paw => {
            r#"<circle cx="-6" cy="-4" r="2.2" fill="currentColor" stroke="none"/><circle cx="0" cy="-7" r="2.2" fill="currentColor" stroke="none"/><circle cx="6" cy="-4" r="2.2" fill="currentColor" stroke="none"/><path d="M-6 5Q0-2 6 5Q0 9-6 5Z" fill="currentColor" stroke="none"/>"#
        }
        Glyph::Coin => {
            r#"<circle cx="0" cy="1" r="8" fill="none" stroke-width="2.4"/><path d="M0-3V5" fill="none" stroke-width="2.2" stroke-linecap="round"/>"#
        }
        Glyph::Alert => {
            r#"<path d="M0-9L10 8H-10ZM0-3V2" fill="none" stroke-width="2.4" stroke-linejoin="round" stroke-linecap="round"/><circle cx="0" cy="5.5" r="1.3" fill="currentColor" stroke="none"/>"#
        }
        Glyph::Star => {
            r#"<path d="M0-9L2.8-2.8L9.5-2.2L4.4 2.2L6 8.8L0 5.3L-6 8.8L-4.4 2.2L-9.5-2.2L-2.8-2.8Z" fill="currentColor" stroke="none"/>"#
        }
        Glyph::Flag => {
            r#"<path d="M-5-8L8-3L-5 2Z" fill="currentColor" stroke="none"/><path d="M-5-9V10" fill="none" stroke-width="2.6" stroke-linecap="round"/>"#
        }
    }
}

/// Before the name of a stop condition, so that it isn't taken for a crop or a material.
fn small_flag(goal: bool, x: f64, y: f64, scale: f64, color: &str) -> String {
    if !goal {
        return String::new();
    }
    let flag = glyph_svg(Glyph::Flag);
    format!(r#"<g transform="translate({x} {y}) scale({scale})" stroke="{color}" color="{color}">{flag}</g>"#)
}

/// At the left edge of a narrow row: a bar in its colour, or the flag in the same place.
fn row_mark(row: &OverviewRow, x: i32, y: i32, height: i32) -> String {
    if row.goal {
        return small_flag(true, x as f64 + 3.0, y as f64, 0.6, &row.color);
    }
    format!(r##"<rect x="{x}" y="{}" width="4" height="{height}" rx="2" fill="{}"/>"##, y - height / 2, row.color)
}

/// Until 0.20.1 the choices had slightly other colours than those of the other deck plugins.
fn shared_colour(saved: String) -> String {
    match saved.as_str() {
        "#ff4d4d" => "#ff5e68",
        "#ffa657" => "#ff983e",
        "#ffb74d" | "#ffd54f" => "#ffbf56",
        "#68ebc6" => "#6bdcca",
        "#d2a8ff" => "#c2a2ff",
        "#ffffff" => "#f4f7ff",
        _ => return saved,
    }
    .into()
}

fn notice_palette(kind: &str) -> (&'static str, Glyph, bool) {
    match kind {
        "test" => ("#6bdcca", Glyph::Star, true),
        "pet" | "new_item" => ("#ffbf56", Glyph::Star, true),
        "rare_drop" => ("#6bdcca", Glyph::Star, true),
        "slayer" | "mastery" | "done" => ("#54e6a1", Glyph::Star, true),
        "astro_max" => ("#c2a2ff", Glyph::Star, true),
        "short" => ("#ff983e", Glyph::Alert, true),
        _ => ("#ff5e68", Glyph::Alert, false),
    }
}

fn alert_bg_and_chrome_key(overlay: Option<&AlertOverlay>) -> (String, String) {
    let Some(ov) = overlay else {
        return (BG_DARK.into(), String::new());
    };
    let c = &ov.color;
    match ov.style {
        AlertStyle::Off => (BG_DARK.into(), String::new()),
        AlertStyle::SolidBorder => {
            (BG_DARK.into(), format!(r##"<rect x="4" y="4" width="136" height="136" rx="14" fill="none" stroke="{c}" stroke-width="8"/>"##))
        }
        AlertStyle::BlinkBorder | AlertStyle::Takeover => {
            let chrome = if ov.blink_on {
                format!(r##"<rect x="4" y="4" width="136" height="136" rx="14" fill="none" stroke="{c}" stroke-width="8"/>"##)
            } else {
                format!(
                    r##"<rect x="4" y="4" width="136" height="136" rx="14" fill="none" stroke="{c}" stroke-width="3" opacity="0.35"/>"##
                )
            };
            (BG_DARK.into(), chrome)
        }
    }
}

fn alert_bg_and_chrome_strip(overlay: Option<&AlertOverlay>) -> (String, String) {
    let Some(ov) = overlay else {
        return (BG_DARK.into(), String::new());
    };
    let c = &ov.color;
    match ov.style {
        AlertStyle::Off => (BG_DARK.into(), String::new()),
        AlertStyle::SolidBorder => {
            (BG_DARK.into(), format!(r##"<rect x="3" y="3" width="194" height="94" rx="10" fill="none" stroke="{c}" stroke-width="6"/>"##))
        }
        AlertStyle::BlinkBorder | AlertStyle::Takeover => {
            let chrome = if ov.blink_on {
                format!(r##"<rect x="3" y="3" width="194" height="94" rx="10" fill="none" stroke="{c}" stroke-width="6"/>"##)
            } else {
                format!(
                    r##"<rect x="3" y="3" width="194" height="94" rx="10" fill="none" stroke="{c}" stroke-width="2.5" opacity="0.35"/>"##
                )
            };
            (BG_DARK.into(), chrome)
        }
    }
}

// ---------- 144×144 Keypad SVG renderers ----------

fn render_key(scene: &Scene) -> String {
    match scene {
        Scene::Single { header, value, detail, detail_color, color, glyph, overlay } => {
            let (bg, chrome) = alert_bg_and_chrome_key(overlay.as_ref());
            let vlen = value.chars().count();
            let (header_y, value_y, div_y, detail_y, vfs, hfs, dfs) = {
                let vfs = match vlen {
                    0..=4 => 42,
                    5 => 39,
                    6 => 33,
                    7 => 29,
                    8 => 25,
                    _ => 22,
                };
                let hfs = 16;
                let dfs = match detail.chars().count() {
                    0..=9 => 20,
                    10..=12 => 17,
                    _ => 15,
                };
                (47, 79, 102, 120, vfs, hfs, dfs)
            };
            let header = label(header, 12);
            let value = label(value, 10);
            let detail = label(detail, 14);
            let icon_svg =
                format!(r#"<g transform="translate(72 22) scale(0.9)" stroke="{color}" color="{color}">{}</g>"#, glyph_svg(*glyph));
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="144" height="144" viewBox="0 0 144 144">
    <rect width="144" height="144" rx="15" fill="{bg}"/>
    <g font-family="Noto Sans, DejaVu Sans, sans-serif" text-anchor="middle" font-weight="bold">
    {icon_svg}
    <text x="72" y="{header_y}" font-size="{hfs}" fill="{color}">{header}</text>
    <text x="72" y="{value_y}" dy="0.35em" font-family="Noto Sans Mono, DejaVu Sans Mono, monospace" font-size="{vfs}" fill="#ffffff">{value}</text>
    <path d="M22 {div_y}H122" stroke="{color}" stroke-width="2" opacity=".45"/>
    <text x="72" y="{detail_y}" font-size="{dfs}" fill="{detail_color}">{detail}</text>
    </g>{chrome}</svg>"##
            )
        }
        Scene::Overview { rows, max_rows, overlay } => {
            let (bg, chrome) = alert_bg_and_chrome_key(overlay.as_ref());
            let mut body = String::new();
            let count = (*max_rows).clamp(2, 4);

            match count {
                2 => {
                    // 2 large stacked cards: full item name + huge bold mono timer.
                    let tops = [14, 73];
                    for (i, row) in rows.iter().take(2).enumerate() {
                        let y0 = tops[i];
                        if i > 0 {
                            body.push_str(r##"<path d="M12 69H132" stroke="#24334a" stroke-width="1.5"/>"##);
                        }
                        let lbl = label(&row.label, if row.goal { 10 } else { 12 });
                        let (flag, x) = (small_flag(row.goal, 27.0, y0 as f64 + 11.0, 0.72, &row.color), if row.goal { 37 } else { 21 });
                        let raw_val = &row.value_wide;
                        let vfs = match raw_val.chars().count() {
                            0..=5 => 30,
                            6 => 27,
                            7 => 24,
                            _ => 20,
                        };
                        let val = label(raw_val, 9);
                        let val_fill = if row.highlight { &row.color } else { "#ffffff" };
                        let pin_dot = if row.pinned {
                            format!(r##"<circle cx="127" cy="{}" r="3" fill="{}" opacity="0.85"/>"##, y0 + 9, row.color)
                        } else {
                            String::new()
                        };
                        body.push_str(&format!(
                            r##"<rect x="11" y="{y0}" width="5" height="49" rx="2.5" fill="{}"/>
    {pin_dot}{flag}
    <text x="{x}" y="{}" dy="0.32em" text-anchor="start" font-size="15" fill="{}">{lbl}</text>
    <text x="21" y="{}" dy="0.35em" text-anchor="start" font-family="Noto Sans Mono, DejaVu Sans Mono, monospace" font-size="{vfs}" fill="{val_fill}">{val}</text>"##,
                            row.color,
                            y0 + 11,
                            row.color,
                            y0 + 36,
                        ));
                    }
                }
                3 => {
                    // 3 medium stacked rows: full name on top + crisp 20–22px pure white mono below!
                    let tops = [12, 51, 90];
                    for (i, row) in rows.iter().take(3).enumerate() {
                        let y0 = tops[i];
                        if i > 0 {
                            let sep_y = y0 - 2;
                            body.push_str(&format!(r##"<path d="M12 {sep_y}H132" stroke="#223149" stroke-width="1"/>"##));
                        }
                        let lbl = label(&row.label, if row.goal { 11 } else { 13 });
                        let (flag, x) = (small_flag(row.goal, 25.0, y0 as f64 + 8.0, 0.62, &row.color), if row.goal { 34 } else { 20 });
                        let raw_val = &row.value_wide;
                        let vfs = match raw_val.chars().count() {
                            0..=6 => 22,
                            7 => 20,
                            _ => 17,
                        };
                        let val = label(raw_val, 9);
                        let val_fill = if row.highlight { &row.color } else { "#ffffff" };
                        let pin_dot = if row.pinned {
                            format!(r##"<circle cx="128" cy="{}" r="2.5" fill="{}" opacity="0.85"/>"##, y0 + 8, row.color)
                        } else {
                            String::new()
                        };
                        body.push_str(&format!(
                            r##"<rect x="11" y="{}" width="4.5" height="32" rx="2" fill="{}"/>
    {pin_dot}{flag}
    <text x="{x}" y="{}" dy="0.32em" text-anchor="start" font-size="13" fill="{}">{lbl}</text>
    <text x="20" y="{}" dy="0.35em" text-anchor="start" font-family="Noto Sans Mono, DejaVu Sans Mono, monospace" font-size="{vfs}" fill="{val_fill}">{val}</text>"##,
                            y0 + 2,
                            row.color,
                            y0 + 8,
                            row.color,
                            y0 + 25,
                        ));
                    }
                }
                _ => {
                    // 4 compact high-contrast horizontal rows inset safely for urgent borders.
                    let ys = [24, 53, 82, 111];
                    for (i, row) in rows.iter().take(4).enumerate() {
                        let y = ys[i];
                        if i > 0 {
                            let sep_y = y - 15;
                            body.push_str(&format!(r##"<path d="M12 {sep_y}H132" stroke="#223149" stroke-width="1"/>"##));
                        }
                        let val = label(&row.value, 8);
                        let val_fill = if row.highlight { &row.color } else { "#ffffff" };
                        let val_fs = match row.value.chars().count() {
                            0..=5 => 17,
                            6 => 15,
                            7 => 14,
                            _ => 12,
                        };
                        let mark = row_mark(row, 10, y, 20);
                        let lbl = label(&row.label, label_room(18.0, 133.0, 13.0, &row.value, val_fs.into()).min(8));
                        body.push_str(&format!(
                            r##"{mark}
    <text x="18" y="{y}" dy="0.32em" text-anchor="start" font-size="13" fill="#eaf1fa">{lbl}</text>
    <text x="133" y="{y}" dy="0.32em" text-anchor="end" font-family="Noto Sans Mono, DejaVu Sans Mono, monospace" font-size="{val_fs}" fill="{val_fill}">{val}</text>"##
                        ));
                    }
                }
            }
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="144" height="144" viewBox="0 0 144 144">
    <rect width="144" height="144" rx="15" fill="{bg}"/>
    <g font-family="Noto Sans, DejaVu Sans, sans-serif" font-weight="bold" transform="translate(0 4)">{body}</g>{chrome}</svg>"##
            )
        }
        Scene::Banner { notice, extra, bright } => {
            let (accent, glyph, dark_fg) = notice_palette(&notice.kind);
            let (bg, fg, sub_fg, border) = if *bright {
                let text = if dark_fg { BG_DARK } else { "#ffffff" };
                let sub = if dark_fg { "#253146" } else { "#ffe2e2" };
                (accent, text, sub, String::new())
            } else {
                (
                    BG_DARK,
                    accent,
                    "#e8f0fa",
                    format!(r##"<rect x="4" y="4" width="136" height="136" rx="13" fill="none" stroke="{accent}" stroke-width="7"/>"##),
                )
            };
            let title = label(&notice.title, 12);
            let (raw1, raw2) = wrap_two_lines_plain(&notice.detail, 12);
            let body = if let Some(r2) = raw2 {
                let fs = if raw1.chars().count().max(r2.chars().count()) <= 9 { 21 } else { 18 };
                let l1 = xml_escape(&raw1);
                let l2 = xml_escape(&r2);
                format!(
                    r#"<text x="72" y="75" font-size="{fs}" fill="{fg}">{l1}</text>
    <text x="72" y="99" font-size="{fs}" fill="{fg}">{l2}</text>"#
                )
            } else {
                let fs = match raw1.chars().count() {
                    0..=7 => 26,
                    8..=10 => 22,
                    _ => 18,
                };
                let l1 = xml_escape(&raw1);
                format!(r#"<text x="72" y="86" font-size="{fs}" fill="{fg}">{l1}</text>"#)
            };
            let footer = if *extra > 0 { format!("+{extra} more · Tap") } else { "Tap to clear".into() };
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="144" height="144" viewBox="0 0 144 144">
    <rect width="144" height="144" rx="15" fill="{bg}"/>
    {border}
    <g font-family="Noto Sans, DejaVu Sans, sans-serif" text-anchor="middle" font-weight="bold">
    <g transform="translate(72 19)" stroke="{fg}" color="{fg}">{}</g>
    <text x="72" y="48" font-size="16" fill="{fg}">{title}</text>
    {body}
    <text x="72" y="128" font-size="13" fill="{sub_fg}">{footer}</text>
    </g></svg>"##,
                glyph_svg(glyph)
            )
        }
    }
}

// ---------- 200×100 Stream Deck+ Dial Strip SVG renderers ----------

fn render_strip(scene: &Scene) -> String {
    match scene {
        Scene::Single { header, value, detail, detail_color, color, glyph, overlay } => {
            let (bg, chrome) = alert_bg_and_chrome_strip(overlay.as_ref());
            let vfs = match value.chars().count() {
                0..=5 => 38,
                6 => 34,
                7..=8 => 30,
                _ => 24,
            };
            let header = label(header, 14);
            let value = label(value, 10);
            let detail = label(detail, 20);
            let header_svg = format!(
                r#"<g transform="translate(22 18) scale(0.85)" stroke="{color}" color="{color}">{}</g>
    <text x="37" y="18" dy="0.35em" text-anchor="start" font-size="14" fill="{color}">{header}</text>"#,
                glyph_svg(*glyph)
            );
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100">
    <rect width="200" height="100" rx="10" fill="{bg}"/>
    <g font-family="Noto Sans, DejaVu Sans, sans-serif" font-weight="bold">
    {header_svg}
    <text x="100" y="51" dy="0.35em" text-anchor="middle" font-family="Noto Sans Mono, DejaVu Sans Mono, monospace" font-size="{vfs}" fill="#ffffff">{value}</text>
    <text x="100" y="79" dy="0.32em" text-anchor="middle" font-size="14" fill="{detail_color}">{detail}</text>
    </g>{chrome}</svg>"##
            )
        }
        Scene::Overview { rows, max_rows, overlay } => {
            let (bg, chrome) = alert_bg_and_chrome_strip(overlay.as_ref());
            let mut body = String::new();
            let count = (*max_rows).clamp(2, 4);
            let (ys, bar_h, lfs, vfs, lmax): (&[i32], i32, i32, i32, usize) = match count {
                2 => (&[27, 67], 28, 17, 23, 10),
                3 => (&[19, 47, 75], 20, 15, 18, 11),
                _ => (&[15, 36, 57, 78], 15, 13, 15, 12),
            };
            for (i, row) in rows.iter().take(count).enumerate() {
                let y = ys[i];
                if i > 0 {
                    let sep_y = (ys[i - 1] + y) / 2;
                    body.push_str(&format!(r##"<path d="M12 {sep_y}H188" stroke="#223149" stroke-width="1"/>"##));
                }
                let val = label(&row.value_wide, 9);
                let mark = row_mark(row, 9, y, bar_h);
                let lbl = label(&row.label, lmax.min(label_room(18.0, 190.0, lfs.into(), &row.value_wide, vfs.into())));
                let val_fill = if row.highlight { &row.color } else { "#ffffff" };
                let pin_mark = if row.pinned { "·" } else { "" };
                body.push_str(&format!(
                    r##"{mark}
    <text x="18" y="{y}" dy="0.33em" text-anchor="start" font-size="{lfs}" fill="#eaf1fa">{lbl}<tspan fill="{}">{pin_mark}</tspan></text>
    <text x="190" y="{y}" dy="0.33em" text-anchor="end" font-family="Noto Sans Mono, DejaVu Sans Mono, monospace" font-size="{vfs}" fill="{val_fill}">{val}</text>"##,
                    row.color
                ));
            }
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100">
    <rect width="200" height="100" rx="10" fill="{bg}"/>
    <g font-family="Noto Sans, DejaVu Sans, sans-serif" font-weight="bold">{body}</g>{chrome}</svg>"##
            )
        }
        Scene::Banner { notice, extra, bright } => {
            let (accent, glyph, dark_fg) = notice_palette(&notice.kind);
            let (bg, fg, sub_fg, border) = if *bright {
                let text = if dark_fg { BG_DARK } else { "#ffffff" };
                let sub = if dark_fg { "#253146" } else { "#ffe2e2" };
                (accent, text, sub, String::new())
            } else {
                (
                    BG_DARK,
                    accent,
                    "#e8f0fa",
                    format!(r##"<rect x="3" y="3" width="194" height="94" rx="9" fill="none" stroke="{accent}" stroke-width="6"/>"##),
                )
            };
            let title = label(&notice.title, 14);
            let raw_detail = truncate_plain(&notice.detail, 18);
            let dfs = if raw_detail.chars().count() <= 13 { 22 } else { 17 };
            let detail = xml_escape(&raw_detail);
            let footer = if *extra > 0 { format!("+{extra} more · Tap or press") } else { "Tap or press to clear".into() };
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100">
    <rect width="200" height="100" rx="10" fill="{bg}"/>
    {border}
    <g font-family="Noto Sans, DejaVu Sans, sans-serif" font-weight="bold">
    <g transform="translate(24 20) scale(0.9)" stroke="{fg}" color="{fg}">{}</g>
    <text x="108" y="20" dy="0.35em" text-anchor="middle" font-size="16" fill="{fg}">{title}</text>
    <text x="100" y="56" dy="0.35em" text-anchor="middle" font-size="{dfs}" fill="{fg}">{detail}</text>
    <text x="100" y="86" dy="0.3em" text-anchor="middle" font-size="12" fill="{sub_fg}">{footer}</text>
    </g></svg>"##,
                glyph_svg(glyph)
            )
        }
    }
}

fn active_notices(data: &Value, dismissed: &HashSet<NoticeId>, cfg: &Config) -> Vec<Notice> {
    let Some(arr) = data["notices"].as_array() else { return Vec::new() };
    let mut out = Vec::new();
    for item in arr {
        let Some(id) = notice_id(item) else { continue };
        if dismissed.contains(&id) {
            continue;
        }
        let kind = item["Kind"].as_str().unwrap_or("");
        let (enabled, priority) = match kind {
            "test" => (true, 8),
            // Something to do comes before news.
            "bank_full" | "stopped" | "done" | "rebuy_fail" | "short" => (cfg.notify_stops, 7),
            "pet" => (cfg.notify_pets, 6),
            "new_item" => {
                // The mod names the skill only when it made the item.
                let made = item["Skill"].as_str().is_some_and(|s| !s.is_empty());
                (cfg.new_items == NewItems::All || cfg.new_items == NewItems::Found && !made, 5)
            }
            "rare_drop" => {
                let ok = cfg.rare_drop_max_chance > 0.0
                    && item["Chance"].as_f64().is_none_or(|c| c.is_finite() && c <= cfg.rare_drop_max_chance + 1e-9);
                (ok, 4)
            }
            "slayer" | "mastery" => (cfg.notify_milestones, 2),
            "astro_max" => (cfg.notify_astro_max, 1),
            _ => (false, 0),
        };
        if !enabled {
            continue;
        }
        out.push(Notice {
            id,
            kind: kind.to_string(),
            title: item["Title"].as_str().unwrap_or("NOTICE").to_string(),
            detail: item["Detail"].as_str().unwrap_or("").to_string(),
            priority,
        });
    }
    out.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| b.id.cmp(&a.id)));
    out
}

/// The game has several currencies. The usual one has a short name.
fn currency(data: &Value) -> &str {
    match data["money"]["Currency"].as_str() {
        None | Some("" | "Gold Pieces") => "GP",
        Some(other) => other,
    }
}

fn ranching_attention_summary(ranch: &Value, cfg: &Config) -> Option<(String, String, bool)> {
    let sick = ranch["SickCount"].as_u64().unwrap_or(0);
    let hungry = ranch["HungryCount"].as_u64().unwrap_or(0);
    let low_maint = ranch["LowMaintenanceCount"].as_u64().unwrap_or(0);
    let pets = ranch["PetsNeeded"].as_u64().unwrap_or(0);
    if sick > 0 {
        return Some((format!("{sick} sick"), "Cure animal".into(), true));
    }
    if hungry > 0 {
        return Some(("Hungry".into(), format!("{hungry} pen{}", if hungry == 1 { "" } else { "s" }), true));
    }
    if let Some(pct) = num(ranch, "MinMaintenance").map(|m| m * 100.0)
        && pct <= cfg.ranch_maint_pct
    {
        return Some(("Repair".into(), format!("{}% condition", pct.round() as u64), false));
    }
    if pets > 0 && cfg.ranch_petting {
        let val = if pets == 1 { "1 pet".into() } else { format!("{pets} pets") };
        return Some((val, "Pet animals".into(), false));
    }
    // Something the counts don't tell. What they do tell was either shown above or isn't wanted.
    if ranch["Attention"] == true && low_maint == 0 && pets == 0 {
        return Some(("Check".into(), "Ranching".into(), false));
    }
    None
}

/// The colour of a stop condition. Nothing else has it.
const GOAL: &str = "#ff8fc7";

fn overview_rows(data: &Value, track: &CountdownTrack, now: u64, cfg: &Config, max_rows: usize) -> Vec<OverviewRow> {
    let mut pinned = Vec::new();
    let mut auto = Vec::new();
    let r = &data["reading"];
    let state = r["State"].as_str().unwrap_or("");
    let skill = r["Skill"].as_str().unwrap_or("");
    // A warned row has the colour of its border.
    let (crit, attn) = (cfg.alert_color(Severity::Critical), cfg.alert_color(Severity::Attention));

    let mut push = |row: OverviewRow| {
        if row.pinned {
            pinned.push(row);
        } else {
            auto.push(row);
        }
    };

    // 0: Active supply (the material that runs out first, as everything stops then) / Astrology Max
    if cfg.ov_active != OverviewMode::Off {
        let is_pin = cfg.ov_active == OverviewMode::Pin;
        // Nothing is learned any more when the game is closed.
        let unsure = track.limit_unsure && !away(data);
        if state == "active" || (state == "waiting" && (unsure || track.remaining("limit", now).is_some())) {
            let (potions, drains): (Vec<_>, Vec<_>) =
                track.active_drains_list(data, now).into_iter().partition(|(name, _)| track.is_potion(name));
            for (name, t) in potions.into_iter().filter(|_| cfg.potions) {
                let warn = track.runs_low(t, cfg);
                push(OverviewRow {
                    pinned: false,
                    pin_order: 0,
                    sort_key: t,
                    label: name,
                    value: track.stock_compact(t, now, cfg),
                    value_wide: track.stock(t, now, cfg),
                    color: (if warn { crit } else { "#ffbf56" }).into(),
                    highlight: warn,
                    goal: false,
                });
            }
            if unsure {
                // Not the time of the materials, which could be taken for this one.
                push(OverviewRow {
                    pinned: is_pin,
                    pin_order: 0,
                    sort_key: f64::MIN_POSITIVE,
                    label: track.limit.clone(),
                    value: "…".into(),
                    value_wide: "…".into(),
                    color: GOAL.into(),
                    highlight: false,
                    goal: true,
                });
            } else if let Some((name, t)) = drains.into_iter().next() {
                let warn = track.runs_low(t, cfg);
                push(OverviewRow {
                    pinned: is_pin,
                    pin_order: 0,
                    sort_key: t,
                    label: name,
                    value: track.stock_compact(t, now, cfg),
                    value_wide: track.stock(t, now, cfg),
                    color: (if warn { crit } else { "#ffbf56" }).into(),
                    highlight: warn,
                    goal: false,
                });
            } else if let Some(t) = track.remaining("limit", now) {
                let ends = |eta: String| if t > 0.0 { eta } else { "Done".into() };
                push(OverviewRow {
                    pinned: is_pin,
                    pin_order: 0,
                    sort_key: t,
                    label: track.limit.clone(),
                    value: ends(track.eta_compact(t, now, cfg)),
                    value_wide: ends(track.eta(t, now, cfg)),
                    color: GOAL.into(),
                    highlight: false,
                    goal: true,
                });
            } else if data["astrology"].is_object() {
                let astro = &data["astrology"];
                if astro["IsMaxed"].as_bool() == Some(true) {
                    push(OverviewRow {
                        pinned: is_pin,
                        pin_order: 0,
                        sort_key: 0.0,
                        label: "Astrology".into(),
                        value: "Maxed".into(),
                        value_wide: "Maxed".into(),
                        color: "#6bdcca".into(),
                        highlight: true,
                        goal: false,
                    });
                } else if let Some(t) = track.remaining("astro_max", now) {
                    push(OverviewRow {
                        pinned: is_pin,
                        pin_order: 0,
                        sort_key: t,
                        label: astro["Constellation"].as_str().filter(|s| !s.is_empty()).unwrap_or("Astro").to_string(),
                        value: track.eta_compact(t, now, cfg),
                        value_wide: track.eta(t, now, cfg),
                        color: "#c2a2ff".into(),
                        highlight: false,
                        goal: false,
                    });
                } else if is_pin {
                    push(OverviewRow {
                        pinned: true,
                        pin_order: 0,
                        sort_key: f64::MAX,
                        label: "Astrology".into(),
                        value: "Study".into(),
                        value_wide: "Studying".into(),
                        color: "#c2a2ff".into(),
                        highlight: false,
                        goal: false,
                    });
                }
            } else if is_pin {
                push(OverviewRow {
                    pinned: true,
                    pin_order: 0,
                    sort_key: f64::MAX,
                    label: if skill.is_empty() { "Supply".into() } else { skill.to_string() },
                    value: "No drain".into(),
                    value_wide: "No drain".into(),
                    color: "#ffbf56".into(),
                    highlight: false,
                    goal: false,
                });
            }
        } else if is_pin || (state == "idle" && !away(data)) {
            // Nothing is being done: that is worth a row, but not a warning.
            let word = match state {
                "idle" => "Idle",
                "paused" => "Paused",
                "waiting" => "Learning",
                _ => "No data",
            };
            push(OverviewRow {
                pinned: is_pin,
                pin_order: 0,
                sort_key: if is_pin { f64::MAX } else { f64::MIN_POSITIVE },
                label: if skill.is_empty() { "Activity".into() } else { skill.to_string() },
                value: word.into(),
                value_wide: word.into(),
                color: "#99b3ce".into(),
                highlight: false,
                goal: false,
            });
        }
    }

    // 1: Next Skill Level
    if cfg.ov_level != OverviewMode::Off {
        let is_pin = cfg.ov_level == OverviewMode::Pin;
        if state == "active"
            && let Some(t) = track.remaining("level", now)
            && (is_pin || !track.level_out_of_reach(data))
        {
            let lbl = match r["Target"].as_u64() {
                Some(n) if n > 0 => format!("Lvl {n}"),
                _ => "Level".into(),
            };
            push(OverviewRow {
                pinned: is_pin,
                pin_order: 1,
                sort_key: t,
                label: lbl,
                value: if t > 0.0 { track.eta_compact(t, now, cfg) } else { "Done".into() },
                value_wide: if t > 0.0 { track.eta(t, now, cfg) } else { "Done".into() },
                color: "#6bdcca".into(),
                highlight: false,
                goal: false,
            });
        } else if is_pin {
            let val = if state == "active" && r["Target"].as_u64() == Some(0) {
                "Max"
            } else if state == "active" {
                "No XP"
            } else {
                "Idle"
            };
            push(OverviewRow {
                pinned: true,
                pin_order: 1,
                sort_key: f64::MAX,
                label: "Level".into(),
                value: val.into(),
                value_wide: val.into(),
                color: "#6bdcca".into(),
                highlight: false,
                goal: false,
            });
        }
    }

    // 2: Farming
    if cfg.ov_farming != OverviewMode::Off && data["farming"].is_object() {
        let is_pin = cfg.ov_farming == OverviewMode::Pin;
        let crops = wanted_crops(data, now, cfg);
        let ready = ready_crops(&crops);
        let empty = crops.iter().map(|c| c.empty).sum::<u64>();
        if let Some(n) = Some(empty).filter(|n| *n > 0 && cfg.empty_plots) {
            push(OverviewRow {
                pinned: false,
                pin_order: 2,
                sort_key: 0.0,
                label: "Plots".into(),
                value: format!("{n} empty"),
                value_wide: format!("{n} empty"),
                color: "#54e6a1".into(),
                highlight: true,
                goal: false,
            });
        }
        if let Some((n, name, at_least)) = &ready {
            let value = if *at_least || *n == 1 || *n > 9 { "Ready".into() } else { format!("{n} ready") };
            push(OverviewRow {
                pinned: is_pin,
                pin_order: 2,
                sort_key: 0.0,
                label: name.clone(),
                value: value.clone(),
                value_wide: value,
                color: attn.into(),
                highlight: true,
                goal: false,
            });
        }
        let growing: Vec<(&Crop, f64)> = crops.iter().filter_map(|c| Some((c, track.left(track.crops.get(&c.key())?, now)))).collect();
        // One of them is shown: of the highest priority the soonest, but not one that is too far away to show.
        let near = growing.iter().any(|(_, t)| *t <= cfg.overview_max_sec);
        let next = (growing.iter().enumerate())
            .filter(|(_, (_, t))| !near || *t <= cfg.overview_max_sec)
            .min_by(|(_, (a, s)), (_, (b, t))| cfg.crop_rank(&a.kind).cmp(&cfg.crop_rank(&b.kind)).then_with(|| s.total_cmp(t)))
            .map(|(i, _)| i)
            .filter(|_| ready.is_none());
        for (i, (crop, t)) in growing.iter().enumerate().filter(|(i, _)| cfg.later || next == Some(*i)) {
            push(OverviewRow {
                pinned: is_pin && next == Some(i),
                pin_order: 2,
                sort_key: *t,
                label: if crop.name.is_empty() { "Crop".into() } else { crop.name.clone() },
                value: track.eta_compact(*t, now, cfg),
                value_wide: track.eta(*t, now, cfg),
                color: "#54e6a1".into(),
                highlight: false,
                goal: false,
            });
        }
        if is_pin && ready.is_none() && next.is_none() {
            push(OverviewRow {
                pinned: true,
                pin_order: 2,
                sort_key: f64::MAX,
                label: "Farm".into(),
                value: "Clear".into(),
                value_wide: "All clear".into(),
                color: "#54e6a1".into(),
                highlight: false,
                goal: false,
            });
        }
    }

    // 3: Wine
    if cfg.ov_wine != OverviewMode::Off {
        let is_pin = cfg.ov_wine == OverviewMode::Pin;
        if let Some(t) = track.remaining("wine", now) {
            let warn = cfg.wine_warn_sec > 0.0 && t <= cfg.wine_warn_sec;
            let item = data["wine"]["Item"].as_str().filter(|s| !s.is_empty()).unwrap_or("Wine");
            push(OverviewRow {
                pinned: is_pin,
                pin_order: 3,
                sort_key: t,
                label: item.to_string(),
                value: track.stock_compact(t, now, cfg),
                value_wide: track.stock(t, now, cfg),
                color: (if warn { crit } else { "#c2a2ff" }).into(),
                highlight: warn,
                goal: false,
            });
        } else if is_pin {
            push(OverviewRow {
                pinned: true,
                pin_order: 3,
                sort_key: f64::MAX,
                label: "Wine".into(),
                value: "None".into(),
                value_wide: "No usage".into(),
                color: "#c2a2ff".into(),
                highlight: false,
                goal: false,
            });
        }
    }

    // 4: Ranching
    if cfg.ov_ranching != OverviewMode::Off && data["ranching"].is_object() {
        let is_pin = cfg.ov_ranching == OverviewMode::Pin;
        let ranch = &data["ranching"];
        let has_attention = if let Some((val, _, urgent)) = ranching_attention_summary(ranch, cfg) {
            push(OverviewRow {
                pinned: is_pin,
                pin_order: 4,
                sort_key: 0.0,
                label: "Ranch".into(),
                value: val.clone(),
                value_wide: val,
                color: (if urgent { crit } else { attn }).into(),
                highlight: true,
                goal: false,
            });
            true
        } else {
            false
        };
        if let Some(t) = track.remaining("food", now) {
            let warn = cfg.food_warn_sec > 0.0 && t <= cfg.food_warn_sec;
            if !has_attention || warn {
                let food = ranch["FoodItem"].as_str().filter(|s| !s.is_empty()).unwrap_or("Food");
                push(OverviewRow {
                    pinned: is_pin && !has_attention,
                    pin_order: 4,
                    sort_key: t,
                    label: food.to_string(),
                    value: track.stock_compact(t, now, cfg),
                    value_wide: track.stock(t, now, cfg),
                    color: (if warn { crit } else { "#60bfff" }).into(),
                    highlight: warn,
                    goal: false,
                });
            }
        } else if is_pin && !has_attention {
            push(OverviewRow {
                pinned: true,
                pin_order: 4,
                sort_key: f64::MAX,
                label: "Ranch".into(),
                value: "OK".into(),
                value_wide: "All good".into(),
                color: "#60bfff".into(),
                highlight: false,
                goal: false,
            });
        }
    }

    // 5: Auto-buy GP
    if cfg.ov_money != OverviewMode::Off {
        let is_pin = cfg.ov_money == OverviewMode::Pin;
        if let Some(t) = track.remaining("money", now) {
            let warn = cfg.money_warn_sec > 0.0 && t <= cfg.money_warn_sec;
            push(OverviewRow {
                pinned: is_pin,
                pin_order: 5,
                sort_key: t,
                label: currency(data).into(),
                value: track.stock_compact(t, now, cfg),
                value_wide: track.stock(t, now, cfg),
                color: (if warn { crit } else { "#ffbf56" }).into(),
                highlight: warn,
                goal: false,
            });
        } else if let Some(net) = data["money"]["NetPerHour"].as_f64() {
            let r = format_rate(net);
            push(OverviewRow {
                pinned: is_pin,
                pin_order: 5,
                sort_key: f64::MAX,
                label: format!("{} net", currency(data)),
                value: r.clone(),
                value_wide: r,
                color: "#54e6a1".into(),
                highlight: false,
                goal: false,
            });
        } else if is_pin {
            push(OverviewRow {
                pinned: true,
                pin_order: 5,
                sort_key: f64::MAX,
                label: currency(data).into(),
                value: "OK".into(),
                value_wide: "No drain".into(),
                color: "#54e6a1".into(),
                highlight: false,
                goal: false,
            });
        }
    }

    // 6: How long a closed game still makes progress
    if away(data) {
        let t = ((away_until(data) - now as f64) / 1000.0).max(0.0);
        let full = t <= 0.0;
        push(OverviewRow {
            pinned: false,
            pin_order: 6,
            sort_key: t,
            label: "Limit".into(),
            value: if full { "Full".into() } else { track.eta_compact(t, now, cfg) },
            value_wide: if full { "Full".into() } else { track.eta(t, now, cfg) },
            color: (if full { "#ff983e" } else { "#99b3ce" }).into(),
            highlight: full,
            goal: false,
        });
    }

    pinned.sort_by_key(|r| r.pin_order);
    auto.sort_by(|a, b| a.sort_key.total_cmp(&b.sort_key));
    let wanted = |r: &OverviewRow| r.highlight || r.sort_key <= cfg.overview_max_sec;
    if pinned.is_empty() && !auto.iter().any(wanted) {
        auto.truncate(1); // rather the soonest one than an empty key
    } else {
        auto.retain(wanted);
    }

    let mut result = Vec::new();
    for row in pinned.into_iter().take(max_rows) {
        result.push(row);
    }
    if result.len() < max_rows {
        let need = max_rows - result.len();
        for row in auto.into_iter().take(need) {
            result.push(row);
        }
    }
    result
}

/// The row that `warning` is about, also when its timer is set to Never.
fn warned_row(data: &Value, track: &CountdownTrack, now: u64, cfg: &Config, warning: &Alert) -> Option<OverviewRow> {
    let (order, label) = match warning.kind {
        "active" => (0, warning.detail.as_str()),
        "farm" if warning.detail == "Harvest crops" => (2, "Farm"),
        "farm" => (2, warning.detail.as_str()),
        "wine" => (3, warning.detail.as_str()),
        "ranch" => (4, "Ranch"),
        "food" => (4, warning.detail.as_str()),
        "money" => (5, currency(data)),
        _ => return None,
    };
    let shown = |mode: OverviewMode| if mode == OverviewMode::Off { OverviewMode::Auto } else { mode };
    let all = Config {
        ov_active: shown(cfg.ov_active),
        ov_farming: shown(cfg.ov_farming),
        ov_wine: shown(cfg.ov_wine),
        ov_ranching: shown(cfg.ov_ranching),
        ov_money: shown(cfg.ov_money),
        ..cfg.clone()
    };
    let rows = overview_rows(data, track, now, &all, usize::MAX);
    rows.into_iter().find(|r| r.highlight && r.pin_order == order && r.label == label)
}

/// Make sure that the thing a warning is about is on the key. The row that can wait longest makes room.
fn keep_warned(rows: &mut Vec<OverviewRow>, warned: OverviewRow, max_rows: usize) {
    if rows.iter().any(|r| r.pin_order == warned.pin_order && r.label == warned.label) {
        return;
    }
    rows.truncate(max_rows.saturating_sub(1));
    let place = rows.iter().position(|r| !r.pinned && r.sort_key > warned.sort_key).unwrap_or(rows.len());
    rows.insert(place, OverviewRow { pinned: false, ..warned });
}

/// Every alert that applies now, the most urgent first.
fn current_alerts(data: &Value, track: &CountdownTrack, now: u64, cfg: &Config) -> Vec<Alert> {
    // While the game is closed there are only timers.
    if away(data) {
        return Vec::new();
    }
    let mut candidates: Vec<Alert> = Vec::new();
    let r = &data["reading"];

    if r["State"].as_str() == Some("active")
        && let Some((res, t)) = track.supply(data, now, cfg)
        && track.runs_low(t, cfg)
    {
        candidates.push(Alert {
            kind: "active",
            about: r["Skill"].as_str().unwrap_or("").into(),
            severity: Severity::Critical,
            eta_sec: t,
            header: "RUNS OUT".into(),
            value: track.stock(t, now, cfg),
            detail: res,
            glyph: Glyph::Gem,
        });
    }

    if cfg.wine_warn_sec > 0.0
        && let Some(t) = track.remaining("wine", now)
        && t <= cfg.wine_warn_sec
    {
        let item = data["wine"]["Item"].as_str().unwrap_or("Wine");
        candidates.push(Alert {
            kind: "wine",
            about: String::new(),
            severity: Severity::Critical,
            eta_sec: t,
            header: "WINE LOW".into(),
            value: track.stock(t, now, cfg),
            detail: item.into(),
            glyph: Glyph::Wine,
        });
    }

    if cfg.food_warn_sec > 0.0
        && let Some(t) = track.remaining("food", now)
        && t <= cfg.food_warn_sec
    {
        let item = data["ranching"]["FoodItem"].as_str().unwrap_or("Food");
        candidates.push(Alert {
            kind: "food",
            about: String::new(),
            severity: Severity::Critical,
            eta_sec: t,
            header: "FOOD LOW".into(),
            value: track.stock(t, now, cfg),
            detail: item.into(),
            glyph: Glyph::Paw,
        });
    }

    if cfg.money_warn_sec > 0.0
        && let Some(t) = track.remaining("money", now)
        && t <= cfg.money_warn_sec
    {
        let net = data["money"]["NetPerHour"].as_f64().unwrap_or(0.0);
        candidates.push(Alert {
            kind: "money",
            about: String::new(),
            severity: Severity::Critical,
            eta_sec: t,
            header: if currency(data) == "GP" { "GP LOW".into() } else { "MONEY LOW".into() },
            value: track.stock(t, now, cfg),
            detail: format!("{} net", format_rate(net)),
            glyph: Glyph::Coin,
        });
    }

    if cfg.alert_farming_ready
        && let Some((ready, name, _)) = ready_crops(&wanted_crops(data, now, cfg))
    {
        let val = format!("{ready} plot{}", if ready == 1 { "" } else { "s" });
        candidates.push(Alert {
            kind: "farm",
            about: String::new(),
            severity: Severity::Attention,
            eta_sec: 0.0,
            header: "FARM READY".into(),
            value: val,
            detail: if name == "Farm" { "Harvest crops".into() } else { name },
            glyph: Glyph::Leaf,
        });
    }

    let ranch = &data["ranching"];
    if cfg.alert_ranch_attention
        && ranch.is_object()
        && let Some((val, detail, critical)) = ranching_attention_summary(ranch, cfg)
    {
        candidates.push(Alert {
            kind: "ranch",
            about: String::new(),
            severity: if critical { Severity::Critical } else { Severity::Attention },
            eta_sec: if critical { 0.0 } else { 1.0 },
            header: "RANCHING".into(),
            value: val,
            detail,
            glyph: if critical { Glyph::Alert } else { Glyph::Paw },
        });
    }

    candidates.sort_by(|a, b| b.severity.cmp(&a.severity).then_with(|| a.eta_sec.total_cmp(&b.eta_sec)));
    candidates
}

fn preview_alert() -> Alert {
    Alert {
        kind: "preview",
        about: String::new(),
        severity: Severity::Critical,
        eta_sec: 42.0,
        header: "TEST WARNING".into(),
        value: "0:42".into(),
        detail: "Just a test".into(),
        glyph: Glyph::Alert,
    }
}

fn make_overlay(alert: Option<&Alert>, cfg: &Config, now: u64) -> Option<AlertOverlay> {
    let a = alert?;
    if cfg.alert_style == AlertStyle::Off {
        return None;
    }
    let blink_on = if cfg.alert_style.blinks() { (now / 1000) % 2 == 0 } else { true };
    Some(AlertOverlay { color: cfg.alert_color(a.severity).to_string(), style: cfg.alert_style, blink_on })
}

/// `warning` is the alert to show, if any.
fn build_scene(
    data: &Value,
    track: &CountdownTrack,
    now: u64,
    dismissed: &HashSet<NoticeId>,
    cfg: &Config,
    encoder: bool,
    warning: Option<&Alert>,
) -> Scene {
    let overlay = make_overlay(warning, cfg, now);
    let previewing = warning.is_some_and(|a| a.kind == "preview");
    let single = |header: &str, value: &str, detail: &str, color: &str, glyph: Glyph, overlay: Option<AlertOverlay>| Scene::Single {
        header: header.into(),
        value: value.into(),
        detail: detail.into(),
        detail_color: "#e8f0fa".into(),
        color: color.into(),
        glyph,
        overlay,
    };
    let status = |value: &str, detail: &str, overlay| single("MELVOR II", value, detail, "#99b3ce", Glyph::Gem, overlay);

    if !fresh(data, now) {
        return status(OFFLINE, if previewing { "Just a test" } else { "No signal" }, overlay.filter(|_| previewing));
    }
    let state = data["reading"]["State"].as_str().unwrap_or("");
    if state == "menu" {
        return status("Menu", "Pick a save", overlay);
    }

    let pending = active_notices(data, dismissed, cfg);
    if !previewing && let Some(top) = pending.first() {
        let bright = !cfg.pulse_notices || (now / 1000) % 2 == 0;
        return Scene::Banner { notice: top.clone(), extra: pending.len() - 1, bright };
    }

    if cfg.alert_style == AlertStyle::Takeover
        && let Some(a) = warning
    {
        return single(&a.header, &a.value, &a.detail, cfg.alert_color(a.severity), a.glyph, overlay);
    }

    let max_rows = cfg.overview_rows.resolve(encoder);
    let mut rows = overview_rows(data, track, now, cfg, max_rows);
    // What comes after these, however far away.
    let after = |shown: &[OverviewRow]| {
        let all = Config { overview_max_sec: f64::INFINITY, later: true, ..cfg.clone() };
        let mut rows = overview_rows(data, track, now, &all, usize::MAX);
        rows.retain(|r| !shown.iter().any(|s| s.pin_order == r.pin_order && s.label == r.label && s.sort_key == r.sort_key));
        rows
    };
    if cfg.later {
        rows = after(&rows);
        rows.truncate(max_rows);
        if rows.is_empty() {
            return status("That's all", "No later timers", overlay);
        }
    } else if let Some(row) = warning.and_then(|w| warned_row(data, track, now, cfg, w)) {
        keep_warned(&mut rows, row, max_rows);
    }
    match &rows[..] {
        [] => {
            let skill = data["reading"]["Skill"].as_str().unwrap_or("");
            match state {
                "idle" => status("Idle", "No action", overlay),
                "paused" => status("Paused", skill, overlay),
                "waiting" => status("Learning", skill, overlay),
                "unsupported" => status("No data", skill, overlay),
                _ => status("All clear", "No timers", overlay),
            }
        }
        [row] => {
            let usual = [Glyph::Gem, Glyph::Chevron, Glyph::Leaf, Glyph::Wine, Glyph::Paw, Glyph::Coin, Glyph::Gem][row.pin_order];
            let glyph = if row.goal { Glyph::Flag } else { usual };
            let next = after(&rows).into_iter().find(|r| !cfg.later && r.sort_key > 0.0 && r.sort_key < f64::MAX);
            let todo = match (row.pin_order, row.label.as_str()) {
                _ if row.sort_key > 0.0 || row.value == "Done" => "",
                (2, "Plots") => "Plant",
                (2, _) => "Harvest",
                _ => "Now",
            };
            let mut scene = single(&row.label, &row.value_wide, todo, &row.color, glyph, overlay);
            // Always two timers: of the second one only the time, in its colour.
            if let (Scene::Single { detail, detail_color, .. }, Some(next)) = (&mut scene, next) {
                (*detail, *detail_color) = (next.value_wide, next.color);
            }
            scene
        }
        _ => {
            let max_rows = rows.len().clamp(2, max_rows);
            Scene::Overview { rows, max_rows, overlay }
        }
    }
}

/// An alert that has been seen on a key.
struct AlertState {
    about: String,
    severity: Severity,
    /// When it was first missing. It is forgotten only after ALERT_GONE, so that a timer
    /// wobbling around its limit doesn't sound and blink again each time.
    absent: Option<Instant>,
    snoozed: bool,
}
/// How long a tap shows the later timers.
const PEEK: Duration = Duration::from_secs(15);
const ALERT_GONE: Duration = Duration::from_secs(60);

/// What a key remembers while its page or profile isn't shown.
#[derive(Default)]
struct Memory {
    dismissed: HashSet<NoticeId>,
    alerts: HashMap<&'static str, AlertState>,
}

impl Memory {
    /// Note the alerts that apply now. Returns whether one of them is new, about something else or has become critical.
    fn note(&mut self, alerts: &[Alert], now: Instant) -> bool {
        let mut news = false;
        for a in alerts {
            match self.alerts.get_mut(a.kind) {
                Some(s) if s.about == a.about && s.severity >= a.severity => s.absent = None,
                _ => {
                    let new = AlertState { about: a.about.clone(), severity: a.severity, absent: None, snoozed: false };
                    self.alerts.insert(a.kind, new);
                    news = true;
                }
            }
        }
        self.alerts
            .retain(|kind, s| alerts.iter().any(|a| a.kind == *kind) || now.duration_since(*s.absent.get_or_insert(now)) < ALERT_GONE);
        news
    }
}

struct Key {
    context: Value,
    controller: String,
    settings: Value,
    cfg: Config,
    visible: bool,
    last: String,
    layout_sent: bool,
    pressed: Option<Instant>,
    held: bool,
    /// It was held: start the game if it is closed.
    start: bool,
    mem: Memory,
    /// Notices up to this time have had their sound.
    sounded_at: u64,
    /// Nothing sounds the first time a key is drawn: what it shows was there already.
    first: bool,
    /// The alert that is shown. A tap clears it.
    warning: Option<&'static str>,
    preview_until: Option<Instant>,
    /// Until then the list has the later timers instead.
    peek_until: Option<Instant>,
}

impl Key {
    fn new(context: Value, controller: String, settings: Value) -> Self {
        let cfg = Config::from(&settings);
        Self {
            context,
            controller,
            settings,
            cfg,
            visible: true,
            last: String::new(),
            layout_sent: false,
            pressed: None,
            held: false,
            start: false,
            mem: Memory::default(),
            sounded_at: 0,
            first: true,
            warning: None,
            preview_until: None,
            peek_until: None,
        }
    }

    fn is_encoder(&self) -> bool {
        self.controller == "Encoder"
    }

    fn dismiss_all(&mut self, data: &Value) {
        self.mem.dismissed.extend(data["notices"].as_array().into_iter().flatten().filter_map(notice_id));
    }

    fn snooze(&mut self, kind: &str) {
        if let Some(s) = self.mem.alerts.get_mut(kind) {
            s.snoozed = true;
        }
    }

    fn is_preview_active(&self) -> bool {
        self.preview_until.is_some_and(|t| Instant::now() < t)
    }

    /// A short press or tap: clear the banner, or else the warning. With neither, look at the later timers, or stop looking.
    fn tap(&mut self, data: &Value) {
        if self.is_preview_active() {
            self.preview_until = None;
        } else if let Some(top) = active_notices(data, &self.mem.dismissed, &self.cfg).first() {
            self.mem.dismissed.insert(top.id);
        } else if let Some(kind) = self.warning.take() {
            self.snooze(kind);
        } else {
            self.peek_until = if self.peeking() { None } else { Some(Instant::now() + PEEK) };
        }
    }

    fn peeking(&self) -> bool {
        self.peek_until.is_some_and(|t| Instant::now() < t)
    }

    /// A long press, or the dial pressed: clear everything.
    fn clear_all(&mut self, data: &Value) {
        self.dismiss_all(data);
        self.mem.alerts.values_mut().for_each(|s| s.snoozed = true);
        self.peek_until = None;
        self.preview_until = None;
    }

    /// The key or the strip was held. Turning the dial's knob into a start button would be too easy to hit.
    fn hold(&mut self, data: &Value) {
        self.clear_all(data);
        self.start = self.cfg.hold_starts;
    }

    /// Bring the key up to date. Returns what to show and whether to play its sound.
    fn update(&mut self, data: &Value, track: &CountdownTrack, now: u64) -> (Scene, bool) {
        let now_i = Instant::now();
        let valid = fresh(data, now);
        let mut sound = false;
        if valid && !away(data) {
            // A notice that has left the list never comes back. While there is no reading, remember them all.
            let listed: HashSet<NoticeId> = data["notices"].as_array().into_iter().flatten().filter_map(notice_id).collect();
            self.mem.dismissed.retain(|id| listed.contains(id));
        }

        let pending = active_notices(data, &self.mem.dismissed, &self.cfg);
        if let Some(newest) = pending.iter().map(|n| n.id.1).max().filter(|at| *at > self.sounded_at) {
            sound |= self.cfg.sound_on_banner;
            self.sounded_at = newest;
        }
        let alerts = if valid { current_alerts(data, track, now, &self.cfg) } else { Vec::new() };
        if valid {
            sound |= self.mem.note(&alerts, now_i);
        }
        let preview = self.is_preview_active().then(preview_alert);
        if preview.is_none() {
            self.preview_until = None;
        }
        // One that was cleared stays away until it has been over for a while, or gets worse.
        let warning = preview.as_ref().or_else(|| alerts.iter().find(|a| !self.mem.alerts.get(a.kind).is_some_and(|s| s.snoozed)));
        self.warning = warning.map(|a| a.kind);
        let peek = self.peeking().then(|| Config { later: true, ..self.cfg.clone() });
        let cfg = peek.as_ref().unwrap_or(&self.cfg);
        let scene = build_scene(data, track, now, &self.mem.dismissed, cfg, self.is_encoder(), warning);
        // Only a first drawing with readings settles what "was there already".
        if valid && std::mem::take(&mut self.first) {
            sound = false;
        }
        (scene, sound)
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn next_wait(keys: &HashMap<String, Key>) -> Duration {
    if !keys.values().any(|k| k.visible) {
        // A hidden key still follows the game, to know its last readings when it closes.
        return Duration::from_secs(if keys.is_empty() { 3600 } else { 20 });
    }
    let mut wait = Duration::from_millis(1000 - now_ms() % 1000 + 10);
    for k in keys.values().filter(|k| k.visible) {
        let mut wake_in = |left: Duration| wait = wait.min(left.max(Duration::from_millis(10)));
        if let Some(t) = k.pressed
            && !k.held
        {
            wake_in(HOLD.saturating_sub(t.elapsed()));
        }
        if let Some(until) = k.peek_until.filter(|t| *t > Instant::now()) {
            wake_in(until.saturating_duration_since(Instant::now()));
        }
        if let Some(until) = k.preview_until {
            wake_in(until.saturating_duration_since(Instant::now()));
        }
    }
    wait
}

fn handle(keys: &mut HashMap<String, Key>, deck: &Deck, event: Value, data: &Value) {
    if event.event() == "systemDidWakeUp" {
        for k in keys.values_mut() {
            k.pressed = None;
            k.last.clear();
        }
        return;
    }
    if event.action() != ACTION {
        return;
    }
    let context = event.context();
    if event.event() == "sendToPlugin" && event["payload"]["cmd"] == "crops" {
        deck.send_to_pi(&context, ACTION, json!({"crops": growing(data, now_ms())}));
        return;
    }
    let id = context.to_string();
    if event.event() == "willAppear" {
        let mut key = Key::new(context, event.controller().to_string(), event.settings());
        if let Some(before) = keys.remove(&id) {
            key.mem = before.mem;
        }
        keys.insert(id, key);
        return;
    }
    let Some(k) = keys.get_mut(&id).filter(|k| k.visible) else {
        if event.event() == "sendToPlugin" && event["payload"]["cmd"] == "testSound" {
            play_sound(event["payload"]["sound"].as_str().unwrap_or("chime"));
        }
        return;
    };
    match event.event() {
        "willDisappear" => k.visible = false,
        "didReceiveSettings" => {
            k.settings = event.settings();
            k.cfg = Config::from(&k.settings);
            k.last.clear();
        }
        "sendToPlugin" => match event["payload"]["cmd"].as_str() {
            Some("testSound") => play_sound(event["payload"]["sound"].as_str().unwrap_or("chime")),
            Some("previewAlert") => {
                k.preview_until = Some(Instant::now() + Duration::from_secs(5));
                k.last.clear();
                play_sound(&k.cfg.alert_sound);
            }
            _ => {}
        },
        "keyDown" => {
            k.pressed = Some(Instant::now());
            k.held = false;
        }
        "keyUp" => {
            if k.pressed.take().is_some() && !std::mem::take(&mut k.held) {
                k.tap(data);
            }
        }
        "dialDown" => {
            k.clear_all(data);
            deck.show_ok(&k.context);
        }
        "touchTap" => {
            if event["payload"]["hold"].as_bool().unwrap_or(false) {
                k.hold(data);
                deck.show_ok(&k.context);
            } else {
                k.tap(data);
            }
        }
        _ => (),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    deck_sdk::leave_plugin_dir();
    let (deck, rx) = deck_sdk::connect(&deck_sdk::Args::parse())?;
    let mut keys: HashMap<String, Key> = HashMap::new();
    let mut feed = Feed::default();
    let mut track = CountdownTrack::default();
    let mut connected = false;
    let mut started: Option<Instant> = None;
    let mut latest_data = Value::Null;
    let mut last_seen = LastSeen::load(LastSeen::default_file());

    loop {
        match rx.recv_timeout(next_wait(&keys)) {
            Ok(event) => {
                if event.event() == "systemDidWakeUp" {
                    track.clear(); // the countdowns were anchored to the time before the sleep
                }
                handle(&mut keys, &deck, event, &latest_data);
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => (),
        }
        let live = feed.read(now_ms());
        let now = now_ms();
        latest_data = last_seen.follow(live, now);
        if !keys.values().any(|k| k.visible) {
            continue;
        }
        let valid = fresh(&latest_data, now) && !away(&latest_data);
        if connected != valid {
            connected = valid;
            deck.log(if valid {
                "MelvorDeck Monitor: receiving live timer readings"
            } else {
                "MelvorDeck Monitor: timer readings stopped"
            });
        }
        track.ingest(&latest_data, now);

        // Several keys may want the same sound at the same moment: play it once.
        let mut sounds: HashSet<String> = HashSet::new();
        for key in keys.values_mut().filter(|k| k.visible) {
            if !key.held && key.pressed.is_some_and(|t| t.elapsed() >= HOLD) {
                key.held = true;
                key.hold(&latest_data);
                deck.show_ok(&key.context);
            }
            if std::mem::take(&mut key.start) && started.is_none_or(|t| t.elapsed() > START_AGAIN) && !game_running() {
                started = Some(Instant::now());
                if let Err(e) = start_game() {
                    deck.log(&format!("MelvorDeck Monitor: could not run steam: {e}"));
                    deck.show_alert(&key.context);
                }
            }
            let (scene, sound) = key.update(&latest_data, &track, now);
            if sound {
                sounds.insert(key.cfg.alert_sound.clone());
            }
            let svg = if key.is_encoder() { render_strip(&scene) } else { render_key(&scene) };
            if svg == key.last {
                continue;
            }
            if !key.is_encoder() {
                deck.set_image(&key.context, &svg_data_uri(&svg));
            } else {
                if !std::mem::replace(&mut key.layout_sent, true) {
                    deck.set_feedback_layout(&key.context, STRIP_LAYOUT);
                }
                deck.set_feedback(&key.context, json!({"canvas": {"value": svg_data_uri(&svg)}}));
            }
            key.last = svg;
        }
        sounds.iter().for_each(|s| play_sound(s));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_game_by_its_program_name_in_any_folder() {
        assert!(game_file(std::process::id(), GAME).is_none());
        let me = std::env::current_exe().unwrap();
        let file = game_file(std::process::id(), me.file_name().unwrap().to_str().unwrap()).unwrap();
        assert!(file.ends_with(NAME) && file.starts_with(format!("/proc/{}/root", std::process::id())));
    }

    #[test]
    fn adaptive_precision_formatting() {
        assert_eq!(format_eta(0.0), "0:00");
        assert_eq!(format_eta(59.1), "1:00");
        assert_eq!(format_eta(1741.6), "29:02");
        assert_eq!(format_eta(3599.0), "59:59");
        assert_eq!(format_eta(3600.0), "1h 00m");
        assert_eq!(format_eta(4.0 * 3600.0 + 12.0 * 60.0), "4h 12m");
        assert_eq!(format_eta(86400.0), "1d 00h");
        assert_eq!(format_eta(158310.0), "1d 19h");
        assert_eq!(format_eta(999.0 * 86400.0), ">999d");
    }

    #[test]
    fn overview_first_material_and_pinned_rows() {
        let mut track = CountdownTrack::default();
        let data = json!({
            "version": 1,
            "at": 10000,
            "reading": {"State": "active", "Skill": "Cooking", "Resource": "Sweet Dough", "Seconds": 464.0, "LevelSkill": "Cooking", "Target": 80, "LevelSeconds": 7200.0},
            "activeDrains": [
                {"Name": "Sweet Dough", "Seconds": 464.0},
                {"Name": "Cherries", "Seconds": 1200.0},
                {"Name": "Milk", "Seconds": 2400.0},
                {"Name": "Flour", "Seconds": 5000.0}
            ],
            "wine": {"Item": "Wine", "Seconds": 161233.0, "Stock": 1798, "PerDay": 963.0},
            "farming": {"Attention": false, "ReadyCount": 0, "NextSeconds": 9850.0, "NextCrop": "Apple Tree"},
            "money": {"Currency": "GP", "Balance": 500000.0, "IncomePerHour": 0.0, "SpendPerHour": 11000.0, "NetPerHour": -11000.0, "Seconds": 78900.0}
        });
        track.ingest(&data, 10000);

        // Of the four materials only the first to run out, then the rest. The level is out of reach by then.
        let cfg_single = Config::from(&json!({"overviewRows": "4", "overviewMaxHours": 0, "ovLevel": "auto"}));
        let rows_single = overview_rows(&data, &track, 10000, &cfg_single, 4);
        assert_eq!(rows_single[0].label, "Sweet Dough");
        assert_eq!(rows_single[1].label, "Apple Tree");
        assert_eq!(rows_single[2].label, "GP");
        assert_eq!(rows_single[3].label, "Wine");

        // Pin Wine (44h away!) + GP (21h away!) into a 3-row overview:
        // Wine & GP stay pinned at the top, 3rd slot fills with soonest auto item (Sweet Dough)!
        let cfg_pin = Config::from(&json!({"overviewRows": "3", "ovWine": "pin", "ovMoney": "pin"}));
        let rows_pin = overview_rows(&data, &track, 10000, &cfg_pin, 3);
        assert_eq!(rows_pin.len(), 3);
        assert_eq!(rows_pin[0].label, "Wine");
        assert!(rows_pin[0].pinned);
        assert_eq!(rows_pin[1].label, "GP");
        assert!(rows_pin[1].pinned);
        assert_eq!(rows_pin[2].label, "Sweet Dough");
        assert!(!rows_pin[2].pinned);
    }

    #[test]
    fn urgent_border_blinks_and_supports_takeover() {
        let mut track = CountdownTrack::default();
        let data = json!({
            "version": 1,
            "at": 10000,
            "reading": {"State": "active", "Skill": "Cooking", "Resource": "Sweet Dough", "Seconds": 300.0, "LevelSkill": "Cooking", "Target": 80, "LevelSeconds": 7200.0},
            "farming": {"Attention": false, "ReadyCount": 0, "NextSeconds": 9850.0, "NextCrop": "Apple Tree"}
        });
        track.ingest(&data, 10000);

        let cfg = Config::from(&json!({"alertStyle": "blink_border", "critColor": "#ff5ccd"}));
        let alerts = current_alerts(&data, &track, 10000, &cfg);
        let alert = alerts.first();
        assert!(alert.is_some());

        let scene_on = build_scene(&data, &track, 10000, &HashSet::new(), &cfg, false, alert);
        let svg_on = render_key(&scene_on);
        assert!(svg_on.contains("Apple Tree"));
        assert!(svg_on.contains(r##"stroke="#ff5ccd" stroke-width="8""##));

        // Alternate second (11000ms) dims the blinking border!
        let scene_off = build_scene(&data, &track, 11000, &HashSet::new(), &cfg, false, alert);
        let svg_off = render_key(&scene_off);
        assert!(svg_off.contains(r##"stroke="#ff5ccd" stroke-width="3" opacity="0.35""##));

        // Takeover shows RUNS OUT in place of the list until it is cleared.
        let cfg_take = Config::from(&json!({"alertStyle": "takeover"}));
        let scene_take = build_scene(&data, &track, 10000, &HashSet::new(), &cfg_take, false, alert);
        assert!(render_key(&scene_take).contains("RUNS OUT"));
        let scene_snoozed = build_scene(&data, &track, 10000, &HashSet::new(), &cfg_take, false, None);
        assert!(render_key(&scene_snoozed).contains("Apple Tree"));
    }

    #[test]
    fn a_tap_clears_the_warning_until_it_comes_again() {
        for style in ["solid_border", "takeover"] {
            let mut track = CountdownTrack::default();
            let mut k = Key::new(json!("k"), "Keypad".into(), json!({"alertStyle": style}));
            let low = reading(10_000, 300.0, &[]);
            assert!(scene_has_urgent_border(&round(&mut k, &mut track, &low, 10_000).0));
            k.tap(&low);
            let scene = round(&mut k, &mut track, &low, 10_000).0;
            assert!(!scene_has_urgent_border(&scene) && render_key(&scene).contains("Dough"));
            // Over for more than a minute, and then low again.
            k.mem.alerts.clear();
            assert!(scene_has_urgent_border(&round(&mut k, &mut track, &low, 10_000).0));
            k.clear_all(&low);
            assert!(!scene_has_urgent_border(&round(&mut k, &mut track, &low, 10_000).0));
        }
    }

    #[test]
    fn without_timers_the_key_says_what_the_game_does() {
        let shown = |state: &str| {
            let data = json!({"version": 1, "at": 10_000, "reading": {"State": state, "Skill": "Mining"}});
            render_key(&build_scene(&data, &CountdownTrack::default(), 10_000, &HashSet::new(), &Config::from(&json!({})), false, None))
        };
        for (state, word) in
            [("idle", "Idle"), ("paused", "Paused"), ("waiting", "Learning"), ("unsupported", "No data"), ("active", "All clear")]
        {
            assert!(shown(state).contains(word), "{state}");
        }
    }

    #[test]
    fn repeated_identical_reading_never_bounces_back_up() {
        let mut track = CountdownTrack::default();
        let make = |at: u64, secs: f64| {
            json!({
                "version": 1,
                "at": at,
                "reading": {"State": "active", "Skill": "Thieving", "Resource": "Glowing Sushi", "Seconds": secs, "LevelSkill": "Thieving", "Target": 72, "LevelSeconds": 1741.6}
            })
        };
        let mut last_lvl = f64::MAX;
        for step in 0..5u64 {
            let at = 10_000 + step * 1010;
            let now = at + 20;
            let d = make(at, 158_310.0);
            track.ingest(&d, now);
            let rem = track.remaining("level", now).unwrap();
            assert!(rem <= last_lvl, "countdown bounced up: {last_lvl} -> {rem}");
            last_lvl = rem;
        }
        assert!(last_lvl < 1738.5 && last_lvl > 1736.5, "got {last_lvl}");
    }

    fn scene_has_urgent_border(scene: &Scene) -> bool {
        match scene {
            Scene::Single { overlay, .. } | Scene::Overview { overlay, .. } => overlay.is_some(),
            Scene::Banner { .. } => true,
        }
    }

    #[test]
    fn a_tap_shows_the_later_timers_for_a_while() {
        let mut data = reading(1_000_000, 170_000.0, &[]);
        data["wine"] = json!({"Item": "Wine", "Seconds": 148_000.0});
        data["farming"] = json!({"ReadyCount": 0, "NextSeconds": 300.0, "NextCrop": "Wheat"});
        let mut track = CountdownTrack::default();
        let mut k = Key::new(json!("k"), "Keypad".into(), json!({}));
        let shown = |k: &mut Key, track: &mut CountdownTrack| match round(k, track, &data, 1_000_100).0 {
            Scene::Overview { rows, .. } => rows.into_iter().map(|r| r.label).collect::<Vec<_>>().join(","),
            Scene::Single { header, .. } => header,
            Scene::Banner { .. } => panic!("no banner here"),
        };
        assert_eq!(shown(&mut k, &mut track), "Wheat");
        k.tap(&data);
        assert_eq!(shown(&mut k, &mut track), "Wine,Dough");
        k.cfg.overview_rows = OverviewRows::Two;
        k.cfg.overview_max_sec = 150_000.0;
        assert_eq!(shown(&mut k, &mut track), "Dough");
        k.cfg.overview_max_sec = f64::INFINITY;
        k.cfg.overview_rows = OverviewRows::Auto;
        assert_eq!(shown(&mut k, &mut track), "MELVOR II", "nothing is left for later");
        k.cfg = Config::from(&json!({}));
        k.tap(&data);
        assert_eq!(shown(&mut k, &mut track), "Wheat");
        k.tap(&data);
        k.clear_all(&data);
        assert_eq!(shown(&mut k, &mut track), "Wheat");
        k.peek_until = Some(Instant::now());
        assert_eq!(shown(&mut k, &mut track), "Wheat", "over by itself");
    }

    #[test]
    fn a_ready_crop_says_what_to_do() {
        let look = |farm: Value, away: bool| {
            let data = json!({"version": 1, "at": 1_000_000, "away": away, "reading": {"State": "active"}, "farming": farm});
            let mut track = CountdownTrack::default();
            track.ingest(&data, 1_000_000);
            match build_scene(&data, &track, 1_000_000, &HashSet::new(), &Config::from(&json!({})), false, None) {
                Scene::Single { header, value, detail, .. } => format!("{header}|{value}|{detail}"),
                _ => panic!("one row expected"),
            }
        };
        // While the game is closed there is always its limit as the next timer.
        let crop = |name: &str, ready: u64, secs: Option<f64>| json!({"Type": "Allotments", "Crop": name, "Ready": ready, "Seconds": secs});
        assert_eq!(look(json!({"Crops": [crop("Wheat", 0, Some(0.0))]}), true), "Wheat|Ready|1d 00h");
        assert_eq!(look(json!({"Crops": [crop("Wheat", 1, None), crop("Corn", 2, Some(0.0))]}), true), "Wheat+|Ready|1d 00h");
        assert_eq!(look(json!({"Crops": [crop("Wheat", 1, None)]}), false), "Wheat|Ready|Harvest");
        assert_eq!(look(json!({"Crops": [crop("Wheat", 2, None)]}), false), "Wheat|2 ready|Harvest");
        assert_eq!(look(json!({"Crops": [crop("Wheat", 1, None), crop("Lettuce", 2, None)]}), false), "Wheat+|3 ready|Harvest");
        assert_eq!(look(json!({"Crops": [crop("Wheat", 1, None), crop("Lettuce", 0, Some(600.0))]}), false), "Wheat|Ready|10:00");
        // Readings from a mod before 0.16.
        assert_eq!(look(json!({"ReadyCount": 2, "NextCrop": "Wheat"}), false), "Farm|2 ready|Harvest");
    }

    #[test]
    fn a_single_timer_has_the_next_ones_time_below() {
        let mut data = reading(1_000_000, 53_460.0, &[]);
        data["farming"] = json!({"ReadyCount": 0, "NextSeconds": 13_140.0, "NextCrop": "Wheat"});
        let look = |data: &Value, settings: Value| {
            let mut track = CountdownTrack::default();
            track.ingest(data, 1_000_000);
            match build_scene(data, &track, 1_000_000, &HashSet::new(), &Config::from(&settings), false, None) {
                Scene::Single { header, value, detail, detail_color, .. } => format!("{header}|{value}|{detail}|{detail_color}"),
                _ => panic!("one row expected"),
            }
        };
        assert_eq!(look(&data, json!({})), "Wheat|3h 39m|14h 51m|#ffbf56");
        assert_eq!(look(&data, json!({"overviewMaxHours": 1})), "Wheat|3h 39m|14h 51m|#ffbf56");
        assert_eq!(look(&data, json!({"ovActive": "off"})), "Wheat|3h 39m||#e8f0fa");
        data["farming"]["ReadyCount"] = json!(2);
        assert_eq!(look(&data, json!({})), "Farm|2 ready|3h 39m|#54e6a1");
    }

    #[test]
    fn milestones_are_off_unless_wanted() {
        let data = json!({"notices": [
            {"Id": 1, "Kind": "mastery", "Title": "T", "Detail": "D", "At": 1},
            {"Id": 2, "Kind": "slayer", "Title": "T", "Detail": "D", "At": 2},
            {"Id": 3, "Kind": "astro_max", "Title": "T", "Detail": "D", "At": 3}
        ]});
        let shown = |s: Value| active_notices(&data, &HashSet::new(), &Config::from(&s)).len();
        assert_eq!((shown(json!({})), shown(json!({"notifyMilestones": true}))), (1, 3));
    }

    #[test]
    fn new_items_can_be_only_the_found_ones() {
        let data = json!({"notices": [
            {"Id": 1, "Kind": "new_item", "Title": "T", "Detail": "Bread", "Skill": "Cooking", "At": 1},
            {"Id": 2, "Kind": "new_item", "Title": "T", "Detail": "Ring", "Skill": "", "At": 2},
            {"Id": 3, "Kind": "new_item", "Title": "T", "Detail": "Egg", "At": 3}
        ]});
        let shown = |s: Value| active_notices(&data, &HashSet::new(), &Config::from(&s)).iter().map(|n| n.id.0).collect::<Vec<_>>();
        assert_eq!(shown(json!({})), [3, 2, 1]);
        assert_eq!(shown(json!({"newItems": "found"})), [3, 2]);
        assert!(shown(json!({"newItems": "off"})).is_empty());
        // The checkbox it used to be, until something is chosen from the menu.
        assert!(shown(json!({"notifyNewItems": false})).is_empty());
        assert_eq!(shown(json!({"notifyNewItems": true})), [3, 2, 1]);
        assert_eq!(shown(json!({"notifyNewItems": false, "newItems": "auto"})), [3, 2, 1]);
    }

    #[test]
    fn opt_in_rare_drop_odds() {
        let mut track = CountdownTrack::default();
        let data = json!({
            "version": 1,
            "at": 10000,
            "reading": {"State": "active", "Skill": "Thieving"},
            "farming": {"ReadyCount": 0},
            "ranching": {"Attention": true, "PetsNeeded": 2, "FoodItem": "Hay", "FoodSeconds": 3600.0},
            "notices": [
                {"Id": 1, "Kind": "rare_drop", "Title": "RARE DROP!", "Detail": "Yew Logs", "Skill": "Thieving", "At": 9800, "Chance": 0.03},
                {"Id": 2, "Kind": "rare_drop", "Title": "RARE DROP!", "Detail": "Bandit's Axe", "Skill": "Thieving", "At": 9900, "Chance": 0.002}
            ]
        });
        track.ingest(&data, 10000);

        let cfg = Config::from(&json!({}));
        // Repeat rare drops are OFF by default (no Yew Logs spam!).
        assert!(active_notices(&data, &HashSet::new(), &cfg).is_empty());

        // When user opts in to <= 0.5%, Bandit's Axe (0.2%) shows while Yew Logs (3%) stays silenced!
        let cfg_rare = Config::from(&json!({"rareDropMaxPct": 0.5}));
        let active = active_notices(&data, &HashSet::new(), &cfg_rare);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].detail, "Bandit's Axe");

        // Test banner always appears even when all filters are OFF, and font sizing ignores XML escape expansion.
        let test_data = json!({
            "version": 1,
            "at": 10000,
            "reading": {"State": "active", "Skill": "Thieving"},
            "notices": [{"Id": 1, "Kind": "test", "Title": "TEST BANNER", "Detail": "A's & B's", "Skill": "MelvorDeck", "At": 9900}]
        });
        let cfg_off = Config::from(&json!({"notifyNewItems": false, "notifyPets": false, "rareDropMaxPct": 0}));
        let scene = build_scene(&test_data, &track, 10000, &HashSet::new(), &cfg_off, false, None);
        let key_svg = render_key(&scene);
        assert!(key_svg.contains("TEST BANNER") && key_svg.contains("A&apos;s &amp; B&apos;s") && key_svg.contains(r#"font-size="22""#));

        // 2-row stacked overview renders big 27px mono timers cleanly for 6-char values!
        let cfg_2 = Config::from(&json!({"overviewRows": "2", "overviewMaxHours": 0, "ranchMaintPct": 75, "ranchPetting": true}));
        let rows2 = overview_rows(&data, &track, 10000, &cfg_2, 2);
        let scene2 = Scene::Overview { rows: rows2, max_rows: 2, overlay: None };
        let svg2 = render_key(&scene2);
        assert!(svg2.contains("Ranch") && svg2.contains("Hay") && svg2.contains(r#"font-size="27""#));
    }

    // --- Problems found in the 0.7.0 audit ---

    fn event(keys: &mut HashMap<String, Key>, deck: &Deck, data: &Value, name: &str, payload: Value) {
        handle(keys, deck, json!({"action": ACTION, "event": name, "context": "k", "payload": payload}), data);
    }
    fn appear(keys: &mut HashMap<String, Key>, deck: &Deck, data: &Value, settings: Value) {
        event(keys, deck, data, "willAppear", json!({"controller": "Keypad", "settings": settings}));
    }
    fn tap(keys: &mut HashMap<String, Key>, deck: &Deck, data: &Value) {
        event(keys, deck, data, "keyDown", json!({}));
        event(keys, deck, data, "keyUp", json!({}));
    }
    const K: &str = "\"k\"";
    /// Readings at `at` with notices as (number, kind, time).
    fn reading(at: u64, supply: f64, notices: &[(u64, &str, u64)]) -> Value {
        let notices: Vec<Value> =
            notices.iter().map(|(id, kind, t)| json!({"Id": id, "Kind": kind, "Title": "T", "Detail": kind, "At": t})).collect();
        json!({"version": 1, "at": at, "reading": {"State": "active", "Skill": "Cooking", "Resource": "Dough", "Seconds": supply}, "notices": notices})
    }
    /// One round of the main loop for one key, one second or more after the last.
    fn round(k: &mut Key, track: &mut CountdownTrack, data: &Value, now: u64) -> (Scene, bool) {
        track.ingest(data, now);
        k.update(data, track, now)
    }

    #[test]
    fn snapshot_published_after_our_clock_reading_is_fresh() {
        let at = |at: u64| json!({"version": 1, "at": at});
        assert!(fresh(&at(10_003), 10_000));
        assert!(fresh(&at(4_001), 10_000));
        assert!(!fresh(&at(4_000), 10_000));
        assert!(!fresh(&at(60_000), 10_000));
    }

    #[test]
    fn dismissed_banner_stays_away_after_page_switch_and_feed_gap() {
        let (deck, _rx) = Deck::unconnected();
        let mut track = CountdownTrack::default();
        let data = reading(10_000, 90_000.0, &[(1, "pet", 9_000)]);
        let mut keys = HashMap::new();
        appear(&mut keys, &deck, &data, json!({}));
        assert!(matches!(round(keys.get_mut(K).unwrap(), &mut track, &data, 10_000).0, Scene::Banner { .. }));
        tap(&mut keys, &deck, &data);
        assert!(!matches!(round(keys.get_mut(K).unwrap(), &mut track, &data, 10_000).0, Scene::Banner { .. }));

        event(&mut keys, &deck, &data, "willDisappear", json!({}));
        assert_eq!(next_wait(&keys), Duration::from_secs(20));
        appear(&mut keys, &deck, &data, json!({}));
        let k = keys.get_mut(K).unwrap();
        assert!(!matches!(round(k, &mut track, &data, 10_000).0, Scene::Banner { .. }));
        round(k, &mut track, &Value::Null, 11_000);
        assert!(!matches!(round(k, &mut track, &data, 12_000).0, Scene::Banner { .. }));

        // The game restarted: number 1 again, but another notice.
        let again = reading(20_000, 90_000.0, &[(1, "pet", 19_500)]);
        assert!(matches!(round(k, &mut track, &again, 20_000).0, Scene::Banner { .. }));
    }

    #[test]
    fn banner_sounds_once_when_it_arrives() {
        let mut track = CountdownTrack::default();
        let mut k = Key::new(json!("k"), "Keypad".into(), json!({"alertSound": "chime", "soundOnBanner": true}));
        // Already there when the key appeared: silent.
        assert!(!round(&mut k, &mut track, &reading(10_000, 90_000.0, &[(1, "pet", 9_000)]), 10_000).1);
        // A less important one arrives behind it: sounds now, and not when the first is cleared.
        let two = reading(11_000, 90_000.0, &[(1, "pet", 9_000), (2, "new_item", 10_900)]);
        assert!(round(&mut k, &mut track, &two, 11_000).1);
        k.tap(&two);
        assert!(!round(&mut k, &mut track, &two, 11_500).1);
    }

    #[test]
    fn a_changed_estimate_is_reached_although_the_game_repeats_it() {
        let mut track = CountdownTrack::default();
        track.ingest(&reading(10_000, 90_000.0, &[]), 10_000);
        for s in 1..=25u64 {
            track.ingest(&reading(10_000 + s * 1000, 300.0, &[]), 10_000 + s * 1000);
        }
        let left = track.remaining("active", 35_000).unwrap(); // 300 s, told 24 s ago
        assert!((left - 276.0).abs() < 5.0, "{left}");
    }

    #[test]
    fn alert_sounds_once_and_not_for_every_wobble() {
        let mut k = Key::new(json!("k"), "Keypad".into(), json!({"alertSound": "chime", "alertStyle": "takeover"}));
        // A countdown of its own each time: here it's about the alert, not the smoothing.
        let round = |k: &mut Key, data: &Value, now: u64| {
            let mut track = CountdownTrack::default();
            round(k, &mut track, data, now)
        };
        assert!(!round(&mut k, &reading(10_000, 5_000.0, &[]), 10_000).1);
        let mut other = reading(11_000, 300.0, &[]);
        assert!(round(&mut k, &other, 11_000).1);
        k.tap(&other);
        // Another ingredient is now the soonest: same alert, still snoozed.
        other["at"] = json!(12_000);
        other["reading"]["Resource"] = json!("Milk");
        assert!(!round(&mut k, &other, 12_000).1);
        assert_eq!(k.warning, None);
        // Above the limit for a moment and below it again.
        assert!(!round(&mut k, &reading(13_000, 5_000.0, &[]), 13_000).1);
        assert!(!round(&mut k, &reading(14_000, 300.0, &[]), 14_000).1);
        // A second alert is news, and takes over although the first is snoozed.
        let mut wine = reading(15_000, 300.0, &[]);
        wine["wine"] = json!({"Item": "Wine", "Seconds": 60.0});
        assert!(round(&mut k, &wine, 15_000).1);
        assert_eq!(k.warning, Some("wine"));
        // Gone for longer than ALERT_GONE: news again.
        let past = Instant::now() - ALERT_GONE;
        k.mem.alerts.get_mut("active").unwrap().absent = Some(past);
        k.mem.note(&[], Instant::now());
        assert!(!k.mem.alerts.contains_key("active"));
    }

    #[test]
    fn more_pets_wanted_is_not_a_new_alert_but_a_sick_animal_is() {
        let mut track = CountdownTrack::default();
        let mut k = Key::new(json!("k"), "Keypad".into(), json!({"ranchPetting": true}));
        let ranch = |at: u64, pets: u64, sick: u64| {
            let mut d = reading(at, 90_000.0, &[]);
            d["ranching"] = json!({"PetsNeeded": pets, "SickCount": sick});
            d
        };
        round(&mut k, &mut track, &ranch(10_000, 0, 0), 10_000);
        assert!(round(&mut k, &mut track, &ranch(11_000, 1, 0), 11_000).1);
        assert!(!round(&mut k, &mut track, &ranch(12_000, 2, 0), 12_000).1);
        assert!(round(&mut k, &mut track, &ranch(13_000, 2, 1), 13_000).1);
        assert!(!round(&mut k, &mut track, &ranch(14_000, 2, 0), 14_000).1);
    }

    #[test]
    fn preview_shows_over_a_banner_and_leaves_real_alerts_alone() {
        let mut track = CountdownTrack::default();
        let mut k = Key::new(json!("k"), "Keypad".into(), json!({"alertStyle": "takeover"}));
        let data = reading(10_000, 300.0, &[(1, "pet", 9_000)]);
        round(&mut k, &mut track, &data, 10_000);
        k.preview_until = Some(Instant::now() + Duration::from_secs(5));
        assert!(render_key(&round(&mut k, &mut track, &data, 10_000).0).contains("TEST WARNING"));
        k.tap(&data); // ends the preview, clears nothing
        let (scene, sound) = round(&mut k, &mut track, &data, 10_000);
        assert!(matches!(scene, Scene::Banner { .. }) && !sound);
    }

    #[test]
    fn same_name_twice_in_the_drains_keeps_the_soonest() {
        let mut track = CountdownTrack::default();
        for at in [10_000u64, 11_000, 12_000] {
            let mut d = reading(at, 300.0, &[]);
            d["activeDrains"] = json!([{"Name": "Dough", "Seconds": 300.0}, {"Name": "Dough", "Seconds": 9_000.0}]);
            track.ingest(&d, at);
            let list = track.active_drains_list(&d, at);
            assert!(list.len() == 1 && list[0].1 <= 300.0, "{list:?}");
        }
    }

    #[test]
    fn a_limit_before_the_materials_run_out_takes_their_place() {
        let cfg = Config::from(&json!({"ovLevel": "auto", "trackPotions": true}));
        let look = |limit: Value, at: u64, now: u64, away: bool| {
            let mut data = reading(at, 600.0, &[]);
            data["activeDrains"] = json!([
                {"Name": "Tea", "Seconds": 200.0, "Potion": true}, {"Name": "Dough", "Seconds": 600.0}, {"Name": "Milk", "Seconds": 700.0}]);
            (data["reading"]["LevelSkill"], data["reading"]["Target"]) = (json!("Cooking"), json!(80));
            data["reading"]["LevelSeconds"] = json!(400.0);
            data["limit"] = limit;
            data["away"] = json!(away);
            let mut track = CountdownTrack::default();
            track.ingest(&data, now);
            let rows: Vec<String> = overview_rows(&data, &track, now, &cfg, 4).iter().map(|r| format!("{} {}", r.label, r.value)).collect();
            let alert = current_alerts(&data, &track, now, &cfg).first().map(|a| a.detail.clone());
            (rows.join(", "), alert.unwrap_or_default())
        };
        let at = 1_000_000;
        let limit = |name: &str, secs: f64| json!({"Name": name, "Seconds": secs});
        let is = |rows: &str, alert: &str| (rows.to_string(), alert.to_string());
        assert_eq!(look(Value::Null, at, at, false), is("Tea 3:20, Lvl 80 6:40, Dough 10:00", "Tea"));
        // The dough and the level come after the limit. The potion doesn't.
        assert_eq!(look(limit("Bread", 300.0), at, at, false), is("Tea 3:20, Bread 5:00", "Tea"));
        assert_eq!(look(limit("Bread", 100.0), at, at, false), is("Bread 1:40", ""));
        assert_eq!(look(limit("Bread", 900.0), at, at, false), is("Tea 3:20, Lvl 80 6:40, Dough 10:00", "Tea"));
        // The same level only once.
        assert_eq!(look(limit("Cooking 80", 410.0), at, at, false), is("Tea 3:20, Cooking 80 6:50", "Tea"));
        // Not known yet: no warning about something that may not run out, and no time that could be taken for the limit's.
        assert_eq!(look(json!({"Name": "Bread"}), at, at, false), is("Bread …, Tea 3:20, Lvl 80 6:40", ""));
        assert_eq!(look(json!({"Name": "Bread"}), at, at, true).0, "Tea 3:20, Lvl 80 6:40, Dough 10:00");
        // It was reached while the game was closed.
        assert_eq!(look(limit("Bread", 100.0), at, at + 3_600_000, true).0, "Bread Done");
        // Or something ran out before it.
        assert_eq!(look(limit("Bread", 900.0), at, at + 3_600_000, true).0, "Tea Out, Dough Out, Lvl 80 Done");
    }

    #[test]
    fn a_limit_is_shown_before_the_materials_are_known() {
        let shown = |limit: Value| {
            let data = json!({"version": 1, "at": 10_000, "reading": {"State": "waiting", "Skill": "Smithing"}, "limit": limit});
            let mut track = CountdownTrack::default();
            track.ingest(&data, 10_000);
            render_key(&build_scene(&data, &track, 10_000, &HashSet::new(), &Config::from(&json!({})), false, None))
        };
        let known = shown(json!({"Name": "Iron Bar", "Seconds": 420.0}));
        assert!(known.contains("Iron Bar") && known.contains("7:00") && !known.contains("Learning"), "{known}");
        let unsure = shown(json!({"Name": "Iron Bar"}));
        assert!(unsure.contains("Iron Bar") && unsure.contains('…'), "{unsure}");
        assert!(shown(Value::Null).contains("Learning"));
    }

    #[test]
    fn a_reached_limit_is_shown_with_the_problems() {
        let data = reading(10_000, 9_000.0, &[(1, "done", 9_000), (2, "new_item", 9_500)]);
        let shown = |s: Value| active_notices(&data, &HashSet::new(), &Config::from(&s)).iter().map(|n| n.kind.clone()).collect::<Vec<_>>();
        assert_eq!(shown(json!({})), ["done", "new_item"]);
        assert_eq!(shown(json!({"notifyStops": false})), ["new_item"]);
    }

    #[test]
    fn levels_are_off_unless_wanted() {
        let mut data = reading(1_000_000, 5_000.0, &[]);
        data["reading"]["Target"] = json!(73);
        data["reading"]["LevelSeconds"] = json!(2000.0);
        let mut track = CountdownTrack::default();
        track.ingest(&data, 1_000_100);
        let rows = |s: Value| overview_rows(&data, &track, 1_000_100, &Config::from(&s), 4).len();
        assert_eq!((rows(json!({})), rows(json!({"ovLevel": "auto"})), rows(json!({"n4Level": true}))), (1, 2, 2));
    }

    #[test]
    fn finish_times_for_timers_that_end_within_a_day() {
        let now = 1_798_561_000_000;
        let mut track = CountdownTrack::default();
        let cfg = Config::from(&json!({"timeStyle": "clock"}));
        let end = track.eta(3600.0, now, &cfg);
        assert_eq!(Some(&end), clock(now / 1000 + 3600).as_ref());
        assert!(end.len() == 5 && end.as_bytes()[2] == b':', "{end}");
        assert_eq!(track.eta(3600.0, now, &Config::from(&json!({}))), "1h 00m");
        assert_eq!(track.eta(90_000.0, now, &cfg), "1d 01h");
        assert_eq!(track.eta(0.0, now, &cfg), "0:00");
        // A closed game past its limit stands still, so nothing has an end time.
        track.until = Some(now as f64 - 1.0);
        assert_eq!(track.eta(3600.0, now, &cfg), "1h 00m");
    }

    #[test]
    fn holding_asks_to_start_the_game_but_tapping_and_the_knob_do_not() {
        let (deck, _rx) = Deck::unconnected();
        let data = reading(1_000, 300.0, &[]);
        let mut keys = HashMap::new();
        let mut wants = |settings: Value, name: &str, payload: Value| {
            appear(&mut keys, &deck, &data, settings);
            event(&mut keys, &deck, &data, name, payload);
            keys[K].start
        };
        assert!(wants(json!({}), "touchTap", json!({"hold": true})));
        assert!(!wants(json!({"holdStarts": false}), "touchTap", json!({"hold": true})));
        assert!(!wants(json!({}), "touchTap", json!({"hold": false})));
        assert!(!wants(json!({}), "dialDown", json!({})));
    }

    #[test]
    fn empty_plots_show_only_when_asked_for_and_never_warn() {
        let mut data = reading(1_000_000, 5_000.0, &[]);
        data["farming"] = json!({"ReadyCount": 0, "EmptyCount": 2});
        let mut track = CountdownTrack::default();
        track.ingest(&data, 1_000_100);
        let rows = |s: Value| -> Vec<String> {
            overview_rows(&data, &track, 1_000_100, &Config::from(&s), 4).into_iter().map(|r| format!("{} {}", r.label, r.value)).collect()
        };
        assert_eq!(rows(json!({})), ["Dough 1h23m"]);
        assert_eq!(rows(json!({"emptyPlots": true})), ["Plots 2 empty", "Dough 1h23m"]);
        assert!(current_alerts(&data, &track, 1_000_100, &Config::from(&json!({"emptyPlots": true}))).is_empty());
    }

    #[test]
    fn crops_follow_their_priority_and_ignored_ones_are_gone() {
        let mut data = reading(1_000_000, 90_000.0, &[]);
        data["farming"] = json!({"Crops": [
            {"Type": "Allotments", "Crop": "Lettuce", "Ready": 0, "Seconds": 600.0},
            {"Type": "Herbs", "Crop": "Larx Herb", "Ready": 0, "Seconds": 7200.0},
            {"Type": "Trees", "Crop": "Oak Tree", "Ready": 0, "Seconds": 80_000.0},
            {"Type": "Trees", "Crop": "", "Ready": 0, "Empty": 3}]});
        let see = |data: &Value, settings: Value, later: bool| {
            let mut track = CountdownTrack::default();
            track.ingest(data, 1_000_100);
            let cfg = Config { later, ..Config::from(&settings) };
            let rows = overview_rows(data, &track, 1_000_100, &cfg, 9).into_iter().filter(|r| r.pin_order == 2);
            let alerts = current_alerts(data, &track, 1_000_100, &cfg).into_iter().filter(|a| a.kind == "farm");
            (rows.map(|r| r.label).collect::<Vec<_>>().join(","), alerts.map(|a| format!("{} {}", a.detail, a.value)).collect::<String>())
        };
        let rows = |settings: Value| see(&data, settings, false).0;
        assert_eq!(rows(json!({})), "Lettuce");
        assert_eq!(rows(json!({"farmHerbs": "high"})), "Larx Herb");
        assert_eq!(rows(json!({"farmAllotments": "low"})), "Larx Herb");
        assert_eq!(rows(json!({"farmTrees": "high"})), "Lettuce", "too far away to show");
        assert_eq!(rows(json!({"farmTrees": "high", "overviewMaxHours": 0})), "Oak Tree");
        assert_eq!(rows(json!({"farmAllotments": "ignore", "farmHerbs": "ignore", "farmTrees": "ignore", "emptyPlots": true})), "");
        assert_eq!(rows(json!({"emptyPlots": true})), "Plots,Lettuce");
        // A tap shows all of them.
        assert_eq!(see(&data, json!({"overviewMaxHours": 0}), true).0, "Lettuce,Larx Herb,Oak Tree");

        for i in 0..2 {
            data["farming"]["Crops"][i]["Ready"] = json!(1);
        }
        assert_eq!(see(&data, json!({}), false), ("Lettuce+".into(), "Lettuce+ 2 plots".into()));
        assert_eq!(see(&data, json!({"farmHerbs": "high"}), false), ("Larx Herb+".into(), "Larx Herb+ 2 plots".into()));
        assert_eq!(see(&data, json!({"farmHerbs": "ignore"}), false), ("Lettuce".into(), "Lettuce 1 plot".into()));
        let (rows, alerts) = see(&data, json!({"farmHerbs": "ignore", "farmAllotments": "ignore", "overviewMaxHours": 0}), false);
        assert_eq!((rows.as_str(), alerts.as_str()), ("Oak Tree", ""));
        assert_eq!(label("Barrentoe Herb+", 10), "Barrento…+");
    }

    #[test]
    fn the_settings_page_hears_what_grows() {
        let crop =
            |kind: &str, name: &str, ready: u64, secs: Option<f64>| json!({"Type": kind, "Crop": name, "Ready": ready, "Seconds": secs});
        let mut data = reading(1_000_000, 5_000.0, &[]);
        data["farming"] = json!({"Crops": [
            crop("Orchard", "Cherry Tree", 0, Some(900.0)), crop("Orchard", "Apple Tree", 0, Some(600.0)),
            crop("MillFarm", "Sugarcane", 0, Some(60.0)), crop("MillFarm", "Wheat", 1, Some(3600.0)),
            {"Type": "Herbs", "Crop": "", "Ready": 0, "Empty": 6}]});
        assert_eq!(growing(&data, 1_000_100), json!({"Orchard": "Apple Tree, Cherry Tree", "MillFarm": "Wheat (ready), Sugarcane"}));
        // The game is closed, and the apples have had their time.
        data["away"] = json!(true);
        assert_eq!(growing(&data, 1_700_000)["Orchard"], "Apple Tree (ready), Cherry Tree");
        // A mod before 0.16, or no readings at all.
        assert_eq!(growing(&json!({"farming": {"ReadyCount": 2, "NextCrop": "Wheat", "NextSeconds": 5.0}}), 1), json!({}));
        assert_eq!(growing(&Value::Null, 1), json!({}));
    }

    #[test]
    fn a_warning_cleared_in_one_skill_still_comes_in_another() {
        let mut k = Key::new(json!("k"), "Keypad".into(), json!({"alertSound": "chime"}));
        let mut see = |skill: &str, at: u64| {
            let mut data = reading(at, 300.0, &[]);
            data["reading"]["Skill"] = json!(skill);
            let mut track = CountdownTrack::default();
            let sound = round(&mut k, &mut track, &data, at).1;
            let warns = k.warning.is_some();
            k.tap(&data);
            (sound, warns)
        };
        see("Cooking", 10_000);
        assert_eq!(see("Cooking", 11_000), (false, false));
        assert_eq!(see("Smithing", 12_000), (true, true));
        assert_eq!(see("Smithing", 13_000), (false, false));
    }

    #[test]
    fn a_problem_is_shown_before_news_and_goes_by_itself() {
        let mut track = CountdownTrack::default();
        let mut k = Key::new(json!("k"), "Keypad".into(), json!({}));
        let both = reading(10_000, 90_000.0, &[(1, "stopped", 9_000), (2, "new_item", 9_500)]);
        let shown = |scene: Scene| if let Scene::Banner { notice, .. } = scene { notice.kind } else { String::new() };
        assert_eq!(shown(round(&mut k, &mut track, &both, 10_000).0), "stopped");
        let going = reading(11_000, 90_000.0, &[(2, "new_item", 9_500)]);
        assert_eq!(shown(round(&mut k, &mut track, &going, 11_000).0), "new_item");
    }

    #[test]
    fn a_level_is_in_reach_without_bait() {
        let mut data = reading(1_000_000, 300.0, &[]);
        data["reading"]["LevelSeconds"] = json!(2000.0);
        data["activeDrains"] = json!([{"Name": "Worm", "Seconds": 300.0, "Optional": true}]);
        let mut track = CountdownTrack::default();
        track.ingest(&data, 1_000_100);
        assert!(!track.level_out_of_reach(&data));
        data["at"] = json!(1_001_000);
        data["activeDrains"][0]["Optional"] = Value::Null;
        track.ingest(&data, 1_001_100);
        assert!(track.level_out_of_reach(&data));
    }

    #[test]
    fn what_has_run_out_says_so_and_money_has_its_name() {
        let mut data = reading(1_000_000, 300.0, &[]);
        data["money"] = json!({"Currency": "Slayer Coins", "NetPerHour": -10.0, "Seconds": 600.0});
        let mut last = seen(data);
        let now = 1_000_000 + 3_600_000;
        let data = last.follow(None, now);
        let mut track = CountdownTrack::default();
        track.ingest(&data, now);
        let rows: Vec<_> =
            overview_rows(&data, &track, now, &Config::from(&json!({})), 4).into_iter().map(|r| (r.label, r.value)).collect();
        assert_eq!(rows, [("Dough".to_string(), "Out".to_string()), ("Slayer Coins".into(), "Out".into())]);
    }

    #[test]
    fn warnings_without_a_sign_still_sound() {
        let mut track = CountdownTrack::default();
        let mut k = Key::new(json!("k"), "Keypad".into(), json!({"alertStyle": "off"}));
        round(&mut k, &mut track, &reading(10_000, 1_000.0, &[]), 10_000);
        let (scene, sound) = round(&mut k, &mut track, &reading(11_000, 700.0, &[]), 11_000);
        assert!(!scene_has_urgent_border(&scene));
        let later = round(&mut k, &mut track, &reading(12_000, 700.0, &[]), 12_000).1;
        let last = round(&mut k, &mut track, &reading(13_000, 700.0, &[]), 13_000).1;
        assert!(sound || later || last);
    }

    #[test]
    fn long_names_leave_room_for_the_time() {
        assert_eq!(label_room(18.0, 190.0, 17.0, "10:21", 23.0), 9);
        assert_eq!(label_room(18.0, 133.0, 13.0, "22h13m", 15.0), 7);
        assert_eq!(label_room(18.0, 60.0, 13.0, "22h13m", 15.0), 3);
    }

    #[test]
    fn potions_are_left_out_unless_wanted() {
        let mut data = reading(1_000_000, 5_000.0, &[]);
        data["activeDrains"] = json!([{"Name": "Cooking Potion", "Seconds": 300.0, "Potion": true}, {"Name": "Dough", "Seconds": 5_000.0}]);
        let mut track = CountdownTrack::default();
        track.ingest(&data, 1_000_100);
        let look = |data: &Value, track: &CountdownTrack, settings: Value| {
            let cfg = Config::from(&settings);
            let rows: Vec<String> = overview_rows(data, track, 1_000_100, &cfg, 4).into_iter().map(|r| r.label).collect();
            let alerts: Vec<String> = current_alerts(data, track, 1_000_100, &cfg).into_iter().map(|a| a.detail).collect();
            (rows.join(","), alerts.join(","))
        };
        let is = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(look(&data, &track, json!({})), is("Dough", ""));
        assert_eq!(look(&data, &track, json!({"trackPotions": true})), is("Cooking Potion,Dough", "Cooking Potion"));

        // An activity that uses nothing but a potion, such as Thieving without food.
        data["reading"]["Resource"] = json!("");
        data["reading"].as_object_mut().unwrap().remove("Seconds");
        data["activeDrains"].as_array_mut().unwrap().pop();
        let mut only = CountdownTrack::default();
        only.ingest(&data, 1_000_100);
        let (rows, alerts) = look(&data, &only, json!({}));
        assert!(!rows.contains("Potion") && alerts.is_empty(), "{rows} {alerts}");
    }

    /// Readings of a character, and the answer when the game is closed after them.
    fn seen(reading: Value) -> LastSeen {
        let mut seen = LastSeen::load(None);
        let at = reading["at"].as_u64().unwrap();
        assert_eq!(seen.follow(Some(reading.clone()), at + 100), reading);
        seen
    }

    #[test]
    fn overview_leaves_out_long_timers_and_adapts_to_the_rest() {
        let mut data = reading(1_000_000, 170_000.0, &[]);
        data["reading"]["Target"] = json!(73);
        data["reading"]["LevelSeconds"] = json!(2000.0);
        data["wine"] = json!({"Item": "Wine", "Seconds": 148_000.0});
        data["farming"] = json!({"ReadyCount": 0, "NextSeconds": 2600.0, "NextCrop": "Apple Tree"});
        data["money"] = json!({"NetPerHour": 31_000.0});
        let mut track = CountdownTrack::default();
        track.ingest(&data, 1_000_100);
        let show = |data: &Value, track: &CountdownTrack, mut settings: Value| {
            if settings["ovLevel"].is_null() {
                settings["ovLevel"] = json!("auto");
            }
            let cfg = Config::from(&settings);
            match build_scene(data, track, 1_000_100, &HashSet::new(), &cfg, true, None) {
                Scene::Overview { rows, max_rows, .. } => (max_rows, rows.into_iter().map(|r| r.label).collect::<Vec<_>>().join(",")),
                Scene::Single { header, .. } => (1, header),
                Scene::Banner { .. } => panic!("no banner here"),
            }
        };
        let is = |n: usize, s: &str| (n, s.to_string());
        assert_eq!(show(&data, &track, json!({})), is(2, "Lvl 73,Apple Tree"));
        assert_eq!(show(&data, &track, json!({"overviewMaxHours": 0})), is(4, "Lvl 73,Apple Tree,Wine,Dough"));
        assert_eq!(show(&data, &track, json!({"overviewMaxHours": 42})), is(3, "Lvl 73,Apple Tree,Wine"));
        assert_eq!(show(&data, &track, json!({"ovWine": "pin"})), is(3, "Wine,Lvl 73,Apple Tree"));
        // Of several materials only the first to run out.
        let mut cooking = data.clone();
        cooking["activeDrains"] = json!([{"Name": "Milk", "Seconds": 900.0}, {"Name": "Flour", "Seconds": 1200.0}]);
        let mut cook = CountdownTrack::default();
        cook.ingest(&cooking, 1_000_100);
        assert_eq!(show(&cooking, &cook, json!({})), is(2, "Milk,Apple Tree"));
        assert_eq!(show(&cooking, &cook, json!({"ovLevel": "pin"})), is(3, "Lvl 73,Milk,Apple Tree"));
        // A warning is shown although it is further away.
        assert_eq!(show(&data, &track, json!({"wineWarnHours": 48})), is(3, "Lvl 73,Apple Tree,Wine"));
        assert_eq!(show(&data, &track, json!({"ovLevel": "off"})), is(1, "Apple Tree"));
        // Nothing within the limit: the soonest one, not an empty key.
        assert_eq!(show(&data, &track, json!({"ovLevel": "off", "ovFarming": "off"})), is(1, "Wine"));
    }

    #[test]
    fn petting_and_maintenance_show_only_when_asked_for() {
        let what = |ranch: Value, settings: Value| ranching_attention_summary(&ranch, &Config::from(&settings)).map(|s| s.0);
        let calm = json!({"Attention": true, "PetsNeeded": 2, "LowMaintenanceCount": 1, "MinMaintenance": 0.72});
        assert_eq!(what(calm.clone(), json!({})), None);
        assert_eq!(what(calm.clone(), json!({"ranchPetting": true})).unwrap(), "2 pets");
        assert_eq!(what(calm.clone(), json!({"ranchMaintPct": 75})).unwrap(), "Repair");
        assert_eq!(what(calm, json!({"ranchMaintPct": 50})), None);
        assert_eq!(what(json!({"SickCount": 1, "PetsNeeded": 2}), json!({})).unwrap(), "1 sick");
        assert_eq!(what(json!({"HungryCount": 1}), json!({})).unwrap(), "Hungry");
        assert_eq!(what(json!({"Attention": true}), json!({})).unwrap(), "Check");
    }

    #[test]
    fn timers_go_on_while_the_game_is_closed() {
        let mut data = reading(1_000_000, 3600.0, &[(1, "pet", 990_000)]);
        data["farming"] = json!({"ReadyCount": 0, "NextSeconds": 1200.0, "NextCrop": "Carrot"});
        data["offlineMax"] = json!(7200.0);
        let (mut seen, mut track, cfg) = (seen(data.clone()), CountdownTrack::default(), Config::from(&json!({"overviewRows": "4"})));
        track.ingest(&data, 1_000_100);
        let mut after = |secs: u64| {
            let now = 1_000_000 + secs * 1000;
            let d = seen.follow(None, now);
            assert!(fresh(&d, now) && active_notices(&d, &HashSet::new(), &cfg).is_empty());
            track.ingest(&d, now);
            let rows =
                overview_rows(&d, &track, now, &cfg, 4).into_iter().map(|r| format!("{} {}", r.label, r.value_wide)).collect::<Vec<_>>();
            assert!(current_alerts(&d, &track, now, &cfg).is_empty(), "urgent warnings are for the open game");
            (track.remaining("active", now).unwrap().round() as u64, rows)
        };
        let (left, rows) = after(600);
        assert_eq!(left, 3000);
        assert!(rows[0] == "Carrot 10:00" && rows.contains(&"Limit 1h 50m".to_string()), "{rows:?}");
        let (left, rows) = after(1300);
        assert_eq!(left, 2300);
        assert!(rows.contains(&"Carrot Ready".to_string()), "{rows:?}");
        assert_eq!(after(4000).0, 0);
        let (_, rows) = after(7300);
        assert!(rows.contains(&"Limit Full".to_string()), "{rows:?}");
    }

    #[test]
    fn urgent_warnings_sound_only_while_the_game_is_open() {
        let mut data = reading(1_000_000, 960.0, &[]);
        let (mut seen, mut track) = (seen(data.clone()), CountdownTrack::default());
        let mut k = Key::new(json!("k"), "Keypad".into(), json!({"alertStyle": "takeover", "alertSound": "chime"}));
        assert!(!round(&mut k, &mut track, &data, 1_000_100).1);
        for now in [1_100_000, 1_900_000] {
            let (scene, sound) = round(&mut k, &mut track, &seen.follow(None, now), now);
            assert!(!sound && k.warning.is_none() && !scene_has_urgent_border(&scene), "closed at {now}");
        }
        data["at"] = json!(1_950_000);
        data["reading"]["Seconds"] = json!(10.0);
        let (scene, sound) = round(&mut k, &mut track, &data, 1_950_100);
        assert!(sound && k.warning == Some("active") && scene_has_urgent_border(&scene), "open again");
    }

    #[test]
    fn a_closed_game_stands_still_after_its_limit() {
        let mut data = reading(1_000_000, 10_000.0, &[]);
        data["offlineMax"] = json!(4000.0);
        let (mut seen, mut track) = (seen(data), CountdownTrack::default());
        for secs in [5_000, 50_000] {
            let now = 1_000_000 + secs * 1000;
            track.ingest(&seen.follow(None, now), now);
            assert_eq!(track.remaining("active", now).unwrap().round(), 6000.0);
        }
        assert_eq!(seen.follow(None, 1_000_000 + LastSeen::FORGET_MS), Value::Null);
    }

    #[test]
    fn last_readings_go_on_in_the_menu_and_after_a_restart() {
        let dir = std::env::temp_dir().join(format!("melvordeck-test-{}", std::process::id()));
        let file = dir.join("state/last-reading.json");
        let mut seen = LastSeen::load(Some(file.clone()));
        let menu = json!({"version": 1, "at": 1_010_000, "reading": {"State": "menu"}});
        assert_eq!(seen.follow(Some(menu.clone()), 1_010_100), menu, "nothing known yet");
        seen.follow(Some(reading(1_000_000, 500.0, &[])), 1_000_100);
        seen.follow(Some(reading(1_005_000, 495.0, &[])), 1_005_100);
        let in_menu = seen.follow(Some(menu), 1_010_100);
        assert!(away(&in_menu) && in_menu["at"] == 1_005_000 && in_menu["reading"]["Resource"] == "Dough");
        let closed = seen.follow(None, 1_030_000);
        assert_eq!(closed["at"], 1_005_000);
        assert_eq!(LastSeen::load(Some(file.clone())).follow(None, 1_030_000), closed);
        std::fs::write(&file, "broken").unwrap();
        assert_eq!(LastSeen::load(Some(file)).follow(None, 1_030_000), Value::Null);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_short_gap_in_the_readings_brings_no_dismissed_banner_back() {
        let data = reading(1_000_000, 500.0, &[(1, "pet", 999_000)]);
        let (mut seen, mut track) = (seen(data.clone()), CountdownTrack::default());
        let mut k = Key::new(json!("k"), "Keypad".into(), json!({}));
        assert!(matches!(round(&mut k, &mut track, &data, 1_000_100).0, Scene::Banner { .. }));
        k.tap(&data);
        let gap = seen.follow(None, 1_010_000);
        assert!(!matches!(round(&mut k, &mut track, &gap, 1_010_000).0, Scene::Banner { .. }));
        let mut back = data;
        back["at"] = json!(1_020_000);
        assert!(!matches!(round(&mut k, &mut track, &back, 1_020_100).0, Scene::Banner { .. }));
    }

    #[test]
    fn finished_programs_leave_no_zombies() {
        run_and_reap(Command::new("/usr/bin/true")).join().unwrap();
        let me = std::process::id().to_string();
        let zombies =
            std::fs::read_dir("/proc").unwrap().flatten().filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok()).filter(|s| {
                let rest: Vec<&str> = s.rsplit(')').next().unwrap().split_whitespace().collect();
                rest[0] == "Z" && rest[1] == me
            });
        assert_eq!(zombies.count(), 0);
    }

    /// What a key draws, with the warning that applies.
    fn drawn(data: &Value, settings: Value, encoder: bool) -> String {
        let (mut track, cfg) = (CountdownTrack::default(), Config::from(&settings));
        track.ingest(data, 10_000);
        let alerts = current_alerts(data, &track, 10_000, &cfg);
        let scene = build_scene(data, &track, 10_000, &HashSet::new(), &cfg, encoder, alerts.first());
        if encoder { render_strip(&scene) } else { render_key(&scene) }
    }

    #[test]
    fn what_a_warning_is_about_is_always_shown() {
        let mut data = json!({"version": 1, "at": 10_000,
            "reading": {"State": "active", "Skill": "Smithing", "Resource": "Iron Ore", "Seconds": 3600.0},
            "farming": {"Crops": [{"Type": "Allotments", "Crop": "Wheat", "Seconds": 1800.0}]},
            "ranching": {"FoodItem": "Grain", "FoodSeconds": 28_800.0},
            "money": {"Currency": "Gold Pieces", "Seconds": 39_600.0, "NetPerHour": -11_000.0}});
        // Three sooner timers, and money that runs low: the longest of the three makes room.
        let svg = drawn(&data, json!({}), false);
        assert!(svg.contains("GP") && svg.contains("Wheat") && svg.contains("Iron Ore") && !svg.contains("Grain"), "{svg}");
        // Also when every row is set to Always, or the timer to Never.
        let svg = drawn(&data, json!({"ovActive": "pin", "ovFarming": "pin", "ovRanching": "pin"}), false);
        assert!(svg.contains("GP") && !svg.contains("Grain"), "{svg}");
        assert!(drawn(&data, json!({"ovMoney": "off"}), false).contains("GP"));
        assert!(drawn(&data, json!({"ovMoney": "off"}), true).contains("GP"));
        // Without a warning it stays away.
        assert!(!drawn(&data, json!({"ovMoney": "off", "moneyWarnHours": 0}), true).contains("GP"));
        // Every kind of warning finds its row.
        data["money"] = Value::Null;
        for (part, value, off, name) in [
            ("wine", json!({"Item": "Fine Wine", "Seconds": 600.0}), "ovWine", "Fine Wine"),
            ("ranching", json!({"FoodItem": "Hay", "FoodSeconds": 600.0}), "ovRanching", "Hay"),
            ("ranching", json!({"SickCount": 1}), "ovRanching", "1 sick"),
            ("farming", json!({"Crops": [{"Type": "Herbs", "Crop": "Mint", "Ready": 2}]}), "ovFarming", "Mint"),
            ("farming", json!({"ReadyCount": 2}), "ovFarming", "2 ready"),
            ("reading", json!({"State": "active", "Skill": "Smithing", "Resource": "Coal", "Seconds": 60.0}), "ovActive", "Coal"),
        ] {
            let mut data = data.clone();
            data[part] = value;
            assert!(drawn(&data, json!({off: "off"}), false).contains(name), "{name}");
        }
    }

    #[test]
    fn a_warned_row_has_the_colour_of_the_border() {
        let data = json!({"version": 1, "at": 10_000, "reading": {"State": "active", "Skill": "Smithing", "Resource": "Coal", "Seconds": 60.0},
            "farming": {"Crops": [{"Type": "Herbs", "Crop": "Mint", "Ready": 2}]}});
        let svg = drawn(&data, json!({"critColor": "#ff5ccd", "attnColor": "#60bfff"}), false);
        assert!(svg.contains(r##"fill="#ff5ccd">1:00"##) && svg.contains(r##"fill="#60bfff">2 ready"##), "{svg}");
    }

    #[test]
    fn doing_nothing_has_a_row_while_the_game_is_open() {
        let mut data = json!({"version": 1, "at": 10_000, "reading": {"State": "idle"},
            "farming": {"Crops": [{"Type": "Herbs", "Crop": "Mint", "Seconds": 600.0}]}, "wine": {"Item": "Wine", "Seconds": 30_000.0}});
        let svg = drawn(&data, json!({}), false);
        assert!(svg.find("Idle") < svg.find("10:00") && svg.contains("Activity") && !svg.contains("stroke-width=\"8\""), "{svg}");
        assert!(!drawn(&data, json!({"ovActive": "off"}), false).contains("Idle"));
        data["reading"]["State"] = json!("active");
        assert!(!drawn(&data, json!({}), false).contains("Idle"));
        (data["reading"]["State"], data["away"]) = (json!("idle"), json!(true));
        assert!(!drawn(&data, json!({}), false).contains("Idle"));
    }

    #[test]
    fn a_stop_condition_has_a_flag_and_its_own_colour() {
        let mut data = json!({"version": 1, "at": 10_000, "reading": {"State": "active", "Skill": "Smithing"}, "limit": {"Name": "Iron Bar", "Seconds": 1200.0},
            "farming": {"Crops": [{"Type": "MillFarm", "Crop": "Wheat", "Seconds": 1800.0}]}});
        let flag = glyph_svg(Glyph::Flag);
        for (rows, encoder) in [("2", false), ("3", false), ("4", false), ("4", true)] {
            let svg = drawn(&data, json!({"overviewRows": rows}), encoder);
            assert!(svg.matches(flag).count() == 1 && svg.contains(GOAL) && svg.contains("Iron Bar"), "{svg}");
        }
        data["farming"] = Value::Null;
        assert!(drawn(&data, json!({}), false).contains(flag));
        data["limit"] = Value::Null;
        assert!(!drawn(&data, json!({}), false).contains(flag));
    }

    #[test]
    fn four_rows_have_room_for_whole_words() {
        let data = json!({"version": 1, "at": 10_000, "reading": {"State": "waiting", "Skill": "Mining"},
            "farming": {"Crops": [{"Type": "Herbs", "Crop": "", "Empty": 12}]}});
        let svg =
            drawn(&data, json!({"overviewRows": "4", "ovActive": "pin", "emptyPlots": true, "ovWine": "pin", "ovMoney": "pin"}), false);
        assert!(svg.contains("Learning") && svg.contains("12 empty"), "{svg}");
    }

    #[test]
    fn too_few_materials_are_a_problem_to_hear_about() {
        let mut data = reading(10_000, 9_000.0, &[(1, "short", 9_000), (2, "new_item", 9_500)]);
        data["notices"][0]["Title"] = json!("NOT ENOUGH");
        let first = |s: Value| active_notices(&data, &HashSet::new(), &Config::from(&s))[0].title.clone();
        assert_eq!(first(json!({})), "NOT ENOUGH");
        assert_ne!(first(json!({"notifyStops": false})), "NOT ENOUGH");
    }

    #[test]
    fn saved_colours_become_the_shared_ones() {
        let of = |c: &str, a: &str| {
            let cfg = Config::from(&json!({"critColor": c, "attnColor": a}));
            (cfg.crit_color, cfg.attn_color)
        };
        assert_eq!(of("#ff4d4d", "#ffa657"), ("#ff5e68".into(), "#ff983e".into()));
        assert_eq!(of("#ffb74d", "#ffd54f"), ("#ffbf56".into(), "#ffbf56".into()));
        assert_eq!(of("#ffffff", "#68ebc6"), ("#f4f7ff".into(), "#6bdcca".into()));
        assert_eq!(of("#ff5ccd", "#d2a8ff"), ("#ff5ccd".into(), "#c2a2ff".into()), "one of its own stays");
        let cfg = Config::from(&json!({}));
        assert_eq!((cfg.crit_color.as_str(), cfg.attn_color.as_str()), ("#ff5e68", "#ff983e"));
    }
}
