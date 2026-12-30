<script lang="ts">
  import { onMount } from 'svelte';
  import {
    fmtOrdinal,
    getPlayerDetail,
    predictMatchup,
    searchPlayers,
    type Discipline,
    type PlayerSearchItem,
    type PredictResponse,
    type RatingSet,
  } from '../lib/api';
  import { router } from '../lib/router.svelte';

  const initQs = router.queryParams();
  let ratingSet = $state<RatingSet>(initQs.get('set') === 'usab' ? 'usab' : 'club');
  let discipline = $state<Discipline>(initQs.get('discipline') === 'doubles' ? 'doubles' : 'singles');

  let teamA = $state<(PlayerSearchItem | null)[]>([null, null]);
  let teamB = $state<(PlayerSearchItem | null)[]>([null, null]);

  let queriesA = $state<string[]>(['', '']);
  let queriesB = $state<string[]>(['', '']);
  let resultsA = $state<PlayerSearchItem[][]>([[], []]);
  let resultsB = $state<PlayerSearchItem[][]>([[], []]);
  let openSlot = $state<string | null>(null);

  let prediction = $state<PredictResponse | null>(null);
  let predictError = $state<string | null>(null);
  let predicting = $state(false);
  let hydratedFromUrl = $state(false);

  let slotCount = $derived(discipline === 'singles' ? 1 : 2);

  function parseKeyList(raw: string | null): string[] {
    if (!raw) return [];
    return raw
      .split(',')
      .map((s) => s.trim())
      .filter((s) => s.length > 0)
      .slice(0, 2);
  }

  async function hydrateSlot(side: 'A' | 'B', idx: number, keyOrId: string) {
    try {
      const detail = await getPlayerDetail(keyOrId);
      const key = `${ratingSet}_${discipline}` as
        | 'usab_singles'
        | 'usab_doubles'
        | 'club_singles'
        | 'club_doubles';
      const card = detail.ratings[key];
      const item: PlayerSearchItem = {
        player_id: detail.player_id,
        player_key: detail.player_key,
        player_url: detail.player_url,
        usab_id: detail.usab_id,
        name: detail.name,
        clubs: detail.clubs,
        states: detail.states,
        country: detail.country,
        is_international: detail.is_international,
        ordinal: card?.ordinal ?? (detail.is_international ? 1780 : 1500),
        mu: card?.mu ?? (detail.is_international ? 32 : 25),
        sigma: card?.sigma ?? (detail.is_international ? 6 : 25 / 3),
        matches_played: card?.matches_played ?? 0,
        is_provisional: card?.is_provisional ?? true,
      };
      if (side === 'A') {
        teamA[idx] = item;
        queriesA[idx] = item.name;
      } else {
        teamB[idx] = item;
        queriesB[idx] = item.name;
      }
    } catch {
      // Ignore invalid player keys in shared URL
    }
  }

  onMount(async () => {
    const aInit = parseKeyList(initQs.get('a'));
    const bInit = parseKeyList(initQs.get('b'));
    await Promise.all([
      ...aInit.map((k, idx) => hydrateSlot('A', idx, k)),
      ...bInit.map((k, idx) => hydrateSlot('B', idx, k)),
    ]);
    hydratedFromUrl = true;
  });

  async function runSearch(side: 'A' | 'B', idx: number, q: string) {
    openSlot = `${side}${idx}`;
    try {
      const items = await searchPlayers(q, ratingSet, discipline, 10);
      if (side === 'A') resultsA[idx] = items;
      else resultsB[idx] = items;
    } catch {
      if (side === 'A') resultsA[idx] = [];
      else resultsB[idx] = [];
    }
  }

  function pickPlayer(side: 'A' | 'B', idx: number, p: PlayerSearchItem) {
    if (side === 'A') {
      teamA[idx] = p;
      queriesA[idx] = p.name;
      resultsA[idx] = [];
    } else {
      teamB[idx] = p;
      queriesB[idx] = p.name;
      resultsB[idx] = [];
    }
    openSlot = null;
  }

  function clearSlot(side: 'A' | 'B', idx: number) {
    if (side === 'A') {
      teamA[idx] = null;
      queriesA[idx] = '';
    } else {
      teamB[idx] = null;
      queriesB[idx] = '';
    }
    prediction = null;
  }

  $effect(() => {
    const aPicked = teamA.slice(0, slotCount).filter((p): p is PlayerSearchItem => p !== null);
    const bPicked = teamB.slice(0, slotCount).filter((p): p is PlayerSearchItem => p !== null);
    const aIds = aPicked.map((p) => p.player_id);
    const bIds = bPicked.map((p) => p.player_id);

    if (hydratedFromUrl) {
      router.replaceQuery({
        set: ratingSet !== 'club' ? ratingSet : null,
        discipline: discipline !== 'singles' ? discipline : null,
        a: aPicked.length > 0 ? aPicked.map((p) => p.player_key).join(',') : null,
        b: bPicked.length > 0 ? bPicked.map((p) => p.player_key).join(',') : null,
      });
    }

    if (aIds.length !== slotCount || bIds.length !== slotCount) {
      prediction = null;
      predictError = null;
      return;
    }

    predicting = true;
    predictError = null;
    predictMatchup({
      set: ratingSet,
      discipline,
      team_a: aIds,
      team_b: bIds,
    })
      .then((res) => {
        prediction = res;
      })
      .catch((e) => {
        prediction = null;
        predictError = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        predicting = false;
      });
  });

  function qualityLabel(draw: number, maxWin: number): string {
    if (maxWin < 0.57) return 'Toss-Up Thriller';
    if (maxWin < 0.68) return 'Competitive Matchup';
    if (maxWin < 0.82) return 'Clear Favorite';
    return draw > 0.15 ? 'Solid Favorite' : 'Heavy Favorite';
  }
  function slotStats(side: 'A' | 'B', idx: number) {
    const live =
      side === 'A' ? prediction?.team_a_players[idx] : prediction?.team_b_players[idx];
    const picked = side === 'A' ? teamA[idx] : teamB[idx];
    return live ?? picked;
  }

  let predSummary = $derived(
    prediction
      ? {
          pA: prediction.team_a_win_prob * 100,
          pB: prediction.team_b_win_prob * 100,
          maxP: Math.max(prediction.team_a_win_prob, prediction.team_b_win_prob),
        }
      : null
  );
