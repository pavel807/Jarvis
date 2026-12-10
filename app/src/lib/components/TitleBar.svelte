<script lang="ts">
  import { onMount } from "svelte";
  import { Command, Maximize2, Minimize2, Minus, X } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import coreMark from "$lib/assets/core.png";
  import { ui } from "$lib/api/store.svelte";
  import { windowControls } from "$lib/api";
  import { ru } from "$lib/i18n/ru";

  let stateLabel = $derived(ru.states[ui.state].label);
  let maximized = $state(false);

  onMount(() => {
    let alive = true;
    const sync = async () => {
      const value = await windowControls.isMaximized();
      if (alive) maximized = value;
    };
    void sync();
    window.addEventListener("resize", sync);
    return () => {
      alive = false;
      window.removeEventListener("resize", sync);
    };
  });

  function toggleMaximize() {
    maximized = !maximized;
    void windowControls.toggleMaximize();
  }
</script>

<header class="titlebar" data-tauri-drag-region>
  <div class="titlebar__left" data-tauri-drag-region>
    <span class="brand-mark" aria-hidden="true">
      <img src={coreMark} alt="" width={22} height={22} />
    </span>
    <span class="wordmark" data-tauri-drag-region>J.A.R.V.I.S</span>
    {#if ui.settings.assistantName && ui.settings.assistantName !== "Джарвис"}
      <span class="titlebar__sep" aria-hidden="true"></span>
      <span class="assistant-name" data-tauri-drag-region>{ui.settings.assistantName}</span>
    {/if}
  </div>

  <div class="titlebar__right">
    <div class="readout" aria-live="polite">
      <span
        class="readout__lamp"
        class:readout__lamp--live={ui.state === "listening" || ui.state === "speaking"}
        aria-hidden="true"
      ></span>
      <span class="readout__value">{stateLabel}</span>
    </div>

    <button
      class="command-trigger"
      aria-label="Командная строка"
      title="Командная строка"
      onclick={() => ui.openPalette()}
    >
      <Icon icon={Command} role="xs" />
      <span>K</span>
    </button>

    <div class="window-controls" role="group" aria-label="Управление окном">
      <button
        class="window-control"
        aria-label="Свернуть"
        title="Свернуть"
        onclick={() => windowControls.minimize()}
      >
        <Icon icon={Minus} role="xs" />
      </button>
      <button
        class="window-control"
        aria-label={maximized ? "Восстановить" : "Развернуть"}
        title={maximized ? "Восстановить" : "Развернуть"}
        onclick={toggleMaximize}
      >
        {#if maximized}
          <Icon icon={Minimize2} role="xs" />
        {:else}
          <Icon icon={Maximize2} role="xs" />
        {/if}
      </button>
      <span class="window-controls__divider" aria-hidden="true"></span>
      <button
        class="window-control window-control--close"
        aria-label="Закрыть"
        title="Закрыть"
        onclick={() => windowControls.close()}
      >
        <Icon icon={X} role="xs" />
      </button>
    </div>
  </div>

  <span class="titlebar__rule" aria-hidden="true"></span>
</header>

<style>
  .titlebar {
    position: relative;
    z-index: 50;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--gap-3);
    height: var(--titlebar-h);
    flex: 0 0 var(--titlebar-h);
    padding: 0 var(--gap-3) 0 14px;
    user-select: none;
  }

  /* Тонкая линия под заголовком: цвет — состояние прибора */
  .titlebar__rule {
    position: absolute;
    right: 0;
    bottom: 0;
    left: 0;
    height: 1px;
    background: color-mix(in srgb, var(--state-color) 30%, transparent);
    transition: background 600ms var(--ease-in-out);
  }

  .titlebar__left {
    display: flex;
    align-items: center;
    gap: var(--gap-2);
    min-width: 0;
    overflow: hidden;
  }

  .wordmark {
    font-family: var(--font-display);
    font-size: 10.5px;
    font-weight: 500;
    letter-spacing: 0.28em;
    color: var(--text);
    white-space: nowrap;
  }

  .titlebar__sep {
    flex: 0 0 auto;
    width: 1px;
    height: 11px;
    background: var(--line-strong);
  }

  .assistant-name {
    overflow: hidden;
    font-size: 11.5px;
    font-weight: 450;
    color: var(--muted);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .titlebar__right {
    display: flex;
    align-items: center;
    gap: var(--gap-2);
    flex: 0 0 auto;
  }

  .readout {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 9px;
    border: 1px solid var(--line);
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.016);
  }

  /* Лампа состояния: цвет и пульс, без свечения вокруг. */
  .readout__lamp {
    width: 5px;
    height: 5px;
    flex: 0 0 5px;
    border-radius: 999px;
    background: var(--state-color);
    transition: background 500ms var(--ease-in-out);
  }

  .readout__lamp--live {
    animation: lamp 2.2s var(--ease-in-out) infinite;
  }

  .readout__value {
    font-family: var(--font-mono);
    font-size: 9.5px;
    font-weight: 500;
    letter-spacing: 0.04em;
    color: var(--text-soft);
  }

  /* Отметка — то же ядро, что и в значке приложения. */
  .brand-mark {
    display: grid;
    flex: 0 0 auto;
    place-items: center;
    width: 22px;
    height: 22px;
  }

  .brand-mark img {
    width: 22px;
    height: 22px;
    display: block;
  }

  .command-trigger {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 24px;
    padding: 0 7px;
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
    background: rgba(255, 255, 255, 0.022);
    color: var(--muted);
    font-family: var(--font-mono);
    font-size: 9.5px;
    line-height: 1;
    transition:
      color 140ms var(--ease-soft),
      border-color 140ms var(--ease-soft),
      background 140ms var(--ease-soft);
  }

  .command-trigger:hover {
    border-color: var(--signal-line);
    background: var(--signal-soft);
    color: var(--signal-bright);
  }

  /* --- Кнопки окна ---------------------------------------------------- */
  .window-controls {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    height: 28px;
    padding: 2px;
    border: 1px solid var(--line);
    border-radius: var(--radius-md);
    background: var(--surface);
  }

  .window-control {
    display: grid;
    place-items: center;
    width: 26px;
    height: 22px;
    border-radius: var(--radius-sm);
    color: var(--muted);
    transition:
      background 130ms var(--ease-soft),
      color 130ms var(--ease-soft),
      transform 90ms var(--ease-soft);
  }

  .window-control:hover {
    background: rgba(255, 255, 255, 0.05);
    color: var(--text);
  }

  .window-control:active {
    transform: scale(0.94);
  }

  .window-control--close:hover {
    background: rgba(255, 107, 122, 0.16);
    color: #ffb7be;
  }

  .window-controls__divider {
    width: 1px;
    height: 12px;
    margin: 0 1px;
    background: var(--line-strong);
  }

  .window-control:focus-visible {
    outline: 2px solid var(--signal);
    outline-offset: 1px;
  }

  @media (max-width: 560px) {
    .readout {
      display: none;
    }
  }

  @media (max-width: 440px) {
    .titlebar__sep,
    .assistant-name {
      display: none;
    }

    .wordmark {
      letter-spacing: 0.2em;
    }

    .window-control {
      width: 24px;
    }
  }
</style>
