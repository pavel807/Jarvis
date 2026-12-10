<script lang="ts">
  import {
    ChevronDown,
    Cloud,
    Cpu,
    Download,
    FolderOpen,
    HardDrive,
    LoaderCircle,
    Mic,
    Trash2,
    Volume2,
  } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { cloudPreset, providerLabel } from "$lib/api/cloud";
  import { ui } from "$lib/api/store.svelte";
  import { ru } from "$lib/i18n/ru";
  import { formatSize } from "$lib/utils/format";
  import type { ModelCard, ModelRole } from "$lib/api/types";

  type Filter = "all" | ModelRole;

  let filter = $state<Filter>("all");
  let removing = $state<string | null>(null);
  let qwenOpen = $state(/qwen3\.5/i.test(ui.settings.llmLocalModel));

  const filters: Array<{ id: Filter; label: string }> = [
    { id: "all", label: ru.models.all },
    { id: "llm", label: ru.models.llm },
    { id: "asr", label: ru.models.asr },
    { id: "tts", label: ru.models.tts },
  ];

  let counts = $derived.by(() => {
    const base: Record<Filter, number> = { all: ui.models.length, llm: 0, asr: 0, tts: 0 };
    for (const model of ui.models) base[model.role] += 1;
    return base;
  });

  let filtered = $derived(
    filter === "all" ? ui.models : ui.models.filter((model) => model.role === filter),
  );

  /** Qwen 3.5 — отдельная ветка каталога: моделей много, и они не должны
   *  раздувать общий список. Скачивание и выбор работают внутри группы. */
  let qwenModels = $derived(
    filtered.filter((model) => /qwen3\.5/i.test(`${model.name} ${model.title}`)),
  );
  let otherModels = $derived(
    filtered.filter((model) => !/qwen3\.5/i.test(`${model.name} ${model.title}`)),
  );
  let qwenInstalled = $derived(qwenModels.filter((model) => model.installed).length);
  let qwenDownloading = $derived(qwenModels.some((model) => model.progress != null));

  let diskUsed = $derived(
    ui.models.filter((model) => model.installed).reduce((sum, model) => sum + model.sizeMb, 0),
  );

  let cloudConfigured = $derived.by(() => {
    const preset = cloudPreset(ui.settings.llmPreset);
    return (
      !!ui.settings.llmApiKey.trim() &&
      !!ui.settings.llmCloudModel.trim() &&
      (!preset.needsFolder || !!ui.settings.llmFolderId.trim())
    );
  });
  let cloudActive = $derived.by(() => {
    return ui.settings.llmSource === "cloud" && cloudConfigured;
  });
  let localActive = $derived(ui.settings.llmSource === "local");

  function roleLabel(role: ModelRole): string {
    if (role === "llm") return ru.models.llm;
    if (role === "asr") return ru.models.asr;
    return ru.models.tts;
  }

  function roleIcon(role: ModelRole) {
    if (role === "llm") return Cpu;
    if (role === "asr") return Mic;
    return Volume2;
  }

  function isActive(model: ModelCard): boolean {
    return (
      localActive &&
      model.installed &&
      model.role === "llm" &&
      (ui.settings.llmLocalModel === model.name ||
        ui.status.llmModel === model.name)
    );
  }

  function useModel(model: ModelCard) {
    if (model.role !== "llm") return;
    void ui.saveSettings({
      ...ui.settings,
      llmSource: "local",
      llmModel: model.name,
      llmLocalModel: model.name,
    });
  }

  function useCloud() {
    if (!cloudConfigured) {
      ui.openSettings("brain");
      return;
    }
    void ui.saveSettings({
      ...ui.settings,
      llmSource: "cloud",
      llmModel: ui.settings.llmCloudModel,
    });
  }

  function askRemove(name: string) {
    if (removing === name) {
      removing = null;
      void ui.removeModel(name);
    } else {
      removing = name;
      setTimeout(() => {
        if (removing === name) removing = null;
      }, 4000);
    }
  }
</script>

