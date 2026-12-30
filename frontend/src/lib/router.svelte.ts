export type Route =
  | { name: 'leaderboard' }
  | { name: 'player'; playerKey: string }
  | { name: 'predict' }
  | { name: 'about' };

function safeDecode(segment: string): string {
  try {
    return decodeURIComponent(segment);
  } catch {
    return segment;
  }
}

export function parseRoute(pathname: string): Route {
  const clean = pathname.replace(/\/+$/, '') || '/';
  if (clean === '/predict') return { name: 'predict' };
  if (clean === '/about') return { name: 'about' };

  const usabMatch = clean.match(/^\/players\/usab\/([^/]+)$/);
  if (usabMatch) {
    return { name: 'player', playerKey: `usab:${safeDecode(usabMatch[1])}` };
  }
  const clubMatch = clean.match(/^\/players\/club\/([^/]+)$/);
  if (clubMatch) {
    return { name: 'player', playerKey: `club:${safeDecode(clubMatch[1])}` };
  }
  const intlMatch = clean.match(/^\/players\/intl\/([^/]+)\/([^/]+)$/);
  if (intlMatch) {
    return {
      name: 'player',
      playerKey: `intl:${safeDecode(intlMatch[1])}:${safeDecode(intlMatch[2])}`,
    };
  }
  const numericMatch = clean.match(/^\/players\/(\d+)$/);
  if (numericMatch) {
    return { name: 'player', playerKey: numericMatch[1] };
  }
  return { name: 'leaderboard' };
}

class RouterState {
  current = $state<Route>(parseRoute(window.location.pathname));
  search = $state<string>(window.location.search);
  /** Increments on explicit navigate() and browser popstate (NOT on replaceQuery) so pages resync URL state. */
  navVersion = $state<number>(0);

  constructor() {
    window.addEventListener('popstate', () => {
      this.current = parseRoute(window.location.pathname);
      this.search = window.location.search;
      this.navVersion += 1;
    });
  }

  queryParams(): URLSearchParams {
    return new URLSearchParams(this.search);
  }

  navigate(pathWithQuery: string) {
    const url = new URL(pathWithQuery, window.location.origin);
    const full = `${url.pathname}${url.search}`;
    const existing = `${window.location.pathname}${window.location.search}`;
    if (existing !== full) {
      window.history.pushState({}, '', full);
    }
    this.current = parseRoute(url.pathname);
    this.search = url.search;
    this.navVersion += 1;
    window.scrollTo({ top: 0, behavior: 'instant' });
  }

  replacePathAndQuery(pathname: string, params: Record<string, string | null | undefined>) {
    const qs = new URLSearchParams();
    for (const [k, v] of Object.entries(params)) {
      if (v !== null && v !== undefined && v !== '') {
        qs.set(k, v);
      }
    }
    const queryStr = qs.toString();
    const nextSearch = queryStr ? `?${queryStr}` : '';
    const nextFull = `${pathname}${nextSearch}`;
    const existing = `${window.location.pathname}${window.location.search}`;
    if (existing !== nextFull) {
      window.history.replaceState({}, '', nextFull);
      this.search = nextSearch;
    }
  }

  replaceQuery(params: Record<string, string | null | undefined>) {
    this.replacePathAndQuery(window.location.pathname, params);
  }
}

export const router = new RouterState();

/** Preserve native browser behavior for Ctrl/Cmd/Shift/Alt/middle-click (open in new tab/window). */
export function handleLinkClick(e: MouseEvent, href: string) {
  if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) {
    return;
  }
  e.preventDefault();
  router.navigate(href);
}
