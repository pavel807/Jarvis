---
language: [ru]
tags: [jarvis, burn, gguf, speech]
---
# Jarvis — локальные модели

Для Jarvis с audio.cpp v0.9.9, Burn 0.22 и speakrs 0.7.0. Скопируйте содержимое каждой папки в указанный подкаталог `JARVIS_MODELS_DIR`. Не переименовывайте файлы. Проверьте контрольные суммы в корне пакета: `shasum -a 256 -c SHA256SUMS`.

| Папка пакета | Каталог Jarvis | Источник и назначение |
| --- | --- | --- |
| `gigaam-v4` | `gigaam` | [ai-sage/GigaAM-v4](https://huggingface.co/ai-sage/GigaAM-v4), MIT. RNN-T F16 GGUF, raw и e2e. |
| `gigaedge-tts` | `gigaedge-tts` | [amx-community/GigaEdge-TTS-GGUF](https://huggingface.co/amx-community/GigaEdge-TTS-GGUF), исходник [ai-sage/GigaEdge-Models](https://huggingface.co/ai-sage/GigaEdge-Models). F32, голос `voice_2`, 24 кГц. См. встроенные NOTICE и лицензии компонентов GGUF. Дополнительные словари CC BY-SA в пакет не включены. |
| `giga-embeddings-480m-burn` | `giga-embeddings` | [ai-sage/Giga-Embeddings-instruct-480M-0826](https://huggingface.co/ai-sage/Giga-Embeddings-instruct-480M-0826/tree/1763d603adac8057bd6482a708001b0ed2e0a903), MIT. Конвертация в Burnpack, матрицы FP16, RMSNorm и pooling FP32. Нужен граф энкодера Jarvis. |
| `speakrs` | `speakrs` | [avencera/speakrs-models](https://huggingface.co/avencera/speakrs-models/tree/67f963b6a1d94fcd4678948237b3cc8bd69bf1d8), CC BY 4.0. Сегментация pyannote, WeSpeaker и PLDA, без изменений. Нативный CPU-пайплайн читает safetensors напрямую. |

Права на модели принадлежат указанным авторам. См. [MIT](https://opensource.org/license/mit) и [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Лицензии отдельных компонентов не заменяются общей лицензией пакета. Не содержит записей пользователей, локальных профилей, ключей, LLM, библиотек платформы или весов для конвертации. Отдельная модель Silero VAD в текущем голосовом пути не загружается.
