<script lang="ts">
  import { Check, Copy, X } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { ui } from "$lib/api/store.svelte";
  import { ru } from "$lib/i18n/ru";
  import { DUR, motionOut, reveal } from "$lib/ui/motion";

  let copied = $state(false);

  async function copy() {
    try {
      await navigator.clipboard.writeText(ui.speechText || ui.reply);
      copied = true;
      setTimeout(() => (copied = false), 1400);
    } catch {
      /* clipboard может быть недоступен */
    }
  }
</script>

{#if ui.answerOpen && ui.displayText && !ui.choice && !ui.onboarding}
  <div
    class="answer"
    role="dialog"
    aria-label={ru.home.reply}
    use:reveal={{ y: 12, duration: DUR.base }}
    out:motionOut={{ y: 8, duration: DUR.quick }}
  >
    <header class="answer__head">
      <div class="answer__label">
        <span class="eyebrow">{ru.home.reply}</span>
        {#if ui.streaming}<span class="answer__live">Говорю</span>{/if}
      </div>
      <div class="answer__actions">
        <button class="answer__btn" aria-label="Скопировать" title="Скопировать" onclick={copy}>
          {#if copied}
            <Icon icon={Check} role="sm" strokeWidth={2} />
          {:else}
            <Icon icon={Copy} role="sm" />
          {/if}
        </button>
        <button
          class="answer__btn"
          aria-label={ru.common.close}
          title={ru.common.close}
          onclick={() => (ui.answerOpen = false)}
        >
          <Icon icon={X} role="sm" />
        </button>
      </div>
    </header>

    <div class="answer__body">
      <p>{ui.speechText || ui.reply}</p>
    </div>

    <footer class="answer__foot">
      <span>{ui.streaming ? "текст появляется по мере генерации" : "полный ответ"}</span>
      <span class="mono">ESC</span>
    </footer>
  </div>
{/if}

<style>
  /* Центрирование — отступом, а не сдвигом: трансформацию занимает
     Motion, иначе карточка уезжает из центра при появлении. */
  .answer {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 96px;
    z-index: 36;
    display: flex;
    flex-direction: column;
    width: min(640px, calc(100vw - 32px));
    max-height: 46vh;
    margin-inline: auto;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-xl);
    background: var(--surface-2);
    box-shadow:
      0 30px 80px rgba(0, 0, 0, 0.5),
      inset 0 1px 0 rgba(255, 255, 255, 0.04);
    overflow: hidden;
  }

  .answer__head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 11px 12px 9px 15px;
    border-bottom: 1px solid var(--border);
  }

  .answer__label {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .answer__live {
    color: var(--cyan);
    font-size: 10px;
    animation: breathe 1.5s ease-in-out infinite;
  }

  .answer__actions {
    display: flex;
    gap: 4px;
  }

  .answer__btn {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border: 1px solid transparent;
    border-radius: 7px;
    color: var(--faint);
    transition:
      color 130ms var(--ease-soft),
      border-color 130ms var(--ease-soft),
      background 130ms var(--ease-soft);
  }

  .answer__btn:hover {
    border-color: var(--border);
    background: rgba(255, 255, 255, 0.04);
    color: var(--text);
  }

  .answer__body {
    padding: 14px 16px;
    overflow-y: auto;
    overscroll-behavior: contain;
  }

  .answer__body p {
    margin: 0;
    color: var(--text-soft);
    font-size: 13.5px;
    line-height: 1.62;
    white-space: pre-wrap;
  }

  .answer__foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 9px 15px;
    border-top: 1px solid var(--border);
    color: var(--faint);
    font-size: 9.5px;
  }

  @media (max-width: 520px) {
    .answer {
      bottom: 92px;
      max-height: 50vh;
    }
  }
</style>
