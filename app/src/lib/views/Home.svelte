<script lang="ts">
  import { onMount } from "svelte";
  import {
    ArrowUpRight,
    Check,
    ChevronDown,
    Command,
    ListTodo,
    Timer as TimerIcon,
  } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { ui } from "$lib/api/store.svelte";
  import { ru } from "$lib/i18n/ru";
  import { formatDuration, formatTime, relativeTimeShort } from "$lib/utils/format";
  import CoreStage from "$lib/components/CoreStage.svelte";

  let now = $state(Date.now());

  onMount(() => {
    const handle = setInterval(() => {
      now = Date.now();
    }, 15000);
    return () => clearInterval(handle);
  });

  let stateLabel = $derived(ru.states[ui.state].label);
  let stateHint = $derived(ru.states[ui.state].hint.replace("{wake}", ui.settings.wakeWord));
  let text = $derived(ui.displayText);
  let isTranscript = $derived(!ui.streaming && ui.state === "listening" && !!ui.transcript);
  let showExpand = $derived(!ui.streaming && text.length > 120);

  let openTasks = $derived(ui.tasks.filter((task) => !task.done).slice(0, 3));
  let activeTimers = $derived(ui.timers.filter((timer) => timer.remainingSecs > 0).slice(0, 3));
  let recent = $derived(ui.activity.slice(0, 6));
</script>

