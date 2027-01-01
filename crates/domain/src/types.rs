use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RatingSet {
    Usab,
    Club,
}

impl RatingSet {
    pub fn as_str(&self) -> &'static str {
        match self {
            RatingSet::Usab => "usab",
            RatingSet::Club => "club",
        }
    }
}

impl fmt::Display for RatingSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RatingSet {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "usab" => Ok(RatingSet::Usab),
            "club" => Ok(RatingSet::Club),
            other => Err(format!("invalid rating_set: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Discipline {
    Singles,
    Doubles,
}

impl Discipline {
    pub fn as_str(&self) -> &'static str {
        match self {
            Discipline::Singles => "singles",
            Discipline::Doubles => "doubles",
        }
    }

    pub fn from_category(cat: &str) -> Option<Self> {
        match cat.trim().to_ascii_uppercase().as_str() {
            "BS" | "GS" | "MS" | "WS" | "S" | "SINGLES" => Some(Discipline::Singles),
            "BD" | "GD" | "XD" | "MD" | "WD" | "D" | "DOUBLES" => Some(Discipline::Doubles),
            _ => None,
        }
    }
}

impl fmt::Display for Discipline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Discipline {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "singles" => Ok(Discipline::Singles),
            "doubles" => Ok(Discipline::Doubles),
            other => Err(format!("invalid discipline: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchSource {
    Usab,
    Club,
}

impl MatchSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            MatchSource::Usab => "usab",
            MatchSource::Club => "club",
        }
    }

    /// Deterministic tie-breaker rank in chronological replay ordering.
    pub fn source_rank(&self) -> u8 {
        match self {
            MatchSource::Usab => 0,
            MatchSource::Club => 1,
        }
    }
}

impl fmt::Display for MatchSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MatchSource {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "usab" => Ok(MatchSource::Usab),
            "club" => Ok(MatchSource::Club),
            other => Err(format!("invalid match source: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchStatus {
    Completed,
    Retired,
    Walkover,
    Nullified,
}

impl MatchStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            MatchStatus::Completed => "completed",
            MatchStatus::Retired => "retired",
            MatchStatus::Walkover => "walkover",
            MatchStatus::Nullified => "nullified",
        }
    }

    pub fn is_rated(&self) -> bool {
        matches!(self, MatchStatus::Completed | MatchStatus::Retired)
    }
}

impl fmt::Display for MatchStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MatchStatus {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "completed" => Ok(MatchStatus::Completed),
            "retired" => Ok(MatchStatus::Retired),
            "walkover" => Ok(MatchStatus::Walkover),
            "nullified" => Ok(MatchStatus::Nullified),
            other => Err(format!("invalid match status: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WinnerSide {
    A,
    B,
}

impl WinnerSide {
    pub fn as_str(&self) -> &'static str {
        match self {
            WinnerSide::A => "A",
            WinnerSide::B => "B",
        }
    }
}

impl fmt::Display for WinnerSide {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for WinnerSide {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_uppercase().as_str() {
            "A" => Ok(WinnerSide::A),
            "B" => Ok(WinnerSide::B),
            other => Err(format!("invalid winner side: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverrideAction {
    OverrideScore,
    Nullify,
    Restore,
}

impl OverrideAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            OverrideAction::OverrideScore => "override_score",
            OverrideAction::Nullify => "nullify",
            OverrideAction::Restore => "restore",
        }
    }
}

impl fmt::Display for OverrideAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for OverrideAction {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "override_score" => Ok(OverrideAction::OverrideScore),
            "nullify" => Ok(OverrideAction::Nullify),
            "restore" => Ok(OverrideAction::Restore),
            other => Err(format!("invalid override action: {other}")),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Player {
    pub player_id: i64,
    pub usab_id: Option<String>,
    pub club_player_key: Option<String>,
    pub international_key: Option<String>,
    pub name: String,
    pub gender: Option<String>,
    pub clubs: Vec<String>,
    pub states: Vec<String>,
    pub est_birth_year: Option<i32>,
    pub country: Option<String>,
    pub is_international: bool,
    pub is_inactive: bool,
    pub is_alumni: bool,
    pub last_synced_at: Option<DateTime<Utc>>,
}

impl Player {
    pub fn feathers_url(&self) -> Option<String> {
        self.usab_id
            .as_ref()
            .filter(|id| !id.trim().is_empty())
            .map(|id| format!("https://www.16feathers.org/#player/{}", id.trim()))
    }

    /// Stable, DB-independent identifier key (survives DB wipes/rebuilds):
    /// `usab:<usab_id>`, `club:<club_player_key>`, or `intl:<country>:<slug>`.
    pub fn stable_key(&self) -> String {
        if let Some(ref id) = self.usab_id {
            let trimmed = id.trim();
            if !trimmed.is_empty() {
                return format!("usab:{trimmed}");
            }
        }
        if let Some(ref key) = self.club_player_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                return format!("club:{trimmed}");
            }
        }
        if self.is_international {
            let country = self
                .country
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("intl")
                .to_ascii_lowercase();
            return format!("intl:{country}:{}", slugify_player_name(&self.name));
        }
        self.player_id.to_string()
    }

