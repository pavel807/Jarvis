<script lang="ts">
  import { onMount } from "svelte";
  import { Activity, Check, Trash2 } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { ui } from "$lib/api/store.svelte";
  import { ru } from "$lib/i18n/ru";
  import { relativeTime } from "$lib/utils/format";
  import type { ActivityKind } from "$lib/api/types";

  type Filter = "all" | "voice" | "action" | "system" | "error";

  let filter = $state<Filter>("all");
  let confirming = $state(false);
  let now = $state(Date.now());

  onMount(() => {
    const handle = setInterval(() => (now = Date.now()), 60000);
    return () => clearInterval(handle);
  });

  const filters: Array<{ id: Filter; label: string }> = [
    { id: "all", label: ru.activity.all },
    { id: "voice", label: ru.activity.voice },
    { id: "action", label: ru.activity.action },
    { id: "system", label: ru.activity.system },
    { id: "error", label: ru.activity.error },
  ];

  function categoryOf(kind: ActivityKind): Filter {
    if (kind === "user" || kind === "assistant") return "voice";
    if (kind === "action") return "action";
    if (kind === "error") return "error";
    return "system";
  }

  let counts = $derived.by(() => {
    const base: Record<Filter, number> = {
      all: ui.activity.length,
      voice: 0,
      action: 0,
      system: 0,
      error: 0,
    };
    for (const entry of ui.activity) {
      base[categoryOf(entry.kind)] += 1;
    }
    return base;
  });

  let filtered = $derived(
    filter === "all"
      ? ui.activity
      : ui.activity.filter((entry) => categoryOf(entry.kind) === filter),
  );

  let groups = $derived.by(() => {
    const map = new Map<string, typeof filtered>();
    for (const entry of filtered) {
      const label = dayLabel(entry.at);
      const list = map.get(label) ?? [];
      list.push(entry);
      map.set(label, list);
    }
    return Array.from(map.entries());
  });

  function dayLabel(timestamp: number): string {
    const date = new Date(timestamp);
    const today = new Date();
    const yesterday = new Date();
    yesterday.setDate(today.getDate() - 1);
    const sameDay = (a: Date, b: Date) =>
      a.getFullYear() === b.getFullYear() &&
      a.getMonth() === b.getMonth() &&
      a.getDate() === b.getDate();
    if (sameDay(date, today)) return ru.activity.today;
    if (sameDay(date, yesterday)) return ru.activity.yesterday;
    return new Intl.DateTimeFormat("ru-RU", {
      day: "numeric",
      month: "long",
    }).format(date);
  }

  function clear() {
    void ui.clearActivity();
    confirming = false;
  }

  function time(timestamp: number): string {
    return new Intl.DateTimeFormat("ru-RU", {
      hour: "2-digit",
      minute: "2-digit",
    }).format(timestamp);
  }
</script>

