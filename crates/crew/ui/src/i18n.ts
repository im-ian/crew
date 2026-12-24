import { josa, type Josa } from "./koParticle";
import { EN, KO, type MessageKey } from "./locales";

export type Locale = "ko" | "en";
export type { MessageKey };
export type Vars = Record<string, string | number>;
export type TFn = (key: MessageKey, vars?: Vars) => string;

const KEY = "crew.locale";

const DICTS: Record<Locale, { [K in MessageKey]: string }> = { ko: KO, en: EN };

export function loadLocale(): Locale {
  try {
    const v = localStorage.getItem(KEY);
    if (v === "en" || v === "ko") return v;
  } catch {
    /* private mode */
  }
  return "ko";
}

export function saveLocale(locale: Locale) {
  try {
    localStorage.setItem(KEY, locale);
  } catch {
    /* private mode */
  }
}

export function applyLocale(locale: Locale) {
  document.documentElement.lang = locale === "en" ? "en" : "ko";
}

/**
 * Fills `{name}` slots. `{name:이가}` also puts the Korean particle that
 * follows the value, so a string never fixes one after a slot.
 */
export function interpolate(template: string, vars?: Vars): string {
  if (!vars) return template;
  return template.replace(/\{(\w+)(?::(은는|이가|을를|과와|으로))?\}/g, (slot, name: string, pair?: Josa) => {
    if (vars[name] === undefined) return slot;
    const value = String(vars[name]);
    return pair ? value + josa(value, pair) : value;
  });
}

/**
 * `userName` is what the user set in Settings › Display. Where the app would
 * call them "나" or "You", it calls them by it instead.
 */
export function translate(
  locale: Locale,
  key: MessageKey,
  vars?: Vars,
  userName = "",
): string {
  if (key === "thread.you" && userName) return userName;
  const table = DICTS[locale] ?? DICTS.ko;
  return interpolate(table[key] ?? DICTS.ko[key] ?? key, vars);
}

/** The app's `t`: `locale`'s words, with the user called `userName` when set. */
export function makeT(locale: Locale, userName = "", touch = false): TFn {
  if (touch) return (key, vars) => dropShortcut(translate(locale, key, vars, userName));
  return (key, vars) => translate(locale, key, vars, userName);
}

/**
 * A label without the keyboard shortcut at its end ("검색 ⌘F" → "검색"), for
 * a touch screen, which has no keyboard to press it on.
 */
export function dropShortcut(text: string): string {
  return text.replace(/\s+[⌘⌥⌃⇧][^\s]*$/u, "");
}

/** A sentence's period already parts it from what follows, so no "요. ·". */
export function undot(line: string): string {
  return line.replace(/\. · /g, ". ");
}
