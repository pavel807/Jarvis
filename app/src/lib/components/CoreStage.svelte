<script lang="ts">
  import { onMount } from "svelte";
  import { ui } from "$lib/api/store.svelte";
  import { SphereRenderer } from "$lib/core/sphere";
  import { ru } from "$lib/i18n/ru";

  let { mini = false, onActivate }: { mini?: boolean; onActivate?: () => void } = $props();

  let container: HTMLDivElement;
  let renderer = $state.raw<SphereRenderer | null>(null);
  let stageElement: HTMLDivElement;

  let introPlaying = $state(false);
  let introHint = $state(false);
  let introHintTimer: ReturnType<typeof setTimeout> | null = null;
  let introTimer: ReturnType<typeof setTimeout> | null = null;

  type Mode = "idle" | "pending" | "hold";
  let mode: Mode = "idle";
  let holdTimer: ReturnType<typeof setTimeout> | null = null;
  let pointerId = -1;
  let startX = 0;
  let startY = 0;
  /** Указатель считается «ушшим», если его увели дальше этого расстояния:
   *  тогда жест — попытка сдвинуть окно, а не нажатие на ядро. */
  const MOVE_SLOP = 8;
  /** Сглаженный уровень звука для ореола; пишем прямо в CSS-переменную,
   *  чтобы не перерисовывать компонент на каждый аудио-пакет. */
  let haloLevel = 0;

  let timers = $derived(ui.timers.filter((timer) => timer.remainingSecs > 0).slice(0, 3));

  function cleanupIntroTimers() {
    if (introHintTimer) clearTimeout(introHintTimer);
    if (introTimer) clearTimeout(introTimer);
    introHintTimer = null;
    introTimer = null;
  }

  function finishIntro() {
    introPlaying = false;
    introHint = false;
    cleanupIntroTimers();
    try {
      sessionStorage.setItem("jarvis.intro", "1");
    } catch {
      /* ignore */
    }
  }

  function startIntro() {
    cleanupIntroTimers();
    introPlaying = true;
    introHint = false;
    renderer?.replayIntro();
    introHintTimer = setTimeout(() => {
      introHint = true;
    }, 750);
    introTimer = setTimeout(() => finishIntro(), 2500);
  }

  function skipIntro() {
    renderer?.skipIntro();
    finishIntro();
  }

  onMount(() => {
    const shouldIntro =
      !mini &&
      !ui.reducedMotion &&
      sessionStorage.getItem("jarvis.intro") !== "1" &&
      !ui.mini;

    const instance = new SphereRenderer(container, {
      // Плотность снижена: 1000 крупных точек читаются лучше, чем 7000 мелких.
      points: mini ? 700 : 1000,
      intro: shouldIntro,
      onRenderer: (kind) => ui.setRenderer(kind),
      onFps: (fps) => ui.reportFps(fps),
      onError: (message) => {
        console.warn("[core]", message);
      },
    });

    renderer = instance;
    instance.setReducedMotion(ui.reducedMotion);
    instance.setState(ui.state);
    void instance.init();

    const offAudio = ui.onAudio((value, source) => {
      instance.setLevel(value, source);
      if (ui.reducedMotion) return;
      // Всплеск — мгновенно, спад — плавно: ореол не дёргается.
      haloLevel = value > haloLevel ? value : haloLevel + (value - haloLevel) * 0.12;
      stageElement?.style.setProperty("--level", haloLevel.toFixed(3));
    });

    if (shouldIntro) {
      introPlaying = true;
      introHintTimer = setTimeout(() => {
        introHint = true;
      }, 750);
      introTimer = setTimeout(() => finishIntro(), 2500);
    }

    const onKey = (event: KeyboardEvent) => {
      if (!introPlaying) return;
      if (event.key === "Meta" || event.key === "Control" || event.key === "Alt" || event.key === "Shift") {
        return;
      }
      skipIntro();
    };
    window.addEventListener("keydown", onKey);

    return () => {
      offAudio();
      window.removeEventListener("keydown", onKey);
      cleanupIntroTimers();
      instance.destroy();
      renderer = null;
    };
  });

  $effect(() => {
    const state = ui.state;
    renderer?.setState(state);
  });

  $effect(() => {
    const reduced = ui.reducedMotion;
    renderer?.setReducedMotion(reduced);
    if (reduced) {
      haloLevel = 0;
      stageElement?.style.setProperty("--level", "0");
    }
  });

  $effect(() => {
    const nonce = ui.introNonce;
    if (nonce > 0 && !mini) {
      startIntro();
    }
  });

  function clearHold() {
    if (holdTimer) clearTimeout(holdTimer);
    holdTimer = null;
  }

  function down(event: PointerEvent) {
    if (event.button !== 0) return;
    if (introPlaying) {
      skipIntro();
      return;
    }
    if (mode !== "idle") return;
    pointerId = event.pointerId;
    startX = event.clientX;
    startY = event.clientY;
    mode = "pending";
    stageElement.setPointerCapture(event.pointerId);
    // Во время речи и прослушивания жест — обычный клик, а не удержание.
    if (ui.state === "speaking" || ui.state === "listening") return;
    holdTimer = setTimeout(() => {
      if (mode !== "pending") return;
      mode = "hold";
      ui.beginHold();
    }, 260);
  }

  function move(event: PointerEvent) {
    if (mode !== "pending") return;
    // Жест отменяется, если указатель ушёл: это не нажатие на ядро,
    // а попытка сдвинуть окно.
    if (Math.hypot(event.clientX - startX, event.clientY - startY) > MOVE_SLOP) {
      clearHold();
      mode = "idle";
      pointerId = -1;
      releaseCapture(event);
    }
  }

  function releaseCapture(event: PointerEvent) {
    try {
      if (stageElement.hasPointerCapture(event.pointerId)) {
        stageElement.releasePointerCapture(event.pointerId);
      }
    } catch {
      /* pointer уже отпущен */
    }
  }

  function up(event: PointerEvent) {
    if (pointerId !== event.pointerId) return;
    clearHold();
    const currentMode = mode;
    mode = "idle";
    pointerId = -1;
    releaseCapture(event);

    if (currentMode === "hold") {
      ui.endHold();
      return;
    }
    if (currentMode === "pending") {
      if (onActivate) {
        onActivate();
      } else if (ui.state === "speaking") {
        void ui.stopSpeech();
      } else if (ui.state === "listening") {
        void ui.stopListening();
      } else if (ui.state === "paused") {
        void ui.togglePause();
      }
    }
  }

  function cancel(event: PointerEvent) {
    if (pointerId !== event.pointerId) return;
    clearHold();
    if (mode === "hold") ui.cancelHold();
    mode = "idle";
    pointerId = -1;
    releaseCapture(event);
  }

  function keyDown(event: KeyboardEvent) {
    if (introPlaying) {
      skipIntro();
      return;
    }

    // Мышь не вращает сферу — поворот остаётся на стрелках.
    if (event.key.startsWith("Arrow")) {
      event.preventDefault();
      const step = event.shiftKey ? 0.24 : 0.09;
      if (event.key === "ArrowLeft") renderer?.rotateBy(-step, 0);
      else if (event.key === "ArrowRight") renderer?.rotateBy(step, 0);
      else if (event.key === "ArrowUp") renderer?.rotateBy(0, -step);
      else if (event.key === "ArrowDown") renderer?.rotateBy(0, step);
      return;
    }

    if (event.key === " " || event.key === "Spacebar") {
      event.preventDefault();
      if (!event.repeat) ui.beginHold();
    } else if (event.key === "Enter") {
      event.preventDefault();
      if (ui.state === "speaking") void ui.stopSpeech();
      else if (ui.state === "listening") void ui.stopListening();
      else if (ui.state === "paused") void ui.togglePause();
    }
  }

  function keyUp(event: KeyboardEvent) {
    if (event.key === " " || event.key === "Spacebar") {
      event.preventDefault();
      ui.endHold();
    }
  }
