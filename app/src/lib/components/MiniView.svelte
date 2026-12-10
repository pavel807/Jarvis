<script lang="ts">
  import { Maximize2 } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { ui } from "$lib/api/store.svelte";
  import { ru } from "$lib/i18n/ru";
  import CoreStage from "$lib/components/CoreStage.svelte";

  let label = $derived(ru.states[ui.state].label);

  function restore() {
    void ui.toggleMini(false);
  }
</script>

<div class="mini" data-tauri-drag-region>
  <button
    class="mini__restore"
    aria-label={ru.mini.restore}
    title={ru.mini.restore}
    onclick={restore}
  >
    <Icon icon={Maximize2} role="xs" />
  </button>

  <div class="mini__core">
    <CoreStage mini onActivate={restore} />
  </div>

  <div class="mini__meta" data-tauri-drag-region>
    <span class="mini__dot" aria-hidden="true"></span>
    <span class="mini__state">{label}</span>
  </div>

  <span class="mini__hint" data-tauri-drag-region>{ru.mini.hint}</span>
</div>

<style>
  .mini {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    width: 100%;
    height: 100dvh;
    padding: 18px 14px 12px;
    background: var(--bg);
    overflow: hidden;
    user-select: none;
  }

  .mini::after {
    content: "";
    position: absolute;
    inset: 5px;
    border: 1px solid var(--signal-line);
    opacity: 0.4;
    border-radius: var(--radius-lg);
    pointer-events: none;
  }

  .mini__core {
    position: relative;
    z-index: 1;
    /* Ядро вписывается и по ширине, и по высоте окна 240 × 240. */
    width: min(74vw, 172px, calc(100dvh - 84px));
  }

  .mini__meta {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 2px;
  }

  .mini__dot {
    width: 4px;
    height: 4px;
    border-radius: 999px;
    background: var(--state-color, var(--signal-bright));
  }

  .mini__state {
    font-size: 10.5px;
    font-weight: 500;
    letter-spacing: 0;
    color: var(--text-soft);
  }

  .mini__hint {
    color: var(--faint);
    font-size: 10px;
    line-height: 1.3;
    text-align: center;
  }

  .mini__restore {
    position: absolute;
    top: 10px;
    right: 10px;
    z-index: 2;
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: rgba(255, 255, 255, 0.025);
    color: var(--faint);
    opacity: 0.75;
    transition:
      color 140ms var(--ease-soft),
      border-color 140ms var(--ease-soft),
      background 140ms var(--ease-soft),
      opacity 140ms var(--ease-soft);
  }

  .mini__restore:hover {
    border-color: var(--border-strong);
    background: rgba(255, 255, 255, 0.05);
    color: var(--text);
    opacity: 1;
  }
</style>
