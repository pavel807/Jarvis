import type { AppInfo, AppStatus, Settings } from "./types";

export const defaultSettings: Settings = {
  assistantName: "Джарвис",
  wakeWord: "джарвис",
  ttsSpeakAnswers: true,
  ttsSpeed: 1,
  allowShell: false,
  weatherCity: "Москва",
  telegramToken: "",
  telegramChats: "",
  telegramBlockedChats: "",
  telegramExecute: false,
  llmSource: "local",
  llmModel: "qwen3.5-0.8b",
  llmLocalModel: "qwen3.5-0.8b",
  llmCloudModel: "yandexgpt-lite",
  llmPreset: "yandex",
  llmBaseUrl: "https://llm.api.cloud.yandex.net/v1",
  llmApiKey: "",
  llmScope: "GIGACHAT_API_PERS",
  llmFolderId: "",
};

export const defaultStatus: AppStatus = {
  engineRunning: false,
  paused: false,
  llmStatus: "не подключён",
  ttsReady: false,
  cwd: "",
  llmBackend: null,
  llmPreset: null,
  llmModel: null,
  wakeWord: "джарвис",
  micGranted: true,
  pushToTalk: false,
};

export const defaultInfo: AppInfo = {
  version: "",
  platform: "",
};
