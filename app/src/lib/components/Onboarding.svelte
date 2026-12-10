<script lang="ts">
  import { onDestroy } from "svelte";
  import { ArrowRight, Check, ChevronLeft, Cloud, Cpu, Download, Mic } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import coreMark from "$lib/assets/core.png";
  import BrainPicker from "$lib/components/BrainPicker.svelte";
  import { cloudPreset, providerLabel } from "$lib/api/cloud";  import { ui } from "$lib/api/store.svelte";
  import { ru } from "$lib/i18n/ru";
  import { DUR, reveal } from "$lib/ui/motion";
  import type { Settings } from "$lib/api/types";

  type MicState = "idle" | "checking" | "ok" | "denied";

  let step = $state(1);
  let draft = $state<Settings>({
    ...ui.settings,
    assistantName: ui.settings.assistantName || "Джарвис",
    wakeWord: ui.settings.wakeWord || "джарвис",
  });
  let micState = $state<MicState>("idle");
  let micLevel = $state(0);

  let stream: MediaStream | null = null;
  let audioContext: AudioContext | null = null;
  let analyser: AnalyserNode | null = null;
  let raf = 0;

  let nameOk = $derived(
    draft.assistantName.trim().length > 0 && draft.wakeWord.trim().length > 0,
  );

  let localEntry = $derived(
    ui.models.find(
      (model) => model.role === "llm" && model.name === draft.llmLocalModel,
    ) ??
      ui.models.find((model) => model.role === "llm" && model.installed) ??
      ui.models.find((model) => model.role === "llm"),
  );
  let localReady = $derived(!!localEntry?.installed);
  let localProgress = $derived(localEntry?.progress ?? null);
  let cloudReady = $derived.by(() => {
    const preset = cloudPreset(draft.llmPreset);
    return (
      draft.llmApiKey.trim().length > 0 &&
      draft.llmCloudModel.trim().length > 0 &&
      (!preset.needsFolder || draft.llmFolderId.trim().length > 0)
    );
  });
  let brainReady = $derived(
    draft.llmSource === "local" ? localReady : cloudReady,
  );
  let canFinish = $derived(
    step !== 3 || (draft.llmSource === "local" ? true : cloudReady),
  );
  let brainSummary = $derived(
    draft.llmSource === "local"
      ? localReady
        ? `${ru.onboarding.local} · ${localEntry?.title ?? draft.llmLocalModel}`
        : "Модель можно скачать сейчас или позже в разделе «Модели»."
      : draft.llmApiKey.trim().length === 0
        ? "Добавь ключ провайдера — без него облако не ответит."
        : cloudPreset(draft.llmPreset).needsFolder && !draft.llmFolderId.trim()
          ? "Укажи каталог (folder id) — без него Yandex GPT не ответит."
          : `${providerLabel(draft.llmPreset)} · ${draft.llmCloudModel || "модель не выбрана"}`,
  );

  function downloadLocal() {
    if (!localEntry || localProgress !== null) return;
    draft.llmLocalModel = localEntry.name;
    void ui.downloadModel(localEntry.name);
  }

  let title = $derived(
    step === 1
      ? ru.onboarding.nameTitle
      : step === 2
        ? ru.onboarding.micTitle
        : ru.onboarding.brainTitle,
  );

  let text = $derived(
    step === 1
      ? ru.onboarding.nameText
      : step === 2
        ? ru.onboarding.micText
        : ru.onboarding.brainText,
  );

  const barCount = 32;

  let bars = $derived(
    Array.from({ length: barCount }, (_, index) => {
      const shape = 0.4 + 0.6 * Math.abs(Math.sin(index * 0.55 + 0.8));
      const idle = 0.18 + 0.22 * Math.abs(Math.sin(index * 0.9 + 1.6));
      const energy = micState === "ok" ? micLevel : 0;
      const scale = micState === "ok" ? idle * 0.4 + shape * (0.2 + energy * 1.7) : idle;
      return Math.max(3, Math.round(46 * Math.min(1, scale)));
    }),
  );

  function stopMic() {
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
    analyser = null;
    stream?.getTracks().forEach((track) => track.stop());
    stream = null;
    if (audioContext) {
      void audioContext.close().catch(() => {});
      audioContext = null;
    }
    micLevel = 0;
  }

  function readLevel() {
    if (!analyser) return;
    const data = new Uint8Array(analyser.fftSize);
    analyser.getByteTimeDomainData(data);
    let sum = 0;
    for (let i = 0; i < data.length; i += 1) {
      const value = (data[i] - 128) / 128;
      sum += value * value;
    }
    const rms = Math.sqrt(sum / data.length);
    const level = Math.min(1, rms * 5.5);
    micLevel = micLevel * 0.7 + level * 0.3;
    raf = requestAnimationFrame(readLevel);
  }

  async function checkMic() {
    if (micState === "checking") return;
    if (!navigator.mediaDevices?.getUserMedia) {
      micState = "denied";
      return;
    }

    stopMic();
    micState = "checking";

    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true },
      });
      const AudioCtor =
        window.AudioContext ??
        (window as unknown as { webkitAudioContext?: typeof AudioContext })
          .webkitAudioContext;
      if (!AudioCtor) throw new Error("AudioContext недоступен");

      audioContext = new AudioCtor();
      await audioContext.resume();
      const source = audioContext.createMediaStreamSource(stream);
      analyser = audioContext.createAnalyser();
      analyser.fftSize = 512;
      analyser.smoothingTimeConstant = 0.72;
      source.connect(analyser);
      micState = "ok";
      raf = requestAnimationFrame(readLevel);
    } catch {
      stopMic();
      micState = "denied";
    }
  }

  function goNext() {
    if (step === 1 && !nameOk) return;
    if (step < 3) {
      step += 1;
      return;
    }
    if (!canFinish) return;
    void finish();
  }

  function goBack() {
    if (step > 1) step -= 1;
  }

  async function finish() {
    stopMic();
    await ui.finishOnboarding({
      ...draft,
      assistantName: draft.assistantName.trim(),
      wakeWord: draft.wakeWord.trim(),
    });
  }

  function skipMic() {
    stopMic();
    micState = "idle";
    step = 3;
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    goNext();
  }

  onDestroy(stopMic);
