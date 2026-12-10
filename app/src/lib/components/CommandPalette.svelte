<script lang="ts">
  import { tick } from "svelte";
  import type { Component } from "svelte";
  import {
    Activity,
    CornerDownLeft,
    Cpu,
    EyeOff,
    House,
    ListTodo,
    Pause,
    PictureInPicture2,
    Play,
    Search,
    Send,
    SlidersHorizontal,
    Square,
    Timer,
  } from "lucide-svelte";
  import { ui } from "$lib/api/store.svelte";
  import { ru } from "$lib/i18n/ru";
  import { windowControls } from "$lib/api";
  import Icon from "$lib/ui/Icon.svelte";
  import { DUR, motionOut, reveal, staggerList } from "$lib/ui/motion";

  interface PaletteItem {
    id: string;
    label: string;
    hint?: string;
    icon: typeof House;
    run: () => void;
  }

  let query = $state("");
  let selected = $state(0);
  let inputElement = $state<HTMLInputElement | null>(null);

  let actions = $derived.by<PaletteItem[]>(() => {
    const list: PaletteItem[] = [
      {
        id: "home",
        label: ru.nav.home,
        hint: "⌘1",
        icon: House,
        run: () => ui.setView("home"),
      },
      {
        id: "activity",
        label: ru.nav.activity,
        hint: "Журнал",
        icon: Activity,
        run: () => ui.setView("activity"),
      },
      {
        id: "models",
        label: ru.nav.models,
        hint: "Библиотека",
        icon: Cpu,
        run: () => ui.setView("models"),
      },
      {
        id: "settings",
        label: ru.nav.settings,
        hint: "⌘,",
        icon: SlidersHorizontal,
        run: () => ui.openSettings(),
      },
      {
        id: "utils",
        label: `${ru.home.utilities} · ${ru.home.timers} / ${ru.home.tasks}`,
        icon: Timer,
        run: () => ui.openUtilities("timers"),
      },
      {
        id: "tasks",
        label: ru.home.tasks,
        icon: ListTodo,
        run: () => ui.openUtilities("tasks"),
      },
      {
        id: "pause",
        label: ui.status.paused ? ru.dock.resume : ru.dock.pause,
        icon: ui.status.paused ? Play : Pause,
        run: () => void ui.togglePause(),
      },
    ];

    if (ui.state === "listening") {
      list.push({
        id: "stop-listening",
        label: ru.dock.stopListening,
        icon: Square,
        run: () => void ui.stopListening(),
      });
    }

    if (ui.state === "speaking") {
      list.push({
        id: "stop-speech",
        label: ru.dock.stop,
        icon: Square,
        run: () => void ui.stopSpeech(),
      });
    }

    list.push(
      {
        id: "mini",
        label: "Мини-режим",
        icon: PictureInPicture2,
        run: () => void ui.toggleMini(true),
      },
      {
        id: "hide",
        label: ru.settings.hide,
        icon: EyeOff,
        run: () => void windowControls.hide(),
      },
    );

    return list;
  });

  let filtered = $derived(
    query.trim()
      ? actions.filter((item) =>
          item.label.toLocaleLowerCase("ru").includes(query.trim().toLocaleLowerCase("ru")),
        )
      : actions,
  );

  let askItem = $derived.by<PaletteItem | null>(() => {
    const text = query.trim();
    if (!text) return null;
    return {
      id: "ask",
      label: `«${text}»`,
      hint: ru.palette.askHint,
      icon: Send,
      run: () => void ui.sendChat(text),
    };
  });

  let items = $derived(askItem ? [...filtered, askItem] : filtered);

  $effect(() => {
    if (!ui.paletteOpen) return;
    query = "";
    selected = 0;
    void tick().then(() => inputElement?.focus());
  });

  $effect(() => {
    if (selected > items.length - 1) selected = Math.max(0, items.length - 1);
  });

  function run(item: PaletteItem | undefined) {
    if (!item) return;
    ui.closePalette();
    item.run();
  }

  function press(event: KeyboardEvent) {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      selected = items.length ? (selected + 1) % items.length : 0;
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      selected = items.length ? (selected - 1 + items.length) % items.length : 0;
    } else if (event.key === "Enter") {
      event.preventDefault();
      run(items[selected]);
    } else if (event.key === "Escape") {
      event.preventDefault();
      ui.closePalette();
    }
  }

  function backdrop(event: MouseEvent) {
    if (event.target === event.currentTarget) ui.closePalette();
  }
</script>

