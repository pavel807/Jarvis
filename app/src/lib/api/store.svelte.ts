import {
  api,
  isTauri,
  subscribeActivity,
  subscribeEngineEvents,
  subscribeEngineStream,
  subscribeUiEvents,
  type UiEventName,
} from "./index";
import { defaultInfo, defaultSettings, defaultStatus } from "./defaults";
import type {
  ActivityEntry,
  ActivityKind,
  AppInfo,
  AppStatus,
  AssistantState,
  AudioSource,
  ChoiceRequest,
  ModelCard,
  ModelRole,
  Settings,
  SettingsGroup,
  Task,
  TelegramChat,
  Timer,
  Toast,
  View,
} from "./types";
import { ru } from "../i18n/ru";

const STORAGE_ONBOARDED = "jarvis.onboarded.v1";
const MAX_ACTIVITY = 200;

function readJSON<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return fallback;
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

function writeJSON(key: string, value: unknown): void {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* хранилище может быть недоступно */
  }
}

function normalizeState(raw: string): AssistantState | null {
  switch (raw) {
    case "idle":
    case "listening":
    case "thinking":
    case "speaking":
    case "paused":
    case "error":
      return raw;
    // Ядро в покое слушает фразу активации — это «готов», а не «слушаю».
    // Раньше "wake_word" попадал в "listening", и прибор постоянно показывал
    // «Слушаю» вместе с кнопкой остановки, которая ничего не делала.
    case "wake_word":
      return "idle";
    case "recognizing":
    case "recording":
      return "listening";
    case "generating":
    case "routing":
      return "thinking";
    case "tts":
      return "speaking";
    default:
      return null;
  }
}

function uid(): string {
  if (typeof crypto !== "undefined" && "randomUUID" in crypto) {
    return crypto.randomUUID();
  }
  return `${Date.now()}-${Math.random().toString(16).slice(2)}`;
}

class JarvisStore {
  info = $state<AppInfo>(defaultInfo);
  status = $state<AppStatus>(structuredClone(defaultStatus));
  settings = $state<Settings>(structuredClone(defaultSettings));

  state = $state<AssistantState>("idle");
  view = $state<View>("home");
  wide = $state(false);
  mini = $state(false);
  booted = $state(false);
  /** Приложение открыто не в оболочке: ядро недоступно, показываем честный экран. */
  offlineShell = $state(false);

  reply = $state("");
  streaming = $state("");
  transcript = $state("");
  action = $state("");
  activity = $state<ActivityEntry[]>([]);
  models = $state<ModelCard[]>([]);
  /** Чаты, которые писали боту: список для выбора в настройках. */
  telegramChats = $state<TelegramChat[]>([]);
  tasks = $state<Task[]>([]);
  timers = $state<Timer[]>([]);
  choice = $state<ChoiceRequest | null>(null);
  toasts = $state<Toast[]>([]);

  settingsOpen = $state(false);
  settingsGroup = $state<SettingsGroup>("general");
  utilsOpen = $state(false);
  utilsTab = $state<"timers" | "tasks">("timers");
  paletteOpen = $state(false);
  answerOpen = $state(false);

  onboarding = $state(false);
  onboardingStep = $state(1);

  renderer = $state<"webgpu" | "canvas2d" | "unknown">("unknown");
  fps = $state(0);
  reducedMotion = $state(false);
  levelRing = $state(0);
  introNonce = $state(0);
  holdActive = $state(false);

  private audioTarget = 0;
  private audioSource: AudioSource = "mic";
  private audioListeners = new Set<(level: number, source: AudioSource) => void>();
  private unsubEngine: (() => void) | null = null;
  private unsubStream: (() => void) | null = null;
  private unsubUi: (() => void) | null = null;
  private unsubActivity: (() => void) | null = null;
  private tickHandle: ReturnType<typeof setInterval> | null = null;
  private statusTimer: ReturnType<typeof setInterval> | null = null;
  private lastRingAt = 0;
  private firedToasts = new Set<number>();
  private initialized = false;

  get stateMeta() {
    return ru.states[this.state];
  }

  get speechText(): string {
    return this.streaming || this.reply;
  }