<div class="page">
  <div class="page__inner">
    <header class="page__head">
      <div>
        <span class="eyebrow">ЖУРНАЛ · {ui.activity.length}</span>
        <h1 class="page__title">{ru.activity.title}</h1>
        <p class="page__sub">{ru.activity.subtitle}</p>
      </div>
      <button
        class="btn btn--ghost btn--small"
        disabled={ui.activity.length === 0}
        onclick={() => (confirming = true)}
      >
        <Icon icon={Trash2} role="xs" />
        {ru.activity.clear}
      </button>
    </header>

    {#if confirming}
      <div class="confirm-bar">
        <span>{ru.activity.clearConfirm}</span>
        <div class="confirm-bar__actions">
          <button class="btn btn--small" onclick={() => (confirming = false)}>{ru.activity.cancel}</button>
          <button class="btn btn--danger btn--small" onclick={clear}>{ru.activity.confirm}</button>
        </div>
      </div>
    {/if}

    <div class="filters" role="tablist" aria-label="Фильтр активности">
      {#each filters as item}
        <button
          class="filter"
          class:is-active={filter === item.id}
          role="tab"
          aria-selected={filter === item.id}
          onclick={() => (filter = item.id)}
        >
          {item.label}
          <span class="filter__count mono">{counts[item.id]}</span>
        </button>
      {/each}
    </div>

    {#if filtered.length === 0}
      <div class="empty">
        <span class="empty__icon"><Icon icon={Activity} role="lg" /></span>
        <h2>{ru.activity.empty}</h2>
        <p>{ru.activity.emptyHint}</p>
      </div>
    {:else}
      <div class="timeline">
        {#each groups as [label, entries]}
          <section class="day">
            <div class="day__head">
              <span>{label}</span>
              <span class="day__line"></span>
              <span class="day__count mono">{entries.length}</span>
            </div>
            {#each entries as entry}
              <article class="entry" class:entry--error={entry.kind === "error"}>
                <div class="entry__time mono">{time(entry.at)}</div>
                <div class="entry__rail" aria-hidden="true">
                  <span class="entry__dot" class:entry__dot--user={entry.kind === "user"} class:entry__dot--assistant={entry.kind === "assistant"} class:entry__dot--action={entry.kind === "action"} class:entry__dot--error={entry.kind === "error"}></span>
                </div>
                <div class="entry__body">
                  <div class="entry__meta">
                    <span class="entry__kind">{entry.title ?? ru.activity.system}</span>
                    {#if entry.ok === true}
                      <span class="entry__ok"><Icon icon={Check} role="xs" strokeWidth={2.4} /> {ru.activity.done}</span>
                    {:else if entry.ok === false}
                      <span class="entry__fail">{ru.activity.error}</span>
                    {/if}
                    <span class="entry__ago">{relativeTime(entry.at, now)}</span>
                  </div>
                  <p class="entry__text">{entry.text}</p>
                  {#if entry.detail}
                    <p class="entry__detail mono">{entry.detail}</p>
                  {/if}
                </div>
              </article>
            {/each}
          </section>
        {/each}
      </div>
    {/if}
  </div>
</div>

<style>
  .page__head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 18px;
    margin-bottom: 20px;
  }

  .page__title {
    margin: var(--gap-2) 0 6px;
    font-size: 22px;
    font-weight: 500;
    letter-spacing: -0.02em;
    line-height: 1.2;
  }

  .page__sub {
    margin: 0;
    max-width: 380px;
    color: var(--muted);
    font-size: 11.5px;
    line-height: 1.45;
  }

  .btn--small {
    min-height: 30px;
    padding: 0 10px;
    font-size: 10.5px;
  }

  .confirm-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    padding: 9px 12px;
    margin-bottom: 14px;
    border: 1px solid rgba(251, 113, 133, 0.24);
    border-radius: 11px;
    background: rgba(251, 113, 133, 0.06);
    color: var(--text-soft);
    font-size: 11px;
    animation: fade-in 180ms var(--ease-out) both;
  }

  .confirm-bar__actions {
    display: flex;
    gap: 6px;
    flex: 0 0 auto;
  }

  .filters {
    display: flex;
    align-items: center;
    gap: 4px;
    padding-bottom: 18px;
    margin-bottom: 6px;
    border-bottom: 1px solid var(--border);
    overflow-x: auto;
    scrollbar-width: none;
  }

  .filters::-webkit-scrollbar {
    display: none;
  }

  .filter {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 29px;
    padding: 0 10px;
    border: 1px solid transparent;
    border-radius: 8px;
    color: var(--muted);
    font-size: 10.5px;
    font-weight: 500;
    white-space: nowrap;
    transition:
      color 140ms var(--ease-soft),
      background 140ms var(--ease-soft),
      border-color 140ms var(--ease-soft);
  }

  .filter:hover {
    color: var(--text-soft);
    background: rgba(255, 255, 255, 0.03);
  }

  .filter.is-active {
    border-color: var(--border);
    background: rgba(77, 141, 255, 0.14);
    color: var(--text);
  }

  .filter__count {
    color: var(--faint);
    font-size: 9.5px;
  }

  .filter.is-active .filter__count {
    color: var(--signal-bright);
  }

  .timeline {
    padding-top: 16px;
  }

  .day {
    margin-bottom: 22px;
  }

  .day__head {
    display: flex;
    align-items: center;
    gap: var(--gap-2);
    margin-bottom: var(--gap-2);
    color: var(--faint);
    font-size: 10.5px;
    font-weight: 500;
  }

  .day__line {
    flex: 1;
    height: 1px;
    background: linear-gradient(90deg, var(--border), transparent);
  }

  .day__count {
    font-size: 9px;
    letter-spacing: 0;
  }

  .entry {
    animation: rise 380ms var(--ease-out) both;
    display: grid;
    grid-template-columns: 42px 18px minmax(0, 1fr);
    align-items: stretch;
    padding: 9px 8px 9px 0;
    border-radius: 9px;
    transition: background 140ms var(--ease-soft);
  }

  .entry:hover {
    background: rgba(255, 255, 255, 0.018);
  }

  .entry__time {
    padding-top: 2px;
    color: var(--faint);
    font-size: 9.5px;
    letter-spacing: 0.01em;
  }

  .entry__rail {
    position: relative;
    display: flex;
    justify-content: center;
  }

  .entry__rail::before {
    content: "";
    position: absolute;
    top: -9px;
    bottom: -9px;
    width: 1px;
    background: var(--border);
  }

  .day .entry:first-of-type .entry__rail::before {
    top: 10px;
  }

  .entry:last-child .entry__rail::before {
    bottom: calc(100% - 12px);
  }

  .entry__dot {
    position: relative;
    z-index: 1;
    width: 5px;
    height: 5px;
    margin-top: 6px;
    border-radius: 999px;
    background: var(--faint);
    box-shadow: 0 0 0 3px var(--bg);
  }

  .entry__dot--user {
    background: var(--signal);
  }

  .entry__dot--assistant {
    background: #9cc4ff;
  }

  .entry__dot--action {
    background: var(--success);
  }

  .entry__dot--error {
    background: var(--danger);
  }

  .entry__body {
    min-width: 0;
    padding-bottom: 2px;
  }

  .entry__meta {
    display: flex;
    align-items: baseline;
    gap: 7px;
    min-height: 15px;
  }

  .entry__kind {
    color: var(--muted);
    font-size: 10.5px;
    font-weight: 500;
  }

  .entry--error .entry__kind {
    color: var(--danger);
  }

  .entry__ok,
  .entry__fail {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    color: var(--success);
    font-size: 9.5px;
  }

  .entry__fail {
    color: var(--danger);
  }

  .entry__ago {
    margin-left: auto;
    color: var(--faint);
    font-size: 9.5px;
    white-space: nowrap;
  }

  .entry__text {
    display: -webkit-box;
    line-clamp: 3;
    -webkit-line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    margin: 3px 0 0;
    color: var(--text-soft);
    font-size: 12px;
    line-height: 1.45;
  }

  .entry__detail {
    margin: 4px 0 0;
    color: var(--faint);
    font-size: 9.5px;
    line-height: 1.4;
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 60px 20px;
    text-align: center;
  }

  .empty__icon {
    display: grid;
    place-items: center;
    width: 46px;
    height: 46px;
    margin-bottom: 14px;
    border: 1px solid var(--border);
    border-radius: 999px;
    color: var(--faint);
    background: rgba(255, 255, 255, 0.02);
  }

  .empty h2 {
    margin: 0 0 5px;
    font-size: 13px;
    font-weight: 550;
    color: var(--text-soft);
  }

  .empty p {
    max-width: 320px;
    margin: 0;
    color: var(--faint);
    font-size: 11px;
    line-height: 1.5;
  }

  @media (max-width: 520px) {
    .page__head {
      flex-direction: column;
      gap: 12px;
    }

    .page__sub {
      max-width: 100%;
    }

    .entry {
      grid-template-columns: 34px 16px minmax(0, 1fr);
    }
  }
</style>
