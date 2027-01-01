<script lang="ts">
  import type { MetaResponse } from '../lib/api';

  interface Props {
    meta: MetaResponse | null;
    metaError?: string | null;
    onRetryMeta?: () => void;
  }

  let { meta, metaError = null, onRetryMeta }: Props = $props();
  let provMin = $derived(meta?.openskill.provisional_min_matches ?? 5);
  let mv = $derived(meta?.model_validation ?? null);
</script>

<div class="page-header">
  <div>
    <h1 class="page-title">Why ShuttleSkill &amp; Methodology</h1>
    <p class="page-subtitle">
      Why skill ratings complement traditional tournament rankings, how to read the numbers, empirical validation results, and live sync status.
    </p>
  </div>
</div>

<div id="why" class="card why-card" style="margin-bottom: 18px;">
  <div class="why-grid">
    <div class="why-copy">
      <h2 class="sec-h">Why ShuttleSkill?</h2>
      <p>
        Traditional tournament points rankings (like USAB and BWF) are designed to reward circuit
        participation as much as match strength. <strong>ShuttleSkill</strong> complements those
        rankings with a universal, match-based skill rating—similar in spirit to Chess Elo or
        Tennis UTR/WTN:
      </p>
      <ul class="why-list">
        <li>
          <strong>Skill over travel volume:</strong> A strong player who competes mostly in local
          events can sit far below a weaker player who travels to every national tournament.
          ShuttleSkill rates players strictly by <em>who they beat and how decisively</em>.
        </li>
        <li>
          <strong>One universal scale across age groups &amp; genders:</strong> Instead of splitting
          players into separate U11, U13, U15, U17, and U19 buckets, everyone shares one Singles
          ladder and one Doubles ladder—making it easy to track true progress as juniors play up.
        </li>
        <li>
          <strong>Better doubles partner scouting &amp; club ladders:</strong> Compare potential
          partners and matchups using ratings, calibrated 15-pt / 21-pt score projections, and
          common opponents. An optional <em>Club Mode</em> also lets academies include local
          tournaments or challenge games alongside USAB results to gauge new players objectively.
        </li>
      </ul>
    </div>
    <figure class="why-comic">
      <a href="/why-shuttleskill-comic.jpg" target="_blank" rel="noopener noreferrer" title="Open full-size comic">
        <img
          src="/why-shuttleskill-comic.jpg"
          alt="4-panel comic showing why USAB rankings can fool you when comparing a frequent traveler ranked #45 against a stronger local player ranked #180, and how ShuttleSkill measures true playing strength"
          loading="lazy"
        />
      </a>
      <figcaption>Tap or click the comic to view full size.</figcaption>
    </figure>
  </div>
</div>

<div class="card quick-guide" style="margin-bottom: 18px;">
  <h2 class="sec-h">Quick Guide for Players &amp; Parents</h2>
  <div class="quick-grid">
    <div>
      <h3 class="qg-title">1. Higher rating is stronger ↑</h3>
      <p>
        Just like Elo (chess) or UTR (tennis), a <strong>higher number always means a stronger
        player</strong>. If you are used to USTA's World Tennis Number (WTN), where lower numbers
        are stronger, note that OpenSkill goes the opposite direction.
      </p>
    </div>
    <div>
      <h3 class="qg-title">2. What the numbers mean</h3>
      <p>
        Every new player starts at <strong>1500</strong>. Across USAB juniors today, most rated
        players fall between <strong>~800 and ~3200</strong>, with top national contenders above
        <strong>2800</strong>. On player profiles, check <code>Rank #X / Total</code> to see exact
        ladder standing at a glance.
      </p>
    </div>
    <div>
      <h3 class="qg-title">3. What μ ± σ &amp; "Prov" mean</h3>
      <p>
        <strong>μ</strong> (mu) is our estimate of a player's true skill, and <strong>σ</strong>
        (sigma) is uncertainty. Players with fewer than {provMin} rated matches show a
        <span class="badge badge-prov">Prov</span> badge and have higher uncertainty, so their
        rating moves faster early on and stabilizes as they play more matches. If others
        keep competing while a player sits out more than
        {meta?.openskill.sigma_decay_grace_days ?? 30} days, σ slowly grows again, so the rating eases
        down even though μ stays the same.
      </p>
    </div>
    <div>
      <h3 class="qg-title">4. Cross-age, upsets &amp; score margins</h3>
      <p>
        All ages and genders share one Singles ladder and one Doubles ladder so players who play up
        an age group are rated fairly. Beating a higher-rated opponent or winning decisively (e.g.,
        21–7 or 15–5) earns more points than an expected close win, while walkovers do not change
        ratings.
      </p>
    </div>
  </div>
