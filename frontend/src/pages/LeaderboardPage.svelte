<script lang="ts">
  import {
    fmtDelta,
    fmtOrdinal,
    getRankings,
    type Discipline,
    type MetaResponse,
    type RankingsResponse,
    type RatingSet,
  } from '../lib/api';
  import { router } from '../lib/router.svelte';

  interface Props {
    meta: MetaResponse | null;
  }

  let { meta }: Props = $props();

  const initQs = router.queryParams();
  let ratingSet = $state<RatingSet>(initQs.get('set') === 'club' ? 'club' : 'usab');
  let discipline = $state<Discipline>(initQs.get('discipline') === 'doubles' ? 'doubles' : 'singles');
  let gender = $state(initQs.get('gender') === 'M' || initQs.get('gender') === 'F' ? initQs.get('gender')! : 'all');
  let ageGroup = $state(initQs.get('age_group') || 'all');
  let club = $state(initQs.get('club') || 'all');
  let stateFilter = $state(initQs.get('state') || 'all');
  let includeProvisional = $state(initQs.get('provisional') !== 'false');
  let includeInternational = $state(initQs.get('international') !== 'false');
  let searchText = $state(initQs.get('q') || '');
  const initPage = Number(initQs.get('page'));
  let page = $state(Number.isInteger(initPage) && initPage >= 1 ? initPage : 1);
  const pageSize = 50;

  let loading = $state(false);
  let error = $state<string | null>(null);
  let data = $state<RankingsResponse | null>(null);

  let reqSeq = 0;

  $effect(() => {
    router.replaceQuery({
      set: ratingSet !== 'usab' ? ratingSet : null,
      discipline: discipline !== 'singles' ? discipline : null,
      gender: gender !== 'all' ? gender : null,
      age_group: ageGroup !== 'all' ? ageGroup : null,
      club: club !== 'all' ? club : null,
      state: stateFilter !== 'all' ? stateFilter : null,
      provisional: !includeProvisional ? 'false' : null,
      international: !includeInternational ? 'false' : null,
      q: searchText.trim() ? searchText.trim() : null,
      page: page > 1 ? String(page) : null,
    });

    const params = {
      set: ratingSet,
      discipline,
      gender,
      age_group: ageGroup,
      club,
      state: stateFilter,
      include_provisional: includeProvisional,
      include_international: includeInternational,
      q: searchText,
      page,
      page_size: pageSize,
    };

    const currentSeq = ++reqSeq;
    loading = true;
    error = null;

    getRankings(params)
      .then((res) => {
        if (currentSeq === reqSeq) {
          data = res;
        }
      })
      .catch((e) => {
        if (currentSeq === reqSeq) {
          error = e instanceof Error ? e.message : String(e);
        }
      })
      .finally(() => {
        if (currentSeq === reqSeq) {
          loading = false;
        }
      });
  });

  function resetPage() {
    page = 1;
  }

  let totalPages = $derived(data ? Math.max(1, Math.ceil(data.total / data.page_size)) : 1);
</script>

<div class="page-header">
  <div>
    <h1 class="page-title">OpenSkill Leaderboard</h1>
    <p class="page-subtitle">
      Cross-age, cross-gender Plackett-Luce ratings for USAB tournaments and club play.
    </p>
  </div>

  <div class="toggles-group">
    <div class="segmented" role="group" aria-label="Rating set">
      <button
        class={{ active: ratingSet === 'usab' }}
        onclick={() => {
          ratingSet = 'usab';
          resetPage();
        }}
      >
        USAB
      </button>
      <button
        class={{ active: ratingSet === 'club' }}
        onclick={() => {
          ratingSet = 'club';
          resetPage();
        }}
      >
        Club (Combined)
      </button>
    </div>

    <div class="segmented" role="group" aria-label="Discipline">
      <button
        class={{ active: discipline === 'singles' }}
        onclick={() => {
          discipline = 'singles';
          resetPage();
        }}
      >
        Singles
      </button>
      <button
        class={{ active: discipline === 'doubles' }}
        onclick={() => {
          discipline = 'doubles';
          resetPage();
        }}
      >
        Doubles
      </button>
    </div>
  </div>
</div>

