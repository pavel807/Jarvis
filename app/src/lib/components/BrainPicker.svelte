<script lang="ts">
  import { onMount } from "svelte";
  import {
    Check,
    Cloud,
    Cpu,
    Eye,
    EyeOff,
    LoaderCircle,
    RefreshCw,
  } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { api } from "$lib/api";
  import { GIGACHAT_SCOPES, CLOUD_PRESETS, cloudPreset, providerLabel } from "$lib/api/cloud";
  import { ui } from "$lib/api/store.svelte";
  import { ru } from "$lib/i18n/ru";
  import type { Settings } from "$lib/api/types";

  let {
    draft,
    compact = false,
  }: {
    draft: Settings;
    compact?: boolean;
  } = $props();

  let models = $state<string[]>([]);
  let loading = $state(false);
  let error = $state("");
  let revealKey = $state(false);
  let manual = $state(false);
  let query = $state("");
  let request = 0;
  /** Для какой конфигурации получен текущий список: смена ключа/каталога
   * делает его недействительным, и его нужно запросить заново. */
  let fetchedFor = "";

  let preset = $derived(cloudPreset(draft.llmPreset));
  /** Кто отвечает прямо сейчас: по статусу ядра, а не по форме. */
  let activeSource = $derived.by(() => {
    if (!ui.status.engineRunning) return ru.brain.engineOff;
    if (ui.status.llmPreset) {
      return `${ru.brain.cloud}: ${providerLabel(ui.status.llmPreset)}`;
    }
    const backend = ui.status.llmBackend;
    if (!backend) return ru.brain.engineOff;
    return `${ru.brain.local}: ${backend}`;
  });
  let activeModel = $derived(ui.status.llmModel || "—");
  let localModels = $derived(ui.models.filter((model) => model.role === "llm" && model.installed));
  let activeLocal = $derived(
    ui.settings.llmSource === "local" &&
      (ui.status.llmModel === draft.llmLocalModel ||
        ui.settings.llmLocalModel === draft.llmLocalModel),
  );
  let keyReady = $derived(draft.llmApiKey.trim().length > 0);
  /** Короткий список моделей: поиск нужен только когда их много, иначе
   *  поле ввода отвлекает. Текущая модель всегда закреплена сверху. */
  let visibleModels = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return models;
    return models.filter((model) => model.toLowerCase().includes(q));
  });
  let canFetch = $derived(
    keyReady && (!preset.needsFolder || draft.llmFolderId.trim().length > 0),
  );

  onMount(() => {
    if (draft.llmSource === "cloud" && canFetch && models.length === 0) {
      void loadModels(false);
    }
  });

  function modelTitle(title: string): string {
    const parts = title.split(" — ");
    return parts.length > 1 ? parts.slice(1).join(" — ") : title;
  }

  function choosePreset(id: string) {
    if (draft.llmPreset === id) return;
    const next = cloudPreset(id);
    draft.llmPreset = next.id;
    draft.llmBaseUrl = next.baseUrl;
    draft.llmCloudModel = next.defaultModel;
    if (next.needsScope && !draft.llmScope) {
      draft.llmScope = GIGACHAT_SCOPES[0].id;
    }
    models = [];
    error = "";
    manual = false;
    query = "";
    if (keyReady && (!next.needsFolder || draft.llmFolderId.trim())) {
      void loadModels(false);
    }
  }

  async function loadModels(announce = false): Promise<void> {
    const key = draft.llmApiKey.trim();
    if (!key) return;
    const id = ++request;
    const snapshot = configKey();
    loading = true;
    error = "";
    try {
      const list = await api.cloudModels({
        preset: draft.llmPreset,
        baseUrl: draft.llmBaseUrl.trim() || preset.baseUrl,
        key,
        scope: draft.llmScope,
        folderId: draft.llmFolderId.trim(),
      });
      if (id !== request) return;
      models = list;
      fetchedFor = snapshot;
      if (list.length === 0) {
        error = ru.brain.modelsEmpty;
      } else {
        if (!list.includes(draft.llmCloudModel)) {
          draft.llmCloudModel = list[0];
        }
        if (announce) {
          ui.toast(
            "success",
            ru.toasts.modelsLoaded,
            `${list.length} · ${preset.short}`,
          );
        }
      }
    } catch (reason: unknown) {
      if (id !== request) return;
      models = [];
      fetchedFor = "";
      error = reason instanceof Error ? reason.message : String(reason);
      if (announce) {
        ui.toast("error", ru.toasts.cloudFailed, error);
      }
    } finally {
      if (id === request) loading = false;
    }
  }

  function configKey(): string {
    return [
      draft.llmPreset,
      draft.llmBaseUrl.trim(),
      draft.llmApiKey.trim(),
      draft.llmScope,
      draft.llmFolderId.trim(),
    ].join("|");
  }

  /** После правки ключа/каталога старый список моделей уже не наш. */
  function refreshIfStale(): void {
    if (!canFetch || loading) return;
    if (models.length === 0 || fetchedFor !== configKey()) void loadModels(false);
  }

  function blurKey() {
    refreshIfStale();
  }

  function toggleManual() {
    manual = !manual;
    if (!manual && models.length > 0 && !models.includes(draft.llmCloudModel)) {
      draft.llmCloudModel = models[0];
    }
  }

  function openModels() {
    ui.closeSettings();
    ui.setView("models");
  }
