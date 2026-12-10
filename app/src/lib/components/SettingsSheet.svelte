<script lang="ts">
  import {
    AudioLines,
    Check,
    Cpu,
    EyeOff,
    FolderOpen,
    Monitor,
    PictureInPicture2,
    Plug,
    Power,
    RefreshCw,
    RotateCcw,
    UserRound,
    X,
  } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { ui } from "$lib/api/store.svelte";
  import { windowControls } from "$lib/api";
  import { ru } from "$lib/i18n/ru";
  import { cloudPreset } from "$lib/api/cloud";
  import { defaultSettings } from "$lib/api/defaults";
  import BrainPicker from "$lib/components/BrainPicker.svelte";
  import type { Settings, SettingsGroup, TelegramChat } from "$lib/api/types";
  import { DUR, motionOut, reveal } from "$lib/ui/motion";

  const groups: Array<{
    id: SettingsGroup;
    label: string;
    icon: typeof UserRound;
  }> = [
    { id: "general", label: ru.settings.general, icon: UserRound },
    { id: "voice", label: ru.settings.voice, icon: AudioLines },
    { id: "brain", label: ru.settings.brain, icon: Cpu },
    { id: "integrations", label: ru.settings.integrations, icon: Plug },
    { id: "system", label: ru.settings.system, icon: Monitor },
  ];

  // Значения по умолчанию — основа: ядро может быть старше приложения
  // и не знать новых полей.
  let draft = $state<Settings>({ ...defaultSettings, ...ui.settings });
  let group = $state<SettingsGroup>("general");
  let quitConfirm = $state(false);
  let quitTimer: ReturnType<typeof setTimeout> | null = null;

  let dirty = $derived(JSON.stringify(draft) !== JSON.stringify(ui.settings));

  /** Чат, которого ещё нет в списке: ID вводится руками. */
  let manualChatId = $state("");

  /** Разобрать список ID из строки через запятую. */
  function parseIds(raw?: string): number[] {
    return (raw ?? "")
      .split(",")
      .map((part) => Number(part.trim()))
      .filter((id) => Number.isFinite(id) && id !== 0);
  }

  /** Чаты, которые писали боту, плюс вписанные руками. */
  let chatRows = $derived.by<TelegramChat[]>(() => {
    const rows = new Map<number, TelegramChat>();
    for (const chat of ui.telegramChats) rows.set(chat.chatId, { ...chat });
    for (const id of parseIds(draft.telegramChats)) {
      if (!rows.has(id)) {
        rows.set(id, {
          name: "",
          username: null,
          chatId: id,
          allowed: true,
          blocked: false,
          isChannel: false,
          lastSeen: 0,
        });
      }
    }
    for (const id of parseIds(draft.telegramBlockedChats)) {
      if (!rows.has(id)) {
        rows.set(id, {
          name: "",
          username: null,
          chatId: id,
          allowed: false,
          blocked: true,
          isChannel: false,
          lastSeen: 0,
        });
      }
    }
    return [...rows.values()].sort(
      (a, b) => b.lastSeen - a.lastSeen || a.chatId - b.chatId,
    );
  });

  /** Положение чата: отвечать, не видеть или не выбран. */
  function chatMode(chatId: number): "allowed" | "blocked" | "none" {
    if (parseIds(draft.telegramBlockedChats).includes(chatId)) return "blocked";
    if (parseIds(draft.telegramChats).includes(chatId)) return "allowed";
    return "none";
  }

  /** Перевести чат в другой список: разрешённые и запрещённые не пересекаются. */
  function setChatMode(chatId: number, next: "allowed" | "blocked") {
    const allowed = new Set(parseIds(draft.telegramChats));
    const blocked = new Set(parseIds(draft.telegramBlockedChats));
    if (next === "allowed") {
      allowed.add(chatId);
      blocked.delete(chatId);
    } else {
      blocked.add(chatId);
      allowed.delete(chatId);
    }
    draft.telegramChats = [...allowed].join(", ");
    draft.telegramBlockedChats = [...blocked].join(", ");
  }

  function addManualChat() {
    const id = Number(manualChatId.trim());
    if (!Number.isFinite(id) || id === 0) return;
    const allowed = new Set(parseIds(draft.telegramChats));
    allowed.add(id);
    draft.telegramChats = [...allowed].join(", ");
    manualChatId = "";
  }

  $effect(() => {
    // Список чатов нужен только на вкладке интеграций.
    if (group === "integrations") void ui.reloadTelegramChats();
  });
  let cloudIssue = $derived.by(() => {
    if (draft.llmSource !== "cloud") return "";
    const preset = cloudPreset(draft.llmPreset);
    if (!draft.llmApiKey.trim()) return "Укажи ключ провайдера";
    if (!draft.llmCloudModel.trim()) return "Выбери модель провайдера";
    if (preset.needsFolder && !draft.llmFolderId.trim()) {
      return "Укажи каталог (folder id) для Yandex GPT";
    }
    return "";
  });
  let identityIssue = $derived(
    !draft.assistantName.trim() || !draft.wakeWord.trim(),
  );
  let invalid = $derived(identityIssue || !!cloudIssue);
  let invalidHint = $derived.by(() => {
    if (identityIssue) return "Заполни имя и фразу активации";
    if (cloudIssue) return cloudIssue;
    return "";
  });

  $effect(() => {
    if (!ui.settingsOpen) return;
    draft = { ...defaultSettings, ...ui.settings };
    group = ui.settingsGroup;
  });

  function close() {
    ui.closeSettings();
    quitConfirm = false;
  }

  function backdrop(event: MouseEvent) {
    if (event.target === event.currentTarget) close();
  }

  function reset() {
    draft = { ...ui.settings };
  }

  async function save() {
    if (invalid || !dirty) return;
    const saved = await ui.saveSettings({ ...draft });
    // Ядро нормализует поля (пресет, раздельные модели) — форма должна
    // показать именно то, что записано, а не собственную копию.
    if (saved) draft = { ...ui.settings };
  }

  function percent(value: number, min: number, max: number): string {
    return `${Math.round(((value - min) / (max - min)) * 100)}%`;
  }

  function askQuit() {
    if (quitConfirm) {
      void ui.quit();
      return;
    }
    quitConfirm = true;
    if (quitTimer) clearTimeout(quitTimer);
    quitTimer = setTimeout(() => {
      quitConfirm = false;
    }, 4000);
  }

  function platformLabel(): string {
    if (!ui.info.platform) return "—";
    if (ui.info.platform === "macos") return "macOS";
    if (ui.info.platform === "windows") return "Windows";
    if (ui.info.platform === "linux") return "Linux";
    return ui.info.platform;
  }

  function mini() {
    close();
    void ui.toggleMini(true);
  }

  function hide() {
    close();
    void windowControls.hide();
  }