<div class="card">
  <div class="controls-row">
    <input
      class="input search-input"
      type="search"
      placeholder="Search player name or USAB ID..."
      aria-label="Search player name or USAB ID"
      bind:value={searchText}
      oninput={resetPage}
    />

    <select class="select" aria-label="Gender" bind:value={gender} onchange={resetPage}>
      <option value="all">All Genders</option>
      <option value="M">Male (M)</option>
      <option value="F">Female (F)</option>
    </select>

    <select class="select" aria-label="Age group" bind:value={ageGroup} onchange={resetPage}>
      <option value="all">All Ages</option>
      {#each meta?.facets.age_groups ?? ['U11', 'U13', 'U15', 'U17', 'U19', 'open'] as ag}
        <option value={ag}>{ag === 'open' ? 'Open / Adult' : ag}</option>
      {/each}
    </select>

    <select class="select" aria-label="Club" bind:value={club} onchange={resetPage}>
      <option value="all">All Clubs</option>
      {#each meta?.facets.clubs ?? [] as c}
        <option value={c}>{c}</option>
      {/each}
    </select>

    <select class="select" aria-label="State" bind:value={stateFilter} onchange={resetPage}>
      <option value="all">All States</option>
      {#each meta?.facets.states ?? [] as st}
        <option value={st}>{st}</option>
      {/each}
    </select>
  </div>

  <div class="controls-row secondary-controls">
    <label class="checkbox-label">
      <input type="checkbox" bind:checked={includeProvisional} onchange={resetPage} />
      Include Provisional (&lt;5 matches)
    </label>
    <label class="checkbox-label">
      <input type="checkbox" bind:checked={includeInternational} onchange={resetPage} />
      Include International (PanAm)
    </label>
    <span class="result-count">
      {#if data}
        Showing <strong>{data.items.length}</strong> of <strong>{data.total}</strong> rated players
      {:else if loading}
        Loading ratings...
      {/if}
    </span>
  </div>

  {#if error}
    <div class="alert-error">{error}</div>
  {/if}

  <div class="table-wrap">
    <table>
      <thead>
        <tr>
          <th style="width: 64px;">Rank</th>
          <th>Player</th>
          <th>Club / State</th>
          <th class="text-right">Ordinal</th>
          <th class="text-right">μ ± σ</th>
          <th class="text-right">W–L</th>
          <th class="text-right">Recent Δ</th>
        </tr>
      </thead>
      <tbody>
        {#if !data || data.items.length === 0}
          <tr>
            <td colspan="7" class="empty-cell">
              {loading ? 'Loading leaderboard...' : 'No players match the selected filters.'}
            </td>
          </tr>
        {:else}
          {#each data.items as row (row.player_id)}
            <tr>
              <td class="num rank-cell">
                #{row.filtered_rank}
                {#if row.filtered_rank !== row.rank_overall}
                  <span class="overall-sub" title="Overall ladder rank">(#{row.rank_overall})</span>
                {/if}
              </td>
              <td>
                <div class="player-cell">
                  <a
                    href="{row.player_url}?ladder={ratingSet}_{discipline}"
                    class="player-name"
                    onclick={(e) => {
                      e.preventDefault();
                      router.navigate(`${row.player_url}?ladder=${ratingSet}_${discipline}`);
                    }}
                  >
                    {row.name}
                  </a>
                  {#if row.feathers_url}
                    <a
                      href={row.feathers_url}
                      target="_blank"
                      rel="noopener noreferrer"
                      class="ext-pill"
                      title="View full USAB profile on 16feathers.org"
                    >
                      16feathers ↗
                    </a>
                  {/if}
                  {#if row.is_provisional}
                    <span class="badge badge-prov">Prov</span>
                  {/if}
                  {#if row.is_international}
                    <span class="badge badge-intl">{row.country ?? 'INTL'}</span>
                  {/if}
                </div>
                <div class="player-meta">
                  {#if row.gender}<span>{row.gender}</span> · {/if}
                  <span>{row.age_group === 'open' ? 'Open' : row.age_group}</span>
                  {#if row.usab_id} · <span class="mono">USAB {row.usab_id}</span>{/if}
                </div>
              </td>
              <td class="club-cell">
                <div>{row.clubs.slice(0, 2).join(', ') || '—'}</div>
                {#if row.states.length > 0}
                  <div class="player-meta">{row.states.join(', ')}</div>
                {/if}
              </td>
              <td class="text-right num ordinal-cell">{fmtOrdinal(row.ordinal)}</td>
              <td class="text-right num muted-num">
                {row.mu.toFixed(2)} ± {row.sigma.toFixed(2)}
              </td>
              <td class="text-right num">
                {row.wins}–{row.losses}
              </td>
              <td class="text-right num">
                <span
                  class={row.last_delta_ordinal > 0.05
                    ? 'delta-pos'
                    : row.last_delta_ordinal < -0.05
                      ? 'delta-neg'
                      : 'delta-zero'}
                >
                  {fmtDelta(row.last_delta_ordinal)}
                </span>
              </td>
            </tr>
          {/each}
        {/if}
      </tbody>
    </table>
  </div>

  {#if data && totalPages > 1}
    <div class="pagination">
      <button class="btn" disabled={page <= 1} onclick={() => (page -= 1)}>← Previous</button>
      <span class="mono">Page {page} of {totalPages}</span>
      <button class="btn" disabled={page >= totalPages} onclick={() => (page += 1)}>Next →</button>
    </div>
  {/if}
</div>

<style>
  .toggles-group {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
  }
  .search-input {
    flex: 1 1 240px;
    min-width: 200px;
  }
  .secondary-controls {
    justify-content: space-between;
    padding-bottom: 12px;
    border-bottom: 1px solid var(--border);
  }
  .result-count {
    font-size: 0.86rem;
    color: var(--text-subtle);
    margin-left: auto;
  }
  .rank-cell {
    font-weight: 700;
    color: var(--text-muted);
    white-space: nowrap;
  }
  .overall-sub {
    font-size: 0.75rem;
    font-weight: 400;
    color: var(--text-subtle);
    margin-left: 2px;
  }
  .player-cell {
    display: flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
  }
  .player-name {
    font-weight: 600;
    color: var(--text);
  }
  .player-name:hover {
    color: var(--accent);
  }
  .ext-pill {
    font-size: 0.74rem;
    padding: 1px 6px;
    border-radius: 5px;
    background: var(--surface-muted);
    color: var(--text-muted);
    border: 1px solid var(--border);
  }
  .ext-pill:hover {
    background: var(--accent-soft);
    color: var(--accent-soft-text);
    text-decoration: none;
  }
  .player-meta {
    font-size: 0.78rem;
    color: var(--text-subtle);
    margin-top: 2px;
  }
  .club-cell {
    max-width: 220px;
    font-size: 0.86rem;
  }
  .ordinal-cell {
    font-weight: 700;
    font-size: 1rem;
    color: var(--text);
  }
  .muted-num {
    color: var(--text-muted);
    font-size: 0.86rem;
  }
  .empty-cell {
    text-align: center;
    padding: 36px 12px;
    color: var(--text-subtle);
  }
  .pagination {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-top: 16px;
  }
</style>
