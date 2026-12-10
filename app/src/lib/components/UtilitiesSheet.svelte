<script lang="ts">
  import { Check, ListTodo, Plus, Timer as TimerIcon, Trash2, X } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { ui } from "$lib/api/store.svelte";
  import { ru } from "$lib/i18n/ru";
  import { formatDuration } from "$lib/utils/format";
  import { DUR, motionOut, reveal } from "$lib/ui/motion";

  let tab = $state<"timers" | "tasks">("timers");
  let timerLabel = $state("");
  let minutes = $state(5);
  let taskText = $state("");

  const quick = [1, 3, 5, 10];

  $effect(() => {
    if (ui.utilsOpen) tab = ui.utilsTab;
  });

  let timerCount = $derived(ui.timers.length);
  let taskCount = $derived(ui.tasks.filter((task) => !task.done).length);

  function close() {
    ui.closeUtilities();
  }

  function backdrop(event: MouseEvent) {
    if (event.target === event.currentTarget) close();
  }

  function startTimer(event: SubmitEvent) {
    event.preventDefault();
    const value = Number(minutes);
    if (!Number.isFinite(value) || value <= 0) return;
    const label = timerLabel.trim() || `${value} мин`;
    void ui.startTimer(label, Math.round(value * 60));
    timerLabel = "";
    minutes = 5;
  }

  function addTask(event: SubmitEvent) {
    event.preventDefault();
    if (!taskText.trim()) return;
    void ui.addTask(taskText);
    taskText = "";
  }

  function ringProgress(remaining: number, total?: number): number {
    const size = total && total > 0 ? total : Math.max(remaining, 1);
    return Math.max(0, Math.min(1, remaining / size));
  }
</script>