    /// Human-readable, permanent URL path for this player:
    /// `/players/usab/<usab_id>`, `/players/club/<club_key>`, or `/players/intl/<country>/<slug>`.
    pub fn url_path(&self) -> String {
        if let Some(ref id) = self.usab_id {
            let trimmed = id.trim();
            if !trimmed.is_empty() {
                return format!("/players/usab/{trimmed}");
            }
        }
        if let Some(ref key) = self.club_player_key {
            let trimmed = key.trim();
            if !trimmed.is_empty() {
                return format!("/players/club/{trimmed}");
            }
        }
        if self.is_international {
            let country = self
                .country
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("intl")
                .to_ascii_lowercase();
            return format!(
                "/players/intl/{country}/{}",
                slugify_player_name(&self.name)
            );
        }
        format!("/players/{}", self.player_id)
    }

    /// Derive a junior/open age group label from `est_birth_year` relative to `reference_year`.
    pub fn derived_age_group(&self, reference_year: i32) -> &'static str {
        let Some(birth_year) = self.est_birth_year else {
            return "open";
        };
        let age = reference_year - birth_year;
        if age <= 10 {
            "U11"
        } else if age <= 12 {
            "U13"
        } else if age <= 14 {
            "U15"
        } else if age <= 16 {
            "U17"
        } else if age <= 18 {
            "U19"
        } else {
            "open"
        }
    }
}

