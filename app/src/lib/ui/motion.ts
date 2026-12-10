/**
 * Движение интерфейса: одна библиотека (Motion) и один набор кривых.
 *
 * Кривые совпадают с CSS-токенами из app.css (--ease-out, --ease-in,
 * --ease-soft, --ease-spring), поэтому CSS-анимации и JS-анимации
 * считаются по одной формуле и интерфейс не дёргается на стыке.
 */
import { animate, cubicBezier, stagger } from "motion";

export type Easing = (t: number) => number;

/** Кривые: те же значения, что в app.css. */
export const EASE = {
  out: cubicBezier(0.22, 1, 0.36, 1),
  in: cubicBezier(0.55, 0, 1, 0.45),
  soft: cubicBezier(0.4, 0, 0.2, 1),
  spring: cubicBezier(0.34, 1.56, 0.64, 1),
} as const;

/** Длительности в секундах — те же, что --dur-* в app.css. */
export const DUR = {
  quick: 0.15,
  base: 0.24,
  slow: 0.34,
  sheet: 0.42,
} as const;

/** Система попросила меньше движения — тогда показываем сразу, без анимаций. */
export function reducedMotion(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

export interface RevealOptions {
  /** Подъём снизу, px. */
  y?: number;
  /** Сдвиг по горизонтали, px. */
  x?: number;
  /** Масштаб на старте. */
  scale?: number;
  /** Задержка перед стартом, секунды. */
  delay?: number;
  duration?: number;
  ease?: Easing;
}

/**
 * Появление элемента: он встаёт на место снизу, без «прыжка».
 */
export function revealIn(node: HTMLElement, options: RevealOptions = {}) {
  const {
    y = 8,
    x = 0,
    scale = 1,
    delay = 0,
    duration = DUR.slow,
    ease = EASE.out,
  } = options;

  if (reducedMotion()) return null;

  // Motion принимает независимые трансформации (x/y/scale) рядом с
  // обычными CSS-свойствами; его типы описывают это узко, поэтому
  // ключевые кадры приводим к общему виду.
  const keyframes = {
    opacity: [0, 1],
    ...(y ? { y: [y, 0] } : {}),
    ...(x ? { x: [x, 0] } : {}),
    ...(scale !== 1 ? { scale: [scale, 1] } : {}),
  };

  return animate(node, keyframes as never, { duration, ease, delay });
}

/**
 * Появление как action: срабатывает ровно в момент появления в DOM.
 */
export function reveal(node: HTMLElement, options: RevealOptions = {}) {
  const controls = revealIn(node, options);
  return {
    destroy() {
      controls?.stop();
    },
  };
}

export interface StaggerListOptions {
  /** Селектор элементов очереди внутри контейнера. */
  selector?: string;
  /** Подъём снизу, px. */
  y?: number;
  /** Сдвиг по горизонтали, px. */
  x?: number;
  /** Пауза между элементами, секунды. */
  gap?: number;
  duration?: number;
  ease?: Easing;
}

/**
 * Очередь появления: элементы встают на место по очереди.
 * Паузу между ними считает библиотека (stagger), а не вручную.
 */
export function staggerList(node: HTMLElement, options: StaggerListOptions = {}) {
  const {
    selector = ":scope > *",
    y = 6,
    x = 0,
    gap = 0.022,
    duration = DUR.base,
    ease = EASE.out,
  } = options;

  if (reducedMotion()) return;

  let stop: (() => void) | null = null;
  // Список собирается на следующем кадре — к этому моменту он полный.
  const frame = requestAnimationFrame(() => {
    const items = Array.from(node.querySelectorAll<HTMLElement>(selector));
    if (!items.length) return;
    const keyframes = {
      opacity: [0, 1],
      ...(y ? { y: [y, 0] } : {}),
      ...(x ? { x: [x, 0] } : {}),
    };
    const controls = animate(items, keyframes as never, {
      duration,
      ease,
      delay: stagger(gap) as unknown as number,
    });
    stop = () => controls.stop();
  });

  return {
    destroy() {
      cancelAnimationFrame(frame);
      stop?.();
    },
  };
}

/**
 * Переставить индикатор на активный пункт: он переезжает, а не
 * пересоздаётся — взгляд следит за линией, а не ищет её заново.
 */
export function slideTo(node: HTMLElement, x: number, instant = false): void {
  if (reducedMotion()) {
    node.style.transform = `translateX(${x}px)`;
    node.style.opacity = "1";
    return;
  }
  animate(
    node,
    { x, opacity: 1 } as never,
    instant ? { duration: 0 } : { duration: DUR.base, ease: EASE.out },
  );
}

export interface ExitOptions {
  y?: number;
  x?: number;
  duration?: number;
  ease?: Easing;
}

/**
 * Уход элемента. Кривую отдаём Svelte как `easing` — она считается
 * функцией Motion, поэтому выход совпадает с появлением по ощущению.
 */
export function motionOut(_node: HTMLElement, options: ExitOptions = {}) {
  const { y = 6, x = 0, duration = DUR.base, ease = EASE.in } = options;

  // Система просит меньше движения — элемент просто исчезает.
  if (reducedMotion()) {
    return {
      duration: 0,
      css: (t: number) => `opacity: ${t};`,
    };
  }

  return {
    duration: duration * 1000,
    easing: ease,
    css: (t: number) => {
      const transform = [
        x ? `translateX(${(1 - t) * x}px)` : "",
        y ? `translateY(${(1 - t) * y}px)` : "",
      ]
        .filter(Boolean)
        .join(" ");
      return transform
        ? `opacity: ${t}; transform: ${transform};`
        : `opacity: ${t};`;
    },
  };
}

/**
 * Увести элемент и дождаться конца — для последовательных сцен
 * (сначала уходит старый экран, потом приходит новый).
 */
export async function dismiss(
  node: HTMLElement,
  options: ExitOptions = {},
): Promise<void> {
  if (reducedMotion()) return;
  const { y = 6, duration = DUR.quick, ease = EASE.in } = options;
  await animate(node, { opacity: [1, 0], y: [0, -y] } as never, {
    duration,
    ease,
  }).finished;
}