</script>

<div class="brain-picker" class:compact>
  <!-- Кто отвечает ПРЯМО СЕЙЧАС: выбор в форме и реальный ответчик —
       разные вещи, пока выбор не сохранён или пока ядро не перезагрузило
       модель. Разница видна сразу, а не после неудачного запроса. -->
  <div class="live-readout" class:live-readout--cloud={ui.status.llmPreset !== null}>
    <span class="live-readout__label">{ru.brain.answering}</span>
    <span class="live-readout__value mono">
      {activeSource}
      <span class="live-readout__sep" aria-hidden="true">·</span>
      {activeModel}
    </span>
  </div>

  <div class="source" role="radiogroup" aria-label={ru.brain.source}>
    <button
      type="button"
      class="source__card"
      class:selected={draft.llmSource === "local"}
      role="radio"
      aria-checked={draft.llmSource === "local"}
      onclick={() => (draft.llmSource = "local")}
    >
      <span class="source__icon"><Icon icon={Cpu} role="md" /></span>
      <span class="source__text">
        <span class="source__title">{ru.brain.local}</span>
        <span class="source__note">{ru.brain.localNote}</span>
      </span>
      {#if draft.llmSource === "local"}
        <span class="source__check"><Icon icon={Check} role="xs" strokeWidth={2.6} /></span>
      {/if}
    </button>

    <button
      type="button"
      class="source__card"
      class:selected={draft.llmSource === "cloud"}
      role="radio"
      aria-checked={draft.llmSource === "cloud"}
      onclick={() => (draft.llmSource = "cloud")}
    >
      <span class="source__icon"><Icon icon={Cloud} role="md" /></span>
      <span class="source__text">
        <span class="source__title">{ru.brain.cloud}</span>
        <span class="source__note">{ru.brain.cloudFast}</span>
      </span>
      {#if draft.llmSource === "cloud"}
        <span class="source__check"><Icon icon={Check} role="xs" strokeWidth={2.6} /></span>
      {/if}
    </button>
  </div>

  {#if draft.llmSource === "local"}
    <div class="block">
      <label class="field-block">
        <span class="field-label">{ru.brain.localModel}</span>
        {#if localModels.length > 0}
          <select class="field select" bind:value={draft.llmLocalModel}>
            {#if draft.llmLocalModel && !localModels.some((model) => model.name === draft.llmLocalModel)}
              <option value={draft.llmLocalModel}>{draft.llmLocalModel} · не скачана</option>
            {/if}
            {#each localModels as model}
              <option value={model.name}>{modelTitle(model.title)}</option>
            {/each}
          </select>
          <span class="field-hint">
            {#if activeLocal}<span class="live">{ru.brain.localReady}</span>{:else}Выбор применится сразу после сохранения.{/if}
          </span>
        {:else}
          <div class="empty-inline">
            <span>{ru.brain.noLocal}</span>
            {#if !compact}
              <button type="button" class="link" onclick={openModels}>{ru.brain.openModels}</button>
            {/if}
          </div>
        {/if}
      </label>

      <p class="quiet">{ru.brain.localNote}. Модель скачивается в разделе «Модели».</p>
    </div>
  {:else}
    <div class="presets" role="radiogroup" aria-label="Провайдер">
      {#each CLOUD_PRESETS as item}
        <button
          type="button"
          class="preset"
          class:selected={draft.llmPreset === item.id}
          role="radio"
          aria-checked={draft.llmPreset === item.id}
          onclick={() => choosePreset(item.id)}
        >
          {item.short}
        </button>
      {/each}
    </div>

    <label class="field-block">
      <span class="field-label">{ru.brain.key}</span>
      <span class="keyline">
        <input
          class="field field--key"
          type={revealKey ? "text" : "password"}
          bind:value={draft.llmApiKey}
          placeholder={preset.keyHint}
          autocomplete="off"
          spellcheck="false"
          onblur={blurKey}
        />
        <button
          type="button"
          class="keyline__eye"
          aria-label={revealKey ? "Скрыть ключ" : "Показать ключ"}
          title={revealKey ? "Скрыть ключ" : "Показать ключ"}
          onclick={() => (revealKey = !revealKey)}
        >
          {#if revealKey}<Icon icon={EyeOff} role="sm" />{:else}<Icon icon={Eye} role="sm" />{/if}
        </button>
      </span>
      <span class="field-hint">
        {ru.brain.keyStored}
        <button type="button" class="link" onclick={() => ui.openExternal(preset.keyUrl)}>
          {ru.brain.whereKey}
        </button>
      </span>
    </label>

    {#if preset.needsFolder}
      <label class="field-block">
        <span class="field-label">{ru.brain.folder}</span>
        <input
          class="field mono"
          bind:value={draft.llmFolderId}
          placeholder="b1g…"
          autocomplete="off"
          spellcheck="false"
          onblur={blurKey}
        />
        <span class="field-hint">{ru.brain.folderHint}</span>
      </label>
    {/if}

    {#if preset.needsScope}
      <label class="field-block">
        <span class="field-label">{ru.brain.scope}</span>
        <select class="field select" bind:value={draft.llmScope} onchange={refreshIfStale}>
          {#each GIGACHAT_SCOPES as scope}
            <option value={scope.id}>{scope.label}</option>
          {/each}
        </select>
        <span class="field-hint">{ru.brain.scopeHint}</span>
      </label>
    {/if}

    <div class="models">
      <div class="models__head">
        <span class="field-label">{ru.brain.model}</span>
        {#if models.length > 0 && !manual}
          <button
            type="button"
            class="mini-link"
            disabled={loading || !keyReady}
            onclick={() => loadModels(true)}
          >
            {#if loading}<span class="spin"><Icon icon={LoaderCircle} role="xs" /></span>{:else}<Icon icon={RefreshCw} role="xs" />{/if}
            {ru.brain.refresh}
          </button>
        {/if}
      </div>

      {#if manual}
        <input
          class="field mono"
          bind:value={draft.llmCloudModel}
          placeholder={preset.defaultModel || "имя модели"}
          autocomplete="off"
          spellcheck="false"
        />
      {:else if models.length > 0}
        <div class="picker">
          <div class="picker__current">
            <span class="picker__current-label">{ru.brain.currentModel}</span>
            <span class="picker__current-name mono">{draft.llmCloudModel || "—"}</span>
            <Icon icon={Check} role="sm" strokeWidth={2.4} />
          </div>

          {#if models.length > 6}
            <input
              class="field picker__search"
              bind:value={query}
              placeholder={ru.brain.searchModel}
              autocomplete="off"
              spellcheck="false"
            />
          {/if}

          <div class="picker__list" role="listbox" aria-label={ru.brain.model}>
            {#each visibleModels as model}
              <button
                type="button"
                class="picker__item"
                class:selected={draft.llmCloudModel === model}
                role="option"
                aria-selected={draft.llmCloudModel === model}
                title={model}
                onclick={() => (draft.llmCloudModel = model)}
              >
                <span class="picker__name mono">{model}</span>
                {#if draft.llmCloudModel === model}
                  <Icon icon={Check} role="xs" strokeWidth={2.4} />
                {/if}
              </button>
            {:else}
              <span class="picker__empty">{ru.brain.modelsEmptyQuery}</span>
            {/each}
          </div>
        </div>
      {:else}
        <button
          type="button"
          class="fetch"
          disabled={!canFetch || loading}
          onclick={() => loadModels(true)}
        >
          {#if loading}
            <span class="spin"><Icon icon={LoaderCircle} role="sm" /></span>
            {ru.brain.modelsLoading}
          {:else}
            <Icon icon={RefreshCw} role="sm" />
            {ru.brain.checkKey}
          {/if}
        </button>
      {/if}

      <div class="models__status" class:is-error={!!error} class:is-ok={models.length > 0 && !error}>
        {#if loading}
          {ru.brain.modelsLoading}
        {:else if error}
          {error}
        {:else if models.length > 0}
          {ru.brain.modelsLoaded}
        {:else if !keyReady}
          {ru.brain.keyMissing}
        {:else if preset.needsFolder && !draft.llmFolderId.trim()}
          {ru.brain.folderHint}
        {:else}
          {#if draft.llmCloudModel}Сейчас: <span class="mono">{draft.llmCloudModel}</span>{/if}
        {/if}
      </div>

      <button type="button" class="mini-link manual" onclick={toggleManual}>
        {manual ? ru.brain.modelList : ru.brain.modelManual}
      </button>
    </div>

    <details class="advanced">
      <summary>{ru.brain.baseUrl}</summary>
      <input
        class="field mono"
        bind:value={draft.llmBaseUrl}
        placeholder={preset.baseUrl}
        autocomplete="off"
        spellcheck="false"
      />
    </details>

    {#if !compact}
      <p class="quiet">{ru.brain.cloudNote}</p>
    {/if}
  {/if}
</div>

<style>
  .brain-picker {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  /* Показание «кто отвечает сейчас»: прибор, а не подпись. */
  .live-readout {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    padding: 9px 11px;
    border: 1px solid var(--line);
    border-radius: 10px;
    background: rgba(255, 255, 255, 0.015);
    transition:
      border-color 200ms var(--ease-soft),
      background 200ms var(--ease-soft);
  }

  .live-readout--cloud {
    border-color: var(--signal-line);
    background: var(--signal-soft);
  }

  .live-readout__label {
    color: var(--faint);
    font-size: 10.5px;
    font-weight: 500;
    white-space: nowrap;
  }

  .live-readout__value {
    overflow: hidden;
    color: var(--text-soft);
    font-size: 10.5px;
    text-align: right;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .live-readout__sep {
    margin: 0 0.45em;
    color: var(--faint);
  }

  .live-readout--cloud .live-readout__value {
    color: var(--signal-bright);
  }

  .source {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }

  .source__card {
    position: relative;
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 58px;
    padding: 10px 11px;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: rgba(255, 255, 255, 0.015);
    text-align: left;
    transition:
      border-color 160ms var(--ease-soft),
      background 160ms var(--ease-soft);
  }

  .source__card:hover {
    border-color: var(--line-strong);
    background: rgba(255, 255, 255, 0.03);
  }

  .source__card.selected {
    border-color: var(--signal-line);
    background: var(--signal-soft);
  }

  .source__icon {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    flex: 0 0 30px;
    border: 1px solid var(--line);
    border-radius: 9px;
    color: var(--muted);
    transition:
      color 160ms var(--ease-soft),
      border-color 160ms var(--ease-soft);
  }

  .source__card.selected .source__icon {
    border-color: var(--signal-line);
    color: var(--signal-bright);
  }

  .source__text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .source__title {
    color: var(--text-soft);
    font-size: 12px;
    font-weight: 550;
    line-height: 1.2;
  }

  .source__note {
    overflow: hidden;
    color: var(--faint);
    font-size: 9.5px;
    line-height: 1.3;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .source__check {
    position: absolute;
    top: 8px;
    right: 8px;
    display: grid;
    place-items: center;
    width: 16px;
    height: 16px;
    border-radius: 999px;
    background: var(--signal);
    color: #04101f;
  }

  .block {
    display: flex;
    flex-direction: column;
    gap: 8px;
    animation: rise 240ms var(--ease-out) both;
  }

  .field-block {
    display: block;
  }

  .field-label {
    display: block;
    margin-bottom: 6px;
    color: var(--text-soft);
    font-size: 11px;
    font-weight: 500;
  }

  .field-hint {
    display: block;
    margin-top: 6px;
    color: var(--faint);
    font-size: 9.5px;
    line-height: 1.45;
  }

  .live {
    color: var(--success);
  }

  .select {
    appearance: none;
    padding-right: 30px;
    background-image: linear-gradient(45deg, transparent 50%, var(--muted) 50%),
      linear-gradient(135deg, var(--muted) 50%, transparent 50%);
    background-position:
      calc(100% - 15px) calc(50% + 1px),
      calc(100% - 11px) calc(50% + 1px);
    background-size: 4px 4px, 4px 4px;
    background-repeat: no-repeat;
    cursor: pointer;
  }

  .keyline {
    position: relative;
    display: block;
  }

  .field--key {
    padding-right: 38px;
  }

  .keyline__eye {
    position: absolute;
    top: 50%;
    right: 6px;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 7px;
    color: var(--faint);
    transform: translateY(-50%);
    transition:
      color 140ms var(--ease-soft),
      background 140ms var(--ease-soft);
  }

  .keyline__eye:hover {
    background: rgba(255, 255, 255, 0.05);
    color: var(--text-soft);
  }

  .presets {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    animation: rise 240ms var(--ease-out) both;
  }

  .preset {
    height: 29px;
    padding: 0 11px;
    border: 1px solid var(--line);
    border-radius: 8px;
    color: var(--muted);
    font-size: 11px;
    font-weight: 500;
    transition:
      color 140ms var(--ease-soft),
      border-color 140ms var(--ease-soft),
      background 140ms var(--ease-soft);
  }

  .preset:hover {
    border-color: var(--line-strong);
    color: var(--text-soft);
  }

  .preset.selected {
    border-color: var(--signal-line);
    background: var(--signal-soft);
    color: var(--signal-bright);
  }

  .picker {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .picker__current {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    border: 1px solid var(--signal-line);
    border-radius: 9px;
    background: var(--signal-soft);
    color: var(--signal-bright);
    font-size: 10.5px;
  }

  .picker__current-label {
    flex: 0 0 auto;
    color: var(--faint);
    font-family: var(--font-mono);
    font-size: 8.5px;
    letter-spacing: 0.12em;
    text-transform: uppercase;
  }

  .picker__current-name {
    overflow: hidden;
    flex: 1;
    color: var(--text);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .picker__search {
    min-height: 32px;
    font-size: 11.5px;
  }

  .picker__list {
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-height: 168px;
    padding: 4px;
    overflow-y: auto;
    overscroll-behavior: contain;
    border: 1px solid var(--line);
    border-radius: 9px;
    background: rgba(0, 0, 0, 0.16);
    scrollbar-width: thin;
  }

  .picker__item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-height: 28px;
    padding: 0 8px;
    border-radius: 6px;
    color: var(--text-soft);
    font-size: 11.5px;
    text-align: left;
    transition:
      background 120ms var(--ease-soft),
      color 120ms var(--ease-soft);
  }

  .picker__item:hover {
    background: rgba(77, 141, 255, 0.09);
    color: var(--text);
  }

  .picker__item.selected {
    background: var(--signal-soft);
    color: var(--signal-bright);
  }

  .picker__name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .picker__empty {
    padding: 8px;
    color: var(--faint);
    font-size: 10.5px;
    text-align: center;
  }

  .models {
    display: flex;
    flex-direction: column;
    gap: 6px;
    animation: rise 240ms var(--ease-out) both;
  }

  .models__head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
  }

  .models__head .field-label {
    margin-bottom: 0;
  }

  .mini-link {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--faint);
    font-size: 9.5px;
    transition: color 140ms var(--ease-soft);
  }

  .mini-link:hover {
    color: var(--signal-bright);
  }

  .spin {
    display: grid;
    place-items: center;
  }

  .manual {
    align-self: flex-start;
  }

  .fetch {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    min-height: 36px;
    padding: 0 12px;
    border: 1px dashed var(--line-strong);
    border-radius: 10px;
    color: var(--text-soft);
    font-size: 11px;
    transition:
      border-color 160ms var(--ease-soft),
      color 160ms var(--ease-soft),
      background 160ms var(--ease-soft);
  }

  .fetch:hover:not(:disabled) {
    border-color: var(--signal-line);
    background: var(--signal-soft);
    color: var(--text);
  }

  .models__status {
    min-height: 13px;
    color: var(--faint);
    font-size: 9.5px;
    line-height: 1.4;
  }

  .models__status.is-ok {
    color: var(--success);
  }

  .models__status.is-error {
    color: var(--coral);
  }

  .empty-inline {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 11px;
    border: 1px dashed var(--line-strong);
    border-radius: 10px;
    color: var(--faint);
    font-size: 10.5px;
    line-height: 1.4;
  }

  .link {
    flex: 0 0 auto;
    color: var(--signal-bright);
    font-size: 10px;
    text-decoration: underline;
    text-underline-offset: 3px;
  }

  .quiet {
    margin: 0;
    color: var(--faint);
    font-size: 9.5px;
    line-height: 1.45;
  }

  .advanced {
    border-top: 1px solid var(--line);
    padding-top: 10px;
  }

  .advanced summary {
    color: var(--faint);
    font-size: 9.5px;
    cursor: pointer;
    list-style: none;
    transition: color 140ms var(--ease-soft);
  }

  .advanced summary::-webkit-details-marker {
    display: none;
  }

  .advanced summary::before {
    content: "+";
    display: inline-block;
    width: 14px;
    font-family: var(--font-mono);
    color: var(--faint);
  }

  .advanced[open] summary::before {
    content: "−";
  }

  .advanced summary:hover {
    color: var(--text-soft);
  }

  .advanced .field {
    margin-top: 8px;
  }

  .compact .source__card {
    min-height: 52px;
    padding: 8px 10px;
  }

  .compact .source__note {
    display: none;
  }

  @media (max-width: 460px) {
    .source {
      grid-template-columns: 1fr;
    }

    .source__note {
      white-space: normal;
    }
  }
</style>