<section class="home" class:home--wide={ui.wide}>
  <div class="home__main">
    <div class="stage-holder">
      <CoreStage />
      {#if !ui.status.engineRunning}
        <span class="stage-chip">
          <span class="dot" aria-hidden="true"></span>
          {ru.app.offline}
        </span>
      {/if}
    </div>

    <div class="caption" aria-live="polite">
      <span class="caption__state">{stateLabel}</span>
      <span class="caption__hint">{stateHint}</span>
    </div>
  </div>

  <section class="card home__answer">
    <header class="card__head">
      <span class="card__title">
        {isTranscript ? ru.home.transcript : ru.home.reply}
      </span>
      {#if showExpand}
        <button class="card__link" onclick={() => (ui.answerOpen = true)}>
          {ru.home.expand}
          <Icon icon={ChevronDown} role="xs" />
        </button>
      {/if}
    </header>

    <div class="card__body" class:card__body--empty={!text}>
      {#if text}
        <p class="speech__text" class:streaming={!!ui.streaming}>{text}</p>
      {:else}
        <p class="speech__empty">{ru.home.emptyReply}</p>
        <button class="speech__command" onclick={() => ui.openPalette()}>
          <Icon icon={Command} role="xs" />
          <span>{ru.home.command}</span>
          <span class="kbd">⌘K</span>
        </button>
      {/if}
    </div>
  </section>

  {#if ui.wide}
    <aside class="rail">
      <section class="card rail__card">
        <header class="card__head">
          <span class="card__title">
            <span class="card__icon" aria-hidden="true">
              <Icon icon={TimerIcon} role="xs" />
            </span>
            {ru.home.timers}
          </span>
          <button class="card__link" onclick={() => ui.openUtilities("timers")}>
            {ru.home.utilities}
            <Icon icon={ArrowUpRight} role="xs" />
          </button>
        </header>
        <div class="card__body">
          {#if activeTimers.length > 0}
            <div class="timer-list">
              {#each activeTimers as timer}
                {@const total = timer.totalSecs && timer.totalSecs > 0 ? timer.totalSecs : Math.max(timer.remainingSecs, 1)}
                {@const progress = Math.max(0, Math.min(1, timer.remainingSecs / total))}
                <div class="timer-row">
                  <div class="timer-row__top">
                    <span class="timer-row__label">{timer.label}</span>
                    <span class="timer-row__time mono" class:soon={timer.remainingSecs <= 60}>
                      {formatDuration(timer.remainingSecs)}
                    </span>
                  </div>
                  <div class="timer-row__track">
                    <span style={`width:${progress * 100}%`}></span>
                  </div>
                </div>
              {/each}
            </div>
          {:else}
            <p class="rail__empty">{ru.home.noTimers}</p>
          {/if}
        </div>
      </section>

      <section class="card rail__card">
        <header class="card__head">
          <span class="card__title">
            <span class="card__icon" aria-hidden="true">
              <Icon icon={ListTodo} role="xs" />
            </span>
            {ru.home.tasks}
          </span>
          <span class="rail__count mono">{ui.runningTasks}</span>
        </header>
        <div class="card__body">
          {#if openTasks.length > 0}
            <div class="task-list">
              {#each openTasks as task}
                <button class="task-row" onclick={() => ui.toggleTask(task.id, true)}>
                  <span class="task-check" aria-hidden="true">
                    <Icon icon={Check} role="xs" strokeWidth={2.4} />
                  </span>
                  <span class="task-text">{task.text}</span>
                </button>
              {/each}
            </div>
          {:else}
            <p class="rail__empty">{ru.home.noTasks}</p>
          {/if}
        </div>
      </section>

      <section class="card rail__card rail__card--grow">
        <header class="card__head">
          <span class="card__title">{ru.home.recent}</span>
          <button class="card__link" onclick={() => ui.setView("activity")}>
            {ru.home.openActivity}
            <Icon icon={ArrowUpRight} role="xs" />
          </button>
        </header>
        <div class="card__body">
          {#if recent.length > 0}
            <div class="recent-list">
              {#each recent as entry}
                <div class="recent-row">
                  <span class="recent-row__time mono">{relativeTimeShort(entry.at, now)}</span>
                  <span class="recent-row__text">{entry.text}</span>
                </div>
              {/each}
            </div>
          {:else}
            <p class="rail__empty">{ru.home.noActivity}</p>
          {/if}
        </div>
      </section>
    </aside>
  {/if}
</section>

<style>
  /* Сетка экрана: ядро и ответ в левой колонке, «Сейчас» — в правой.
     В узком окне правая колонка уходит, и остаётся одна колонка. */
  .home {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: auto minmax(0, 1fr);
    row-gap: var(--gap-4);
    height: 100%;
    padding:
      var(--gap-4)
      var(--gap-5)
      calc(var(--dock-h) + var(--dock-gap) + var(--gap-6));
    overflow: hidden;
    overscroll-behavior: none;
  }

  .home--wide {
    grid-template-columns: minmax(0, 1fr) minmax(288px, 340px);
    column-gap: var(--gap-5);
  }

  /* Содержимое главной колонки держит одну ширину: ядро и ответ стоят
     на общей оси, а не растягиваются во всю окно. */
  .home__main,
  .home__answer {
    width: 100%;
    max-width: 640px;
    margin-inline: auto;
  }

  .home__main {
    grid-column: 1;
    grid-row: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    min-width: 0;
  }

  .home__answer {
    grid-column: 1;
    grid-row: 2;
    min-height: 0;
    overflow: hidden;
  }

  .stage-holder {
    position: relative;
    display: flex;
    flex: 0 0 auto;
    width: 100%;
    justify-content: center;
  }

  .stage-chip {
    position: absolute;
    top: 6px;
    right: 0;
    z-index: 2;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 9px;
    border: 1px solid rgba(251, 113, 133, 0.22);
    border-radius: var(--radius-sm);
    background: rgba(251, 113, 133, 0.08);
    color: var(--coral);
    font-size: 10px;
  }

  .stage-chip .dot {
    background: var(--coral);
  }

  /* Состояние прибора — заголовок экрана: читается первым, цветом, а не
     капсом. */
  .caption {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    margin-top: var(--gap-3);
    text-align: center;
    animation: rise 420ms 60ms var(--ease-out) both;
  }

  .caption__state {
    font-size: 13.5px;
    font-weight: 500;
    letter-spacing: -0.01em;
    line-height: 1.3;
    color: var(--state-color);
    transition: color 600ms var(--ease-in-out);
  }

  .caption__hint {
    color: var(--faint);
    font-size: 12px;
    line-height: 1.4;
  }

  .speech__text {
    display: -webkit-box;
    overflow: hidden;
    margin: 0;
    color: var(--text);
    font-size: 15px;
    line-height: 1.55;
    text-wrap: pretty;
    line-clamp: 6;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 6;
  }

  .speech__text.streaming {
    color: var(--text-soft);
  }

  /* Каретка потока: видно, что ответ ещё пишется */
  .speech__text.streaming::after {
    content: "";
    display: inline-block;
    width: 6px;
    height: 1em;
    margin-left: 5px;
    vertical-align: -0.16em;
    background: var(--signal);
    animation: caret 1.05s steps(2, start) infinite;
  }

  @keyframes caret {
    50% {
      opacity: 0;
    }
  }

  /* Пустой ответ: текст по центру карточки, а не прижат к верху —
     иначе карточка читается как недоделанный блок. */
  .card__body--empty {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    justify-content: center;
  }

  .speech__empty {
    margin: 0;
    color: var(--faint);
    font-size: 13px;
    line-height: 1.5;
  }

  .speech__command {
    display: inline-flex;
    align-items: center;
    gap: var(--gap-2);
    height: 32px;
    padding: 0 10px;
    margin-top: var(--gap-3);
    border: 1px solid var(--line);
    border-radius: var(--radius-md);
    background: rgba(255, 255, 255, 0.02);
    color: var(--muted);
    font-size: 11.5px;
    transition:
      border-color 160ms var(--ease-soft),
      color 160ms var(--ease-soft),
      background 160ms var(--ease-soft);
  }

  .speech__command:hover {
    border-color: var(--signal-line);
    background: var(--signal-soft);
    color: var(--text);
  }

  /* Правая колонка: три карточки, каждая со своим заголовком. */
  .rail {
    grid-column: 2;
    grid-row: 1 / -1;
    display: flex;
    flex-direction: column;
    gap: var(--gap-3);
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
    animation: rise 460ms 80ms var(--ease-out) both;
  }

  .rail__card {
    flex: 0 0 auto;
  }

  /* Последняя карточка тянется до низа колонки: иначе под колонкой
     остаётся пустое поле, и правая часть экрана выглядит обрезанной. */
  .rail__card--grow {
    flex: 1 1 auto;
    min-height: 0;
  }

  .rail__empty {
    margin: 0;
    color: var(--faint);
    font-size: 11.5px;
  }

  .rail__count {
    display: grid;
    place-items: center;
    min-width: 20px;
    height: 20px;
    padding: 0 6px;
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
    color: var(--muted);
    font-size: 10px;
  }

  .timer-list,
  .task-list,
  .recent-list {
    display: flex;
    flex-direction: column;
    gap: var(--gap-3);
  }

  .timer-row__top {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--gap-3);
    margin-bottom: 5px;
  }

  .timer-row__label {
    overflow: hidden;
    color: var(--text-soft);
    font-size: 11.5px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .timer-row__time {
    color: var(--signal-bright);
    font-size: 11px;
  }

  .timer-row__time.soon {
    color: var(--amber);
  }

  .timer-row__track {
    height: 2px;
    overflow: hidden;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.06);
  }

  .timer-row__track span {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--signal);
    transition: width 900ms linear;
  }

  .task-row {
    display: flex;
    align-items: center;
    gap: var(--gap-2);
    min-height: 24px;
    width: 100%;
    text-align: left;
    color: var(--text-soft);
    font-size: 12px;
    line-height: 1.35;
  }

  .task-check {
    display: grid;
    place-items: center;
    width: 15px;
    height: 15px;
    flex: 0 0 15px;
    border: 1px solid var(--line-strong);
    border-radius: 4px;
    color: transparent;
    transition:
      border-color 140ms var(--ease-soft),
      color 140ms var(--ease-soft),
      background 140ms var(--ease-soft);
  }

  .task-row:hover .task-check {
    border-color: var(--signal-line);
    background: var(--signal-soft);
    color: var(--signal-bright);
  }

  .task-text {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .recent-row {
    display: flex;
    align-items: baseline;
    gap: var(--gap-2);
    min-width: 0;
  }

  .recent-row__time {
    flex: 0 0 auto;
    color: var(--faint);
    font-size: 9.5px;
  }

  .recent-row__text {
    overflow: hidden;
    color: var(--muted);
    font-size: 11.5px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  @media (max-width: 520px) {
    .home {
      padding:
        var(--gap-3)
        var(--gap-4)
        calc(var(--dock-h) + var(--dock-gap) + var(--gap-5));
    }
  }
</style>
