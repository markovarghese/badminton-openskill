<script lang="ts">
  import { onMount } from 'svelte';
  import { getMeta, type MetaResponse } from './lib/api';
  import { handleLinkClick, router } from './lib/router.svelte';
  import AboutPage from './pages/AboutPage.svelte';
  import LeaderboardPage from './pages/LeaderboardPage.svelte';
  import PlayerDetailPage from './pages/PlayerDetailPage.svelte';
  import PredictPage from './pages/PredictPage.svelte';

  let meta = $state<MetaResponse | null>(null);
  let metaError = $state<string | null>(null);

  async function loadMeta() {
    metaError = null;
    try {
      meta = await getMeta();
    } catch (e) {
      metaError = e instanceof Error ? e.message : String(e);
    }
  }

  onMount(() => {
    loadMeta();
  });

  $effect(() => {
    const r = router.current;
    if (r.name === 'leaderboard') {
      document.title = 'Leaderboard — ShuttleSkill';
    } else if (r.name === 'player') {
      document.title = 'Player Profile — ShuttleSkill';
    } else if (r.name === 'predict') {
      document.title = 'Head-to-Head & Matchup Predictor — ShuttleSkill';
    } else if (r.name === 'about') {
      document.title = 'Methodology & Status — ShuttleSkill';
    }
  });
</script>

<a class="skip-link" href="#main-content">Skip to main content</a>

<header class="topbar">
  <div class="container topbar-inner">
    <a href="/" class="brand" onclick={(e) => handleLinkClick(e, '/')}>
      <img class="brand-logo" src="/logo.png" alt="" width="34" height="34" aria-hidden="true" />
      <span class="brand-wordmark">Shuttle<span class="brand-skill">Skill</span></span>
    </a>

    <nav class="nav" aria-label="Main navigation">
      <a
        href="/"
        class={['nav-link', { active: router.current.name === 'leaderboard' || router.current.name === 'player' }]}
        aria-current={router.current.name === 'leaderboard' ? 'page' : undefined}
        onclick={(e) => handleLinkClick(e, '/')}
      >
        Leaderboard
      </a>
      <a
        href="/predict"
        class={['nav-link', { active: router.current.name === 'predict' }]}
        aria-current={router.current.name === 'predict' ? 'page' : undefined}
        onclick={(e) => handleLinkClick(e, '/predict')}
      >
        Matchup Predictor
      </a>
      <a
        href="/about"
        class={['nav-link', { active: router.current.name === 'about' }]}
        aria-current={router.current.name === 'about' ? 'page' : undefined}
        onclick={(e) => handleLinkClick(e, '/about')}
      >
        Methodology &amp; Status
      </a>
    </nav>
  </div>
</header>

<main id="main-content" class="main">
  <div class="container">
    {#if router.current.name === 'leaderboard'}
      <LeaderboardPage {meta} />
    {:else if router.current.name === 'player'}
      <PlayerDetailPage playerKey={router.current.playerKey} {meta} />
    {:else if router.current.name === 'predict'}
      <PredictPage {meta} />
    {:else}
      <AboutPage {meta} {metaError} onRetryMeta={loadMeta} />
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
      {#if meta}
        v{meta.app_version}{#if meta.git_sha} · {meta.git_sha}{/if}
      {/if}
    </span>
  </div>
</footer>
