/**
 * Облачные провайдеры: единственный источник правды для формы мозга.
 *
 * Пресет задаёт адрес и штатную модель. Список моделей всё равно приходит
 * от провайдера: модель, которой у него нет, в запросе даёт 404 — выбирать
 * её «на глаз» нельзя.
 */

export type CloudPresetId = "yandex" | "gigachat" | "evolution" | "openai";

export interface CloudPreset {
  id: CloudPresetId;
  label: string;
  short: string;
  baseUrl: string;
  /** Штатная модель, пока список провайдера не загружен. */
  defaultModel: string;
  keyHint: string;
  keyUrl: string;
  needsFolder: boolean;
  needsScope: boolean;
}

export const CLOUD_PRESETS: CloudPreset[] = [
  {
    id: "yandex",
    label: "Yandex GPT",
    short: "Yandex",
    baseUrl: "https://llm.api.cloud.yandex.net/v1",
    defaultModel: "yandexgpt-lite",
    keyHint: "API-ключ сервисного аккаунта",
    keyUrl: "https://console.yandex.cloud/",
    needsFolder: true,
    needsScope: false,
  },
  {
    id: "gigachat",
    label: "GigaChat",
    short: "GigaChat",
    baseUrl: "https://api.giga.chat/v1",
    defaultModel: "GigaChat-2",
    keyHint: "Ключ авторизации GigaChat",
    keyUrl: "https://developers.sber.ru/portal/products/gigachat",
    needsFolder: false,
    needsScope: true,
  },
  {
    id: "evolution",
    label: "Cloud.ru Evolution",
    short: "Evolution",
    baseUrl: "https://foundation-models.api.cloud.ru/v1",
    defaultModel: "GigaChat/GigaChat-3-Pro",
    keyHint: "Ключ Foundation Models",
    keyUrl: "https://cloud.ru/products/evolution",
    needsFolder: false,
    needsScope: false,
  },
  {
    id: "openai",
    label: "OpenAI",
    short: "OpenAI",
    baseUrl: "https://api.openai.com/v1",
    defaultModel: "",
    keyHint: "Ключ API OpenAI",
    keyUrl: "https://platform.openai.com/api-keys",
    needsFolder: false,
    needsScope: false,
  },
];

export const GIGACHAT_SCOPES = [
  { id: "GIGACHAT_API_PERS", label: "Физлицо" },
  { id: "GIGACHAT_API_B2B", label: "Юрлицо · B2B" },
  { id: "GIGACHAT_API_CORP", label: "Корпоративный" },
] as const;

export function cloudPreset(id: string): CloudPreset {
  return CLOUD_PRESETS.find((preset) => preset.id === id) ?? CLOUD_PRESETS[0];
}

export function providerLabel(id: string): string {
  return CLOUD_PRESETS.find((preset) => preset.id === id)?.short ?? "Облако";
}

/** Провайдер относится к известным — значит, форму можно показать без сюрпризов. */
export function isCloudPreset(id: string): id is CloudPresetId {
  return CLOUD_PRESETS.some((preset) => preset.id === id);
}