  get displayText(): string {
    if (this.streaming) return this.streaming;
    if (this.state === "listening" && this.transcript) return this.transcript;
    return this.reply;
  }

  get hasSpeech(): boolean {
    return this.displayText.length > 0;
  }

  get runningTasks(): number {
    return this.tasks.filter((task) => !task.done).length;
  }

  get activeTimers(): number {
    return this.timers.filter((timer) => timer.remainingSecs > 0).length;
  }

  get rendererLabel(): string {
    if (this.renderer === "webgpu") return "WebGPU";
    if (this.renderer === "canvas2d") return "Canvas 2D";
    return "—";
  }

  /** Что сейчас с мозгом: ядро отдаёт сырой статус, мы говорим по-человечески. */
  get brainLabel(): string {
    const status = String(this.status.llmStatus ?? "offline");
    switch (status) {
      case "ready":
        return ru.brain.ready;
      case "loading":
        return ru.brain.loading;
      case "missing":
        return ru.brain.missing;
      case "failed":
        return ru.brain.failed;
      default:
        return ru.brain.offline;
    }
  }

  /** Название модели, которая реально отвечает. */
  get brainModel(): string {
    return this.status.llmModel || this.settings.llmModel || "—";
  }

  get engineLabel(): string {
    if (!this.status.engineRunning) return ru.brain.engineOff;
    return this.status.paused ? ru.brain.enginePaused : ru.brain.engineOn;
  }

  async init(): Promise<void> {
    if (this.initialized) return;
    this.initialized = true;

    this.reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    window.matchMedia("(prefers-reduced-motion: reduce)").addEventListener("change", (event) => {
      this.reducedMotion = event.matches;
    });
    this.updateWide();
    window.addEventListener("resize", this.updateWide);

    // Без оболочки Tauri ядро недоступно: дальше идти незачем.
    if (!isTauri) {
      this.offlineShell = true;
      this.booted = true;
      return;
    }

    this.startTimerTick();

    const [info, status, settings, models, tasks, timers, activity] = await Promise.allSettled([
      api.info(),
      api.status(),
      api.settings(),
      api.models(),
      api.tasks(),
      api.timers(),
      api.activity(),
    ]);

    if (info.status === "fulfilled" && info.value) this.info = info.value;
    if (status.status === "fulfilled" && status.value) this.status = status.value;
    // Значения по умолчанию — основа: ядро может быть старше приложения
    // и не знать новых полей. Тогда настройка остаётся рабочей.
    if (settings.status === "fulfilled" && settings.value) {
      this.settings = { ...defaultSettings, ...settings.value };
    }
    if (models.status === "fulfilled") this.models = models.value ?? [];
    if (tasks.status === "fulfilled") this.tasks = tasks.value ?? [];
    if (timers.status === "fulfilled") {
      this.timers = (timers.value ?? []).map((timer) => ({
        ...timer,
        totalSecs: timer.totalSecs ?? timer.remainingSecs,
      }));
    }
    if (activity.status === "fulfilled") {
      this.activity = (activity.value ?? []).slice(0, MAX_ACTIVITY);
    }

    this.onboarding = !localStorage.getItem(STORAGE_ONBOARDED);
    this.state = this.status.paused ? "paused" : "idle";

    // RAW IPC: свой канал на компонент вместо общей шины. События идут
    // по одному каналу, а не рассылаются всем слушателям сразу.
    //
    // Общая шина остаётся запасным путём: если канал по какой-то причине
    // не поднялся, события не пропадают — они приходят по-старому.
    let streamReady = false;
    try {
      this.unsubStream = await subscribeEngineStream((event) => this.handleEvent(event));
      streamReady = true;
    } catch {
      this.unsubStream = null;
    }
    if (!streamReady) {
      this.unsubEngine = await subscribeEngineEvents((event) => this.handleEvent(event));
    }
    this.unsubActivity = await subscribeActivity((entry) => this.pushActivity(entry));
    this.unsubUi = await subscribeUiEvents((event) => this.handleUiEvent(event));

    // Показания прибора обновляются сами: движок поднимается, модель
    // грузится, озвучка прогревается — интерфейс должен видеть это без
    // перезапуска.
    this.statusTimer = setInterval(() => void this.refreshStatus(), 2000);

    this.booted = true;
  }

