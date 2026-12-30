<script lang="ts">
  import RatingChart from '../components/RatingChart.svelte';
  import {
    fmtDelta,
    fmtOrdinal,
    getPlayerDetail,
    type HistoryPoint,
    type PlayerDetailResponse,
    type RatingCard,
  } from '../lib/api';
  import { router } from '../lib/router.svelte';

  interface Props {
    playerKey: string;
  }

  let { playerKey }: Props = $props();

  type LadderKey = 'usab_singles' | 'usab_doubles' | 'club_singles' | 'club_doubles';
  const validLadders: LadderKey[] = ['usab_singles', 'usab_doubles', 'club_singles', 'club_doubles'];

  function parseLadderParam(raw: string | null): LadderKey | null {
    return raw && validLadders.includes(raw as LadderKey) ? (raw as LadderKey) : null;
  }

  let loading = $state(true);
  let error = $state<string | null>(null);
  let player = $state<PlayerDetailResponse | null>(null);
  let selectedChart = $state<LadderKey>(
    parseLadderParam(router.queryParams().get('ladder')) ?? 'usab_singles'
  );
  let showAllMatches = $state(router.queryParams().get('matches') === 'all');

  function syncUrl(canonicalPath?: string) {
    const path = canonicalPath ?? player?.player_url ?? window.location.pathname;
    router.replacePathAndQuery(path, {
      ladder: selectedChart,
      matches: showAllMatches ? 'all' : null,
    });
  }

  $effect(() => {
    const key = playerKey;
    const urlLadder = parseLadderParam(router.queryParams().get('ladder'));
    const urlAll = router.queryParams().get('matches') === 'all';
    if (urlLadder) selectedChart = urlLadder;
    showAllMatches = urlAll;

    loading = true;
    error = null;
    getPlayerDetail(key)
      .then((res) => {
        player = res;
        // Only auto-pick first populated ladder when URL didn't explicitly specify one
        if (!urlLadder) {
          if (res.history.usab_singles.length > 0) selectedChart = 'usab_singles';
          else if (res.history.club_singles.length > 0) selectedChart = 'club_singles';
          else if (res.history.usab_doubles.length > 0) selectedChart = 'usab_doubles';
          else if (res.history.club_doubles.length > 0) selectedChart = 'club_doubles';
        }
        syncUrl(res.player_url);
      })
      .catch((e) => {
        error = e instanceof Error ? e.message : String(e);
      })
      .finally(() => {
        loading = false;
      });
  });

  const ladderDefs: {
    key: 'usab_singles' | 'usab_doubles' | 'club_singles' | 'club_doubles';
    label: string;
  }[] = [
    { key: 'usab_singles', label: 'USAB Singles' },
    { key: 'usab_doubles', label: 'USAB Doubles' },
    { key: 'club_singles', label: 'Club Singles' },
    { key: 'club_doubles', label: 'Club Doubles' },
  ];

  function getCard(p: PlayerDetailResponse, key: (typeof ladderDefs)[number]['key']): RatingCard | null {
    return p.ratings[key];
  }

  function getHistory(p: PlayerDetailResponse, key: (typeof ladderDefs)[number]['key']): HistoryPoint[] {
    return p.history[key];
  }
  let ratingCards = $derived(
    player ? ladderDefs.map((ld) => ({ ld, card: getCard(player!, ld.key) })) : []
  );

  let selectedLadderLabel = $derived(
    ladderDefs.find((l) => l.key === selectedChart)?.label ?? ''
  );

  let isUsabLadder = $derived(selectedChart.startsWith('usab_'));

  let ladderMatches = $derived.by(() => {
    if (!player) return [];
    const wantDisc = selectedChart.endsWith('_singles') ? 'singles' : 'doubles';
    const wantUsabOnly = selectedChart.startsWith('usab_');
    return player.matches.filter((m) => {
      if (m.discipline !== wantDisc) return false;
      if (wantUsabOnly && m.source !== 'usab') return false;
      return true;
    });
  });

  let ladderRatedCount = $derived(
    player ? getHistory(player, selectedChart).length : 0
  );

  let ladderCountSummary = $derived(
    ladderMatches.length === ladderRatedCount
      ? `${ladderMatches.length}`
      : `${ladderMatches.length} · ${ladderRatedCount} rated`
  );

  let displayedMatches = $derived(
    player ? (showAllMatches ? player.matches : ladderMatches) : []
  );
</script>