</script>

{#if ui.onboarding}
<div class="onboard">
  <form class="panel" onsubmit={submit}>
    <header class="panel__head">
      <div class="brand">
        <span class="brand__mark" aria-hidden="true">
          <img src={coreMark} alt="" width={20} height={20} />
        </span>
        <div class="brand__text">
          <span class="brand__name">J.A.R.V.I.S</span>
          <span class="brand__sub">{ru.onboarding.firstRun}</span>
        </div>
      </div>

      <button class="skip" type="button" onclick={() => ui.skipOnboarding()}>
        {ru.onboarding.skip}
      </button>
    </header>

    <div class="progress" aria-hidden="true">
      {#each [1, 2, 3] as index}
        <span class="progress__seg" class:done={step >= index}></span>
      {/each}
    </div>

    <div class="panel__body">
      {#key step}
        <div class="step" use:reveal={{ y: 10, duration: DUR.base }}>
        <span class="eyebrow">
          {ru.onboarding.step.replace("{n}", String(step))}
        </span>
        <h1 class="step__title">{title}</h1>
        <p class="step__text">{text}</p>

        {#if step === 1}
          <div class="fields">
            <label class="field-block">
              <span class="field-label">{ru.onboarding.nameLabel}</span>
              <input
                class="field"
                bind:value={draft.assistantName}
                placeholder={ru.onboarding.namePlaceholder}
                maxlength="32"
                autocomplete="off"
                spellcheck="false"
              />
            </label>

            <label class="field-block">
              <span class="field-label">{ru.onboarding.wakeLabel}</span>
              <input
                class="field"
                bind:value={draft.wakeWord}
                placeholder={ru.onboarding.wakePlaceholder}
                maxlength="48"
                autocomplete="off"
                spellcheck="false"
              />
              <span class="field-hint">{ru.settings.wakeHint}</span>
            </label>
          </div>
        {/if}

        {#if step === 2}
          <div class="mic">
            <div class="mic__meter" class:active={micState === "ok"}>
              {#each bars as height, index}
                <span
                  class="mic__bar"
                  style={`height:${height}px; animation-delay:${index * -47}ms`}
                ></span>
              {/each}
            </div>

            <div class="mic__status" class:ok={micState === "ok"} class:bad={micState === "denied"}>
              {#if micState === "ok"}
                <Icon icon={Check} role="xs" strokeWidth={2.4} />
                <span>{ru.onboarding.micOk}</span>
              {:else if micState === "denied"}
                <Icon icon={Mic} role="xs" />
                <span>{ru.onboarding.micDenied}</span>
              {:else if micState === "checking"}
                <span class="mic__pulse"></span>
                <span>{ru.onboarding.micWait}</span>
              {:else}
                <Icon icon={Mic} role="xs" />
                <span>{ru.onboarding.micHint}</span>
              {/if}
            </div>

            {#if micState === "denied"}
              <p class="mic__hint">{ru.onboarding.micPermission}</p>
            {/if}

            <button class="btn mic__button" type="button" onclick={checkMic} disabled={micState === "checking"}>
              <Icon icon={Mic} role="sm" />
              {micState === "ok" ? ru.onboarding.micAgain : ru.onboarding.micAllow}
            </button>
          </div>
        {/if}

        {#if step === 3}
          <div class="brain">
            <BrainPicker {draft} compact />

            {#if draft.llmSource === "local" && !localReady && localEntry}
              <button
                class="btn btn--small download"
                type="button"
                onclick={downloadLocal}
                disabled={localProgress !== null}
              >
                {#if localProgress !== null}
                  <span
                    class="download__fill"
                    style={`width:${Math.round(localProgress * 100)}%`}
                  ></span>
                  <span class="download__text">
                    {Math.round(localProgress * 100)}% · {localEntry.title}
                  </span>
                {:else}
                  <Icon icon={Download} role="xs" />
                  <span class="download__text">{ru.onboarding.download}</span>
                {/if}
              </button>
            {/if}

            <div class="ready" class:ready--calm={!brainReady}>
              <span class="ready__icon">
                {#if draft.llmSource === "local"}
                  <Icon icon={Cpu} role="xs" />
                {:else}
                  <Icon icon={Cloud} role="xs" />
                {/if}
              </span>
              <span>{brainSummary}</span>
            </div>
          </div>
        {/if}
        </div>
      {/key}
    </div>

    <footer class="panel__foot">
      <div class="panel__left">
        {#if step > 1}
          <button class="btn btn--ghost" type="button" onclick={goBack}>
            <Icon icon={ChevronLeft} role="sm" />
            {ru.onboarding.back}
          </button>
        {/if}
      </div>

      <div class="panel__right">
        {#if step === 2}
          <button class="skip-mic" type="button" onclick={skipMic}>
            {ru.onboarding.micSkip}
          </button>
        {/if}

        <button
          class="btn btn--primary next"
          type="submit"
          disabled={(step === 1 && !nameOk) || !canFinish}
        >
          {step === 3 ? ru.onboarding.done : ru.onboarding.next}
          {#if step === 3}
            <Icon icon={Check} role="sm" strokeWidth={2.2} />
          {:else}
            <Icon icon={ArrowRight} role="sm" />
          {/if}
        </button>
      </div>
    </footer>
  </form>
</div>
{/if}

<style>
  .onboard {
    position: fixed;
    inset: 0;
    z-index: 80;
    display: grid;
    place-items: center;
    padding: 24px;
    background: rgba(3, 3, 4, 0.82);
    backdrop-filter: blur(14px) saturate(1.05);
    -webkit-backdrop-filter: blur(14px) saturate(1.05);
    animation: fade-in 260ms var(--ease-out) both;
  }

  .panel {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    width: min(460px, 100%);
    max-height: calc(100dvh - 48px);
    padding: 22px 24px 18px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-xl);
    background: var(--surface-2);
    box-shadow: var(--shadow-3);
    overflow: hidden;
  }

  .panel__head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .brand__mark {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    border: 1px solid var(--signal-line);
    border-radius: var(--radius-md);
    background: var(--signal-soft);
  }

  .brand__mark img {
    width: 20px;
    height: 20px;
    display: block;
  }

  .brand__text {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  .brand__name {
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.24em;
    color: var(--text-soft);
  }

  .brand__sub {
    color: var(--faint);
    font-size: 10px;
  }

  .skip {
    height: 26px;
    padding: 0 9px;
    border: 1px solid transparent;
    border-radius: 7px;
    color: var(--faint);
    font-size: 10px;
    transition:
      color 140ms var(--ease-soft),
      border-color 140ms var(--ease-soft),
      background 140ms var(--ease-soft);
  }

  .skip:hover {
    border-color: var(--border);
    background: rgba(255, 255, 255, 0.03);
    color: var(--text-soft);
  }

  .progress {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 4px;
    margin: 18px 0 22px;
  }

  .progress__seg {
    height: 3px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.06);
    transition: background 320ms var(--ease-soft);
  }

  .progress__seg.done {
    background: var(--signal);
  }

  .panel__body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  .step__title {
    margin: var(--gap-2) 0 var(--gap-2);
    font-size: 22px;
    font-weight: 500;
    letter-spacing: -0.02em;
    line-height: 1.2;
    color: var(--text);
  }

  .step__text {
    margin: 0 0 20px;
    max-width: 370px;
    color: var(--muted);
    font-size: 12px;
    line-height: 1.5;
  }

  .fields {
    display: flex;
    flex-direction: column;
    gap: 13px;
  }

  .field-block {
    display: block;
  }

  .field-label {
    display: block;
    margin-bottom: 6px;
    color: var(--text-soft);
    font-size: 10.5px;
    font-weight: 500;
  }

  .field-hint {
    display: block;
    margin-top: 6px;
    color: var(--faint);
    font-size: 9.5px;
    line-height: 1.4;
  }

  .mic {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    padding: 18px 16px;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--bg-soft);
  }

  .mic__meter {
    display: flex;
    align-items: flex-end;
    justify-content: center;
    gap: 3px;
    width: 100%;
    height: 50px;
  }

  .mic__bar {
    width: 3px;
    min-height: 3px;
    border-radius: 999px;
    background: var(--cyan);
    transform-origin: bottom;
    animation: bar-idle 1.6s ease-in-out infinite alternate;
    transition:
      height 90ms linear,
      opacity 180ms var(--ease-soft);
    opacity: 0.5;
  }

  .mic__meter.active .mic__bar {
    opacity: 0.95;
  }

  .mic__status {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: 18px;
    color: var(--faint);
    font-size: 10.5px;
    text-align: center;
  }

  .mic__status.ok {
    color: var(--success);
  }

  .mic__status.bad {
    color: var(--danger);
  }

  .mic__pulse {
    width: 5px;
    height: 5px;
    border-radius: 999px;
    background: var(--cyan);
    animation: breathe 1s ease-in-out infinite;
  }

  .mic__hint {
    margin: -4px 0 0;
    color: var(--faint);
    font-size: 9.5px;
    line-height: 1.4;
    text-align: center;
  }

  .mic__button {
    min-height: 32px;
    padding: 0 12px;
    font-size: 11px;
  }

  .brain {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .ready {
    display: flex;
    align-items: center;
    gap: 7px;
    color: var(--success);
    font-size: 10.5px;
    line-height: 1.4;
  }

  .download {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 7px;
    min-height: 34px;
    padding: 0 12px;
    overflow: hidden;
    border: 1px dashed var(--line-strong);
    border-radius: 10px;
    color: var(--text-soft);
    font-size: 10.5px;
    transition:
      border-color 160ms var(--ease-soft),
      color 160ms var(--ease-soft),
      background 160ms var(--ease-soft);
  }

  .download:hover:not(:disabled) {
    border-color: var(--signal-line);
    background: var(--signal-soft);
    color: var(--text);
  }

  .download__fill {
    position: absolute;
    inset: 0 auto 0 0;
    background: rgba(77, 141, 255, 0.14);
    transition: width 180ms linear;
  }

  .download__text,
  .download :global(svg) {
    position: relative;
    z-index: 1;
  }

  .ready__icon {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    flex: 0 0 20px;
    border: 1px solid rgba(156, 196, 255, 0.28);
    border-radius: 999px;
    background: rgba(156, 196, 255, 0.1);
  }

  .ready--calm {
    color: var(--muted);
  }

  .ready--calm .ready__icon {
    border-color: var(--line-strong);
    background: rgba(255, 255, 255, 0.025);
  }

  .panel__foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding-top: 18px;
    margin-top: 18px;
    border-top: 1px solid var(--border);
  }

  .panel__left,
  .panel__right {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .next {
    min-height: 34px;
    padding: 0 14px;
    font-size: 11.5px;
  }

  .skip-mic {
    color: var(--faint);
    font-size: 10px;
    transition: color 140ms var(--ease-soft);
  }

  .skip-mic:hover {
    color: var(--text-soft);
  }

  @keyframes bar-idle {
    from {
      transform: scaleY(0.55);
    }
    to {
      transform: scaleY(1);
    }
  }

  @media (max-width: 460px) {
    .onboard {
      padding: 12px;
    }

    .panel {
      padding: 18px 18px 14px;
      max-height: calc(100dvh - 24px);
    }

    .step__title {
      font-size: 22px;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .mic__bar {
      animation: none;
    }
  }
</style>