  private updateWide = () => {
    this.wide = window.innerWidth >= 1000;
  };

  /** Снимок статуса ядра: движок, модель, озвучка. */
  async refreshStatus(): Promise<void> {
    if (!isTauri) return;
    try {
      const status = await api.status();
      // Пауза — решение пользователя, и опрос не должен её затирать:
      // ответ, ушедший до паузы, вернулся бы позже и снова включил бы
      // её — кнопка «продолжить» жгла бы паузу вместо снятия.
      this.status = { ...status, paused: this.status.paused };
    } catch {
      /* ядро недоступно — оставляем прошлые показания */
    }
  }

  async reloadModels(): Promise<void> {
    try {
      this.models = await api.models();
    } catch {
      /* ядро может быть недоступно */
    }
  }

  /** Перечитать список чатов Telegram: бот мог узнать новых. */
  async reloadTelegramChats(): Promise<void> {
    try {
      this.telegramChats = await api.telegramChats();
    } catch {
      /* ядро может быть недоступно */
    }
  }

  /** Перечитать настройки: ядро могло изменить их само (например, после
   * загрузки модели оно делает её активной). */
  async refreshSettings(): Promise<void> {
    try {
      this.settings = { ...defaultSettings, ...(await api.settings()) };
    } catch {
      /* ядро может быть недоступно */
    }
  }

  setView(view: View): void {
    this.view = view;
    this.answerOpen = false;
  }

  openSettings(group: SettingsGroup = "general"): void {
    this.settingsGroup = group;
    this.settingsOpen = true;
    this.paletteOpen = false;
  }

  closeSettings(): void {
    this.settingsOpen = false;
  }

  openUtilities(tab: "timers" | "tasks" = "timers"): void {
    this.utilsTab = tab;
    this.utilsOpen = true;
    this.paletteOpen = false;
  }

  closeUtilities(): void {
    this.utilsOpen = false;
  }

  openPalette(): void {
    this.paletteOpen = true;
    this.answerOpen = false;
  }

  closePalette(): void {
    this.paletteOpen = false;
  }

  closeTopLayer(): boolean {
    if (this.paletteOpen) {
      this.paletteOpen = false;
      return true;
    }
    if (this.settingsOpen) {
      this.settingsOpen = false;
      return true;
    }
    if (this.utilsOpen) {
      this.utilsOpen = false;
      return true;
    }
    if (this.answerOpen) {
      this.answerOpen = false;
      return true;
    }
    return false;
  }

  async toggleMini(next = !this.mini): Promise<void> {
    this.mini = next;
    try {
      await api.setMiniMode(next);
    } catch {
      /* в браузере окно не меняется */
    }
    if (!next) this.updateWide();
  }

  async togglePause(): Promise<void> {
    const next = !this.status.paused;
    try {
      await api.setPaused(next);
      this.status.paused = next;
      this.state = next ? "paused" : "idle";
      this.transcript = "";
    } catch {
      this.toast("error", ru.toasts.engineError);
    }
  }

  async stopSpeech(): Promise<void> {
    try {
      await api.stopSpeech();
      this.state = "idle";
    } catch {
      this.toast("error", ru.toasts.engineError);
    }
  }

  /**
   * Остановить прослушивание.
   *
   * Кнопка «стоп» одна, а случая два:
   *  - идёт запись по удержанию — останавливаем её, сказанное уходит
   *    в распознавание;
   *  - ядро слушает само (по фразе активации) — прослушивание
   *    останавливается паузой, буфер записи выбрасывается.
   */
  async stopListening(): Promise<void> {
    if (this.holdActive) {
      this.holdActive = false;
      try {
        await api.pttStop();
      } catch (error: unknown) {
        const detail = error instanceof Error ? error.message : "";
        this.toast("error", ru.toasts.engineError, detail);
      }
      return;
    }
    try {
      await api.setPaused(true);
      this.status.paused = true;
      this.state = "paused";
      this.transcript = "";
    } catch {
      this.toast("error", ru.toasts.engineError);
    }
  }

  micClick(): void {
    if (this.state === "speaking") {
      void this.stopSpeech();
    } else if (this.state === "listening") {
      void this.stopListening();
    } else if (this.state === "paused") {
      void this.togglePause();
    } else {
      // Короткий клик не должен ставить ассистента на паузу: микрофон
      // включается удержанием, о чём и говорит подсказка.
      this.toast("neutral", ru.dock.mic);
    }
  }