<div class="back-row">
  <a
    href="/"
    onclick={(e) => {
      e.preventDefault();
      router.navigate('/');
    }}
  >
    ← Back to Leaderboard
  </a>
</div>

{#if loading}
  <div class="card">Loading player rating profile...</div>
{:else if error}
  <div class="alert-error">{error}</div>
{:else if player}
  <div class="page-header">
    <div>
      <div class="title-badges">
        <h1 class="page-title">{player.name}</h1>
        {#if player.is_international}
          <span class="badge badge-intl">{player.country ?? 'INTL'}</span>
        {/if}
      </div>
      <p class="page-subtitle">
        {#if player.gender}{player.gender} · {/if}
        {player.age_group === 'open' ? 'Open / Adult' : player.age_group}
        {#if player.clubs.length > 0} · {player.clubs.join(', ')}{/if}
        {#if player.states.length > 0} ({player.states.join(', ')}){/if}
        {#if player.usab_id} · <span class="mono">USAB #{player.usab_id}</span>{/if}
      </p>
    </div>

    {#if player.feathers_url}
      <a
        href={player.feathers_url}
        target="_blank"
        rel="noopener noreferrer"
        class="btn btn-primary"
      >
        View full USAB profile on 16feathers.org ↗
      </a>
    {/if}
  </div>

  <div class="grid-4" style="margin-bottom: 18px;">
    {#each ratingCards as { ld, card }}
      <button
        type="button"
        class={['card', 'rating-card', { selected: selectedChart === ld.key }]}
        onclick={() => {
          selectedChart = ld.key;
          showAllMatches = false;
          syncUrl();
        }}
      >
        <div class="rc-top">
          <span class="rc-label">{ld.label}</span>
          {#if card?.is_provisional}
            <span class="badge badge-prov">Prov</span>
          {/if}
        </div>
        {#if card}
          <div class="rc-ord num">{fmtOrdinal(card.ordinal)}</div>
          <div class="rc-sub mono">μ {card.mu.toFixed(2)} ± σ {card.sigma.toFixed(2)}</div>
          <div class="rc-meta">
            <span>Rank #{card.rank_overall}</span>
            <span class="mono">{card.wins}W–{card.losses}L</span>
            <span class="mono {card.last_delta_ordinal >= 0 ? 'delta-pos' : 'delta-neg'}">
              {fmtDelta(card.last_delta_ordinal)}
            </span>
          </div>
        {:else}
          <div class="rc-unrated">Unrated</div>
        {/if}
      </button>
    {/each}
  </div>

  <div class="card" style="margin-bottom: 18px;">
    <div class="controls-row">
      <div class="segmented" role="group" aria-label="History ladder">
        {#each ladderDefs as ld}
          <button
            class={{ active: selectedChart === ld.key }}
            onclick={() => {
              selectedChart = ld.key;
              showAllMatches = false;
              syncUrl();
            }}
          >
            {ld.label} ({getHistory(player, ld.key).length})
          </button>
        {/each}
      </div>
    </div>

    <RatingChart
      points={getHistory(player, selectedChart)}
      label={selectedLadderLabel}
    />
  </div>

  <div class="card">
    <div class="matches-header">
      <h2 class="section-title" style="margin: 0;">
        Match History &amp; Rating Deltas —
        {#if showAllMatches}
          All Matches ({player.matches.length})
        {:else}
          {selectedLadderLabel} ({ladderCountSummary})
        {/if}
      </h2>
      <div class="segmented" role="group" aria-label="Match history filter">
        <button
          class={{ active: !showAllMatches }}
          onclick={() => {
            showAllMatches = false;
            syncUrl();
          }}
        >
          {selectedLadderLabel} ({ladderMatches.length})
        </button>
        <button
          class={{ active: showAllMatches }}
          onclick={() => {
            showAllMatches = true;
            syncUrl();
          }}
        >
          All Matches ({player.matches.length})
        </button>
      </div>
    </div>
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>Date</th>
            <th>Event / Round</th>
            <th>Type</th>
            <th>Result</th>
            <th>Score</th>
            <th>Partner / Opponents</th>
            {#if showAllMatches || isUsabLadder}
              <th class="text-right">Δ USAB</th>
            {/if}
            {#if showAllMatches || !isUsabLadder}
              <th class="text-right">Δ Club</th>
            {/if}
          </tr>
        </thead>
        <tbody>
          {#if displayedMatches.length === 0}
            <tr>
              <td colspan={showAllMatches ? 8 : 7} style="text-align:center; padding: 28px; color: var(--text-subtle);">
                No matches recorded for this filter yet.
              </td>
            </tr>
          {:else}
            {#each displayedMatches as m (m.match_id)}
              <tr>
                <td class="mono" style="white-space: nowrap;">{m.played_date}</td>
                <td>
                  <div style="font-weight: 500;">{m.event_name}</div>
                  <div class="sub-line">
                    {m.category ?? m.discipline}{m.age_group ? ` ${m.age_group}` : ''}
                    {m.round_name ? ` · ${m.round_name}` : ''}
                  </div>
                </td>
                <td>
                  <span class="badge badge-muted">{m.source}</span>
                </td>
                <td>
                  {#if m.status === 'walkover'}
                    <span class="badge badge-prov">Walkover</span>
                  {:else if m.status === 'nullified'}
                    <span class="badge badge-muted">Nullified</span>
                  {:else}
                    <span class="badge {m.won ? 'badge-win' : 'badge-loss'}">
                      {m.won ? 'Win' : 'Loss'}
                    </span>
                    {#if m.status === 'retired'}
                      <span class="badge badge-prov" style="margin-left:4px;">Retired</span>
                    {/if}
                  {/if}
                </td>
                <td class="mono" style="white-space: nowrap;">{m.raw_score ?? '—'}</td>
                <td>
                  {#if m.partner}
                    <div class="sub-line">
                      w/
                      <a
                        href={m.partner.player_url}
                        onclick={(e) => {
                          e.preventDefault();
                          router.navigate(m.partner!.player_url);
                        }}
                      >
                        {m.partner.name}
                      </a>
                    </div>
                  {/if}
                  <div>
                    vs
                    {#each m.opponents as opp, idx}
                      {#if idx > 0} / {/if}
                      <a
                        href={opp.player_url}
                        onclick={(e) => {
                          e.preventDefault();
                          router.navigate(opp.player_url);
                        }}
                      >
                        {opp.name}
                      </a>
                      {#if opp.is_international && opp.country}
                        <span class="badge badge-intl" style="margin-left: 3px;">{opp.country}</span>
                      {/if}
                    {/each}
                  </div>
                </td>
                {#if showAllMatches || isUsabLadder}
                  <td class="text-right num">
                    {#if m.delta_ordinal_usab !== null}
                      <span class={m.delta_ordinal_usab >= 0 ? 'delta-pos' : 'delta-neg'}>
                        {fmtDelta(m.delta_ordinal_usab)}
                      </span>
                    {:else}
                      <span class="delta-zero">—</span>
                    {/if}
                  </td>
                {/if}
                {#if showAllMatches || !isUsabLadder}
                  <td class="text-right num">
                    {#if m.delta_ordinal_club !== null}
                      <span class={m.delta_ordinal_club >= 0 ? 'delta-pos' : 'delta-neg'}>
                        {fmtDelta(m.delta_ordinal_club)}
                      </span>
                    {:else}
                      <span class="delta-zero">—</span>
                    {/if}
                  </td>
                {/if}
              </tr>
            {/each}
          {/if}
        </tbody>
      </table>
    </div>
  </div>
{/if}

<style>
  .back-row {
    margin-bottom: 12px;
    font-size: 0.9rem;
  }
  .title-badges {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .rating-card {
    padding: 16px;
    text-align: left;
    width: 100%;
    cursor: pointer;
    font: inherit;
    color: inherit;
    transition: border-color 0.15s, box-shadow 0.15s;
  }
  .rating-card:hover {
    border-color: var(--border-strong);
  }
  .rating-card.selected {
    border-color: var(--accent);
    box-shadow: 0 0 0 1px var(--accent);
  }
  .matches-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    margin-bottom: 14px;
  }
  .rc-top {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 8px;
  }
  .rc-label {
    font-size: 0.82rem;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--text-subtle);
  }
  .rc-ord {
    font-size: 1.8rem;
    font-weight: 800;
    letter-spacing: -0.03em;
    line-height: 1.1;
  }
  .rc-sub {
    font-size: 0.82rem;
    color: var(--text-muted);
    margin-top: 4px;
  }
  .rc-meta {
    display: flex;
    justify-content: space-between;
    margin-top: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
    font-size: 0.82rem;
    color: var(--text-muted);
  }
  .rc-unrated {
    color: var(--text-subtle);
    padding: 20px 0;
    font-size: 0.95rem;
  }
  .section-title {
    margin: 0 0 14px;
    font-size: 1.1rem;
  }
  .sub-line {
    font-size: 0.79rem;
    color: var(--text-subtle);
  }
</style>
