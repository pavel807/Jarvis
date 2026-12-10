export type AssistantState =
  | "idle"
  | "listening"
  | "thinking"
  | "speaking"
  | "paused"
  | "error";

export type AudioSource = "mic" | "tts";
export type View = "home" | "activity" | "models";
export type SettingsGroup = "general" | "voice" | "brain" | "integrations" | "system";
export type ModelRole = "llm" | "asr" | "tts";

/** Сырое состояние LLM, которое отдаёт ядро. */
export type LlmStatus = "ready" | "loading" | "missing" | "failed" | "offline";

export interface AppStatus {
  engineRunning: boolean;
  paused: boolean;
  llmStatus: LlmStatus | string;
  ttsReady: boolean;
  cwd: string;
  llmBackend: string | null;
  llmPreset: string | null;
  llmModel: string | null;
  wakeWord: string;
  micGranted: boolean;
  pushToTalk: boolean;
}

export interface AppInfo {
  version: string;
  platform: string;
}

/**
 * Настройки, которые меняются из интерфейса.
 *
 * Тонкие параметры генерации (температура, лимит токенов, шаги диффузии),
 * фильтр говорящего и сценарии живут в settings.toml — интерфейс ими не
 * пользуется, и в списке их нет.
 */
export interface Settings {
  assistantName: string;
  wakeWord: string;
  ttsSpeakAnswers: boolean;
  ttsSpeed: number;
  allowShell: boolean;
  weatherCity: string;
  telegramToken: string;
  telegramChats: string;
  /** Чаты, которых бот не видит вообще: список сильнее telegramChats. */
  telegramBlockedChats: string;
  telegramExecute: boolean;
  llmSource: "local" | "cloud";
  /** Действующая модель: облачная в облаке, локальная локально. */
  llmModel: string;
  /** Обе модели хранятся раздельно — переключение источника их не затирает. */
  llmLocalModel: string;
  llmCloudModel: string;
  llmPreset: string;
  llmBaseUrl: string;
  llmApiKey: string;
  /** GigaChat: GIGACHAT_API_PERS | GIGACHAT_API_B2B | GIGACHAT_API_CORP. */
  llmScope: string;
  /** Яндекс GPT: каталог (folder id, b1g…). */
  llmFolderId: string;
}

/** Параметры ещё не сохранённого облака для запроса списка моделей. */
export interface CloudRequest {
  preset: string;
  baseUrl: string;
  key: string;
  scope: string;
  folderId: string;
}

export interface ModelCard {
  name: string;
  title: string;
  role: ModelRole;
  installed: boolean;
  sizeMb: number;
  path?: string;
  progress?: number | null;
  note?: string;
}

/**
 * Чат, который писал боту: карточка в списке настроек Telegram.
 *
 * Список собирает сам бот — он запоминает, кто ему писал, а интерфейс
 * выбирает из этого списка, кому отвечать, а кого не замечать.
 */
export interface TelegramChat {
  /** Имя чата: заголовок группы или «Имя Фамилия». */
  name: string;
  /** Ник Telegram (@user), если есть. */
  username: string | null;
  chatId: number;
  /** Бот отвечает этому чату. */
  allowed: boolean;
  /** Чат в списке запрещённых: бот его не видит. */
  blocked: boolean;
  /** Это канал: бот видит его посты и отвечает на вопросы о них. */
  isChannel: boolean;
  /** Unix-время последнего сообщения. */
  lastSeen: number;
}

export interface Task {
  id: number;
  text: string;
  done: boolean;
}

export interface Timer {
  id: number;
  label: string;
  remainingSecs: number;
  totalSecs?: number;
  kind: "timer" | "alarm";
  ringing: boolean;
}

export type ActivityKind =
  | "user"
  | "assistant"
  | "action"
  | "system"
  | "error"
  | "download";

export interface ActivityEntry {
  id: string;
  kind: ActivityKind;
  title?: string;
  text: string;
  at: number;
  detail?: string;
  ok?: boolean;
}

export interface ChoiceOption {
  index: number;
  label: string;
}

export interface ChoiceRequest {
  id: number;
  prompt: string;
  options: ChoiceOption[];
}

export interface Toast {
  id: string;
  tone: "neutral" | "success" | "error" | "warning";
  title: string;
  text?: string;
}

/** События ядра. Теги и поля — как сериализует jarvis-core. */
export type EngineEvent =
  | { type: "state_changed"; state: string }
  | { type: "wake_word_detected"; name: string; score: number }
  | { type: "transcript"; text: string }
  | { type: "partial_transcript"; text: string }
  | { type: "command_matched"; name: string }
  | { type: "command_not_found"; text: string }
  | { type: "action_started"; tool: string; summary: string }
  | { type: "action_result"; ok: boolean; summary: string }
  | { type: "topic_resumed"; topic: string }
  | { type: "router_verdict"; intent: string; confidence: number; force_tool: boolean }
  | { type: "choice_requested"; choice_id: number; prompt: string; options: ChoiceOption[] }
  | { type: "choice_resolved"; choice_id: number; index: number | null; label: string | null }
  | { type: "tool_parse_failed"; reason: string; raw: string }
  | { type: "reply"; text: string }
  | { type: "llm_chunk"; text: string }
  | { type: "llm_done"; text: string }
  | { type: "llm_status"; status: string }
  | { type: "mic_permission"; granted: boolean }
  | { type: "timer_started"; id: number; label: string; seconds: number; kind: "timer" | "alarm" }
  | { type: "timer_fired"; id: number; label: string; seconds: number; kind: "timer" | "alarm" }
  | { type: "timer_stopped"; id: number }
  | { type: "open_utils"; tab: string }
  | { type: "close_utils" }
  | { type: "reactor_intro" }
  | { type: "ui_action"; action: string; target: string | null }
  | { type: "download_progress"; what: string; percent: number }
  | { type: "audio_level"; level: number; source: AudioSource }
  | { type: "error"; message: string }
  | { type: "log"; message: string };
