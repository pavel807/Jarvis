<script lang="ts">
  import { Activity, Cpu, House, Mic, Play, SlidersHorizontal, Square } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { ui } from "$lib/api/store.svelte";
  import { ru } from "$lib/i18n/ru";
  import type { View } from "$lib/api/types";
  import { slideTo } from "$lib/ui/motion";

  type NavId = View | "settings";

  const items: Array<{
    id: NavId;
    label: string;
    icon: typeof House;
  }> = [
    { id: "home", label: ru.nav.home, icon: House },
    { id: "activity", label: ru.nav.activity, icon: Activity },
    { id: "models", label: ru.nav.models, icon: Cpu },
    { id: "settings", label: ru.nav.settings, icon: SlidersHorizontal },
  ];

  let navEl = $state<HTMLElement | null>(null);
  let indicatorEl = $state<HTMLElement | null>(null);
  let indicatorPlaced = false;

  /** Активный раздел: открытые настройки важнее вкладки. */
  let activeId = $derived(ui.settingsOpen ? "settings" : ui.view);

  $effect(() => {
    const id = activeId;
    if (!navEl || !indicatorEl) return;

    const place = () => {
      const item = navEl?.querySelector<HTMLElement>(`[data-id="${id}"]`);
      const indicator = indicatorEl;
      if (!item || !indicator) return;
      const itemBox = item.getBoundingClientRect();
      const navBox = navEl?.getBoundingClientRect();
      if (!navBox) return;
      slideTo(indicator, itemBox.left - navBox.left + itemBox.width / 2, !indicatorPlaced);
      indicatorPlaced = true;
    };

    // Боксы считаем после отрисовки и пересчитываем при resize.
    const frame = requestAnimationFrame(place);
    window.addEventListener("resize", place);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("resize", place);
    };
  });

  let holdTimer: ReturnType<typeof setTimeout> | null = null;
  let pressed = false;
  let holding = false;
  let micButton: HTMLButtonElement | null = null;

  let isActive = (id: NavId) =>
    id === "settings" ? ui.settingsOpen : ui.view === id && !ui.settingsOpen;

  /** Кнопка микрофона говорит о двух разных вещах: идёт запись (нужен
   *  «стоп») и ядро слушает само (тоже нужен «стоп»). Подпись различает
   *  их, иначе непонятно, что именно остановится. */
  let micLabel = $derived(
    ui.state === "speaking"
      ? ru.dock.stop
      : ui.state === "listening"
        ? ru.dock.stopListening
        : ui.state === "paused"
          ? ru.dock.resume
          : ru.dock.mic,
  );

  /** Идёт запись по удержанию — тогда это кнопка «стоп», а не «держать». */
  let micIsStop = $derived(ui.state === "listening" || ui.state === "speaking");

  function down(event: PointerEvent) {
    if (event.button !== 0) return;
    pressed = true;
    // Во время речи и прослушивания кнопка — обычный переключатель:
    // удержание здесь только мешало бы, оно запускало бы вторую запись.
    if (micIsStop) return;
    holding = false;
    micButton?.setPointerCapture(event.pointerId);
    holdTimer = setTimeout(() => {
      if (!pressed) return;
      holding = true;
      ui.beginHold();
    }, 180);
  }

  function up() {
    if (!pressed) return;
    pressed = false;
    if (holdTimer) clearTimeout(holdTimer);
    holdTimer = null;
    if (holding) {
      holding = false;
      ui.endHold();
      return;
    }
    ui.micClick();
  }

  function cancel() {
    if (holdTimer) clearTimeout(holdTimer);
    holdTimer = null;
    pressed = false;
    if (holding) {
      holding = false;
      ui.cancelHold();
    }
  }
</script>

