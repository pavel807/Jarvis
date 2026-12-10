<script lang="ts">
  import { X } from "lucide-svelte";
  import Icon from "$lib/ui/Icon.svelte";
  import { ui } from "$lib/api/store.svelte";
  import { DUR, motionOut, reveal } from "$lib/ui/motion";
</script>

{#if !ui.mini && !ui.onboarding}
  <div class="toasts" aria-live="polite" aria-atomic="false">
    {#each ui.toasts as toast (toast.id)}
      <div
        class="toast"
        class:toast--success={toast.tone === "success"}
        class:toast--error={toast.tone === "error"}
        class:toast--warning={toast.tone === "warning"}
        role="status"
        use:reveal={{ x: 14, duration: DUR.base }}
        out:motionOut={{ x: 10, duration: DUR.quick }}
      >
        <span class="toast__dot" aria-hidden="true"></span>
        <div class="toast__body">
          <span class="toast__title">{toast.title}</span>
          {#if toast.text}<span class="toast__text">{toast.text}</span>{/if}
        </div>
        <button class="toast__close" aria-label="Закрыть" onclick={() => ui.dismissToast(toast.id)}>
          <Icon icon={X} role="xs" />
        </button>
      </div>
    {/each}
  </div>
{/if}

<style>
  .toasts {
    position: fixed;
    right: 18px;
    bottom: 90px;
    z-index: 88;
    display: flex;
    flex-direction: column;
    gap: 7px;
    width: min(320px, calc(100vw - 36px));
    pointer-events: none;
  }

  .toast {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    padding: 10px 10px 10px 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
    background: var(--surface-2);
    box-shadow: var(--shadow-2);
    pointer-events: auto;
  }

  .toast__dot {
    width: 6px;
    height: 6px;
    margin-top: 5px;
    flex: 0 0 6px;
    border-radius: 999px;
    background: var(--signal-bright);
  }

  .toast--success .toast__dot {
    background: var(--success);
  }

  .toast--error .toast__dot {
    background: var(--danger);
  }

  .toast--warning .toast__dot {
    background: var(--warning);
  }

  .toast__body {
    display: flex;
    flex-direction: column;
    gap: 2px;
    flex: 1;
    min-width: 0;
  }

  .toast__title {
    color: var(--text-soft);
    font-size: 11.5px;
    font-weight: 500;
    line-height: 1.35;
  }

  .toast__text {
    color: var(--faint);
    font-size: 10px;
    line-height: 1.4;
    overflow-wrap: anywhere;
  }

  .toast__close {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    flex: 0 0 24px;
    margin: -2px -2px 0 0;
    border-radius: 6px;
    color: var(--faint);
    transition:
      color 130ms var(--ease-soft),
      background 130ms var(--ease-soft);
  }

  .toast__close:hover {
    background: rgba(255, 255, 255, 0.05);
    color: var(--text);
  }

</style>
