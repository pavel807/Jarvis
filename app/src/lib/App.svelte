<script lang="ts">
  import { onMount, tick } from "svelte";
  import { ui } from "$lib/api/store.svelte";
  import type { View } from "$lib/api/types";
  import { DUR, dismiss, revealIn } from "$lib/ui/motion";
  import { ru } from "$lib/i18n/ru";
  import TitleBar from "$lib/components/TitleBar.svelte";
  import Dock from "$lib/components/Dock.svelte";
  import Home from "$lib/views/Home.svelte";
  import ActivityView from "$lib/views/ActivityView.svelte";
  import ModelsView from "$lib/views/ModelsView.svelte";
  import SettingsSheet from "$lib/components/SettingsSheet.svelte";
  import UtilitiesSheet from "$lib/components/UtilitiesSheet.svelte";
  import CommandPalette from "$lib/components/CommandPalette.svelte";
  import AnswerCard from "$lib/components/AnswerCard.svelte";
  import ChoiceCard from "$lib/components/ChoiceCard.svelte";
  import Onboarding from "$lib/components/Onboarding.svelte";
  import Toasts from "$lib/components/Toasts.svelte";
  import MiniView from "$lib/components/MiniView.svelte";

  function isTyping(target: EventTarget | null): boolean {
    if (!(target instanceof HTMLElement)) return false;
    if (target.isContentEditable) return true;
    return !!target.closest("input, textarea, select, [contenteditable='true']");
  }

  function goView(view: "home" | "activity" | "models") {
    ui.closePalette();
    ui.closeSettings();
    ui.closeUtilities();
    ui.setView(view);
  }

  /** Экран, который сейчас нарисован. Он меняется не мгновенно, а после
   *  ухода предыдущего: переход читается как движение, а не как мигание. */
  let displayView = $state<View>("home");
  let viewsEl = $state<HTMLElement | null>(null);
  let firstView = true;
  let swapToken = 0;

  $effect(() => {
    const target = ui.view;
    if (!ui.booted || ui.mini) return;
    if (firstView) {
      firstView = false;
      displayView = target;
      void showView();
      return;
    }
    if (target === displayView) return;
    void swapView(target);
  });

  async function showView() {
    await tick();
    const node = viewsEl?.querySelector<HTMLElement>(":scope > section");
    if (node) revealIn(node, { y: 10, duration: DUR.slow });
  }

  async function swapView(target: View) {
    const token = ++swapToken;
    const current = viewsEl?.querySelector<HTMLElement>(":scope > section");
    if (current) await dismiss(current, { y: 6, duration: DUR.quick });
    if (token !== swapToken) return;
    displayView = target;
    await tick();
    if (token !== swapToken) return;
    const next = viewsEl?.querySelector<HTMLElement>(":scope > section");
    if (next) revealIn(next, { y: 10, duration: DUR.slow });
  }

  function onKeydown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      if (ui.onboarding) return;
      if (
        ui.choice &&
        !ui.settingsOpen &&
        !ui.utilsOpen &&
        !ui.paletteOpen &&
        !ui.answerOpen
      ) {
        event.preventDefault();
        void ui.resolveChoice(null);
        return;
      }
      if (ui.closeTopLayer()) {
        event.preventDefault();
        return;
      }
      if (ui.mini) {
        event.preventDefault();
        void ui.toggleMini(false);
      }
      return;
    }

    if (ui.onboarding || ui.mini) return;

    const mod = event.metaKey || event.ctrlKey;
    if (!mod) {
      if (
        ui.choice &&
        !isTyping(event.target) &&
        !ui.settingsOpen &&
        !ui.utilsOpen &&
        !ui.paletteOpen &&
        /^[1-9]$/.test(event.key)
      ) {
        const index = Number(event.key);
        const option = ui.choice.options.find((item) => item.index === index);
        if (option) {
          event.preventDefault();
          void ui.resolveChoice(index);
        }
      }
      return;
    }

    const key = event.key.toLowerCase();
    if (key === "k") {
      event.preventDefault();
      if (ui.paletteOpen) ui.closePalette();
      else ui.openPalette();
      return;
    }

    if (event.key === ",") {
      event.preventDefault();
      if (ui.settingsOpen) ui.closeSettings();
      else ui.openSettings();
      return;
    }

    if (event.key === "1") {
      event.preventDefault();
      goView("home");
    } else if (event.key === "2") {
      event.preventDefault();
      goView("activity");
    } else if (event.key === "3") {
      event.preventDefault();
      goView("models");
    }
  }

  onMount(() => {
    void ui.init();
    window.addEventListener("keydown", onKeydown);
    return () => window.removeEventListener("keydown", onKeydown);
  });
</script>