</script>

<div class="page-header">
  <div>
    <h1 class="page-title">Matchup Predictor</h1>
    <p class="page-subtitle">
      Simulate 1v1 singles and 2v2 doubles matchups using OpenSkill v5.2.0 <code>predictWin</code> &amp; <code>predictDraw</code>.
    </p>
  </div>

  <div class="toggles-group">
    <div class="segmented" role="group" aria-label="Rating set">
      <button class={{ active: ratingSet === 'usab' }} onclick={() => (ratingSet = 'usab')}>USAB</button>
      <button class={{ active: ratingSet === 'club' }} onclick={() => (ratingSet = 'club')}>
        Club (Combined)
      </button>
    </div>

    <div class="segmented" role="group" aria-label="Discipline">
      <button class={{ active: discipline === 'singles' }} onclick={() => (discipline = 'singles')}>
        1v1 Singles
      </button>
      <button class={{ active: discipline === 'doubles' }} onclick={() => (discipline = 'doubles')}>
        2v2 Doubles
      </button>
    </div>
  </div>
</div>

<div class="grid-2" style="margin-bottom: 20px;">
  <div class="card">
    <h2 class="team-heading team-a-title">Team A</h2>
    {#each Array.from({ length: slotCount }, (_, i) => i) as idx}
      <div class="slot-wrap">
        <label class="slot-label" for="team-a-{idx}">
          {slotCount === 1 ? 'Player A' : `Player A${idx + 1}`}
        </label>
        <div class="slot-input-row">
          <input
            id="team-a-{idx}"
            class="input"
            style="width: 100%;"
            placeholder="Type player name or USAB ID..."
            value={queriesA[idx]}
            onfocus={() => runSearch('A', idx, queriesA[idx])}
            oninput={(e) => {
              queriesA[idx] = (e.currentTarget as HTMLInputElement).value;
              runSearch('A', idx, queriesA[idx]);
            }}
          />
          {#if teamA[idx]}
            <button class="btn" onclick={() => clearSlot('A', idx)} aria-label="Clear slot">✕</button>
          {/if}
        </div>
        {#if openSlot === `A${idx}` && resultsA[idx].length > 0}
          <div class="dropdown">
            {#each resultsA[idx] as item (item.player_id)}
              <button class="drop-item" onclick={() => pickPlayer('A', idx, item)}>
                <span>
                  <strong>{item.name}</strong>
                  {#if item.usab_id}<span class="mono sub"> · {item.usab_id}</span>{/if}
                </span>
                <span class="mono ord-pill">{fmtOrdinal(item.ordinal)}</span>
              </button>
            {/each}
          </div>
        {/if}
        {#if teamA[idx]}
          <div class="selected-meta mono">
            Ordinal {fmtOrdinal(slotStats('A', idx)!.ordinal)} (μ {slotStats('A', idx)!.mu.toFixed(2)} ± σ {slotStats('A', idx)!.sigma.toFixed(2)}, {slotStats('A', idx)!.matches_played} matches)
          </div>
        {/if}
      </div>
    {/each}
  </div>

  <div class="card">
    <h2 class="team-heading team-b-title">Team B</h2>
    {#each Array.from({ length: slotCount }, (_, i) => i) as idx}
      <div class="slot-wrap">
        <label class="slot-label" for="team-b-{idx}">
          {slotCount === 1 ? 'Player B' : `Player B${idx + 1}`}
        </label>
        <div class="slot-input-row">
          <input
            id="team-b-{idx}"
            class="input"
            style="width: 100%;"
            placeholder="Type player name or USAB ID..."
            value={queriesB[idx]}
            onfocus={() => runSearch('B', idx, queriesB[idx])}
            oninput={(e) => {
              queriesB[idx] = (e.currentTarget as HTMLInputElement).value;
              runSearch('B', idx, queriesB[idx]);
            }}
          />
          {#if teamB[idx]}
            <button class="btn" onclick={() => clearSlot('B', idx)} aria-label="Clear slot">✕</button>
          {/if}
        </div>
        {#if openSlot === `B${idx}` && resultsB[idx].length > 0}
          <div class="dropdown">
            {#each resultsB[idx] as item (item.player_id)}
              <button class="drop-item" onclick={() => pickPlayer('B', idx, item)}>
                <span>
                  <strong>{item.name}</strong>
                  {#if item.usab_id}<span class="mono sub"> · {item.usab_id}</span>{/if}
                </span>
                <span class="mono ord-pill">{fmtOrdinal(item.ordinal)}</span>
              </button>
            {/each}
          </div>
        {/if}
        {#if teamB[idx]}
          <div class="selected-meta mono">
            Ordinal {fmtOrdinal(slotStats('B', idx)!.ordinal)} (μ {slotStats('B', idx)!.mu.toFixed(2)} ± σ {slotStats('B', idx)!.sigma.toFixed(2)}, {slotStats('B', idx)!.matches_played} matches)
          </div>
        {/if}
      </div>
    {/each}
  </div>
</div>

{#if predictError}
  <div class="alert-error">{predictError}</div>
{/if}

{#if prediction && predSummary}
  <div class="card result-card">
    <div class="prob-header">
      <div>
        <div class="prob-team">Team A Win Probability</div>
        <div class="prob-pct num" style="color: #0f766e;">{predSummary.pA.toFixed(1)}%</div>
      </div>
      <div class="quality-center">
        <span class="badge badge-info-pill">
          {qualityLabel(prediction.draw_quality, predSummary.maxP)}
        </span>
        <div class="quality-num mono">
          Match Quality (predictDraw): {(prediction.draw_quality * 100).toFixed(1)}%
        </div>
      </div>
      <div style="text-align: right;">
        <div class="prob-team">Team B Win Probability</div>
        <div class="prob-pct num" style="color: #1d4ed8;">{predSummary.pB.toFixed(1)}%</div>
      </div>
    </div>

    <div class="prob-bar" aria-label="Win probability bar">
      <div class="prob-fill-a" style="width: {predSummary.pA.toFixed(2)}%"></div>
      <div class="prob-fill-b" style="width: {predSummary.pB.toFixed(2)}%"></div>
    </div>

    <div class="grid-2" style="margin-top: 20px;">
      <div>
        <h3 class="breakdown-title">Team A Breakdown</h3>
        {#each prediction.team_a_players as p}
          <div class="breakdown-row">
            <a
              href={p.player_url}
              onclick={(e) => {
                e.preventDefault();
                router.navigate(p.player_url);
              }}
            >
              {p.name}
            </a>
            <span class="mono">
              <strong>{fmtOrdinal(p.ordinal)}</strong> (μ {p.mu.toFixed(2)} ± σ {p.sigma.toFixed(2)})
            </span>
          </div>
        {/each}
      </div>

      <div>
        <h3 class="breakdown-title">Team B Breakdown</h3>
        {#each prediction.team_b_players as p}
          <div class="breakdown-row">
            <a
              href={p.player_url}
              onclick={(e) => {
                e.preventDefault();
                router.navigate(p.player_url);
              }}
            >
              {p.name}
            </a>
            <span class="mono">
              <strong>{fmtOrdinal(p.ordinal)}</strong> (μ {p.mu.toFixed(2)} ± σ {p.sigma.toFixed(2)})
            </span>
          </div>
        {/each}
      </div>
    </div>
  </div>
{:else if !predicting}
  <div class="card empty-pred">
    Select {slotCount === 1 ? 'a player for each side' : 'two players per side'} above to calculate live win probability and match competitiveness.
  </div>
{/if}

<style>
  .toggles-group {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
  }
  .team-heading {
    margin: 0 0 14px;
    font-size: 1.05rem;
  }
  .team-a-title {
    color: #0f766e;
  }
  .team-b-title {
    color: #1d4ed8;
  }
  .slot-wrap {
    position: relative;
    margin-bottom: 14px;
  }
  .slot-label {
    display: block;
    font-size: 0.8rem;
    font-weight: 600;
    color: var(--text-subtle);
    margin-bottom: 4px;
  }
  .slot-input-row {
    display: flex;
    gap: 6px;
  }
  .dropdown {
    position: absolute;
    left: 0;
    right: 0;
    top: calc(100% + 4px);
    background: var(--surface);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-sm);
    box-shadow: var(--shadow);
    z-index: 20;
    max-height: 240px;
    overflow-y: auto;
  }
  .drop-item {
    width: 100%;
    text-align: left;
    border: none;
    background: transparent;
    padding: 9px 12px;
    display: flex;
    justify-content: space-between;
    align-items: center;
    cursor: pointer;
    font-size: 0.88rem;
  }
  .drop-item:hover {
    background: var(--surface-muted);
  }
  .sub {
    color: var(--text-subtle);
    font-size: 0.8rem;
  }
  .ord-pill {
    font-weight: 700;
    color: var(--accent);
  }
  .selected-meta {
    margin-top: 5px;
    font-size: 0.8rem;
    color: var(--text-muted);
  }
  .prob-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    margin-bottom: 12px;
  }
  .prob-team {
    font-size: 0.82rem;
    color: var(--text-subtle);
    font-weight: 600;
    text-transform: uppercase;
  }
  .prob-pct {
    font-size: 2rem;
    font-weight: 800;
    line-height: 1.1;
  }
  .quality-center {
    text-align: center;
  }
  .badge-info-pill {
    background: var(--accent-soft);
    color: var(--accent-soft-text);
    padding: 4px 10px;
    font-size: 0.78rem;
  }
  .quality-num {
    font-size: 0.82rem;
    color: var(--text-muted);
    margin-top: 5px;
  }
  .prob-bar {
    display: flex;
    height: 16px;
    border-radius: 999px;
    overflow: hidden;
    background: var(--surface-muted);
  }
  .prob-fill-a {
    background: linear-gradient(90deg, #0f766e, #14b8a6);
    transition: width 0.25s ease;
  }
  .prob-fill-b {
    background: linear-gradient(90deg, #2563eb, #1d4ed8);
    transition: width 0.25s ease;
  }
  .breakdown-title {
    margin: 0 0 8px;
    font-size: 0.92rem;
    color: var(--text-muted);
  }
  .breakdown-row {
    display: flex;
    justify-content: space-between;
    padding: 7px 0;
    border-bottom: 1px solid var(--border);
    font-size: 0.88rem;
  }
  .empty-pred {
    text-align: center;
    color: var(--text-subtle);
    padding: 32px 20px;
  }
</style>