  beginHold(): void {
    if (this.holdActive) return;
    // Говорит — удержание обрывает речь и только: вторая запись сейчас
    // столкнулась бы с микрофоном движка.
    if (this.state === "speaking") {
      void this.stopSpeech();
      return;
    }
    // Ядро и так слушает (по фразе активации) — ещё одна запись не нужна.
    if (this.state === "listening") return;
    this.holdActive = true;
    this.transcript = "";
    this.audioTarget = 0;
    api
      .pttStart()
      .then(() => {
        // Палец уже отпустили, пока шёл запуск записи: гасим микрофон,
        // иначе он остался бы включённым до следующей команды.
        if (!this.holdActive) {
          void api.pttStop().catch(() => {});
          return;
        }
        this.state = "listening";
        this.status.paused = false;
      })
      .catch((error: unknown) => {
        this.holdActive = false;
        this.state = "idle";
        const detail = error instanceof Error ? error.message : "";
        this.toast("error", ru.toasts.pttFailed, detail);
      });
  }

  endHold(): void {
    if (!this.holdActive) return;
    this.holdActive = false;
    // Останавливаем запись по факту удержания, а не по состоянию: запуск
    // pttStart асинхронный и мог ещё не перевести состояние в listening.
    void api.pttStop().catch((error: unknown) => {
      const detail = error instanceof Error ? error.message : "";
      this.toast("error", ru.toasts.engineError, detail);
    });
  }

  cancelHold(): void {
    if (!this.holdActive) return;
    this.holdActive = false;
    void api.pttCancel().catch(() => {});
    this.state = "idle";
  }

  async sendChat(text: string): Promise<void> {
    const clean = text.trim();
    if (!clean) return;
    this.paletteOpen = false;
    this.state = "thinking";
    this.streaming = "";
    try {
      await api.sendChat(clean);
    } catch (error: unknown) {
      this.state = "error";
      const detail = error instanceof Error ? error.message : "";
      this.toast("error", ru.toasts.engineError, detail);
    }
  }

  async resolveChoice(index: number | null): Promise<void> {
    const choice = this.choice;
    if (!choice) return;
    this.choice = null;
    const option = index === null ? null : choice.options.find((item) => item.index === index);
    if (option) this.toast("neutral", `${ru.home.chosen}: ${option.label}`);
    try {
      await api.resolveChoice(choice.id, index);
    } catch {
      this.toast("error", ru.toasts.engineError);
    }
  }

  /**
   * Сохранить настройки. Возвращает снимок, который ядро реально записало:
   * оно нормализует пресет, разделяет локальную и облачную модели и может
   * поправить поля — интерфейс не должен показывать свою выдумку.
   */
  async saveSettings(next: Settings): Promise<boolean> {
    try {
      const saved = await api.saveSettings(next);
      this.settings = { ...defaultSettings, ...saved };
      this.status.wakeWord = saved.wakeWord;
      void this.refreshStatus();
      this.toast("success", ru.toasts.saved);
      return true;
    } catch (error: unknown) {
      const detail = error instanceof Error ? error.message : "";
      this.toast("error", ru.toasts.engineError, detail);
      return false;
    }
  }

  async addTask(text: string): Promise<void> {
    const clean = text.trim();
    if (!clean) return;
    try {
      const task = await api.taskAdd(clean);
      this.tasks = [...this.tasks, task];
    } catch {
      this.toast("error", ru.toasts.engineError);
    }
  }

  async toggleTask(id: number, done: boolean): Promise<void> {
    this.tasks = this.tasks.map((task) => (task.id === id ? { ...task, done } : task));
    try {
      await api.taskSetDone(id, done);
    } catch {
      this.toast("error", ru.toasts.engineError);
    }
  }

  async removeTask(id: number): Promise<void> {
    this.tasks = this.tasks.filter((task) => task.id !== id);
    try {
      await api.taskRemove(id);
    } catch {
      this.toast("error", ru.toasts.engineError);
    }
  }