{#if ui.paletteOpen}
  <div
    class="overlay palette-overlay"
    role="presentation"
    onmousedown={backdrop}
    use:reveal={{ y: 0, duration: DUR.base }}
    out:motionOut={{ y: 0, duration: DUR.quick }}
  >
    <div
      class="palette"
      role="dialog"
      aria-modal="true"
      aria-label={ru.palette.title}
      use:reveal={{ y: -10, scale: 0.985, duration: DUR.base }}
      out:motionOut={{ y: -8, duration: DUR.quick }}
    >
      <header class="palette__head">
        <Icon icon={Search} role="md" />
        <input
          bind:this={inputElement}
          class="palette__input"
          bind:value={query}
          onkeydown={press}
          placeholder={ru.palette.placeholder}
          aria-label={ru.palette.title}
          autocomplete="off"
          spellcheck="false"
        />
        {#if query}
          <button class="palette__clear" aria-label={ru.common.close} onclick={() => (query = "")}>
            Esc
          </button>
        {:else}
          <span class="kbd">Esc</span>
        {/if}
      </header>

      <div class="palette__section">
        <span class="eyebrow">{query.trim() ? ru.palette.ask : ru.palette.actions}</span>
      </div>

      <div
        class="palette__list"
        role="listbox"
        aria-label={ru.palette.title}
        use:staggerList={{ selector: ".palette__item", y: 6 }}
      >
        {#if items.length === 0}
          <p class="palette__empty">{ru.palette.empty}</p>
        {:else}
          {#each items as item, index (item.id)}
            {@const Glyph = item.icon}
            <button
              class="palette__item"
              class:selected={selected === index}
              class:ask={item.id === "ask"}
              role="option"
              aria-selected={selected === index}
              onmouseenter={() => (selected = index)}
              onclick={() => run(item)}
            >
              <span class="palette__icon"><Icon icon={Glyph} role="md" /></span>
              <span class="palette__label">{item.label}</span>
              {#if item.id === "ask"}
                <span class="palette__hint palette__hint--ask">{ru.palette.askHint}</span>
              {:else if item.hint}
                <span class="palette__hint">{item.hint}</span>
              {/if}
            </button>
          {/each}
        {/if}
      </div>

      <footer class="palette__foot">
        <span class="palette__hints">
          <span class="kbd">↑</span>
          <span class="kbd">↓</span>
          <span>выбор</span>
          <span class="kbd"><Icon icon={CornerDownLeft} role="xs" strokeWidth={2} /></span>
          <span>{ru.palette.hint.split("·")[0]?.trim() ?? "Enter"}</span>
        </span>
        <span class="palette__ask" class:active={!!askItem}>{askItem ? ru.palette.ask : ru.palette.hint}</span>
      </footer>
    </div>
  </div>
{/if}

<style>
  .palette-overlay {
    align-items: flex-start;
    justify-content: center;
    padding-top: min(15vh, 130px);
    background: rgba(4, 3, 8, 0.58);
    backdrop-filter: blur(7px);
    -webkit-backdrop-filter: blur(7px);
  }

  .palette {
    transform-origin: 50% 18%;
    width: min(560px, calc(100vw - 32px));
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-xl);
    background: var(--surface-2);
    box-shadow:
      0 40px 100px rgba(0, 0, 0, 0.62),
      inset 0 1px 0 rgba(255, 255, 255, 0.05);
    overflow: hidden;
  }

  .palette__head {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 52px;
    padding: 0 14px;
    border-bottom: 1px solid var(--border);
    color: var(--muted);
  }

  .palette__input {
    flex: 1;
    min-width: 0;
    height: 100%;
    color: var(--text);
    font-size: 15px;
    font-weight: 450;
    letter-spacing: -0.01em;
  }

  /* Каретка и так показывает, что поле в фокусе: рамка вокруг всего
     поля внутри панели выглядит как ошибка вёрстки. */
  .palette__input:focus-visible {
    outline: none;
  }

  .palette__clear {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-height: 24px;
    padding: 0 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    color: var(--faint);
    font-family: var(--font-mono);
    font-size: 9.5px;
    transition: color 140ms var(--ease-soft);
  }

  .palette__clear:hover {
    color: var(--text);
  }

  .palette__section {
    padding: 11px 16px 5px;
  }

  .palette__list {
    max-height: 336px;
    padding: 0 7px 7px;
    overflow-y: auto;
  }

  .palette__item {
    display: flex;
    align-items: center;
    gap: 10px;
    width: 100%;
    min-height: 40px;
    padding: 0 9px;
    border-radius: 9px;
    color: var(--text-soft);
    text-align: left;
    transition:
      background 120ms var(--ease-soft),
      color 120ms var(--ease-soft);
  }

  .palette__item.selected {
    background: var(--signal-soft);
    color: var(--text);
    box-shadow: inset 0 0 0 1px var(--signal-line);
  }

  .palette__item.ask {
    margin-top: 3px;
    border-top: 1px solid var(--border);
    border-radius: 0 0 9px 9px;
  }

  .palette__item.ask.selected {
    border-top-color: var(--signal-line);
  }

  .palette__icon {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    flex: 0 0 24px;
    border: 1px solid var(--border);
    border-radius: 7px;
    color: var(--muted);
    background: rgba(255, 255, 255, 0.02);
  }

  .palette__item.selected .palette__icon {
    border-color: var(--signal-line);
    color: var(--signal-bright);
    background: var(--signal-soft);
  }

  .palette__label {
    flex: 1;
    overflow: hidden;
    font-size: 12.5px;
    font-weight: 450;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .palette__hint {
    flex: 0 0 auto;
    color: var(--faint);
    font-family: var(--font-mono);
    font-size: 9.5px;
  }

  .palette__hint--ask {
    max-width: 200px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-ui);
    font-size: 9.5px;
  }

  .palette__empty {
    padding: 16px 10px;
    margin: 0;
    color: var(--faint);
    font-size: 11.5px;
  }

  .palette__foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 38px;
    padding: 0 14px;
    border-top: 1px solid var(--border);
    background: rgba(5, 4, 9, 0.32);
  }

  .palette__hints {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--faint);
    font-size: 9.5px;
  }

  .palette__hints > span:not(.kbd) {
    margin-right: 4px;
  }

  .palette__hints .kbd {
    height: 16px;
    min-width: 16px;
    color: var(--muted);
  }

  .palette__ask {
    overflow: hidden;
    color: var(--faint);
    font-size: 9.5px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .palette__ask.active {
    color: var(--signal-bright);
  }

</style>
