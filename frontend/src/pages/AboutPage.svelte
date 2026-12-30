<script lang="ts">
  import type { MetaResponse } from '../lib/api';

  interface Props {
    meta: MetaResponse | null;
    metaError?: string | null;
    onRetryMeta?: () => void;
  }

  let { meta, metaError = null, onRetryMeta }: Props = $props();
  let provMin = $derived(meta?.openskill.provisional_min_matches ?? 5);
</script>

<div class="page-header">
  <div>
    <h1 class="page-title">Methodology &amp; System Status</h1>
    <p class="page-subtitle">
      A plain-English guide to reading ratings, followed by the OpenSkill v5.2.0 math and live sync status.
    </p>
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
        Every new domestic player starts at <strong>1500</strong>. Across USAB juniors today, most
        rated players fall between <strong>~900 and ~2850</strong>, with top national contenders
        above <strong>2600</strong>. On player profiles, check <code>Rank #X / Total</code> to see
        exact ladder standing at a glance.
      </p>
    </div>
    <div>
      <h3 class="qg-title">3. What μ ± σ &amp; "Prov" mean</h3>
      <p>
        <strong>μ</strong> (mu) is our estimate of a player's true skill, and <strong>σ</strong>
        (sigma) is uncertainty. Players with fewer than {provMin} rated matches show a
        <span class="badge badge-prov">Prov</span> badge and have higher uncertainty, so their
        rating moves faster early on and stabilizes as they play more matches.
      </p>
    </div>
    <div>
      <h3 class="qg-title">4. Cross-age, upsets &amp; score margins</h3>
      <p>
        All ages and genders share one Singles ladder and one Doubles ladder so players who play up
        an age group are rated fairly. Beating a higher-rated opponent or winning decisively (e.g.,
        21–7) earns more points than an expected close win, while walkovers do not change ratings.
      </p>
    </div>
  </div>
</div>

<div class="grid-2" style="margin-bottom: 18px;">
  <div class="card">
    <h2 class="sec-h">OpenSkill v5.2.0 (Plackett-Luce)</h2>
    <p>
      Powered by a pure-Rust port of the open-source, patent-free
      <a href="https://openskill.philihp.com" target="_blank" rel="noopener noreferrer">OpenSkill v5.2.0 ↗</a>
      Plackett-Luce rating model (verified against
      <a href="https://github.com/philihp/openskill.js" target="_blank" rel="noopener noreferrer">openskill.js ↗</a>).
      Every player is modeled by a Gaussian skill estimate <strong>μ</strong> (mean skill) and
      <strong>σ</strong> (uncertainty). New domestic players begin at
      <code>μ = {meta?.openskill.mu ?? 25.0}</code>,
      <code>σ = {(meta?.openskill.sigma ?? 8.333).toFixed(3)}</code>.
    </p>
    <p>
      Before each rated match, small dynamics noise
      <code>τ = {(meta?.openskill.tau ?? 0.0833).toFixed(4)}</code> is added to σ so ratings stay
      responsive over time, and <code>limitSigma = {String(meta?.openskill.limit_sigma ?? true)}</code>
      ensures winning a match never lowers a player's leaderboard ordinal.
    </p>
    <p>
      <strong>Display Ordinal:</strong>
      <code>1500 + 20 × (μ − 3σ)</code>. A newcomer starts at <code>1500.0</code>, and an average
      settled player sits near <code>2000</code>.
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
        <strong>Dominance Threshold:</strong> Close wins (≤ ~25% point margin, e.g., 21–16) apply a
        standard <code>1.0×</code> update. Dominant wins beyond <code>margin = {meta?.openskill.margin ?? 2.5}</code>
        amplify μ logarithmically while keeping σ unaffected.
      </li>
      <li>
        <strong>Walkovers &amp; Nullified:</strong> Persisted with badges for full auditability and
        skipped in rating updates.
      </li>
      <li>
        <strong>Retirements:</strong> Rated as pure Win/Loss without margin amplification.
      </li>
      <li>
        <strong>International / PanAm Prior:</strong> Non-USAB international opponents start at
        <code>μ = {meta?.openskill.international_mu ?? 32.0}</code>,
        <code>σ = {meta?.openskill.international_sigma ?? 6.0}</code> so USAB juniors receive fair
        rating credit against international rosters.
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
      <strong>Club Data:</strong> Club matches and score overrides live in version-controlled
      <code>data/*.csv</code> files validated in CI. All age groups and genders are pooled per
      discipline (<code>Singles</code> and <code>Doubles</code>) across two ladders:
      <strong>USAB</strong> and <strong>Club (Combined)</strong>.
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
        <dd class="mono">{meta.players_count.toLocaleString()} players · {meta.matches_count.toLocaleString()} matches</dd>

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
