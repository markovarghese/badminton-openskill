<script lang="ts">
  interface Props {
    text: string;
    label?: string;
    align?: 'left' | 'center' | 'right';
  }

  let { text, label = 'More information', align = 'center' }: Props = $props();
  let open = $state(false);
</script>

<span class="info-tip">
  <span
    class="info-trigger"
    role="button"
    tabindex="0"
    aria-label={label}
    aria-expanded={open}
    onmouseenter={() => (open = true)}
    onmouseleave={() => (open = false)}
    onclick={(e) => {
      e.stopPropagation();
      open = !open;
    }}
    onkeydown={(e) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        e.stopPropagation();
        open = !open;
      } else if (e.key === 'Escape') {
        open = false;
      }
    }}
    onfocus={() => (open = true)}
    onblur={() => (open = false)}
  >
    ?
  </span>
  {#if open}
    <span class={['info-popover', `align-${align}`]} role="tooltip">
      {text}
    </span>
  {/if}
</span>

<style>
  .info-tip {
    position: relative;
    display: inline-flex;
    align-items: center;
    vertical-align: middle;
    margin-left: 4px;
  }

  .info-trigger {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 15px;
    height: 15px;
    border-radius: 999px;
    border: 1px solid var(--border-strong);
    background: var(--surface-muted);
    color: var(--text-subtle);
    font-size: 0.68rem;
    font-weight: 700;
    line-height: 1;
    cursor: help;
    text-transform: none;
    letter-spacing: 0;
    font-family: inherit;
    user-select: none;
    transition: background 0.15s, color 0.15s, border-color 0.15s;
  }

  .info-trigger:hover,
  .info-trigger:focus-visible {
    background: var(--accent-soft);
    border-color: var(--accent);
    color: var(--accent-soft-text);
    outline: none;
  }

  .info-popover {
    position: absolute;
    top: calc(100% + 7px);
    width: 245px;
    padding: 9px 11px;
    border-radius: var(--radius-sm);
    background: #0f172a;
    color: #f8fafc;
    font-size: 0.78rem;
    font-weight: 400;
    line-height: 1.45;
    text-align: left;
    text-transform: none;
    letter-spacing: normal;
    white-space: normal;
    box-shadow: 0 8px 20px rgba(15, 23, 42, 0.22);
    z-index: 60;
    pointer-events: none;
  }

  .align-center {
    left: 50%;
    transform: translateX(-50%);
  }

  .align-left {
    left: 0;
  }

  .align-right {
    right: 0;
  }
</style>
