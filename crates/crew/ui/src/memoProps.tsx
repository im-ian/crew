import { memo, useRef, type ReactNode } from "react";

/** Says a prop draws the same, given the next render's props. */
export type SameProps<P> = { [K in keyof P]?: (prev: P[K], next: P[K], props: P) => boolean };

/** The same value, or a list of the same items. */
function alike(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  return Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((x, i) => Object.is(x, b[i]));
}

/** Two objects holding the same values, field by field, one level deep. */
export function sameFields<T extends object>(a: T, b: T): boolean {
  if (a === b) return true;
  const keys = Object.keys(a) as (keyof T)[];
  return keys.length === Object.keys(b).length && keys.every((k) => Object.is(a[k], b[k]));
}

/**
 * `memo` for a component whose caller makes new closures on each render: every
 * function prop is handed down as one that stays the same and calls the latest.
 * One that appears or goes away still redraws.
 *
 * Only for event handlers: a function called while drawing would not redraw
 * when what it returns changes.
 */
export function memoHandlers<P extends object>(Component: (props: P) => ReactNode, same: SameProps<P> = {}) {
  const Drawn = memo(Component as (props: object) => ReactNode, (prev, next) => {
    const a = prev as Record<string, unknown>;
    const b = next as Record<string, unknown>;
    for (const name of new Set([...Object.keys(a), ...Object.keys(b)])) {
      const eq = (same as Record<string, ((x: unknown, y: unknown, p: object) => boolean) | undefined>)[name];
      if (!(eq ? eq(a[name], b[name], next) : alike(a[name], b[name]))) return false;
    }
    return true;
  });
  return function Kept(props: P) {
    const latest = useRef(props as Record<string, unknown>);
    latest.current = props as Record<string, unknown>;
    const made = useRef(new Map<string, (...args: unknown[]) => unknown>());
    const passed: Record<string, unknown> = {};
    for (const [name, value] of Object.entries(props)) {
      if (typeof value !== "function") {
        passed[name] = value;
        continue;
      }
      let fn = made.current.get(name);
      if (!fn) {
        fn = (...args) => (latest.current[name] as ((...a: unknown[]) => unknown) | undefined)?.(...args);
        made.current.set(name, fn);
      }
      passed[name] = fn;
    }
    return <Drawn {...passed} />;
  };
}

/** The last value that drew differently, so a memo keyed on it holds. */
export function useKept<T>(value: T, same: (a: T, b: T) => boolean): T {
  const kept = useRef(value);
  if (!same(kept.current, value)) kept.current = value;
  return kept.current;
}