{#if ui.utilsOpen}
  <div
    class="overlay utils-overlay"
    role="presentation"
    onmousedown={backdrop}
    use:reveal={{ y: 0, duration: DUR.base }}
    out:motionOut={{ y: 0, duration: DUR.quick }}
  >
    <div
      class="sheet"
      role="dialog"
      aria-modal="true"
      aria-labelledby="utils-title"
      use:reveal={{ x: 28, duration: DUR.sheet }}
      out:motionOut={{ x: 28, duration: DUR.quick }}
    >
      <header class="sheet__head">
        <div>
          <span class="eyebrow">УТИЛИТЫ · {timerCount + taskCount}</span>
          <h2 class="sheet__title" id="utils-title">{ru.utils.title}</h2>
          <p class="sheet__sub">{ru.utils.subtitle}</p>
        </div>
        <button class="sheet__close" aria-label={ru.common.close} onclick={close}>
          <Icon icon={X} role="sm" />
        </button>
      </header>

      <div class="sheet__tabs" role="tablist" aria-label={ru.utils.title}>
        <button
          class="sheet__tab"
          class:active={tab === "timers"}
          role="tab"
          aria-selected={tab === "timers"}
          onclick={() => (tab = "timers")}
        >
          {ru.utils.timers}
          <span class="tab-count mono">{timerCount}</span>
        </button>
        <button
          class="sheet__tab"
          class:active={tab === "tasks"}
          role="tab"
          aria-selected={tab === "tasks"}
          onclick={() => (tab = "tasks")}
        >
          {ru.utils.tasks}
          <span class="tab-count mono">{taskCount}</span>
        </button>
      </div>

      <div class="sheet__body">
        {#if tab === "timers"}
          <section class="section">
            <span class="section__title">Новый таймер</span>
            <form class="timer-form" onsubmit={startTimer}>
              <label class="field-block">
                <span class="field-label">{ru.utils.timerLabel}</span>
                <input
                  class="field"
                  bind:value={timerLabel}
                  placeholder="Проверить сборку"
                  maxlength="64"
                  autocomplete="off"
                />
              </label>

              <div class="timer-form__row">
                <label class="minutes">
                  <span class="field-label">{ru.utils.timerMinutes}</span>
                  <input
                    class="field minutes__input mono"
                    type="number"
                    min="1"
                    max="600"
                    step="1"
                    bind:value={minutes}
                  />
                </label>
                <div class="quick">
                  {#each quick as value}
                    <button
                      type="button"
                      class="quick__chip"
                      class:active={Number(minutes) === value}
                      onclick={() => (minutes = value)}
                    >
                      {value} {ru.utils.minutes}
                    </button>
                  {/each}
                </div>
              </div>

              <button class="btn btn--primary timer-form__submit" type="submit">
                <Icon icon={Plus} role="sm" strokeWidth={2} />
                {ru.utils.start}
              </button>
            </form>
          </section>

          <section class="section section--list">
            <span class="section__title">Активные · {timerCount}</span>
            {#if ui.timers.length === 0}
              <div class="empty">
                <span class="empty__icon"><Icon icon={TimerIcon} role="lg" /></span>
                <p>{ru.utils.noTimers}</p>
              </div>
            {:else}
              <div class="timer-list">
                {#each ui.timers as timer}
                  {@const progress = ringProgress(timer.remainingSecs, timer.totalSecs)}
                  {@const circumference = 2 * Math.PI * 12}
                  <div class="timer-item" class:ringing={timer.ringing}>
                    <div class="timer-ring">
                      <svg viewBox="0 0 32 32" aria-hidden="true">
                        <circle class="timer-ring__track" cx="16" cy="16" r="12" />
                        <circle
                          class="timer-ring__value"
                          cx="16"
                          cy="16"
                          r="12"
                          stroke-dasharray={`${progress * circumference} ${circumference}`}
                          transform="rotate(-90 16 16)"
                        />
                      </svg>
                      <Icon icon={TimerIcon} role="xs" />
                    </div>
                    <div class="timer-item__body">
                      <span class="timer-item__label">{timer.label}</span>
                      <span class="timer-item__meta mono">
                        {timer.ringing ? ru.utils.ringing : formatDuration(timer.remainingSecs)}
                      </span>
                    </div>
                    <button
                      class="icon-btn"
                      aria-label={ru.utils.cancel}
                      title={ru.utils.cancel}
                      onclick={() => ui.cancelTimer(timer.id)}
                    >
                      <Icon icon={X} role="sm" />
                    </button>
                  </div>
                {/each}
              </div>
            {/if}
          </section>
        {/if}

        {#if tab === "tasks"}
          <section class="section">
            <span class="section__title">{ru.utils.newTask}</span>
            <form class="task-form" onsubmit={addTask}>
              <input
                class="field task-form__input"
                bind:value={taskText}
                placeholder={ru.utils.newTask}
                maxlength="180"
                autocomplete="off"
              />
              <button class="btn btn--primary btn--small" type="submit" disabled={!taskText.trim()}>
                <Icon icon={Plus} role="sm" strokeWidth={2} />
                {ru.utils.add}
              </button>
            </form>
          </section>

          <section class="section section--list">
            <span class="section__title">{ru.utils.taskCount.replace("{n}", String(taskCount))}</span>
            {#if ui.tasks.length === 0}
              <div class="empty">
                <span class="empty__icon"><Icon icon={ListTodo} role="lg" /></span>
                <p>{ru.utils.noTasks}</p>
              </div>
            {:else}
              <div class="task-list">
                {#each ui.tasks as task}
                  <div class="task-item" class:done={task.done}>
                    <button
                      class="task-check"
                      class:checked={task.done}
                      role="checkbox"
                      aria-checked={task.done}
                      aria-label={task.done ? "Снять отметку" : ru.utils.done}
                      onclick={() => ui.toggleTask(task.id, !task.done)}
                    >
                      {#if task.done}<Icon icon={Check} role="xs" strokeWidth={2.6} />{/if}
                    </button>
                    <span class="task-item__text">{task.text}</span>
                    <button
                      class="icon-btn"
                      aria-label={ru.utils.remove}
                      title={ru.utils.remove}
                      onclick={() => ui.removeTask(task.id)}
                    >
                      <Icon icon={Trash2} role="xs" />
                    </button>
                  </div>
                {/each}
              </div>
            {/if}
          </section>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .utils-overlay {
    justify-content: flex-end;
  }

  .sheet__sub {
    margin: 4px 0 0;
    color: var(--faint);
    font-size: 11px;
    line-height: 1.4;
  }

  .sheet__body {
    padding-bottom: 26px;
  }

  .tab-count {
    margin-left: 5px;
    color: var(--faint);
    font-size: 9.5px;
  }

  .sheet__tab.active .tab-count {
    color: var(--signal-bright);
  }

  .section {
    padding-bottom: 18px;
  }

  .section + .section {
    padding-top: 16px;
    border-top: 1px solid var(--border);
  }

  .section--list {
    padding-bottom: 4px;
  }

  .section__title {
    display: block;
    margin-bottom: var(--gap-3);
    color: var(--text-soft);
    font-size: 11.5px;
    font-weight: 500;
  }

  .field-block {
    display: block;
    margin-bottom: 10px;
  }

  .field-label {
    display: block;
    margin-bottom: 6px;
    color: var(--text-soft);
    font-size: 11px;
    font-weight: 500;
  }

  .timer-form__row {
    display: flex;
    align-items: flex-end;
    gap: 12px;
    margin-bottom: 12px;
  }

  .minutes {
    flex: 0 0 86px;
  }

  .minutes__input {
    text-align: center;
  }

  .quick {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    padding-bottom: 1px;
  }

  .quick__chip {
    height: 28px;
    padding: 0 9px;
    border: 1px solid var(--border);
    border-radius: 7px;
    background: rgba(255, 255, 255, 0.018);
    color: var(--muted);
    font-size: 10px;
    transition:
      color 130ms var(--ease-soft),
      border-color 130ms var(--ease-soft),
      background 130ms var(--ease-soft);
  }

  .quick__chip:hover {
    border-color: var(--border-strong);
    color: var(--text-soft);
  }

  .quick__chip.active {
    border-color: var(--signal-line);
    background: var(--signal-soft);
    color: var(--signal-bright);
  }

  .timer-form__submit {
    width: 100%;
    min-height: 36px;
  }

  .timer-list,
  .task-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .timer-item {
    display: flex;
    align-items: center;
    gap: 11px;
    min-height: 50px;
    padding: 6px 8px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: rgba(255, 255, 255, 0.014);
  }

  .timer-item.ringing {
    border-color: rgba(251, 113, 133, 0.4);
    background: rgba(251, 113, 133, 0.08);
  }

  .timer-ring {
    position: relative;
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    flex: 0 0 32px;
    color: var(--signal-bright);
  }

  .timer-ring svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  .timer-ring__track {
    fill: none;
    stroke: rgba(255, 255, 255, 0.07);
    stroke-width: 2;
  }

  .timer-ring__value {
    fill: none;
    stroke: currentColor;
    stroke-width: 2;
    stroke-linecap: round;
    transition: stroke-dasharray 900ms linear;
  }

  .timer-item.ringing .timer-ring {
    color: var(--danger);
  }

  .timer-item__body {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
    flex: 1;
  }

  .timer-item__label {
    overflow: hidden;
    color: var(--text-soft);
    font-size: 11.5px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .timer-item__meta {
    color: var(--muted);
    font-size: 9.5px;
  }

  .timer-item.ringing .timer-item__meta {
    color: var(--danger);
  }

  .icon-btn {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    flex: 0 0 28px;
    border: 1px solid transparent;
    border-radius: 7px;
    color: var(--faint);
    transition:
      color 130ms var(--ease-soft),
      border-color 130ms var(--ease-soft),
      background 130ms var(--ease-soft);
  }

  .icon-btn:hover {
    border-color: var(--border);
    background: rgba(255, 255, 255, 0.03);
    color: var(--danger);
  }

  .task-form {
    display: flex;
    gap: 7px;
  }

  .task-form__input {
    flex: 1;
  }

  .btn--small {
    min-height: 36px;
    padding: 0 10px;
    font-size: 10px;
    flex: 0 0 auto;
  }

  .task-item {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 43px;
    padding: 4px 8px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: rgba(255, 255, 255, 0.014);
  }

  .task-check {
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    flex: 0 0 18px;
    border: 1px solid var(--border-strong);
    border-radius: 5px;
    color: #fff;
    transition:
      border-color 130ms var(--ease-soft),
      background 130ms var(--ease-soft);
  }

  .task-check:hover {
    border-color: var(--signal-line);
  }

  .task-check.checked {
    border-color: rgba(77, 141, 255, 0.62);
    background: var(--signal);
  }

  .task-item__text {
    flex: 1;
    min-width: 0;
    color: var(--text-soft);
    font-size: 11.5px;
    line-height: 1.4;
    overflow-wrap: anywhere;
  }

  .task-item.done .task-item__text {
    color: var(--faint);
    text-decoration: line-through;
    text-decoration-color: rgba(142, 134, 163, 0.5);
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 9px;
    padding: 26px 14px;
    border: 1px dashed var(--border);
    border-radius: 12px;
  }

  .empty__icon {
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    border: 1px solid var(--border);
    border-radius: 999px;
    color: var(--faint);
  }

  .empty p {
    margin: 0;
    color: var(--faint);
    font-size: 10.5px;
  }

  @media (max-width: 520px) {
    .sheet {
      width: 100%;
      border-left: 0;
    }

    .timer-form__row {
      flex-direction: column;
      align-items: stretch;
    }

    .minutes {
      flex: 0 0 auto;
    }
  }
</style>
