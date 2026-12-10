<script lang="ts">
  import { ChevronRight, X } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { ui } from "$lib/api/store.svelte";
  import { ru } from "$lib/i18n/ru";
  import { DUR, motionOut, reveal, staggerList } from "$lib/ui/motion";
</script>

{#if ui.choice && !ui.onboarding}
  <div
    class="choice"
    role="dialog"
    aria-label={ru.choice.title}
    use:reveal={{ y: 12, scale: 0.985, duration: DUR.base }}
    out:motionOut={{ y: 8, duration: DUR.quick }}
  >
    <header class="choice__head">
      <div class="choice__titles">
        <span class="eyebrow">{ru.choice.title}</span>
        <p class="choice__prompt">{ui.choice.prompt}</p>
      </div>
      <button
        class="choice__close"
        aria-label={ru.common.cancel}
        title={ru.common.cancel}
        onclick={() => ui.resolveChoice(null)}
      >
        <Icon icon={X} role="sm" />
      </button>
    </header>

    <div class="choice__list" use:staggerList={{ selector: ".choice__item", y: 6 }}>
      {#each ui.choice.options as option}
        <button class="choice__item" onclick={() => ui.resolveChoice(option.index)}>
          <span class="choice__num mono">{option.index}</span>
          <span class="choice__label">{option.label}</span>
          <Icon icon={ChevronRight} role="sm" />
        </button>
      {/each}
    </div>

    <footer class="choice__foot">
      <span>{ru.choice.hint}</span>
      <span class="kbd">1–9</span>
    </footer>
  </div>
{/if}

<style>
  /* Центрирование — отступом: трансформацию занимает Motion. */
  .choice {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 96px;
    z-index: 46;
    display: flex;
    flex-direction: column;
    width: min(430px, calc(100vw - 32px));
    margin-inline: auto;
    border: 1px solid var(--signal-line);
    border-radius: var(--radius-xl);
    background: var(--surface-2);
    box-shadow:
      0 32px 80px rgba(0, 0, 0, 0.6),
      inset 0 1px 0 rgba(255, 255, 255, 0.045);
    overflow: hidden;
  }

  .choice__head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 14px;
    padding: 13px 13px 11px 15px;
    border-bottom: 1px solid var(--border);
  }

  .choice__prompt {
    margin: 6px 0 0;
    color: var(--text);
    font-size: 13px;
    line-height: 1.4;
    text-wrap: balance;
  }

  .choice__close {
    display: grid;
    place-items: center;
    width: 27px;
    height: 27px;
    flex: 0 0 27px;
    border: 1px solid transparent;
    border-radius: 7px;
    color: var(--faint);
    transition:
      color 130ms var(--ease-soft),
      border-color 130ms var(--ease-soft),
      background 130ms var(--ease-soft);
  }

  .choice__close:hover {
    border-color: var(--border);
    background: rgba(255, 255, 255, 0.04);
    color: var(--text);
  }

  .choice__list {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 7px;
    max-height: 40vh;
    overflow-y: auto;
  }

  .choice__item {
    display: flex;
    align-items: center;
    gap: 11px;
    min-height: 40px;
    padding: 0 10px;
    border: 1px solid transparent;
    border-radius: 9px;
    color: var(--text-soft);
    text-align: left;
    transition:
      background 130ms var(--ease-soft),
      border-color 130ms var(--ease-soft),
      color 130ms var(--ease-soft);
  }

  .choice__item:hover,
  .choice__item:focus-visible {
    border-color: var(--signal-line);
    background: var(--signal-soft);
    color: var(--text);
  }

  .choice__num {
    display: grid;
    place-items: center;
    width: 23px;
    height: 23px;
    flex: 0 0 23px;
    border: 1px solid var(--border);
    border-radius: 6px;
    color: var(--signal-bright);
    font-size: 9.5px;
  }

  .choice__label {
    flex: 1;
    font-size: 12px;
    line-height: 1.35;
  }

  .choice__foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 9px 14px;
    border-top: 1px solid var(--border);
    color: var(--faint);
    font-size: 9.5px;
  }

  @media (max-width: 520px) {
    .choice {
      bottom: 92px;
    }
  }
</style>