{#snippet modelCard(model: ModelCard)}
  {@const Glyph = roleIcon(model.role)}
  {@const active = isActive(model)}
  {@const progress = model.progress ?? null}
  <article class="model-card" class:is-active={active}>
    <header class="model-card__head">
      <span class="model-card__role">
        <Icon icon={Glyph} role="xs" />
        {roleLabel(model.role)}
      </span>
      <span class="model-card__state" class:installed={model.installed}>
        <span class="model-card__dot"></span>
        {model.installed ? ru.models.installed : ru.models.notInstalled}
      </span>
    </header>

    <h2 class="model-card__title">{model.title}</h2>
    {#if model.note}<p class="model-card__note">{model.note}</p>{/if}

    <div class="model-card__meta">
      <span class="mono">{formatSize(model.sizeMb)}</span>
      {#if active}
        <span class="model-card__active">{ru.models.active}</span>
      {/if}
    </div>

    {#if progress !== null}
      <div class="progress" role="progressbar" aria-valuenow={Math.round(progress * 100)} aria-valuemin="0" aria-valuemax="100">
        <div class="progress__track">
          <span style={`width:${Math.round(progress * 100)}%`}></span>
        </div>
        <span class="progress__label mono">{Math.round(progress * 100)}%</span>
      </div>
    {/if}

    <footer class="model-card__foot">
      {#if model.installed}
        {#if model.role === "llm" && !active}
          <button class="btn btn--small" onclick={() => useModel(model)}>{ru.models.use}</button>
        {:else}
          <span class="installed-note">
            <span class="dot"></span>
            {ru.models.installed}
          </span>
        {/if}
        <button
          class="icon-btn"
          class:confirm={removing === model.name}
          aria-label={removing === model.name ? ru.models.removeConfirm : ru.models.remove}
          title={removing === model.name ? ru.models.removeConfirm : ru.models.remove}
          onclick={() => askRemove(model.name)}
        >
          {#if removing === model.name}
            <span class="confirm-text">{ru.models.removeConfirm}</span>
          {:else}
            <Icon icon={Trash2} role="sm" />
          {/if}
        </button>
      {:else if progress !== null}
        <button class="btn btn--small" disabled>
          <span class="spin"><Icon icon={LoaderCircle} role="xs" /></span>
          {ru.models.downloading}
        </button>
      {:else}
        <button class="btn btn--primary btn--small" onclick={() => ui.downloadModel(model.name)}>
          <Icon icon={Download} role="xs" />
          {ru.models.download}
        </button>
      {/if}
    </footer>
  </article>
{/snippet}

<div class="page">
  <div class="page__inner">
    <header class="page__head">
      <div>
        <span class="eyebrow">БИБЛИОТЕКА · {ui.models.length}</span>
        <h1 class="page__title">{ru.models.title}</h1>
        <p class="page__sub">{ru.models.subtitle}</p>
      </div>
      <div class="page__actions">
        <span class="disk-chip" title={ru.models.disk}>
          <Icon icon={HardDrive} role="xs" />
          <span class="mono">{formatSize(diskUsed)}</span>
        </span>
        <button class="btn btn--small" onclick={() => ui.openModelsDir()}>
          <Icon icon={FolderOpen} role="xs" />
          <span class="folder-label">{ru.models.disk}</span>
        </button>
      </div>
    </header>

    <div class="filters" role="tablist" aria-label="Тип модели">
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
        <span class="empty__icon"><Icon icon={Cpu} role="lg" /></span>
        <h2>{ru.models.empty}</h2>
        <p>{ru.models.emptyHint}</p>
        <button class="btn btn--small" onclick={() => ui.openModelsDir()}>
          <Icon icon={FolderOpen} role="xs" />
          {ru.models.disk}
        </button>
      </div>
    {:else}
      {#if otherModels.length > 0}
        <div class="model-grid">
          {#each otherModels as model}
            {@render modelCard(model)}
          {/each}
        </div>
      {/if}

      {#if qwenModels.length > 0}
        <section class="qwen" class:open={qwenOpen}>
          <button
            class="qwen__head"
            aria-expanded={qwenOpen}
            onclick={() => (qwenOpen = !qwenOpen)}
          >
            <span class="qwen__icon"><Icon icon={Cpu} role="sm" /></span>
            <span class="qwen__body">
              <span class="qwen__title">Qwen 3.5</span>
              <span class="qwen__sub">
                {qwenModels.length} моделей · установлено {qwenInstalled}
              </span>
            </span>
            {#if qwenDownloading}
              <span class="qwen__live">
                <span class="spin"><Icon icon={LoaderCircle} role="xs" /></span>
                {ru.models.downloading}
              </span>
            {/if}
            <span class="qwen__chevron">
              <Icon icon={ChevronDown} role="sm" />
            </span>
          </button>

          {#if qwenOpen}
            <div class="model-grid model-grid--nested">
              {#each qwenModels as model}
                {@render modelCard(model)}
              {/each}
            </div>
          {/if}
        </section>
      {/if}
    {/if}

    <section class="cloud" class:cloud--on={cloudActive}>
      <div class="cloud__icon"><Icon icon={Cloud} role="md" /></div>
      <div class="cloud__body">
        <div class="cloud__title-row">
          <h2>{ru.models.cloud}</h2>
          {#if cloudConfigured}
            <span class="cloud__state">{providerLabel(ui.settings.llmPreset)}</span>
          {/if}
          {#if cloudActive}
            <span class="model-card__active">{ru.models.active}</span>
          {/if}
        </div>
        {#if cloudConfigured}
          <p class="cloud__model mono">{ui.settings.llmCloudModel}</p>
        {:else}
          <p>{ru.models.cloudHint}</p>
        {/if}
      </div>
      {#if !cloudConfigured}
        <button class="btn btn--small" onclick={() => ui.openSettings("brain")}>
          {ru.models.configure}
        </button>
      {:else if !cloudActive}
        <button class="btn btn--small" onclick={useCloud}>{ru.models.use}</button>
      {:else}
        <button class="btn btn--small" onclick={() => ui.openSettings("brain")}>
          {ru.models.configure}
        </button>
      {/if}
    </section>
  </div>
</div>

<style>
  .page__head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--gap-4);
    margin-bottom: var(--gap-5);
  }

  .page__title {
    margin: var(--gap-2) 0 6px;
    font-size: 24px;
    font-weight: 500;
    letter-spacing: -0.025em;
    line-height: 1.15;
  }

  .page__sub {
    margin: 0;
    color: var(--muted);
    font-size: 11.5px;
  }

  .page__actions {
    display: flex;
    align-items: center;
    gap: var(--gap-2);
    flex: 0 0 auto;
  }

  .disk-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 30px;
    padding: 0 9px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    color: var(--muted);
    font-size: 9.5px;
  }

  .btn--small {
    min-height: 30px;
    padding: 0 10px;
    font-size: 10.5px;
  }

  .filters {
    display: flex;
    gap: var(--gap-1);
    padding-bottom: var(--gap-4);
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
    border-radius: var(--radius-sm);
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
    border-color: var(--signal-line);
    background: var(--signal-soft);
    color: var(--text);
  }

  .filter__count {
    color: var(--faint);
    font-size: 9.5px;
  }

  .filter.is-active .filter__count {
    color: var(--signal-bright);
  }

  /* Библиотека — сетка карточек: одинаковые карточки в ряд читаются
     лучше списка, а по модели видно издалека. */
  .model-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(248px, 1fr));
    gap: var(--gap-3);
    margin-top: var(--gap-4);
  }

  .model-grid--nested {
    margin-top: 0;
    padding: var(--gap-3);
    border-top: 1px solid var(--border);
  }

  .model-card {
    display: flex;
    flex-direction: column;
    gap: var(--gap-2);
    padding: var(--gap-4);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--panel);
    animation: rise 420ms var(--ease-out) both;
    transition:
      border-color 180ms var(--ease-soft),
      background 180ms var(--ease-soft);
  }

  .model-card:hover {
    border-color: var(--border-strong);
    background: var(--panel-2);
  }

  .model-card.is-active {
    border-color: var(--signal-line);
    background: var(--signal-soft);
  }

  .model-card__head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--gap-2);
  }

  .model-card__role {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--muted);
    font-size: 10.5px;
    font-weight: 500;
  }

  .model-card__state {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--faint);
    font-size: 9.5px;
  }

  .model-card__dot {
    width: 4px;
    height: 4px;
    border-radius: 999px;
    background: currentColor;
  }

  .model-card__state.installed {
    color: var(--success);
  }

  .model-card__title {
    margin: 2px 0 0;
    font-size: 14.5px;
    font-weight: 500;
    letter-spacing: -0.015em;
    line-height: 1.3;
    color: var(--text);
  }

  .model-card__note {
    margin: 0;
    color: var(--faint);
    font-size: 10.5px;
    line-height: 1.4;
  }

  .model-card__meta {
    display: flex;
    align-items: center;
    gap: var(--gap-2);
    margin-top: auto;
    padding-top: var(--gap-2);
    color: var(--muted);
    font-size: 9.5px;
  }

  .model-card__active {
    padding: 2px 6px;
    border: 1px solid var(--signal-line);
    border-radius: var(--radius-sm);
    background: var(--signal-soft);
    color: var(--signal-bright);
    font-size: 9.5px;
  }

  .progress {
    display: flex;
    align-items: center;
    gap: var(--gap-2);
  }

  .progress__track {
    flex: 1;
    height: 3px;
    overflow: hidden;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.07);
  }

  .progress__track span {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--signal);
    transition: width 180ms linear;
  }

  .progress__label {
    color: var(--muted);
    font-size: 9.5px;
  }

  .model-card__foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--gap-2);
    padding-top: var(--gap-1);
  }

  .installed-note {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--faint);
    font-size: 9.5px;
  }

  .installed-note .dot {
    width: 4px;
    height: 4px;
    background: var(--success);
  }

  .icon-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    height: 28px;
    min-width: 28px;
    padding: 0 6px;
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    color: var(--faint);
    transition:
      color 140ms var(--ease-soft),
      border-color 140ms var(--ease-soft),
      background 140ms var(--ease-soft);
  }

  .icon-btn:hover {
    border-color: var(--border);
    background: rgba(255, 255, 255, 0.03);
    color: var(--danger);
  }

  .icon-btn.confirm {
    border-color: rgba(255, 107, 122, 0.34);
    background: rgba(255, 107, 122, 0.08);
    color: var(--danger);
  }

  .confirm-text {
    font-size: 10px;
    white-space: nowrap;
  }

  .qwen {
    margin-top: var(--gap-4);
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--panel);
  }

  .qwen__head {
    display: flex;
    align-items: center;
    gap: var(--gap-3);
    width: 100%;
    padding: var(--gap-3) var(--gap-4);
    text-align: left;
    transition: background 140ms var(--ease-soft);
  }

  .qwen__head:hover {
    background: rgba(255, 255, 255, 0.02);
  }

  .qwen__icon {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    flex: 0 0 30px;
    border: 1px solid var(--signal-line);
    border-radius: var(--radius-md);
    background: var(--signal-soft);
    color: var(--signal-bright);
  }

  .qwen__body {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .qwen__title {
    color: var(--text);
    font-size: 12.5px;
    font-weight: 500;
    letter-spacing: 0.01em;
  }

  .qwen__sub {
    color: var(--faint);
    font-size: 10px;
  }

  .qwen__live {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--signal-bright);
    font-size: 9.5px;
    white-space: nowrap;
  }

  .qwen__chevron {
    display: grid;
    flex: 0 0 auto;
    place-items: center;
    color: var(--faint);
    transition: transform 200ms var(--ease-soft);
  }

  .qwen.open .qwen__chevron {
    transform: rotate(180deg);
  }

  .cloud {
    display: flex;
    align-items: center;
    gap: var(--gap-3);
    margin-top: var(--gap-4);
    padding: var(--gap-4);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--panel);
  }

  .cloud--on {
    border-color: var(--signal-line);
  }

  .cloud__icon {
    display: grid;
    place-items: center;
    width: 34px;
    height: 34px;
    flex: 0 0 34px;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    color: var(--signal-bright);
    background: rgba(255, 255, 255, 0.025);
  }

  .cloud__body {
    flex: 1;
    min-width: 0;
  }

  .cloud__title-row {
    display: flex;
    align-items: baseline;
    gap: var(--gap-2);
  }

  .cloud h2 {
    margin: 0;
    font-size: 12px;
    font-weight: 500;
  }

  .cloud__state {
    color: var(--faint);
    font-size: 9.5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .cloud--on .cloud__state {
    color: var(--success);
  }

  .cloud__model {
    margin: 3px 0 0;
    color: var(--muted);
    font-size: 10px;
  }

  .cloud p {
    margin: 3px 0 0;
    color: var(--faint);
    font-size: 10px;
    line-height: 1.4;
  }

  .spin {
    display: grid;
    place-items: center;
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 52px 20px;
    margin-top: var(--gap-4);
    border: 1px dashed var(--border);
    border-radius: var(--radius-xl);
    text-align: center;
  }

  .empty__icon {
    display: grid;
    place-items: center;
    width: 46px;
    height: 46px;
    margin-bottom: var(--gap-3);
    border: 1px solid var(--border);
    border-radius: 999px;
    color: var(--faint);
    background: rgba(255, 255, 255, 0.02);
  }

  .empty h2 {
    margin: 0 0 5px;
    font-size: 13px;
    font-weight: 500;
    color: var(--text-soft);
  }

  .empty p {
    max-width: 360px;
    margin: 0 0 var(--gap-3);
    color: var(--faint);
    font-size: 11px;
    line-height: 1.5;
  }

  @media (max-width: 760px) {
    .page__head {
      flex-direction: column;
      gap: var(--gap-3);
    }

    .folder-label {
      display: none;
    }

    .cloud {
      align-items: flex-start;
      flex-wrap: wrap;
    }

    .cloud .btn {
      margin-left: 46px;
    }
  }
</style>