<div class="app-shell" data-state={ui.state}>
  {#if !ui.booted}
    <div class="boot" role="status" aria-live="polite">
      <div class="boot__mark" aria-hidden="true">
        <svg viewBox="0 0 64 64" fill="none">
          <circle class="boot__track" cx="32" cy="32" r="24" />
          <circle
            class="boot__orbit"
            cx="32"
            cy="32"
            r="24"
            stroke-dasharray="46 110"
          />
          <circle class="boot__inner" cx="32" cy="32" r="10" />
          <circle class="boot__pin" cx="32" cy="32" r="2.4" />
        </svg>
      </div>
      <span class="boot__title">J.A.R.V.I.S</span>
      <span class="eyebrow">{ru.app.booting}</span>
      <p class="boot__hint">{ru.app.bootingHint}</p>
    </div>
  {:else if ui.offlineShell}
    <div class="shell-off" role="alert">
      <div class="shell-off__mark" aria-hidden="true">
        <svg viewBox="0 0 64 64" fill="none">
          <circle cx="32" cy="32" r="24" stroke="currentColor" stroke-width="1" opacity="0.4" />
          <circle cx="32" cy="32" r="10" stroke="currentColor" stroke-width="1" opacity="0.6" />
          <path d="M32 14v10M32 40v10M14 32h10M40 32h10" stroke="currentColor" stroke-width="1" opacity="0.3" />
        </svg>
      </div>
      <h1>{ru.shell.title}</h1>
      <p>{ru.shell.text}</p>
      <code>{ru.shell.hint}</code>
    </div>
  {:else if ui.mini}
    <MiniView />
  {:else}
    <TitleBar />

    <main class="views" bind:this={viewsEl}>
      {#if displayView === "home"}
        <Home />
      {:else if displayView === "activity"}
        <ActivityView />
      {:else}
        <ModelsView />
      {/if}
    </main>

    <Dock />
    <SettingsSheet />
    <UtilitiesSheet />
    <CommandPalette />
    <AnswerCard />
    <ChoiceCard />
    <Toasts />
    <Onboarding />
  {/if}
</div>

<style>
  /* Включение прибора: кольцо прочерчивается, ядро собирается, подписи
     проявляются по очереди — один момент, а не россыпь эффектов. */
  .boot {
    position: fixed;
    inset: 0;
    z-index: 5;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 4px;
    background: var(--bg);
  }

  .boot__mark {
    width: 88px;
    height: 88px;
    margin-bottom: var(--gap-5);
    color: var(--signal);
  }

  .boot__mark svg {
    width: 100%;
    height: 100%;
    overflow: visible;
  }

  .boot__track {
    stroke: rgba(77, 141, 255, 0.14);
    stroke-width: 1;
  }

  .boot__orbit {
    stroke: currentColor;
    stroke-width: 1.4;
    stroke-linecap: round;
    transform-origin: 32px 32px;
    animation: boot-spin 2.4s linear infinite;
  }

  .boot__inner {
    stroke: rgba(77, 141, 255, 0.5);
    stroke-width: 1;
    animation: boot-breathe 2.4s var(--ease-in-out) infinite;
  }

  .boot__pin {
    fill: currentColor;
    animation: boot-breathe 2.4s var(--ease-in-out) infinite;
  }

  .boot__title {
    font-family: var(--font-display);
    font-size: 13px;
    font-weight: 500;
    letter-spacing: 0.3em;
    color: var(--text);
    animation: rise 500ms var(--ease-out) both;
  }

  .boot .eyebrow {
    margin-top: 10px;
    animation: rise 500ms 80ms var(--ease-out) both;
  }

  .boot__hint {
    margin: 6px 0 0;
    color: var(--faint);
    font-size: 11px;
    animation: rise 500ms 160ms var(--ease-out) both;
  }

  .shell-off {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    height: 100dvh;
    padding: 32px;
    text-align: center;
    animation: fade-in 300ms var(--ease-out) both;
  }

  .shell-off__mark {
    width: 64px;
    height: 64px;
    margin-bottom: 8px;
    color: var(--amber);
  }

  .shell-off h1 {
    margin: 0;
    font-size: 18px;
    font-weight: 500;
    letter-spacing: -0.02em;
  }

  .shell-off p {
    max-width: 380px;
    margin: 0;
    color: var(--muted);
    font-size: 12.5px;
    line-height: 1.6;
  }

  .shell-off code {
    margin-top: 10px;
    padding: 7px 11px;
    border: 1px solid var(--line);
    border-radius: var(--radius-md);
    background: rgba(255, 255, 255, 0.02);
    color: var(--text-soft);
    font-family: var(--font-mono);
    font-size: 10.5px;
  }

  @keyframes boot-spin {
    to {
      transform: rotate(360deg);
    }
  }

  @keyframes boot-breathe {
    0%,
    100% {
      opacity: 0.5;
    }
    50% {
      opacity: 1;
    }
  }
</style>