</script>

{#if ui.settingsOpen}
  <div
    class="overlay settings-overlay"
    role="presentation"
    onmousedown={backdrop}
    use:reveal={{ y: 0, duration: DUR.base }}
    out:motionOut={{ y: 0, duration: DUR.quick }}
  >
    <div
      class="sheet"
      role="dialog"
      aria-modal="true"
      aria-labelledby="settings-title"
      use:reveal={{ x: 28, duration: DUR.sheet }}
      out:motionOut={{ x: 28, duration: DUR.quick }}
    >
      <header class="sheet__head">
        <div>
          <span class="eyebrow">КОНФИГУРАЦИЯ</span>
          <h2 class="sheet__title" id="settings-title">{ru.settings.title}</h2>
          <p class="sheet__sub">{ru.settings.subtitle}</p>
        </div>
        <button class="sheet__close" aria-label={ru.common.close} onclick={close}>
          <Icon icon={X} role="sm" />
        </button>
      </header>

      <div class="sheet__tabs" role="tablist" aria-label={ru.settings.title}>
        {#each groups as item}
          {@const Glyph = item.icon}
          <button
            class="sheet__tab"
            class:active={group === item.id}
            role="tab"
            aria-selected={group === item.id}
            onclick={() => (group = item.id)}
          >
            <Icon icon={Glyph} role="xs" />
            {item.label}
          </button>
        {/each}
      </div>

      <div class="sheet__body">
        {#if group === "general"}
          <section class="section">
            <span class="section__title">Идентичность</span>

            <label class="field-block">
              <span class="field-label">{ru.settings.name}</span>
              <input
                class="field"
                bind:value={draft.assistantName}
                maxlength="32"
                autocomplete="off"
                spellcheck="false"
              />
              <span class="field-hint">{ru.settings.nameHint}</span>
            </label>

            <label class="field-block">
              <span class="field-label">{ru.settings.wake}</span>
              <input
                class="field"
                bind:value={draft.wakeWord}
                maxlength="48"
                autocomplete="off"
                spellcheck="false"
              />
              <span class="field-hint">{ru.settings.wakeHint}</span>
            </label>

            <p class="note">{ru.settings.restartNote}</p>
          </section>

          <section class="section">
            <span class="section__title">Окно</span>

            <div class="row row--action">
              <div class="row__text">
                <span class="row__label">{ru.settings.mini}</span>
                <span class="row__hint">Компактное окно 240 × 240</span>
              </div>
              <button class="btn btn--small" onclick={mini}>
                <Icon icon={PictureInPicture2} role="xs" />
                Включить
              </button>
            </div>

            <div class="row row--action">
              <div class="row__text">
                <span class="row__label">{ru.settings.hide}</span>
                <span class="row__hint">⌥Space возвращает окно</span>
              </div>
              <button class="btn btn--small" onclick={hide}>
                <Icon icon={EyeOff} role="xs" />
                {ru.settings.hide}
              </button>
            </div>

            <div class="row row--action">
              <div class="row__text">
                <span class="row__label">Завершение</span>
                <span class="row__hint">Останавливает движок и закрывает окно</span>
              </div>
              <button class="btn btn--danger btn--small" onclick={askQuit}>
                <Icon icon={Power} role="xs" />
                {quitConfirm ? "Завершить?" : ru.settings.quit}
              </button>
            </div>
          </section>
        {/if}

        {#if group === "voice"}
          <section class="section">
            <span class="section__title">Синтез</span>

            <div class="row">
              <div class="row__text">
                <span class="row__label">{ru.settings.speak}</span>
                <span class="row__hint">{ru.settings.speakHint}</span>
              </div>
              <button
                class="toggle"
                role="switch"
                aria-checked={draft.ttsSpeakAnswers}
                aria-label={ru.settings.speak}
                onclick={() => (draft.ttsSpeakAnswers = !draft.ttsSpeakAnswers)}
              ></button>
            </div>

            <div class="slider-row">
              <div class="row__text">
                <span class="row__label">{ru.settings.speed}</span>
              </div>
              <div class="slider-line">
                <input
                  class="slider"
                  type="range"
                  min="0.5"
                  max="1.5"
                  step="0.05"
                  bind:value={draft.ttsSpeed}
                  style={`--fill:${percent(draft.ttsSpeed, 0.5, 1.5)}`}
                  aria-label={ru.settings.speed}
                />
                <span class="slider-value mono">{draft.ttsSpeed.toFixed(2)}×</span>
              </div>
            </div>
          </section>

          <section class="section">
            <span class="section__title">Микрофон</span>
            <div class="diag diag--micro">
              <div class="diag__row">
                <span>Микрофон</span>
                <span class="diag__value" class:ok={ui.status.micGranted}>
                  <span class="diag__dot"></span>
                  {ui.status.micGranted ? "Доступен" : "Нет доступа"}
                </span>
              </div>
              <div class="diag__row">
                <span>{ru.settings.pushToTalk}</span>
                <span class="diag__value" class:ok={ui.status.pushToTalk}>
                  <span class="diag__dot"></span>
                  {ui.status.pushToTalk ? ru.settings.available : ru.settings.unavailable}
                </span>
              </div>
            </div>
          </section>
        {/if}

        {#if group === "brain"}
          <section class="section">
            <span class="section__title">{ru.brain.source}</span>
            <BrainPicker draft={draft} />
          </section>

          <section class="section">
            <span class="section__title">Разрешения</span>
            <div class="row">
              <div class="row__text">
                <span class="row__label">{ru.settings.shell}</span>
                <span class="row__hint">{ru.settings.shellHint}</span>
              </div>
              <button
                class="toggle"
                role="switch"
                aria-checked={draft.allowShell}
                aria-label={ru.settings.shell}
                onclick={() => (draft.allowShell = !draft.allowShell)}
              ></button>
            </div>
          </section>
        {/if}

        {#if group === "integrations"}
          <section class="section">
            <span class="section__title">Погода</span>
            <label class="field-block">
              <span class="field-label">{ru.settings.weather}</span>
              <input
                class="field"
                bind:value={draft.weatherCity}
                autocomplete="off"
                placeholder="Москва"
              />
            </label>
          </section>

          <section class="section">
            <span class="section__title">{ru.settings.telegram}</span>
            <label class="field-block">
              <span class="field-label">{ru.settings.telegramToken}</span>
              <input
                class="field"
                type="password"
                bind:value={draft.telegramToken}
                autocomplete="off"
                placeholder="123456:ABC…"
              />
              <span class="field-hint">{ru.settings.telegramTokenHint}</span>
            </label>

            <div class="row">
              <div class="row__text">
                <span class="row__label">{ru.settings.telegramExecute}</span>
              </div>
              <button
                class="toggle"
                role="switch"
                aria-checked={draft.telegramExecute}
                aria-label={ru.settings.telegramExecute}
                onclick={() => (draft.telegramExecute = !draft.telegramExecute)}
              ></button>
            </div>

            <div class="tg">
              <header class="tg__head">
                <span class="eyebrow">{ru.settings.telegramChatsList}</span>
                <button class="btn btn--small" onclick={() => ui.reloadTelegramChats()}>
                  <Icon icon={RefreshCw} role="xs" />
                  {ru.settings.telegramRefresh}
                </button>
              </header>

              {#if chatRows.length === 0}
                <p class="tg__empty">{ru.settings.telegramChatsEmpty}</p>
                <span class="field-hint">{ru.settings.telegramChatsEmptyHint}</span>
              {:else}
                <div class="tg__list">
                  {#each chatRows as chat (chat.chatId)}
                    {@const mode = chatMode(chat.chatId)}
                    <article
                      class="tg-chat"
                      class:tg-chat--allowed={mode === "allowed"}
                      class:tg-chat--blocked={mode === "blocked"}
                    >
                      <div class="tg-chat__text">
                        <span class="tg-chat__name">{chat.name || `Чат ${chat.chatId}`}</span>
                        {#if chat.isChannel}
                          <span class="tg-chat__badge">{ru.settings.telegramChannelBadge}</span>
                        {/if}
                        <span class="tg-chat__meta mono">
                          {chat.username ? `@${chat.username}` : `#${chat.chatId}`}
                        </span>
                      </div>
                      <div class="tg-chat__choice">
                        <button
                          class="tg-pick"
                          class:tg-pick--on={mode === "allowed"}
                          aria-pressed={mode === "allowed"}
                          onclick={() => setChatMode(chat.chatId, "allowed")}
                        >
                          {ru.settings.telegramAllowed}
                        </button>
                        <button
                          class="tg-pick"
                          class:tg-pick--off={mode === "blocked"}
                          aria-pressed={mode === "blocked"}
                          onclick={() => setChatMode(chat.chatId, "blocked")}
                        >
                          {ru.settings.telegramBlocked}
                        </button>
                      </div>
                    </article>
                  {/each}
                </div>
              {/if}

              <label class="field-block">
                <span class="field-label">{ru.settings.telegramAddTitle}</span>
                <div class="tg__add">
                  <input
                    class="field"
                    bind:value={manualChatId}
                    inputmode="numeric"
                    placeholder="-1001234567890"
                  />
                  <button class="btn btn--small" onclick={addManualChat}>
                    {ru.settings.telegramAdd}
                  </button>
                </div>
                <span class="field-hint">{ru.settings.telegramAddHint}</span>
              </label>
            </div>
          </section>
        {/if}

        {#if group === "system"}
          <section class="section">
            <span class="section__title">Диагностика</span>
            <div class="diag">
              <div class="diag__row">
                <span>{ru.settings.renderer}</span>
                <span class="diag__value">
                  {ui.rendererLabel}{ui.fps > 0 ? ` · ${ui.fps} FPS` : ""}
                </span>
              </div>
              <div class="diag__row">
                <span>{ru.settings.engine}</span>
                <span class="diag__value" class:ok={ui.status.engineRunning}>
                  <span class="diag__dot"></span>
                  {ui.status.engineRunning ? "Работает" : "Не подключён"}
                </span>
              </div>
              <div class="diag__row">
                <span>{ru.settings.pushToTalk}</span>
                <span class="diag__value" class:ok={ui.status.pushToTalk}>
                  <span class="diag__dot"></span>
                  {ui.status.pushToTalk ? ru.settings.available : ru.settings.unavailable}
                </span>
              </div>
              <div class="diag__row">
                <span>{ru.settings.version}</span>
                <span class="diag__value mono">{ui.info.version || "—"}</span>
              </div>
              <div class="diag__row">
                <span>{ru.settings.platform}</span>
                <span class="diag__value mono">{platformLabel()}</span>
              </div>
              <div class="diag__row">
                <span>Данные</span>
                <span class="diag__value mono diag__path" title={ui.status.cwd}>{ui.status.cwd || "—"}</span>
              </div>
            </div>

            {#if ui.reducedMotion}
              <p class="note note--info">{ru.settings.reducedMotion}</p>
            {/if}
          </section>

          <section class="section">
            <span class="section__title">Обслуживание</span>
            <div class="row row--action">
              <div class="row__text">
                <span class="row__label">Папка моделей</span>
                <span class="row__hint">Открыть в Finder / Проводнике</span>
              </div>
              <button class="btn btn--small" onclick={() => ui.openModelsDir()}>
                <Icon icon={FolderOpen} role="xs" />
                Открыть
              </button>
            </div>
          </section>
        {/if}
      </div>

      <footer class="sheet__foot">
        <span class="foot-hint" class:foot-hint--warn={invalid}>
          {invalid ? invalidHint : dirty ? "Есть несохранённые изменения" : "Все изменения сохранены"}
        </span>
        <div class="foot-actions">
          <button class="btn btn--icon" aria-label="Сбросить" title="Сбросить" disabled={!dirty} onclick={reset}>
            <Icon icon={RotateCcw} role="sm" />
          </button>
          <button class="btn btn--primary btn--save" disabled={!dirty || invalid} onclick={save}>
            <Icon icon={Check} role="sm" strokeWidth={2} />
            {dirty ? ru.settings.save : ru.settings.saved}
          </button>
        </div>
      </footer>
    </div>
  </div>
{/if}

<style>
  .settings-overlay {
    justify-content: flex-end;
  }

  .sheet__sub {
    margin: 4px 0 0;
    color: var(--faint);
    font-size: 10.5px;
  }

  .sheet__tab {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .section {
    padding-bottom: 18px;
  }

  .section + .section {
    padding-top: 16px;
    border-top: 1px solid var(--border);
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
    margin-bottom: 13px;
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
    margin-top: 5px;
    color: var(--faint);
    font-size: 9.5px;
    line-height: 1.4;
  }

  .row {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 16px;
    padding: 9px 0;
  }

  .row--action {
    align-items: center;
  }

  .row__text {
    min-width: 0;
  }

  .row__label {
    display: block;
    color: var(--text-soft);
    font-size: 11.5px;
    font-weight: 500;
    line-height: 1.35;
  }

  .row__hint {
    display: block;
    margin-top: 2px;
    color: var(--faint);
    font-size: 9.5px;
    line-height: 1.4;
  }

  .toggle {
    margin-top: 1px;
  }

  .slider-row {
    padding: 10px 0;
  }

  .slider-line {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 8px;
  }

  .slider-value {
    flex: 0 0 42px;
    color: var(--signal-bright);
    font-size: 9.5px;
    text-align: right;
  }

  .note {
    margin: 10px 0 0;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.018);
    color: var(--faint);
    font-size: 9.5px;
    line-height: 1.45;
  }

  .note--info {
    border-color: rgba(34, 211, 238, 0.16);
    background: rgba(34, 211, 238, 0.04);
    color: var(--muted);
  }

  .diag {
    border: 1px solid var(--border);
    border-radius: 11px;
    background: rgba(5, 4, 9, 0.28);
    overflow: hidden;
  }

  .diag--micro {
    margin-top: 8px;
  }

  .diag__row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    min-height: 34px;
    padding: 0 11px;
    border-bottom: 1px solid var(--border);
    color: var(--muted);
    font-size: 10px;
  }

  .diag__row:last-child {
    border-bottom: 0;
  }

  .diag__value {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    color: var(--text-soft);
    font-size: 9.5px;
    text-align: right;
  }

  .diag__value.ok {
    color: var(--success);
  }

  .diag__dot {
    width: 4px;
    height: 4px;
    border-radius: 999px;
    background: currentColor;
  }

  .diag__path {
    max-width: 210px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--faint);
  }

  .btn--small {
    min-height: 28px;
    padding: 0 9px;
    font-size: 10px;
  }

  .btn--icon {
    width: 32px;
    min-width: 32px;
    min-height: 32px;
    padding: 0;
  }

  .btn--save {
    min-height: 34px;
    padding: 0 13px;
    font-size: 11px;
  }

  .sheet__foot {
    gap: 10px;
  }

  .foot-hint {
    color: var(--faint);
    font-size: 9.5px;
    line-height: 1.3;
  }

  .foot-hint--warn {
    color: var(--warning);
  }

  .foot-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 0 0 auto;
  }

  .tg {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 2px;
  }

  .tg__head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .tg__list {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .tg__empty {
    margin: 0;
    color: var(--faint);
    font-size: 11.5px;
  }

  .tg__add {
    display: flex;
    gap: 6px;
  }

  .tg__add .field {
    flex: 1;
    min-width: 0;
  }

  .tg-chat {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: 9px;
    background: rgba(255, 255, 255, 0.02);
  }

  .tg-chat--allowed {
    border-color: var(--signal-line);
  }

  .tg-chat--blocked {
    opacity: 0.55;
  }

  .tg-chat__text {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .tg-chat__name {
    color: var(--text-soft);
    font-size: 12px;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tg-chat__badge {
    align-self: flex-start;
    padding: 1px 6px;
    border: 1px solid var(--border);
    border-radius: 4px;
    color: var(--faint);
    font-size: 9px;
    letter-spacing: 0.08em;
    line-height: 1.5;
    text-transform: uppercase;
  }

  .tg-chat__meta {
    color: var(--faint);
    font-size: 9.5px;
  }

  .tg-chat__choice {
    display: flex;
    flex: 0 0 auto;
    gap: 4px;
  }

  .tg-pick {
    padding: 4px 9px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: transparent;
    color: var(--faint);
    font-size: 10px;
    line-height: 1.3;
    transition:
      color 130ms var(--ease-soft),
      border-color 130ms var(--ease-soft),
      background 130ms var(--ease-soft);
  }

  .tg-pick:hover {
    color: var(--text);
  }

  .tg-pick--on {
    border-color: var(--signal-line);
    background: var(--signal-soft);
    color: var(--signal-bright);
  }

  .tg-pick--off {
    border-color: rgba(255, 107, 122, 0.34);
    background: rgba(255, 107, 122, 0.12);
    color: var(--danger);
  }

  @media (max-width: 520px) {
    .settings-overlay {
      background: rgba(4, 3, 8, 0.72);
    }

    .sheet {
      width: 100%;
      border-left: 0;
    }
  }
</style>