</div>

{#if mv}
  <div class="card" style="margin-bottom: 18px;">
    <div class="val-head">
      <div>
        <h2 class="sec-h" style="margin-bottom: 4px;">Model Validation &amp; Accuracy</h2>
        <p class="val-sub">
          Strict zero-leakage chronological walk-forward study on {mv.dataset_snapshot}.
          Held-out test window: <span class="mono">{mv.heldout_window}</span>.
        </p>
      </div>
      <span class="badge badge-val">Held-Out Test · n = {mv.heldout_matches.toLocaleString()}</span>
    </div>

    <div class="val-kpis">
      <div class="val-kpi">
        <div class="val-kpi-label">Pick Accuracy</div>
        <div class="val-kpi-value mono">{(mv.openskill_pick_accuracy * 100).toFixed(2)}%</div>
        <div class="val-kpi-cmp">
          vs. {(mv.v1_openskill_pick_accuracy * 100).toFixed(2)}% v1.0.0 ·
          {(mv.elo_pick_accuracy * 100).toFixed(2)}% Elo (K={mv.elo_best_k})
        </div>
      </div>

      <div class="val-kpi">
        <div class="val-kpi-label">Log-Loss (lower ↓)</div>
        <div class="val-kpi-value mono">{mv.openskill_log_loss.toFixed(4)}</div>
        <div class="val-kpi-cmp">
          vs. {mv.v1_openskill_log_loss.toFixed(4)} v1.0.0 · {mv.elo_log_loss.toFixed(4)} Elo
        </div>
      </div>

      <div class="val-kpi">
        <div class="val-kpi-label">Calibration Error (ECE ↓)</div>
        <div class="val-kpi-value mono">{(mv.openskill_ece * 100).toFixed(2)}%</div>
        <div class="val-kpi-cmp">
          vs. {(mv.v1_openskill_ece * 100).toFixed(2)}% v1.0.0 · {(mv.elo_ece * 100).toFixed(2)}% Elo
        </div>
      </div>

      <div class="val-kpi">
        <div class="val-kpi-label">2026 Format Generalization</div>
        <div class="val-kpi-value mono">
          {(mv.pt15_2026_pick_accuracy * 100).toFixed(1)}% / {(mv.pt21_2026_pick_accuracy * 100).toFixed(1)}%
        </div>
        <div class="val-kpi-cmp">
          15-pt ({mv.pt15_2026_matches.toLocaleString()}) · 21-pt ({mv.pt21_2026_matches.toLocaleString()})
        </div>
      </div>
    </div>

    <p class="val-note">
      <strong>Calibrated Set &amp; Score Projections on /predict:</strong> Best-of-3 straight-set
      probabilities (<code>2–0</code> / <code>2–1</code> / <code>1–2</code> / <code>0–2</code>) are
      fitted via signed-logit logistic regression separately for Singles/Doubles and 15-pt/21-pt
      formats, guaranteeing exact coherence with the headline OpenSkill win probability. Typical
      game score ranges show the calibrated 25th–75th percentile (IQR) loser points (~50% held-out
      empirical coverage).
    </p>
  </div>
{/if}

<div class="grid-2" style="margin-bottom: 18px;">
  <div class="card">
    <h2 class="sec-h">OpenSkill v5.2.0 (Plackett-Luce)</h2>
    <p>
      Powered by a pure-Rust port of the open-source, patent-free
      <a href="https://openskill.philihp.com" target="_blank" rel="noopener noreferrer">OpenSkill v5.2.0 ↗</a>
      Plackett-Luce rating model (verified against
      <a href="https://github.com/philihp/openskill.js" target="_blank" rel="noopener noreferrer">openskill.js ↗</a>).
      Every player is modeled by a Gaussian skill estimate <strong>μ</strong> (mean skill) and
      <strong>σ</strong> (uncertainty). New players begin at
      <code>μ = {meta?.openskill.mu ?? 25.0}</code>,
      <code>σ = {(meta?.openskill.sigma ?? 25 / 3).toFixed(3)}</code>.
    </p>
    <p>
      Hyperparameters are empirically tuned for USAB junior badminton: match spread
      <code>β = {(meta?.openskill.beta ?? 8.0).toFixed(2)}</code> calibrates win probabilities for
      score-margin dispersion, and <code>limitSigma = {String(meta?.openskill.limit_sigma ?? true)}</code>
      ensures winning a match never lowers a player's leaderboard ordinal.
    </p>
    <p>
      <strong>Time away from play:</strong> Each match makes us more certain about a player, and time
      without matches makes us less certain. After
      {meta?.openskill.sigma_decay_grace_days ?? 30} days without a rated match, σ grows with each further day as
      <code>√(σ² + {(meta?.openskill.sigma_decay_annual_tau ?? 6.0).toFixed(1)}² × years)</code>, up
      to the newcomer value. The skill estimate μ never changes from inactivity, so the displayed
      rating drifts down only because we are less sure of it, and the first matches back move it
      faster. This replaces the fixed per-match <code>τ</code> used in v1.0.0.
    </p>
    <p>
      <strong>Measured to the latest match, not today:</strong> Time away is counted up to the
      most recent rated match in the rating set{#if meta}{' '}(USAB: <span class="mono">{meta.as_of_date}</span>){/if},
      so nobody drifts during an off-season when no one is playing. Junior age groups follow the
      calendar and roll over on January 1, US Central Time.
    </p>
    <p>
      <strong>Display Ordinal:</strong>
      <code>1500 + 20 × (μ − 3σ)</code>. A newcomer starts at <code>1500.0</code>, with established
      players typically spanning <code>~800–3200</code>.
    </p>
  </div>

  <div class="card">
    <h2 class="sec-h">Score-Margin Weighting &amp; Edge Cases</h2>
    <ul class="clean-list">
      <li>
        <strong>Normalized Game Margins:</strong> Each game computes
        <code>gᵢ = (wᵢ − lᵢ) / max(wᵢ, lᵢ)</code> across 15-pt, 21-pt, and deuce games, averaged and
        clamped to <code>[0, 1]</code> so a best-of-3 winner with fewer total points is never inverted.
      </li>
      <li>
        <strong>Dominance Threshold:</strong> Close wins (≤ ~{Math.round((meta?.openskill.margin ?? 3.5) * 10)}% point margin, e.g., 21–14 or 15–10)
        apply a standard <code>1.0×</code> update. Dominant wins beyond
        <code>margin = {meta?.openskill.margin ?? 3.5}</code> amplify μ logarithmically while keeping
        σ unaffected.
      </li>
      <li>
        <strong>Walkovers &amp; Nullified:</strong> Persisted with badges for full auditability and
        skipped in rating updates.
      </li>
      <li>
        <strong>Retirements:</strong> Rated as pure Win/Loss without margin amplification.
      </li>
      <li>
        <strong>International / PanAm Opponents:</strong> Non-USAB opponents initialize at the
        empirically validated prior
        <code>μ = {meta?.openskill.international_mu ?? 25.0}</code>,
        <code>σ = {(meta?.openskill.international_sigma ?? 25 / 3).toFixed(3)}</code> and update
        across all PanAm appearances.
      </li>
    </ul>
  </div>
</div>

<div class="grid-2">
  <div class="card">
    <h2 class="sec-h">Data Sources &amp; Attribution</h2>
    <p>
      <strong>Rating Algorithm:</strong> Built on
      <a href="https://openskill.philihp.com" target="_blank" rel="noopener noreferrer">OpenSkill ↗</a>
      (<a href="https://github.com/philihp/openskill.js" target="_blank" rel="noopener noreferrer">philihp/openskill.js ↗</a>,
      MIT License), created by Philihp Busby as an open-source, patent-free alternative to TrueSkill.
      The underlying Plackett-Luce Bayesian approximation was introduced by Ruby C. Weng &amp; Chih-Jen Lin (2011),
      <a href="https://jmlr.org/papers/v12/weng11a.html" target="_blank" rel="noopener noreferrer"><em>"A Bayesian Approximation Method for Online Ranking"</em> ↗</a>,
      <em>Journal of Machine Learning Research</em> 12, 267–300.
    </p>
    <p>
      <strong>USAB Match Data:</strong> Junior tournament match data is politely synced from
      <a href="https://www.16feathers.org" target="_blank" rel="noopener noreferrer">16feathers.org ↗</a>.
      Player pages link directly back to <code>16feathers.org/#player/&lt;usab_id&gt;</code> for full
      USAB bios, tournament placements, and medals.
    </p>
    <p>
      <strong>Club Data:</strong> Local club matches and score overrides can be added via
      version-controlled <code>data/*.csv</code> files validated in CI. All age groups and genders
      are pooled per discipline (<code>Singles</code> and <code>Doubles</code>); whenever club
      matches are present, a combined <strong>+ Club Matches</strong> ladder appears automatically
      alongside the official <strong>USAB Only</strong> ladder.
    </p>
  </div>

  <div class="card">
    <h2 class="sec-h">Live Runtime &amp; Sync Status</h2>
    {#if meta}
      <dl class="status-grid">
        <dt>App Version</dt>
        <dd class="mono">
          v{meta.app_version}{#if meta.git_sha} ({meta.git_sha}){/if}
        </dd>

        <dt>In-Memory Cache</dt>
        <dd class="mono">
          {meta.players_count.toLocaleString()} players · {meta.matches_count.toLocaleString()} matches{#if meta.club_matches_count > 0} ({meta.club_matches_count.toLocaleString()} club){/if}
        </dd>

        <dt>16feathers db-mtime</dt>
        <dd class="mono">{meta.feathers_db_mtime ?? 'Not synced yet'}</dd>

        <dt>Last Sync Completed</dt>
        <dd class="mono">{meta.last_sync_completed_at ?? '—'}</dd>

        <dt>Last Recompute Time</dt>
        <dd class="mono">
          {meta.last_recompute_duration_ms !== null ? `${meta.last_recompute_duration_ms} ms` : '—'}
        </dd>

        <dt>CSV Bundle SHA-256</dt>
        <dd class="mono">{meta.csv_bundle_hash ? meta.csv_bundle_hash.slice(0, 16) + '…' : '—'}</dd>
      </dl>
    {:else if metaError}
      <div class="alert-error" style="margin-bottom: 10px;">Failed to load system status: {metaError}</div>
      {#if onRetryMeta}
        <button type="button" class="btn" onclick={onRetryMeta}>Retry</button>
      {/if}
    {:else}
      <p style="color: var(--text-subtle);">Loading system metadata...</p>
    {/if}
  </div>
</div>

<style>
  .sec-h {
    margin: 0 0 10px;
    font-size: 1.08rem;
  }
  .why-grid {
    display: grid;
    grid-template-columns: minmax(0, 1.15fr) minmax(260px, 420px);
    gap: 20px 24px;
    align-items: center;
  }
  .why-list {
    margin: 8px 0 0;
    padding-left: 18px;
    color: var(--text-muted);
    font-size: 0.92rem;
    display: flex;
    flex-direction: column;
    gap: 9px;
  }
  .why-comic {
    margin: 0;
    text-align: center;
  }
  .why-comic img {
    width: 100%;
    height: auto;
    display: block;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border);
    box-shadow: var(--shadow-sm);
  }
  .why-comic figcaption {
    margin-top: 6px;
    font-size: 0.78rem;
    color: var(--text-subtle);
  }
  @media (max-width: 820px) {
    .why-grid {
      grid-template-columns: 1fr;
    }
    .why-comic {
      max-width: 480px;
      margin: 0 auto;
    }
  }
  .quick-guide {
    background: #f8fafc;
  }
  .quick-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
    gap: 14px 20px;
  }
  .qg-title {
    margin: 0 0 5px;
    font-size: 0.92rem;
    color: var(--text);
  }
  .val-head {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 12px;
    flex-wrap: wrap;
    margin-bottom: 14px;
  }
  .val-sub {
    margin: 0;
    font-size: 0.85rem;
    color: var(--text-subtle);
  }
  .badge-val {
    background: var(--accent-soft);
    color: var(--accent-soft-text);
    padding: 4px 10px;
    font-size: 0.74rem;
  }
  .val-kpis {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: 12px;
    margin-bottom: 14px;
  }
  .val-kpi {
    background: #f8fafc;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 12px 14px;
  }
  .val-kpi-label {
    font-size: 0.74rem;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--text-subtle);
    margin-bottom: 4px;
  }
  .val-kpi-value {
    font-size: 1.35rem;
    font-weight: 800;
    color: var(--accent);
    line-height: 1.2;
  }
  .val-kpi-cmp {
    font-size: 0.78rem;
    color: var(--text-subtle);
    margin-top: 4px;
  }
  .val-note {
    margin: 0;
    font-size: 0.86rem;
    color: var(--text-muted);
    background: #f8fafc;
    border-left: 3px solid var(--accent);
    padding: 10px 12px;
    border-radius: 0 var(--radius-sm) var(--radius-sm) 0;
  }
  p {
    margin: 0 0 10px;
    color: var(--text-muted);
    font-size: 0.93rem;
  }
  .clean-list {
    margin: 0;
    padding-left: 18px;
    color: var(--text-muted);
    font-size: 0.92rem;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .status-grid {
    display: grid;
    grid-template-columns: minmax(120px, 160px) 1fr;
    gap: 8px 12px;
    margin: 0;
    font-size: 0.88rem;
  }
  @media (max-width: 460px) {
    .status-grid {
      grid-template-columns: 1fr;
      gap: 2px;
    }
    dd {
      margin-bottom: 8px;
    }
  }
  dt {
    color: var(--text-subtle);
    font-weight: 600;
  }
  dd {
    margin: 0;
    color: var(--text);
    word-break: break-all;
  }
</style>