pub fn slugify_player_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_dash = false;
    for ch in crate::fingerprint::strip_seeding_suffix(name).chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "player".to_string()
    } else {
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tournament {
    pub tournament_id: i64,
    pub source: MatchSource,
    pub name: String,
    pub tournament_type: Option<String>,
    pub start_date: Option<NaiveDate>,
    pub end_date: Option<NaiveDate>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub wl_checksum_sha256: Option<String>,
    pub last_synced_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchRecord {
    pub match_id: i64,
    pub source: MatchSource,
    pub match_fingerprint: String,
    pub external_key: Option<String>,
    pub tournament_id: Option<i64>,
    pub club_event: Option<String>,
    pub played_date: NaiveDate,
    pub discipline: Discipline,
    pub category: Option<String>,
    pub age_group: Option<String>,
    pub round_name: Option<String>,
    pub round_order: i32,
    pub team_a_p1: i64,
    pub team_a_p2: Option<i64>,
    pub team_b_p1: i64,
    pub team_b_p2: Option<i64>,
    pub winner_side: WinnerSide,
    pub raw_score: Option<String>,
    pub status: MatchStatus,
    pub duration_minutes: Option<i32>,
    pub updated_at: DateTime<Utc>,
}

impl MatchRecord {
    pub fn team_a_ids(&self) -> Vec<i64> {
        match self.team_a_p2 {
            Some(p2) => vec![self.team_a_p1, p2],
            None => vec![self.team_a_p1],
        }
    }

    pub fn team_b_ids(&self) -> Vec<i64> {
        match self.team_b_p2 {
            Some(p2) => vec![self.team_b_p1, p2],
            None => vec![self.team_b_p1],
        }
    }

    pub fn all_player_ids(&self) -> Vec<i64> {
        let mut ids = self.team_a_ids();
        ids.extend(self.team_b_ids());
        ids
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchOverride {
    pub override_id: i64,
    pub target_source: MatchSource,
    pub target_key: String,
    pub action: OverrideAction,
    pub new_winner: Option<WinnerSide>,
    pub new_scores: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerRating {
    pub rating_set: RatingSet,
    pub discipline: Discipline,
    pub player_id: i64,
    pub mu: f64,
    pub sigma: f64,
    pub ordinal: f64,
    pub matches_played: i32,
    pub wins: i32,
    pub losses: i32,
    pub last_match_date: Option<NaiveDate>,
    pub last_delta_ordinal: f64,
    pub is_provisional: bool,
    pub rank_overall: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatingHistoryPoint {
    pub rating_set: RatingSet,
    pub discipline: Discipline,
    pub player_id: i64,
    pub match_id: i64,
    pub played_date: NaiveDate,
    pub mu_after: f64,
    pub sigma_after: f64,
    pub ordinal_after: f64,
    pub delta_ordinal: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncState {
    pub feathers_db_mtime: Option<String>,
    pub csv_bundle_hash: Option<String>,
    pub openskill_config_hash: Option<String>,
    pub last_sync_started_at: Option<DateTime<Utc>>,
    pub last_sync_completed_at: Option<DateTime<Utc>>,
    pub last_recompute_duration_ms: Option<i64>,
    pub rolling_cursor_player_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenSkillConfig {
    pub mu: f64,
    pub sigma: f64,
    pub beta: f64,
    pub tau: f64,
    pub kappa: f64,
    pub limit_sigma: bool,
    pub pairwise_margin: bool,
    pub margin: Option<f64>,
    pub ordinal_z: f64,
    pub ordinal_alpha: f64,
    pub ordinal_target: f64,
    pub international_mu: f64,
    pub international_sigma: f64,
    pub provisional_min_matches: i32,
    /// Standard deviation added to `σ` (in variance) per year of inactivity; `0.0` disables it.
    pub sigma_decay_annual_tau: f64,
    /// Days of inactivity before `σ` starts growing; `0` grows from the first day.
    pub sigma_decay_grace_days: u32,
}

impl OpenSkillConfig {
    /// Stock OpenSkill v5.2.0 Plackett-Luce reference hyperparameters.
    pub fn stock_v5_2_0() -> Self {
        Self {
            mu: 25.0,
            sigma: 25.0 / 3.0,
            beta: 25.0 / 6.0,
            tau: 25.0 / 300.0,
            kappa: 0.0001,
            limit_sigma: true,
            pairwise_margin: false,
            margin: Some(2.5),
            ordinal_z: 3.0,
            ordinal_alpha: 20.0,
            ordinal_target: 1500.0,
            international_mu: 32.0,
            international_sigma: 6.0,
            provisional_min_matches: 5,
            sigma_decay_annual_tau: 0.0,
            sigma_decay_grace_days: 0,
        }
    }

    /// Production v1.0.0 hyperparameters selected by the Milestone 2 walk-forward
    /// tuning study (`docs/TUNING_REPORT_v1.0.0.md`):
    /// - `margin = Some(2.5)` (best ranking/margin balance)
    /// - `beta = 9.0` (eliminates overconfidence from margin-amplified μ dispersion)
    /// - `tau = 0.5` (keeps σ responsive for fast-improving juniors while `limit_sigma = true`)
    /// - `international_mu = 25.0`, `international_sigma = 25.0 / 3.0` (standard prior; avoids overrating PanAm opponents)
    pub fn production_v1_0_0() -> Self {
        Self {
            beta: 9.0,
            tau: 0.5,
            international_mu: 25.0,
            international_sigma: 25.0 / 3.0,
            ..Self::stock_v5_2_0()
        }
    }

    /// Production v2.0.0 hyperparameters from the Milestone 3 study (`docs/TUNING_REPORT.md`).
    /// Uncertainty grows with calendar time away from play instead of by a fixed `tau` per match:
    /// - `tau = 0.0`, `sigma_decay_annual_tau = 6.0`, `sigma_decay_grace_days = 30`
    /// - `margin = Some(3.5)`, `beta = 8.0` (re-tuned jointly with the growth parameters)
    /// - international prior unchanged from v1.0.0
    pub fn production_v2_0_0() -> Self {
        Self {
            margin: Some(3.5),
            beta: 8.0,
            tau: 0.0,
            sigma_decay_annual_tau: 6.0,
            sigma_decay_grace_days: 30,
            ..Self::production_v1_0_0()
        }
    }

    /// Deterministic SHA-256 fingerprint of all rating hyperparameters so server startup
    /// can detect config changes and trigger an automatic recomputation.
    pub fn config_hash_sha256(&self) -> String {
        fn norm_bits(v: f64) -> u64 {
            if v == 0.0 {
                0.0_f64.to_bits()
            } else {
                v.to_bits()
            }
        }
        let margin_str = match self.margin {
            Some(m) => format!("some:{:016x}", norm_bits(m)),
            None => "none".to_string(),
        };
        let canonical = format!(
            "v2|mu={:016x}|sigma={:016x}|beta={:016x}|tau={:016x}|kappa={:016x}|limit_sigma={}|pairwise_margin={}|margin={}|z={:016x}|alpha={:016x}|target={:016x}|intl_mu={:016x}|intl_sigma={:016x}|prov={}|decay_tau={:016x}|decay_grace={}",
            norm_bits(self.mu),
            norm_bits(self.sigma),
            norm_bits(self.beta),
            norm_bits(self.tau),
            norm_bits(self.kappa),
            self.limit_sigma,
            self.pairwise_margin,
            margin_str,
            norm_bits(self.ordinal_z),
            norm_bits(self.ordinal_alpha),
            norm_bits(self.ordinal_target),
            norm_bits(self.international_mu),
            norm_bits(self.international_sigma),
            self.provisional_min_matches,
            norm_bits(self.sigma_decay_annual_tau),
            self.sigma_decay_grace_days,
        );
        let mut hasher = Sha256::new();
        hasher.update(canonical.as_bytes());
        hex::encode(hasher.finalize())
    }
}

impl Default for OpenSkillConfig {
    fn default() -> Self {
        Self::production_v2_0_0()
    }
}
