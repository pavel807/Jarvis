<script lang="ts">
  import type { ComponentType } from "svelte";

  /**
   * Единая шкала иконок.
   *
   * Раньше размеры и толщины линий гуляли по интерфейсу (11…20 px,
   * stroke 1.4…2.6) — рядом стоящие иконки выглядели как из разных
   * наборов. Теперь у иконки есть роль, и роль задаёт и размер, и
   * толщину: одна оптическая шкала на всё приложение.
   */
  export type IconRole = "xs" | "sm" | "md" | "lg";

  const SIZES: Record<IconRole, number> = { xs: 12, sm: 14, md: 16, lg: 20 };
  const STROKES: Record<IconRole, number> = { xs: 1.8, sm: 1.75, md: 1.7, lg: 1.6 };

  interface Props {
    /** Иконка из lucide-svelte. */
    icon: ComponentType;
    role?: IconRole;
    /** Переопределение толщины — только для сплошных глифов (стоп, play). */
    strokeWidth?: number;
    /** Сплошная заливка — для кнопок-состояний. */
    fill?: string;
    class?: string;
  }

  let {
    icon: Glyph,
    role = "md",
    strokeWidth,
    fill,
    class: className = "",
  }: Props = $props();
</script>

<Glyph
  size={SIZES[role]}
  strokeWidth={strokeWidth ?? STROKES[role]}
  fill={fill ?? "none"}
  class={className}
/>