  async startTimer(label: string, seconds: number): Promise<void> {
    if (!label.trim() || seconds <= 0) return;
    try {
      await api.timerStart(label.trim(), Math.round(seconds));
      this.utilsTab = "timers";
    } catch {
      this.toast("error", ru.toasts.engineError);
    }
  }

  async cancelTimer(id: number): Promise<void> {
    this.timers = this.timers.filter((timer) => timer.id !== id);
    try {
      await api.timerCancel(id);
    } catch {
      this.toast("error", ru.toasts.engineError);
    }
  }

  async downloadModel(name: string): Promise<void> {
    try {
      this.models = this.models.map((model) =>
        model.name === name ? { ...model, progress: 0 } : model,
      );
      await api.modelDownload(name);
      setTimeout(() => void this.reloadModels(), 600);
    } catch (error: unknown) {
      const detail = error instanceof Error ? error.message : "";
      this.toast("error", ru.toasts.modelDownloadFailed, detail);
    }
  }

  async removeModel(name: string): Promise<void> {
    try {
      await api.modelRemove(name);
      this.models = this.models.filter((model) => model.name !== name);
      this.toast("success", ru.toasts.modelRemoved);
    } catch {
      this.toast("error", ru.toasts.engineError);
    }
  }

  async clearActivity(): Promise<void> {
    this.activity = [];
    try {
      await api.activityClear();
    } catch {
      /* локальный список уже очищен */
    }
    this.toast("neutral", ru.toasts.cleared);
  }

  async openModelsDir(): Promise<void> {
    try {
      await api.openModelsDir();
    } catch {
      this.toast("error", ru.toasts.engineError);
    }
  }

  async openExternal(url: string): Promise<void> {
    try {
      await api.openExternal(url);
    } catch {
      window.open(url, "_blank", "noopener");
    }
  }

  async quit(): Promise<void> {
    try {
      await api.quit();
    } catch {
      window.close();
    }
  }

  /** Журнал ведёт ядро: сюда приходят уже готовые записи. */
  pushActivity(entry: ActivityEntry): void {
    if (this.activity.some((item) => item.id === entry.id)) return;
    this.activity = [entry, ...this.activity].slice(0, MAX_ACTIVITY);
  }

  toast(
    tone: Toast["tone"],
    title: string,
    text?: string,
    id: string = uid(),
  ): void {
    this.toasts = [...this.toasts.filter((item) => item.id !== id), { id, tone, title, text }];
    setTimeout(() => {
      this.toasts = this.toasts.filter((item) => item.id !== id);
    }, 4400);
  }

  dismissToast(id: string): void {
    this.toasts = this.toasts.filter((item) => item.id !== id);
  }

  setRenderer(kind: "webgpu" | "canvas2d"): void {
    this.renderer = kind;
  }

  reportFps(fps: number): void {
    const rounded = Math.round(fps);
    if (Math.abs(rounded - this.fps) >= 1) this.fps = rounded;
  }

  onAudio(listener: (level: number, source: AudioSource) => void): () => void {
    this.audioListeners.add(listener);
    return () => this.audioListeners.delete(listener);
  }

  requestIntro(): void {
    this.introNonce += 1;
  }

  async finishOnboarding(settings: Settings): Promise<void> {
    // Сначала сохраняем: если ядро откажет, онбординг остаётся открытым,
    // пользователь видит причину и может повторить, а не потерять выбор.
    const saved = await this.saveSettings(settings);
    if (!saved) return;
    try {
      localStorage.setItem(STORAGE_ONBOARDED, "1");
    } catch {
      /* ignore */
    }
    this.onboarding = false;
  }

  skipOnboarding(): void {
    try {
      localStorage.setItem(STORAGE_ONBOARDED, "1");
    } catch {
      /* ignore */
    }
    this.onboarding = false;
  }

  private startTimerTick(): void {
    if (this.tickHandle) return;
    this.tickHandle = setInterval(() => {
      let changed = false;
      this.timers = this.timers.map((timer) => {
        if (timer.remainingSecs <= 0 || timer.ringing) return timer;
        changed = true;
        const remaining = Math.max(0, timer.remainingSecs - 1);
        return { ...timer, remainingSecs: remaining, ringing: remaining === 0 };
      });
      if (changed) this.timers = [...this.timers];
    }, 1000);
  }