</script>

<div class="stage-wrap" class:stage-wrap--mini={mini}>
  <div
    bind:this={stageElement}
    class="stage"
    class:intro={introPlaying}
    class:mini
    data-state={ui.state}
    role="button"
    tabindex="0"
    aria-label="Ядро ассистента"
    aria-roledescription="сфера реактора"
    title="Клик — остановить речь · удержание — запись · стрелки — поворот"
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={cancel}
    onkeydown={keyDown}
    onkeyup={keyUp}
  >
    <span class="halo" aria-hidden="true"></span>
    <div class="canvas-host" bind:this={container}></div>

    {#if timers.length > 0}
      <svg class="orbit" viewBox="0 0 400 400" aria-hidden="true">
        {#each timers as timer, index}
          {@const radius = 112 + index * 10}
          {@const circumference = 2 * Math.PI * radius}
          {@const total = timer.totalSecs && timer.totalSecs > 0 ? timer.totalSecs : Math.max(timer.remainingSecs, 1)}
          {@const progress = Math.max(0, Math.min(1, timer.remainingSecs / total))}
          <circle class="timer-track" cx="200" cy="200" r={radius} />
          <circle
            class="timer-arc"
            class:soon={timer.remainingSecs <= 60 && !timer.ringing}
            class:ringing={timer.ringing}
            cx="200"
            cy="200"
            r={radius}
            stroke-dasharray={`${progress * circumference} ${circumference}`}
            transform="rotate(-90 200 200)"
          />
        {/each}
      </svg>
    {/if}

    {#if introPlaying}
      <div class="intro-hint" class:visible={introHint}>
        {ru.core.skipIntro}
      </div>
    {/if}
  </div>
</div>

<style>
  .stage-wrap {
    position: relative;
    /* Нижняя граница не даёт ширине схлопнуться в ноль в невысоком окне:
       иначе ядро исчезает совсем. */
    width: min(86vw, 424px, max(160px, calc(100dvh - 330px)));
    max-width: 100%;
    aspect-ratio: 1;
    margin: 0 auto;
  }

  .stage-wrap--mini {
    width: 100%;
    max-width: 100%;
  }

  .stage {
    --level: 0;
    position: absolute;
    inset: 0;
    border-radius: 50%;
    cursor: pointer;
    touch-action: none;
    outline: none;
    isolation: isolate;
  }

  .stage:focus-visible {
    outline: 2px solid var(--signal);
    outline-offset: 8px;
    border-radius: 50%;
  }

  .stage.intro {
    cursor: pointer;
  }

  /* Свечение прибора: растёт от звука, цвет — от состояния */
  .halo {
    position: absolute;
    inset: -12%;
    z-index: -1;
    border-radius: 50%;
    background: radial-gradient(
      circle at 50% 50%,
      color-mix(in srgb, var(--state-color) 24%, transparent) 0%,
      color-mix(in srgb, var(--state-color) 8%, transparent) 42%,
      transparent 68%
    );
    opacity: calc(0.32 + var(--level) * 0.68);
    transform: scale(calc(0.94 + var(--level) * 0.12));
    transition: opacity 120ms linear, transform 120ms linear, background 600ms var(--ease-in-out);
  }

  .canvas-host {
    position: absolute;
    inset: 0;
  }

  .orbit {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    overflow: visible;
    pointer-events: none;
  }

  .timer-track {
    fill: none;
    stroke: rgba(255, 255, 255, 0.03);
    stroke-width: 1;
  }

  .timer-arc {
    fill: none;
    stroke: var(--signal);
    stroke-width: 1.2;
    stroke-linecap: round;
    transition:
      stroke 300ms var(--ease-soft),
      stroke-dasharray 900ms linear;
  }

  .timer-arc.soon {
    stroke: var(--amber);
  }

  .timer-arc.ringing {
    stroke: var(--coral);
    animation: timer-pulse 1.2s ease-in-out infinite;
  }

  .intro-hint {
    position: absolute;
    bottom: 2%;
    left: 50%;
    font-family: var(--font-mono);
    font-size: 10px;
    letter-spacing: 0.06em;
    color: var(--faint);
    white-space: nowrap;
    opacity: 0;
    transform: translateX(-50%);
    transition: opacity 500ms var(--ease-soft);
    pointer-events: none;
  }

  .intro-hint.visible {
    opacity: 0.8;
  }

  .stage-wrap--mini .intro-hint {
    display: none;
  }

  @keyframes timer-pulse {
    0%,
    100% {
      opacity: 0.5;
    }
    50% {
      opacity: 1;
    }
  }

  @media (max-width: 440px) {
    /* Правило касается только обычного окна: в мини-режиме ширину задаёт
       .stage-wrap--mini, и это правило его раньше перебивало. */
    .stage-wrap:not(.stage-wrap--mini) {
      width: min(92vw, 430px, max(160px, calc(100dvh - 300px)));
    }
  }
</style>
