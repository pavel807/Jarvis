import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { JarvisApi } from "./client";
import type {
  ActivityEntry,
  AppInfo,
  AppStatus,
  EngineEvent,
  ModelCard,
  Settings,
  Task,
  TelegramChat,
  Timer,
} from "./types";

/**
 * Приложение живёт только внутри оболочки: ядро, микрофон и модели
 * доступны через IPC с Tauri. В браузере половина команд не имеет
 * смысла — вместо тихой подмены данными мы честно отказываем.
 */
export const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

const OFFSHELL = "Интерфейс работает только в собранном приложении";

const call = <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
  if (!isTauri) {
    return Promise.reject(new Error(OFFSHELL));
  }
  return invoke<T>(command, args);
};

export const api: JarvisApi = {
  info: () => call<AppInfo>("app_info"),
  status: () => call<AppStatus>("status"),
  settings: () => call<Settings>("get_settings"),
  saveSettings: (settings) => call<Settings>("save_settings", { settings }),
  cloudModels: (request) =>
    call<string[]>("cloud_models", {
      preset: request.preset,
      baseUrl: request.baseUrl,
      key: request.key,
      scope: request.scope,
      folderId: request.folderId,
    }),
  setPaused: (paused) => call("set_paused", { paused }),
  stopSpeech: () => call("stop_speech"),
  sendChat: (text) => call("send_chat", { text }),
  pttStart: () => call<string>("ptt_start"),
  pttStop: () => call("ptt_stop"),
  pttCancel: () => call("ptt_cancel"),
  resolveChoice: (choiceId, index) => call("resolve_choice", { choiceId, index }),
  models: () => call<ModelCard[]>("models_status"),
  telegramChats: () => call<TelegramChat[]>("telegram_chats"),
  modelDownload: (name) => call("model_download", { name }),
  modelRemove: (name) => call("model_remove", { name }),
  tasks: () => call<Task[]>("tasks_list"),
  taskAdd: (text) => call<Task>("task_add", { text }),
  taskSetDone: (id, done) => call("task_set_done", { id, done }),
  taskRemove: (id) => call("task_remove", { id }),
  timers: () => call<Timer[]>("timers_list"),
  timerStart: (label, seconds) => call("timer_start", { label, seconds }),
  timerCancel: (id) => call("timer_cancel", { id }),
  activity: () => call<ActivityEntry[]>("activity_load"),
  activityClear: () => call("activity_clear"),
  openModelsDir: () => call("open_models_dir"),
  openExternal: (url) => call("open_external", { url }),
  setMiniMode: (mini) => call("set_mini_mode", { mini }),
  quit: () => call("quit_app"),
};

/** События движка: ядро → интерфейс. */
export async function subscribeEngineEvents(
  handler: (event: EngineEvent) => void,
): Promise<() => void> {
  if (!isTauri) return () => {};
  const unlisten: UnlistenFn = await listen<EngineEvent>("jarvis-event", (event) =>
    handler(event.payload),
  );
  return unlisten;
}

/** Журнал активности: ядро пишет его сам и присылает новые записи. */
export async function subscribeActivity(
  handler: (entry: ActivityEntry) => void,
): Promise<() => void> {
  if (!isTauri) return () => {};
  const unlisten: UnlistenFn = await listen<ActivityEntry>("jarvis-activity", (event) =>
    handler(event.payload),
  );
  return unlisten;
}

/**
 * Поток событий ядра по RAW IPC.
 *
 * Сложные компоненты (реактор, лента активности, поток ответа) берут
 * события из своего канала, а не из общей шины: сообщения не рассыпаются
 * по всем слушателям, а компонент получает ровно свой поток.
 *
 * Возвращает функцию отписки.
 */
export async function subscribeEngineStream(
  handler: (event: EngineEvent) => void,
): Promise<() => void> {
  if (!isTauri) return () => {};
  const channel = new Channel<EngineEvent>();
  channel.onmessage = (event) => handler(event);
  await invoke("subscribe_events", { channel });
  // Канал живёт в Rust, пока держит вебвью; отписка на стороне TS —
  // освобождение ссылки, чтобы сборщик мусора убрал канал.
  return () => {
    channel.onmessage = () => {};
  };
}

export type UiEventName = "hotkey" | "tray-mini" | "tray-pause" | "tray-settings";

export async function subscribeUiEvents(
  handler: (event: UiEventName) => void,
): Promise<() => void> {
  if (!isTauri) return () => {};
  const names: UiEventName[] = [
    "hotkey",
    "tray-mini",
    "tray-pause",
    "tray-settings",
  ];
  const unlisteners = await Promise.all(
    names.map((name) => listen(name, () => handler(name))),
  );
  return () => unlisteners.forEach((unlisten) => unlisten());
}

const currentWindow = isTauri ? getCurrentWindow() : null;

export const windowControls = {
  minimize: () => currentWindow?.minimize(),
  toggleMaximize: () => currentWindow?.toggleMaximize(),
  isMaximized: async (): Promise<boolean> => {
    if (!currentWindow) return false;
    try {
      return await currentWindow.isMaximized();
    } catch {
      return false;
    }
  },
  hide: () => currentWindow?.hide(),
  close: () => currentWindow?.close(),
};