  /** Команды интерфейсу из ядра: вкладки, настройки, mini-режим, пауза,
   *  озвучка. Голосовая фраза уже озвучена движком — здесь только действие. */
  private applyUiAction(action: string, target: string | null): void {
    const groups: SettingsGroup[] = [
      "general",
      "voice",
      "brain",
      "integrations",
      "system",
    ];
    switch (action) {
      case "open_view":
        if (target === "home" || target === "activity" || target === "models") {
          this.closePalette();
          this.closeSettings();
          this.closeUtilities();
          this.setView(target);
        }
        break;
      case "open_settings":
        this.openSettings(
          target && groups.includes(target as SettingsGroup)
            ? (target as SettingsGroup)
            : "general",
        );
        break;
      case "close_settings":
        this.closeSettings();
        break;
      case "mini_on":
        if (!this.mini) void this.toggleMini(true);
        break;
      case "mini_off":
        if (this.mini) void this.toggleMini(false);
        break;
      case "toggle_mini":
        void this.toggleMini();
        break;
      case "pause":
        if (!this.status.paused) void this.togglePause();
        break;
      case "resume":
        if (this.status.paused) void this.togglePause();
        break;
      case "toggle_pause":
        void this.togglePause();
        break;
      case "tts_on":
        if (!this.settings.ttsSpeakAnswers) {
          void this.saveSettings({ ...this.settings, ttsSpeakAnswers: true });
        }
        break;
      case "tts_off":
        if (this.settings.ttsSpeakAnswers) {
          void this.saveSettings({ ...this.settings, ttsSpeakAnswers: false });
        }
        break;
      case "toggle_tts":
        void this.saveSettings({
          ...this.settings,
          ttsSpeakAnswers: !this.settings.ttsSpeakAnswers,
        });
        break;
      case "open_palette":
        this.openPalette();
        break;
      case "close_palette":
        this.closePalette();
        break;
    }
  }

  private handleUiEvent(event: UiEventName): void {
    switch (event) {
      case "hotkey":
        this.openPalette();
        break;
      case "tray-mini":
        void this.toggleMini();
        break;
      case "tray-pause":
        void this.togglePause();
        break;
      case "tray-settings":
        this.openSettings();
        break;
    }
  }