<div class="dock">
  <nav class="dock__nav" bind:this={navEl} aria-label="Основная навигация">
    <span class="dock__indicator" bind:this={indicatorEl} aria-hidden="true"></span>
    {#each items as item}
      {@const Glyph = item.icon}
      <button
        class="dock__item"
        data-id={item.id}
        class:is-active={isActive(item.id)}
        aria-current={isActive(item.id) ? "page" : undefined}
        aria-label={item.label}
        title={item.label}
        onclick={() => {
          if (item.id === "settings") ui.openSettings();
          else ui.setView(item.id);
        }}
      >
        <span class="dock__icon"><Icon icon={Glyph} role="md" /></span>
        <span class="dock__label">{item.label}</span>
      </button>
    {/each}
  </nav>

  <button
    bind:this={micButton}
    class="dock__mic"
    class:mic--listening={ui.state === "listening"}
    class:mic--speaking={ui.state === "speaking"}
    class:mic--paused={ui.state === "paused"}
    class:mic--pending={ui.holdActive}
    aria-label={micLabel}
    title={micLabel}
    onpointerdown={down}
    onpointerup={up}
    onpointercancel={cancel}
  >
    <span class="dock__mic-ring" aria-hidden="true"></span>
    {#if micIsStop}
      <Icon icon={Square} role="sm" strokeWidth={0} fill="currentColor" />
    {:else if ui.state === "paused"}
      <Icon icon={Play} role="sm" strokeWidth={0} fill="currentColor" />
    {:else}
      <Icon icon={Mic} role="md" />
    {/if}
    <span class="dock__tip" aria-hidden="true">{micLabel}</span>
  </button>
</div>

<style>
  .dock {
    position: fixed;
    left: 50%;
    bottom: var(--dock-gap);
    z-index: 40;
    display: flex;
    align-items: center;
    gap: var(--gap-2);
    transform: translateX(-50%);
    animation: dock-in 480ms var(--ease-out) both;
  }

  /* Навигация — тихая: волосяная линия, одна ступень поверх фона. */
  .dock__nav {
    position: relative;
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: 1fr;
    align-items: stretch;
    gap: 2px;
    padding: 4px;
    border: 1px solid var(--line);
    border-radius: var(--radius-lg);
    background: var(--surface);
    box-shadow: var(--shadow-2);
  }

  .dock__item {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 3px;
    width: 58px;
    height: 46px;
    border-radius: var(--radius-sm);
    color: var(--faint);
    transition:
      color 160ms var(--ease-soft),
      background 160ms var(--ease-soft);
  }

  .dock__item:hover {
    color: var(--text-soft);
    background: rgba(255, 255, 255, 0.035);
  }

  .dock__item.is-active {
    color: var(--text);
  }

  .dock__item.is-active .dock__icon {
    color: var(--signal-bright);
  }

  /* Активный пункт отмечен индикатором, а не свечением: линия и цвет.
     Индикатор один — он переезжает между пунктами, поэтому взгляд
     следит за ним, а не ищет его заново. */
  .dock__indicator {
    position: absolute;
    bottom: 4px;
    left: 0;
    width: 14px;
    height: 2px;
    margin-left: -7px;
    border-radius: 999px;
    background: var(--signal);
    opacity: 0;
    pointer-events: none;
  }

  .dock__icon {
    display: grid;
    place-items: center;
    height: 18px;
    transition: color 160ms var(--ease-soft);
  }

  .dock__label {
    font-size: 9.5px;
    font-weight: 500;
    line-height: 1;
    letter-spacing: 0;
    white-space: nowrap;
  }

  .dock__mic {
    position: relative;
    display: grid;
    place-items: center;
    width: 54px;
    height: 54px;
    border: 1px solid var(--line-strong);
    border-radius: 999px;
    background: var(--surface);
    color: var(--muted);
    box-shadow: var(--shadow-2);
    transition:
      border-color 200ms var(--ease-soft),
      background 200ms var(--ease-soft),
      color 200ms var(--ease-soft),
      transform 120ms var(--ease-out);
  }

  .dock__mic:hover {
    border-color: var(--line-strong);
    background: var(--surface-2);
    color: var(--text);
  }

  .dock__mic:active {
    transform: scale(0.96);
  }

  .dock__mic-ring {
    position: absolute;
    inset: -1px;
    border: 1px solid transparent;
    border-radius: 999px;
    pointer-events: none;
  }

  /* Слушает — единственное место, где кольцо живёт: микрофон открыт. */
  .dock__mic.mic--listening {
    border-color: var(--signal-line);
    background: var(--signal-soft);
    color: var(--signal-bright);
  }

  .dock__mic.mic--listening .dock__mic-ring {
    border-color: var(--signal-line);
    animation: mic-pulse 2.4s var(--ease-out) infinite;
  }

  .dock__mic.mic--speaking {
    border-color: var(--line-strong);
    background: var(--surface-2);
    color: var(--text);
  }

  .dock__mic.mic--paused {
    border-color: rgba(242, 179, 61, 0.34);
    color: var(--amber);
  }

  .dock__mic.mic--pending {
    transform: scale(0.94);
    border-color: var(--signal-line);
  }

  .dock__tip {
    position: absolute;
    bottom: calc(100% + 10px);
    left: 50%;
    padding: 5px 9px;
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
    background: var(--surface-2);
    color: var(--text-soft);
    font-size: 10.5px;
    font-weight: 450;
    line-height: 1.2;
    white-space: nowrap;
    opacity: 0;
    pointer-events: none;
    transform: translate(-50%, 4px);
    transition:
      opacity 140ms var(--ease-soft),
      transform 180ms var(--ease-out);
    box-shadow: var(--shadow-2);
  }

  .dock__mic:hover .dock__tip,
  .dock__mic:focus-visible .dock__tip {
    opacity: 1;
    transform: translate(-50%, 0);
  }

  @keyframes dock-in {
    from {
      opacity: 0;
      transform: translate(-50%, 12px);
    }
    to {
      opacity: 1;
      transform: translate(-50%, 0);
    }
  }

  @keyframes mic-pulse {
    0% {
      opacity: 0.8;
      transform: scale(1);
    }
    70%,
    100% {
      opacity: 0;
      transform: scale(1.18);
    }
  }

  @media (max-width: 440px) {
    .dock__item {
      width: 52px;
    }

    .dock__mic {
      width: 50px;
      height: 50px;
    }
  }
</style>
