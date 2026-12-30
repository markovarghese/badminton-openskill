<script lang="ts">
  import { onMount } from 'svelte';
  import { getMeta, type MetaResponse } from './lib/api';
  import { router } from './lib/router.svelte';
  import AboutPage from './pages/AboutPage.svelte';
  import LeaderboardPage from './pages/LeaderboardPage.svelte';
  import PlayerDetailPage from './pages/PlayerDetailPage.svelte';
  import PredictPage from './pages/PredictPage.svelte';

  let meta = $state<MetaResponse | null>(null);

  onMount(async () => {
    try {
      meta = await getMeta();
    } catch {
      // handled gracefully by pages
    }
  });

  function navClick(e: MouseEvent, path: string) {
    e.preventDefault();
    router.navigate(path);
  }
</script>

<header class="topbar">
  <div class="container topbar-inner">
    <a href="/" class="brand" onclick={(e) => navClick(e, '/')}>
      <span class="brand-mark">OS</span>
      <span>Badminton OpenSkill</span>
    </a>

    <nav class="nav" aria-label="Main navigation">
      <a
        href="/"
        class={['nav-link', { active: router.current.name === 'leaderboard' || router.current.name === 'player' }]}
        onclick={(e) => navClick(e, '/')}
      >
        Leaderboard
      </a>
      <a
        href="/predict"
        class={['nav-link', { active: router.current.name === 'predict' }]}
        onclick={(e) => navClick(e, '/predict')}
      >
        Matchup Predictor
      </a>
      <a
        href="/about"
        class={['nav-link', { active: router.current.name === 'about' }]}
        onclick={(e) => navClick(e, '/about')}
      >
        Methodology &amp; Status
      </a>
    </nav>
  </div>
</header>

<main class="main">
  <div class="container">
    {#if router.current.name === 'leaderboard'}
      <LeaderboardPage {meta} />
    {:else if router.current.name === 'player'}
      <PlayerDetailPage playerKey={router.current.playerKey} />
    {:else if router.current.name === 'predict'}
      <PredictPage />
    {:else}
      <AboutPage {meta} />
    {/if}
  </div>
</main>

<footer class="footer">
  <div class="container footer-inner">
    <span>
      Powered by
      <a href="https://openskill.philihp.com" target="_blank" rel="noopener noreferrer">OpenSkill v5.2.0</a>
      (Plackett-Luce) · USAB match data courtesy of
      <a href="https://www.16feathers.org" target="_blank" rel="noopener noreferrer">16feathers.org</a>
    </span>
    <span class="mono">
      v{meta?.app_version ?? '0.2.0'}
      {#if meta?.git_sha} · {meta.git_sha}{/if}
    </span>
  </div>
</footer>