  private handleEvent(event: import("./types").EngineEvent): void {
    switch (event.type) {
      case "state_changed": {
        const next = normalizeState(event.state);
        if (!next) break;
        this.state = next;
        if (next === "listening") {
          this.transcript = "";
          this.streaming = "";
        }
        if (next === "idle") this.streaming = "";
        if (next === "paused") this.status.paused = true;
        if (next === "idle" || next === "listening") this.status.paused = false;
        break;
      }
      case "wake_word_detected": {
        this.state = "listening";
        this.transcript = "";
        break;
      }
      case "transcript": {
        const text = event.text.trim();
        if (!text) break;
        this.transcript = text;
        break;
      }
      case "partial_transcript": {
        // Живой текст фразы: слова появляются, пока пользователь говорит.
        // Итоговый транскрипт придёт следом и заменит его.
        const text = event.text.trim();
        if (!text) break;
        this.transcript = text;
        break;
      }
      case "command_matched":
        this.action = event.name;
        break;
      case "command_not_found":
        break;
      case "action_started":
        this.action = event.summary;
        break;
      case "action_result":
        this.action = "";
        if (!event.ok) this.toast("error", ru.toasts.actionFailed, event.summary);
        break;
      case "tool_parse_failed":
        this.toast("warning", ru.toasts.toolParseFailed, event.reason);
        break;
      case "reply":
      case "llm_done":
        this.commitReply(event.text);
        break;
      case "llm_chunk":
        this.streaming = event.text;
        break;
      case "llm_status":
        this.status = { ...this.status, llmStatus: event.status };
        break;
      case "choice_requested":
        this.choice = {
          id: event.choice_id,
          prompt: event.prompt,
          options: event.options,
        };
        break;
      case "choice_resolved":
        this.choice = null;
        if (event.label) this.toast("neutral", `${ru.home.chosen}: ${event.label}`);
        break;
      case "timer_started": {
        const exists = this.timers.some((timer) => timer.id === event.id);
        if (!exists) {
          this.timers = [
            ...this.timers,
            {
              id: event.id,
              label: event.label,
              remainingSecs: event.seconds,
              totalSecs: event.seconds,
              kind: event.kind,
              ringing: false,
            },
          ];
        }
        this.toast("neutral", ru.utils.timerStarted, event.label);
        break;
      }
      case "timer_fired":
        this.markTimerFired(event.id);
        break;
      case "timer_stopped":
        this.timers = this.timers.filter((timer) => timer.id !== event.id);
        break;
      case "open_utils":
        this.openUtilities(event.tab === "tasks" ? "tasks" : "timers");
        break;
      case "close_utils":
        this.utilsOpen = false;
        break;
      case "reactor_intro":
        this.requestIntro();
        break;
      case "ui_action":
        this.applyUiAction(event.action, event.target);
        break;
      case "download_progress": {
        // Ядро подписывает загрузки по-русски: «Распознавание речи»,
        // «Озвучка», «Модель qwen…». Простое сравнение с title не ловило
        // первые две, и прогресс зависал на нуле.
        // `percent` приходит целым 0–100. Раньше считалось, что значения
        // ≤1 — это доли: на первом проценте шкала прыгала на 100 %.
        const progress = Math.max(0, Math.min(1, event.percent / 100));
        const target = this.downloadTarget(event.what);
        if (target) {
          this.models = this.models.map((model) =>
            model.name === target ? { ...model, progress } : model,
          );
        }
        if (progress >= 1) {
          setTimeout(() => {
            void this.reloadModels();
            // После скачивания ядро само делает локальную модель активной.
            void this.refreshSettings();
          }, 700);
        }
        break;
      }
      case "mic_permission":
        this.status = { ...this.status, micGranted: event.granted };
        if (!event.granted) this.toast("warning", ru.toasts.micDenied);
        break;
      case "audio_level":
        this.dispatchAudio(event.level, event.source);
        break;
      case "error":
        // Ошибка загрузки модели или сети не должна переводить ассистента
        // в «Ошибка»: он по-прежнему готов слушать. Состояние ломается
        // только у прерванного запроса.
        if (this.state === "thinking" || this.state === "listening") {
          this.state = "error";
        }
        this.toast("error", ru.toasts.engineError, event.message);
        break;
      case "log":
        break;
    }
  }

  /** Имя модели по подписи загрузки, которую прислало ядро. */
  private downloadTarget(what: string): string | null {
    const label = what.toLowerCase();
    if (label.includes("распозна") || label.includes("gigaam")) return "gigaam";
    if (label.includes("озвуч") || label.includes("omnivoice")) return "omnivoice";
    const match = this.models.find(
      (model) =>
        model.role === "llm" &&
        (what.includes(model.name) || label.includes(model.name.toLowerCase())),
    );
    return match?.name ?? null;
  }

  private commitReply(text: string): void {
    const clean = text.trim();
    if (!clean) return;
    this.reply = clean;
    this.streaming = "";
  }

  private markTimerFired(id: number): void {
    const timer = this.timers.find((item) => item.id === id);
    const label = timer?.label ?? ru.utils.timer;
    this.timers = this.timers.map((item) =>
      item.id === id ? { ...item, remainingSecs: 0, ringing: true } : item,
    );
    if (!this.firedToasts.has(id)) {
      this.firedToasts.add(id);
      this.toast("warning", ru.toasts.timerDone, label, `timer-${id}`);
    }
  }

  private dispatchAudio(level: number, source: AudioSource): void {
    const clean = Math.max(0, Math.min(1, Number.isFinite(level) ? level : 0));
    this.audioTarget = clean;
    this.audioSource = source;
    for (const listener of this.audioListeners) listener(clean, source);
    if (this.reducedMotion) {
      const now = performance.now();
      if (now - this.lastRingAt > 90) {
        this.lastRingAt = now;
        this.levelRing = this.levelRing + (clean - this.levelRing) * 0.45;
      }
    }
  }

  audio(): { level: number; source: AudioSource } {
    return { level: this.audioTarget, source: this.audioSource };
  }
}

export const ui = new JarvisStore();
export type { ActivityKind, ModelRole, View };
