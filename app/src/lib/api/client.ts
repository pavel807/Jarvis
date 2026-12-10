import type {
  ActivityEntry,
  AppInfo,
  AppStatus,
  ChoiceOption,
  CloudRequest,
  EngineEvent,
  ModelCard,
  Settings,
  Task,
  TelegramChat,
  Timer,
} from "./types";

export interface JarvisApi {
  info(): Promise<AppInfo>;
  status(): Promise<AppStatus>;
  settings(): Promise<Settings>;
  saveSettings(settings: Settings): Promise<Settings>;
  /** Модели провайдера по ещё не сохранённым полям формы. */
  cloudModels(request: CloudRequest): Promise<string[]>;
  setPaused(paused: boolean): Promise<void>;
  stopSpeech(): Promise<void>;
  sendChat(text: string): Promise<void>;
  pttStart(): Promise<string>;
  pttStop(): Promise<void>;
  pttCancel(): Promise<void>;
  resolveChoice(choiceId: number, index: number | null): Promise<void>;
  models(): Promise<ModelCard[]>;
  /** Чаты, которые писали боту: из них выбирают, кому отвечать. */
  telegramChats(): Promise<TelegramChat[]>;
  modelDownload(name: string): Promise<void>;
  modelRemove(name: string): Promise<void>;
  tasks(): Promise<Task[]>;
  taskAdd(text: string): Promise<Task>;
  taskSetDone(id: number, done: boolean): Promise<void>;
  taskRemove(id: number): Promise<void>;
  timers(): Promise<Timer[]>;
  timerStart(label: string, seconds: number): Promise<void>;
  timerCancel(id: number): Promise<void>;
  activity(): Promise<ActivityEntry[]>;
  activityClear(): Promise<void>;
  openModelsDir(): Promise<void>;
  openExternal(url: string): Promise<void>;
  setMiniMode(mini: boolean): Promise<void>;
  quit(): Promise<void>;
}

export type { ChoiceOption };
