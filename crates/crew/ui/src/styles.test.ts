import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { DANCE_MS } from "./botSignals";

// Vitest stubs a CSS import, so `?raw` arrives empty and the brace check
// would pass on nothing. Read the file the build actually ships.
const source = readFileSync(new URL("./styles.css", import.meta.url), "utf8");

/**
 * tsc and the other tests never read the stylesheet, and a brace lost while
 * merging two branches left the phone block open: Vite failed to build and
 * the phone got the desktop layout. Comments and strings are skipped.
 */
describe("styles.css", () => {
  it("keeps iOS from resizing chat text with the width of its box", () => {
    const html = source.match(/^html \{[^}]*text-size-adjust[^}]*\}/m)?.[0] ?? "";
    expect(html).toMatch(/\s-webkit-text-size-adjust:\s*100%;/);
    expect(html).toMatch(/\stext-size-adjust:\s*100%;/);
  });

  it("keeps what sits on a bookmark fill visible where the fill is white", () => {
    expect(source.match(/--bookmark:[^;]*;/g)).toEqual(["--bookmark: var(--ink);"]);
    const filled = [...source.matchAll(/\{[^{}]*background: var\(--bookmark\);[^{}]*\}/g)];
    expect(filled.length).toBe(2);
    for (const [rule] of filled) expect(rule).toContain("color: var(--bg);");
  });

  it("puts no margin above or under a title in a dialog's head", () => {
    // The head centers the title with its margins, so one side's margin moves
    // the words off the buttons beside them.
    const rules = source.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g);
    const titled = /(\.dialog(-head)?|-dialog|-modal)(?![\w-])[^,]*(\sh3|\.dialog-title)(?![\w-])|^\s*\.dialog-title(?![\w-])/;
    const margin = /(^|;|\s)margin(-top|-bottom|-block[\w-]*)?:(?!\s*0\s*(;|$))/;
    const offending = [...rules]
      .filter(([, selector, body]) => selector.split(",").some((s) => titled.test(s)) && margin.test(body.trim()))
      .map(([, selector]) => selector.trim());
    expect(offending).toEqual([]);
  });

  it("keeps a confirm above a sheet and a window, with one scrim", () => {
    const root = source.slice(source.indexOf(":root {"), source.indexOf("}", source.indexOf(":root {")));
    expect(root).toMatch(/--z-window:\s*25/);
    expect(root).toMatch(/--z-sheet:\s*30/);
    expect(root).toMatch(/--z-confirm:\s*100/);
    expect(source).toMatch(/\.overlay\s*\{[^}]*z-index:\s*var\(--z-sheet\)/);
    expect(source).toMatch(/\.modal\s*\{[^}]*z-index:\s*var\(--z-window\)/);
    expect(source).toMatch(/\.confirm-over > \.modal\s*\{[^}]*z-index:\s*var\(--z-confirm\)/);
    expect(source).toMatch(/body:has\(\.confirm-over\) :is\(\.overlay\.open, \.rail-scrim, \.modal\.open\)/);
    const phone = source.slice(
      source.indexOf("@media (max-width: 640px), (hover: none) and (max-height: 500px) {\n  :root {"),
    );
    const phoneRoot = phone.slice(0, phone.indexOf("}"));
    expect(phoneRoot).toMatch(/--z-sheet:\s*45/);
    expect(phoneRoot).toMatch(/--z-window:\s*50/);
    expect(phoneRoot).not.toMatch(/--z-confirm:\s*\d/);
  });

  it("gives the rail, the secrets and the archive one search field", () => {
    for (const file of ["Sidebar", "SecretSettings", "ArchivePane"]) {
      const tsx = readFileSync(new URL(`./components/${file}.tsx`, import.meta.url), "utf8");
      expect(tsx, file).toMatch(/<label className="search-field[ "]/);
    }
    const field = source.match(/^\.search-field > input \{[^}]*\}/m)?.[0] ?? "";
    expect(field).toContain("border-radius: var(--radius-pill);");
    expect(field).toContain("background: var(--field);");
    // The sheets keep only their width or height; the look is the shared one.
    for (const sel of [".vault-search", ".archive-search"]) {
      const own = source.match(new RegExp(`^\\${sel} \\{[^}]*\\}`, "m"))?.[0] ?? "";
      expect(own, sel).not.toMatch(/border|background/);
    }
    // iOS zooms into a focused field under 16px: the shared field is on the phone's list.
    expect(source).toMatch(/\.textin,\n\s*\.search-field > input,/);
  });

  // A one-class rule loses to `.ctx button`, and "Delete bot" was in the plain ink.
  it("draws a deleting row in red, words and icon, and a greyed one faint", () => {
    const at = (rule: string) => {
      expect(source, rule).toContain(rule);
      return source.indexOf(rule);
    };
    const plain = at(".ctx button {");
    const red = at(".ctx button.ctx-remove { color: var(--blocked); }");
    expect(red).toBeGreaterThan(plain);
    expect(at(".ctx button:disabled { color: var(--faint);")).toBeGreaterThan(red);
    at(".ctx-remove > .ctx-ico,\n.ctx button:disabled > .ctx-ico { color: inherit; }");
  });

  // Dark --line is nearly --menu's own grey, so the rules in a menu were there and could not be seen.
  it("draws the rules in a menu with --menu-line, and its outer edge with --line", () => {
    const rules = [...source.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)];
    const body = (sel: string) => rules.filter(([, s]) => s.trim() === sel).map(([, , b]) => b).join();
    for (const sel of [".ctx-sep", ".plus-menu-sep", ".snooze-sep", ".lead-pick-sep", ".input-link-sep"]) {
      expect(body(sel), sel).toContain("background: var(--menu-line);");
    }
    expect(body(".sub-group + .sub-group")).toContain("border-top: 1px solid var(--menu-line);");
    expect(body(".model-pick-col + .model-pick-col")).toContain("border-left: 1px solid var(--menu-line);");
    for (const sel of [".ctx", ".plus-menu", ".mention-menu", ".sub-pop"]) {
      expect(body(sel), sel).toContain("border: 1px solid var(--line);");
    }
    expect(source.match(/^ {2}--menu-line: [^;]+;/gm)).toEqual([
      "  --menu-line: color-mix(in srgb, var(--ink) 14%, transparent);",
      "  --menu-line: var(--line);",
    ]);
  });

  it("sets the first row of tabs and the segments in the well, not the rows under a tab", () => {
    const rule = (sel: string) => source.match(new RegExp(`^\\${sel} \\{[^}]*\\}`, "m"))?.[0] ?? "";
    for (const sel of [".seg", ".pane-tabs"]) {
      expect(rule(sel), sel).toContain("background: var(--track);");
      expect(rule(sel), sel).toContain("1px solid var(--track-line)");
    }
    expect(rule(".settings-nav")).toContain("background: var(--track-deep);");
    // The secrets tabs, a sheet's names and the archive's filter: pills, no well.
    for (const sel of [".vault-tabs", ".file-sheets"]) expect(rule(sel), sel).not.toContain("--track");
    expect(source).toContain(".vault-tabs, .pill-tabs { display: flex; gap: 2px; }");
    expect(source).not.toContain("archive-seg");
  });

  it("sets the boxes to type in on the field tokens, not the page color", () => {
    for (const sel of [".textin, textarea.textin, select.textin", ".member-picker", ".answer-num", ".answer-order-row", ".answer-pickbox"]) {
      const at = source.indexOf(`\n${sel} {`);
      expect(at, sel).toBeGreaterThan(-1);
      const body = source.slice(at, source.indexOf("}", at));
      expect(body, sel).toContain("var(--input-bg)");
      expect(body, sel).toContain("1px solid var(--input-line)");
    }
    const themes = [source.match(/^:root \{[^}]*\}/m)?.[0] ?? "", source.match(/^html\[data-theme="light"\] \{[^}]*\}/m)?.[0] ?? ""];
    for (const t of themes) for (const token of ["--input-bg:", "--input-line:"]) expect(t, token).toContain(token);
  });

  it("lays the four sheet tabs in four columns, with no five-column rule left", () => {
    const rule = (sel: string) => source.match(new RegExp(`^${sel.replace(/\./g, "\\.")} \\{[^}]*\\}`, "m"))?.[0] ?? "";
    expect(rule(".pane-tabs")).toContain("grid-template-columns: repeat(4, minmax(0, 1fr));");
    expect(source).not.toContain(".pane-tabs.five");
    // A nested sub bot drops its indent and tree line on the folded rail.
    expect(rule(".rail-row.compact.sub-nested")).toContain("margin-left: 0;");
    expect(source).toMatch(/\.rail-row\.compact\.sub-nested::before,\n\.rail-row\.compact\.sub-nested::after \{ display: none; \}/);
  });

  it("lifts the picked tab out of the well softly, not as a black pill", () => {
    const rule = (sel: string) => source.match(new RegExp(`^\\${sel.replace(/ /g, "\\s")} \\{[^}]*\\}`, "m"))?.[0] ?? "";
    for (const sel of [".seg button.on", ".pane-tabs button.on", ".settings-nav button.on"]) {
      expect(rule(sel), sel).toContain("background: var(--track-on);");
      expect(rule(sel), sel).toContain("color: var(--track-on-ink);");
      expect(rule(sel), sel).not.toContain("var(--btn)");
    }
    // The settings column is one quiet step off the page, cut by the plain line.
    expect(rule(".settings-nav")).toContain("border-right: 1px solid var(--line);");
    // Both themes carry the whole set, so the well never falls back to nothing.
    const themes = [source.match(/^:root \{[^}]*\}/m)?.[0] ?? "", source.match(/^html\[data-theme="light"\] \{[^}]*\}/m)?.[0] ?? ""];
    for (const t of themes)
      for (const token of ["--track:", "--track-deep:", "--track-line:", "--track-on:", "--track-on-ink:", "--track-on-shadow:"])
        expect(t, token).toContain(token);
  });

  // A token nobody defines drops its whole declaration without a word: the login
  // window lost its padding to a `--space-3`. A `var()` with a fallback is fine.
  it("uses no token that is not defined", () => {
    const dir = new URL(".", import.meta.url);
    const files = readdirSync(dir, { recursive: true, encoding: "utf8" }).filter(
      (f) => /\.(css|tsx?)$/.test(f) && !/\.test\.tsx?$/.test(f),
    );
    const texts = files.map((f) => [f, readFileSync(new URL(f.replace(/\\/g, "/"), dir), "utf8").replace(/\/\*[\s\S]*?\*\//g, (c) => c.replace(/[^\n]/g, ""))] as const);
    // Declared in a stylesheet, or set from code: `style={{ ["--x" as string]: … }}`, `setProperty("--x", …)`.
    const known = new Set(
      texts.flatMap(([f, text]) =>
        [...text.matchAll(f.endsWith(".css") ? /(--[\w-]+)\s*:/g : /["'`](--[\w-]+)["'`]/g)].map((m) => m[1]),
      ),
    );
    const missing = texts.flatMap(([f, text]) =>
      [...text.matchAll(/var\(\s*(--[\w-]+)\s*\)/g)]
        .filter((m) => !known.has(m[1]))
        .map((m) => `${f}:${text.slice(0, m.index).split("\n").length} ${m[1]}`),
    );
    expect(known.size).toBeGreaterThan(100);
    expect(missing).toEqual([]);
  });

  it("closes every block it opens", () => {
    const css = source
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'/g, "");
    let depth = 0;
    let line = 1;
    for (const ch of css) {
      if (ch === "\n") line++;
      if (ch === "{") depth++;
      if (ch === "}") depth--;
      if (depth < 0) throw new Error(`a block closes before it opens near line ${line}`);
    }
    expect(depth, "a block is left open").toBe(0);
  });

  it("keeps the model line on a phone, under the name, off the header buttons", () => {
    const phone = source.slice(source.indexOf("---------- Phone ----------"));
    const run = phone.match(/header \.head-run\s*\{[^}]*\}/);
    expect(run, "the phone rule for .head-run").not.toBeNull();
    expect(run![0]).not.toMatch(/display:\s*none/);
    expect(run![0]).toMatch(/order:\s*2/);
    expect(run![0]).toMatch(/flex:\s*1 0 100%/);
    expect(run![0]).toMatch(/max-width:\s*100%/);
    // The name and the status share the first line; the run line takes the next.
    // Scoped to the chat header, so a lead row's status is left alone.
    expect(phone).toMatch(/header \.head-identity\s*\{[^}]*flex-wrap:\s*wrap/);
    const status = phone.match(/header \.head-status\s*\{[^}]*\}/);
    expect(status, "the phone rule for .head-status").not.toBeNull();
    expect(status![0]).toMatch(/order:\s*1/);
    expect(status![0]).toMatch(/flex:\s*1 1 0/);
    expect(phone).toMatch(/header \.head-identity:has\(\.head-status\) \.who-btn\s*\{[^}]*max-width:\s*calc\(100% - 4\.5em\)/);
    // Header padding is the safe-area inset's neighbor. This change does not touch it.
    expect(phone).toMatch(/header\s*\{[^}]*padding:\s*var\(--space-6\) var\(--space-8\) 0 var\(--space-6\)/);
  });

  it("gives the picture overlay a full screen and a finger-sized bar on a phone", () => {
    const phone = source.slice(source.indexOf("---------- Phone ----------"));
    expect(phone).toMatch(/\.img-preview\s*\{[^}]*height:\s*var\(--phone-h\)/);
    // The chat bar is lifted over the scrim, so the overlay is the whole screen and leaves the bar its room.
    expect(phone).toMatch(/\.img-preview\s*\{[^}]*calc\(var\(--preview-composer, 0px\) \+ 12px\)/);
    expect(phone).not.toMatch(/\.img-preview\.has-composer\s*\{[^}]*height:/);
    expect(phone).toMatch(/\.img-preview:not\(\.has-composer\)\s*\{[^}]*calc\(20px \+ var\(--safe-bottom\)\)/);
    expect(phone).toMatch(/\.img-preview-bar button\s*\{[^}]*min-width:\s*44px/);
    // The close sits in that bar, so a phone rule does not pin it under the notch or resize it on its own.
    expect(phone).not.toMatch(/\.img-preview-close\s*\{[^}]*top:/);
    expect(phone).not.toMatch(/\.img-preview-close\s*\{[^}]*width:/);
    // A mention or + menu pops into the picture, so it has to paint over the scrim.
    expect(source).toMatch(
      /html:has\(\.img-preview\.has-composer\) :is\(\.mention-menu, \.plus-menu\)\s*\{[^}]*z-index:\s*90/,
    );
  });

  it("draws every close control the same, 36px with a 44px press, on a phone", () => {
    const phone = source.slice(source.indexOf("@media (max-width: 640px), (hover: none) and (max-height: 500px) {\n  :root {"));
    expect(phone).toMatch(/\.close-btn\s*\{[^}]*--close-size:\s*36px/);
    expect(phone).toMatch(/\.close-btn::after\s*\{[^}]*inset:\s*-4px/);
    // One rule sizes the button; the sheets and the picture overlay add none of their own.
    expect(source).toMatch(/\.close-btn\s*\{[^}]*width:\s*var\(--close-size\)/);
    expect(source).not.toMatch(/\.sheet-close\b/);
    // A dialog's title bar shows it on a phone only.
    expect(source).toMatch(/\n\.dialog-close\s*\{[^}]*display:\s*none/);
    expect(phone).toMatch(/\.dialog-close\s*\{[^}]*display:\s*grid/);
  });

  it("keeps every phone overlay's title bar clear of the notch and the side edges", () => {
    const phone = source.slice(source.indexOf("@media (max-width: 640px), (hover: none) and (max-height: 500px) {\n  :root {"));
    // A sheet: the top edge's inset plus the same gap, and the side insets.
    expect(phone).toMatch(
      /\.sheet,\s*\.agent-sheet\s*\{[^}]*padding:\s*calc\(var\(--space-12\) \+ var\(--safe-top\)\)\s*calc\(var\(--space-16\) \+ var\(--safe-right\)\)\s*calc\(var\(--space-16\) \+ var\(--safe-bottom\)\)\s*calc\(var\(--space-16\) \+ var\(--safe-left\)\)/,
    );
    // A panel's bar (the room already holds the insets): the same gap on top.
    expect(phone).toMatch(/\.peek-head\s*\{[^}]*padding-top:\s*var\(--space-12\)/);
    // A dialog: below the top inset (its height), the same gap, and the side insets, settings too.
    expect(phone).toMatch(/\.modal \.dialog,[^{]*\{[^}]*padding-top:\s*var\(--space-12\)/);
    expect(phone).toMatch(/\.modal \.dialog\.settings-dialog\s*\{[^}]*padding-left:\s*var\(--safe-left\)/);
    expect(phone).toMatch(/\.modal \.dialog\.settings-dialog\s*\{[^}]*padding-right:\s*var\(--safe-right\)/);
    expect(phone).toMatch(/\.modal \.dialog\.settings-dialog\s*\{[^}]*height:\s*calc\(var\(--phone-h\) - var\(--safe-top\)/);
  });

  it("centers one composer line on the plus and send buttons at every chat size", () => {
    const desktop = source.slice(0, source.indexOf("---------- Phone ----------"));
    const rule = desktop.match(/\.composer-input\s*\{[^}]*\}/);
    expect(rule, "desktop .composer-input").not.toBeNull();
    // The line is 1.4em. What is left of the button is split above and below,
    // so a smaller chat size does not leave the glyphs sitting high.
    expect(rule![0]).toMatch(
      /padding:\s*max\(0px, calc\(\(var\(--control-h\) - var\(--chat-leading, 1\.4\) \* 1em\) \/ 2\)\) var\(--space-4\)/,
    );
    expect(rule![0]).toMatch(/line-height:\s*var\(--chat-leading, 1\.4\)/);
    expect(rule![0]).toMatch(/min-height:\s*var\(--control-h\)/);
    // A phone keeps its own buttons (36px) and the same idea. This does not change that.
    const phone = source.slice(source.indexOf("---------- Phone ----------"));
    expect(phone).toMatch(/\.composer-input\s*\{[^}]*min-height:\s*36px/);
    expect(phone).toMatch(/padding-top:\s*max\(3px, calc\(\(36px - var\(--chat-leading, 1\.4\) \* 1em\) \/ 2\)\)/);
    expect(phone).toMatch(/padding-bottom:\s*max\(3px, calc\(\(36px - var\(--chat-leading, 1\.4\) \* 1em\) \/ 2\)\)/);
    // Answering a card folds the field to that same one line, desktop and phone.
    expect(desktop).toMatch(/\.composer-input\.is-resting\s*\{[^}]*max-height:\s*var\(--control-h\)/);
    expect(phone).toMatch(/\.composer-input\.is-resting\s*\{[^}]*max-height:\s*36px/);
  });

  it("grows the phone plus menu for a finger and leaves the desktop menu", () => {
    const desktop = source.slice(0, source.indexOf("---------- Phone ----------"));
    const phone = source.slice(source.indexOf("---------- Phone ----------"));
    expect(phone).toMatch(/\.plus-menu button\s*\{[^}]*min-height:\s*36px/);
    expect(phone).toMatch(/\.plus-menu button\s*\{[^}]*font-size:\s*15px/);
    expect(phone).toMatch(/\.plus-menu-icon svg\s*\{[^}]*width:\s*17px;\s*height:\s*17px/);
    expect(phone).not.toMatch(/\.plus-menu\s*\{[^}]*min-width:/);
    expect(desktop).toMatch(/\.plus-menu\s*\{[^}]*min-width:\s*168px/);
    expect(desktop).toMatch(/\.plus-menu\s*\{[^}]*padding:\s*var\(--space-4\)/);
    expect(phone).toMatch(/\.attach-btn\s*\{[^}]*width:\s*36px;\s*height:\s*36px/);
    expect(phone).not.toMatch(/\.attach-btn\s*\{[^}]*width:\s*44px/);
    expect(desktop).toMatch(/\.plus-menu button\s*\{[^}]*font-size:\s*var\(--text-lg\)/);
    expect(desktop).toMatch(/\.plus-menu-icon\s*\{[^}]*width:\s*16px;\s*height:\s*16px/);
    expect(desktop).toMatch(/\.plus-menu-sep\s*\{[^}]*height:\s*1px/);
    expect(desktop).toMatch(/\.attach-btn\s*\{[^}]*width:\s*32px;\s*height:\s*32px/);
  });

  it("keeps headings and buttons heavier than the body by the same step", () => {
    expect(source).toMatch(/--btn-weight:\s*600;/);
    expect(source).toMatch(/font-weight:\s*calc\(var\(--btn-weight\) \+ var\(--weight-shift, 0\)\)/);
    expect(source).toMatch(/\.bubble \{[^}]*font-weight:\s*calc\(400 \+ var\(--weight-shift, 0\)\)/);
    expect(source).toMatch(/\.composer-input \{[^}]*font-weight:\s*calc\(400 \+ var\(--weight-shift, 0\)\)/);
    expect(source).toMatch(
      /\.bubble\.md h1[^}]*font-weight:\s*calc\(650 \+ var\(--weight-shift, 0\)\)/,
    );
  });

  it("plays the success dance a few times, never as a loop, then stops for the calm smile", () => {
    const dance = source.match(/\.avatar-face\.is-success\s*\{[^}]*animation:\s*avatar-cheer\s+([\d.]+)s[^}]*\}/);
    expect(dance, "the success rule").not.toBeNull();
    const rule = dance![0];
    expect(rule).toContain("animation-iteration-count: var(--mood-count, 3)");
    // The JS moment that swaps in calm has to match the passes the CSS plays.
    expect(Math.round(Number(dance![1]) * 3 * 1000)).toBeLessThanOrEqual(DANCE_MS);
    expect(DANCE_MS).toBeLessThan(Number(dance![1]) * 3 * 1000 + 300);
    // Nothing else (the phone block included) makes the dance repeat again.
    expect(source.match(/\.avatar-face\.is-success\s*\{[^}]*animation/g)).toHaveLength(1);
    expect(source).not.toMatch(/is-success[^{]*\{[^}]*infinite/);
    // Calm wears the same eyes and carries no animation of its own.
    expect(source).toMatch(/\.avatar-face\.is-calm \.avatar-pill/);
    expect(source).toMatch(/\.avatar-face\.is-calm \.avatar-arc/);
    expect(source).not.toMatch(/\.avatar-face\.is-calm[^{]*\{[^}]*animation/);
  });

  it("keeps the success dance off for people who ask for less motion", () => {
    const reduced = source.slice(source.indexOf("@media (prefers-reduced-motion: reduce)", source.indexOf("@keyframes avatar-snooze")));
    expect(reduced.slice(0, reduced.indexOf("}"))).toContain(".avatar-face.is-success,");
  });
  it("fills a question card to the message column through 820px, then stops at 640px", () => {
    // The thread is already the column's container, so a side panel or a split
    // measures that column and not the window.
    expect(source).toMatch(/\.thread\s*\{[^}]*container-type:\s*inline-size/);
    expect(source).toMatch(/\.choice-card\s*\{[^}]*max-width:\s*min\(100%,\s*640px\)/);
    expect(source).toMatch(
      /\.channel-msg:has\(\.choice-card\.is-pending\):not\(:has\(\.secret-card, \.acct\)\)\s*\{[^}]*width:\s*min\(640px,\s*calc\(100% - var\(--face-col, 42px\)\)\)/,
    );
    expect(source).toMatch(/\.choice-stack\s*\{[^}]*width:\s*100%/);
    expect(source).not.toMatch(/\.choice-card\s*\{[^}]*560px/);
    expect(source).not.toMatch(/\.choice-stack\s*\{[^}]*560px/);
    expect(source).not.toMatch(/\.choice-stack\s*\{[^}]*max-content/);
    const at = source.indexOf("@container (max-width: 820px)");
    expect(at).toBeGreaterThan(0);
    const narrow = source.slice(at, at + 800);
    expect(narrow).toContain(".thread .channel-msg:has(.choice-card)");
    expect(narrow).toContain(".choice-stack");
    expect(narrow).toMatch(/width:\s*100%/);
    expect(narrow).toMatch(/max-width:\s*none/);
    // A phone column is under 820px, so the container rule fills it. The phone
    // block does not put the 560px cap back.
    const phone = source.slice(source.indexOf("@media (max-width: 640px), (hover: none) and (max-height: 500px) {\n  :root {"));
    expect(phone).not.toMatch(/\.choice-card[^{]*\{[^}]*560px/);
    expect(phone).not.toMatch(/\.choice-stack[^{]*\{[^}]*560px/);
  });
  it("lets a bot's balloons fill a touch screen's column of 820px and under, and keeps 72% elsewhere", () => {
    // On a phone a message without a card stopped at 72% of the row, so it
    // was narrower than the one above it that carried a card.
    expect(source).toMatch(/^\.channel-msg \{[^}]*max-width:\s*min\(72%,\s*calc\(100% - var\(--face-col, 42px\)\)\)/m);
    const at = source.indexOf("@media (hover: none) {\n  @container (max-width: 820px) {");
    expect(at).toBeGreaterThan(-1);
    const touch = source.slice(at, source.indexOf("\n}\n", at));
    expect(touch).toMatch(/\.thread \.channel-msg \{\s*max-width:\s*calc\(100% - var\(--face-col, 42px\)\);\s*\}/);
    // A narrow desktop column (a side panel, a split) keeps the cap: its
    // balloons fill nothing, so the hover chip beside them keeps its room.
    const narrow = source.slice(
      source.indexOf("@container (max-width: 820px)"),
      source.indexOf("\n}\n", source.indexOf("@container (max-width: 820px)")),
    );
    expect(narrow).not.toMatch(/\.thread \.channel-msg \{/);
    // The user's own balloons keep their cap.
    expect(touch).not.toMatch(/\.row\.me/);
    expect(source).toMatch(/\.row\.me \.bubble \{\s*max-width:\s*72%/);
  });
  it("lets a chip-less wait balloon use the row, and keeps the phone's own width", () => {
    // A narrow desktop column is still a wide window, so the 640px rule never
    // saw it and 72% wrapped the sentence with room to spare.
    expect(source).toMatch(
      /\.thread \.row\.them\.asked-row \.channel-msg \{\s*max-width:\s*calc\(100% - var\(--face-col, 42px\)\);\s*\}/,
    );
    const phone = source.slice(
      source.indexOf("@media (max-width: 640px), (hover: none) and (max-height: 500px) {\n  .thread {\n    --face-col: 0px;"),
    );
    expect(phone).toMatch(
      /\.thread \.row\.them\.asked-row \.channel-msg \{\s*max-width:\s*calc\(100% - 32px - var\(--face-col\)\);\s*\}/,
    );
    // The folding line may use the gap beside it. A touch screen does not need this.
    expect(source).toMatch(/@media \(hover: hover\) \{\s*\.thread \.bubble-row:has\(> \.bubble\.streaming\.compacting\)/);
  });
  it("drops the face column on a phone, keeping a face only where the bot works", () => {
    const at = source.indexOf("@media (max-width: 640px), (hover: none) and (max-height: 500px) {\n  .thread {\n    --face-col: 0px;");
    expect(at).toBeGreaterThan(-1);
    const phone = source.slice(at, source.indexOf("\n}\n", at));
    expect(phone).toMatch(/\.thread \.row\.them:not\(\.face-now\):not\(\.asked-row\) > \.msg-avatar \{\s*display: none;/);
    expect(phone).toMatch(/\.thread \.row\.them\.cont \.channel-who \{\s*display: none;/);
    expect(phone).toMatch(/\.who-face \{\s*width: 18px;\s*height: 18px;/);
    // A finger has no chip beside the balloon, so only a little room stays.
    expect(source).toMatch(/@media \(max-width: 640px\) and \(hover: none\), \(hover: none\) and \(max-height: 500px\) \{\s*\.thread \{\s*--face-col: var\(--space-20\);/);
  });
  it("grows a stacked question with the window, up to 720px, and to 80% of a phone", () => {
    // The step scrolls, and its title and close stay put while it does.
    expect(source).toMatch(/\.choice-steps > \.choice-q\s*\{[^}]*max-height:\s*clamp\(360px,\s*60vh,\s*720px\)/);
    expect(source).toMatch(/\.choice-steps > \.choice-q > \.choice-head\s*\{[^}]*position:\s*sticky/);
    // A phone uses most of the screen, so a picture question is not a short
    // box fighting the page. It still stops at the desktop cap.
    expect(source).toMatch(
      /@media \(max-width: 640px\), \(hover: none\) and \(max-height: 500px\) \{\s*\.choice-steps > \.choice-q \{\s*max-height:\s*min\(80dvh,\s*720px\)/,
    );
    expect(source).toMatch(/\.choice-steps > \.choice-q\.is-away\s*\{[^}]*pointer-events:\s*none/);
    // A step turned away takes no height, so the card is as tall as the step
    // in front and not as tall as the largest of them.
    expect(source).toMatch(/\.choice-steps > \.choice-q\.is-away\s*\{[^}]*max-height:\s*0;[^}]*overflow:\s*hidden/);
    // A comparison and a secret card are not given this cap. A picture keeps its own frame.
    expect(source).not.toMatch(/\.choice-compare\s*\{[^}]*max-height:\s*360px/);
    // A compare card hovers with the option row's mix. --hover is one step
    // off --elevated, so it did not show on a dark card.
    expect(source).toMatch(/\.choice-cmp \.is-hot\s*\{[^}]*var\(--option-mix-hover/);
    expect(source).not.toMatch(/\.choice-cmp \.is-hot\s*\{[^}]*background:\s*var\(--hover\)/);
    // `th, td { border: 0 }` would zero the used width if it won, so the
    // ring is declared on the element and the class together.
    expect(source).toMatch(
      /\.choice-cmp th\.choice-cmp-col,\s*\.choice-cmp td\.choice-cmp-cell\s*\{[^}]*border-style:\s*solid/,
    );
    // Snap past the row name and both 8px gaps. Padding by the name alone
    // stopped 16px in and covered the first card's left edge.
    expect(source).toMatch(
      /\.choice-cmp-wrap\s*\{[^}]*scroll-padding-left:\s*calc\(var\(--cmp-key,\s*0px\)\s*\+\s*2\s*\*\s*var\(--space-8\)\)/,
    );
    expect(source).not.toMatch(/\.secret-card\s*\{[^}]*max-height/);
  });

  it("keeps the lead's star whole in the @ menu when a long name is cut", () => {
    expect(source).toMatch(/\.lead-mark\s*\{[^}]*flex-shrink:\s*0/);
    expect(source).toMatch(/\.mention-name\s*\{[^}]*text-overflow:\s*ellipsis/);
    expect(source).toMatch(/\.mention-item \.mention-lead\s*\{[^}]*margin-right:\s*-4px/);
  });
  it("writes the island's key hint small and quiet beside Go, not as a button of its own", () => {
    expect(source).toMatch(/\.island-key\s*\{[^}]*margin-left:\s*6px/);
    expect(source).toMatch(/\.island-key\s*\{[^}]*background:\s*none/);
  });
  it("keeps a drag on a bubble's words, so the padding is not a blank selected line", () => {
    const box = source.match(/^\.bubble \{[^}]*\}/m)?.[0] ?? "";
    expect(box).toContain("-webkit-user-select: none;");
    expect(box).toContain("user-select: none;");
    expect(source).toContain(
      ".bubble :is(p, li, h1, h2, h3, h4, h5, h6, blockquote, pre, code, td, th) {\n  -webkit-user-select: text;\n  user-select: text;\n}",
    );
  });

  it("selects only the words a person copies, and leaves the chrome alone", () => {
    expect(source).toMatch(/html,\s*html \* \{\s*-webkit-user-select: none;\s*user-select: none;/);
    expect(source).toContain(
      ".bubble :is(p, li, h1, h2, h3, h4, h5, h6, blockquote, pre, code, td, th) * {\n  -webkit-user-select: text;\n  user-select: text;\n}",
    );
    expect(source).toMatch(/\[contenteditable="true"\][\s\S]*user-select: text;/);
    expect(source).toMatch(/\.choice-title,\s*\.choice-card-title,\s*\.md:not\(\.bubble\)/);
    expect(source).toMatch(/\.file-src,\s*\.file-view :is\(\.file-name, \.file-dir\)/);
    expect(source).toMatch(/\.field-error,\s*\.mobile-error/);
    expect(source).toMatch(/\.tool-args,\s*\.tool-row-summary/);
    expect(source).toMatch(
      /\.attach-error-lines,\s*\.update-banner-error,\s*\.apply-note\.is-error,\s*\.vault-error,\s*\.secret-error,\s*\.ng-error,\s*\.pair-error,\s*\.plan-usage-error,\s*\.remote-card-error,\s*\.secret-use-cmd,\s*\.cmd-pill/,
    );
    expect(source).toMatch(
      /button:is\(\s*\.attach-error-lines,[\s\S]*\.cmd-pill\s*\) button \* \{\s*-webkit-user-select: none;\s*user-select: none;/,
    );
    // A chip in the field stays one unit. The bubble's own line stays text.
    expect(source).toMatch(
      /:is\(\[contenteditable="true"\], \[contenteditable=""\], \[contenteditable="plaintext-only"\]\) \.mention-chip \* \{\s*-webkit-user-select: none;/,
    );
    expect(source).toMatch(/html\.rail-dragging \* \{[^}]*user-select: none !important/);
  });

  it("makes a bot that is out of its AI's plan translucent, and lets it come back over 0.8s", () => {
    expect(source).toMatch(/:root\s*\{[^}]*--sleep-fade:\s*0\.6;/);
    expect(source).toMatch(/html\[data-theme="light"\]\s*\{[^}]*--sleep-fade:\s*0\.72;/);
    expect(source).toMatch(/\.avatar\s*\{[^}]*transition:\s*opacity 0\.8s/);
    expect(source).toMatch(/\.avatar\.is-asleep\s*\{\s*opacity:\s*var\(--sleep-fade\)/);
    expect(source).toMatch(/\.rail-row\.is-asleep \.agent-name-text[^{]*\{\s*opacity:\s*var\(--sleep-fade\)/);
    // Said in words, with no dot, and not made a new colour.
    expect(source).toMatch(/\.head-status\.is-asleep::before\s*\{\s*display:\s*none/);
    expect(source).not.toMatch(/--sleep:\s*#/);
  });

  it("keeps the field gaps (8 label, 6 hint, 14 next field) where parts of a card or a small form stack by hand", () => {
    const rule = (head: string) => {
      const at = source.indexOf(`\n${head}`);
      expect(at, head).toBeGreaterThan(-1);
      return source.slice(at, source.indexOf("}", at));
    };
    // What follows a question's part sets the space under it.
    const next = (after: string) => {
      const at = source.indexOf(`:has(+ :is(${after}))`);
      expect(at, after).toBeGreaterThan(-1);
      return source.slice(at, source.indexOf("}", at));
    };
    expect(next(".choice-fields, .choice-files")).toContain("padding-bottom: var(--field-gap)");
    expect(next(".choice-need, .choice-file-note")).toContain("padding-bottom: var(--field-hint-gap)");
    expect(rule(".choice-q > .choice-direct:has(")).toContain("margin-bottom: var(--field-hint-gap)");
    expect(rule(".choice-hint.md {")).toContain("var(--space-12) var(--field-label-gap)");
    expect(rule(".rate-count {")).toContain("margin-top: var(--field-hint-gap)");
    expect(rule(".model-pick-note {")).toContain("var(--field-hint-gap)");
    expect(rule(".pair-error {")).toContain("var(--field-hint-gap)");
    expect(rule(".mobile-password-form {")).toContain("gap: var(--field-gap)");
    expect(rule(".tpl-bot-edit {")).toContain("gap: var(--field-gap)");
    // `.field-hint` comes later in the file and would take these back.
    expect(rule(".remote-card .remote-card-error {")).toContain("margin: 0 0 var(--space-12)");
    expect(source).toContain(".field-error, .field-hint.field-error { color: var(--blocked); }");
  });

  it("keeps a direct answer's corners still when it grows, and rests the buttons on the last line", () => {
    const at = source.indexOf("\n.choice-direct {");
    expect(at).toBeGreaterThan(-1);
    const row = source.slice(at, source.indexOf("}", at));
    // 999px would turn a tall field into a stadium. The pill token is a
    // capsule at one line and a fixed corner after that.
    expect(row).toContain("border-radius: var(--radius-pill)");
    expect(row).not.toContain("999px");
    expect(row).toContain("align-items: center");
    expect(source).toContain(
      ".choice-direct .choice-attach,\n.choice-direct .choice-direct-send {\n  margin-top: auto;\n}",
    );
    const attach = source.slice(
      source.indexOf("\n.choice-direct .choice-attach {"),
      source.indexOf("}", source.indexOf("\n.choice-direct .choice-attach {")),
    );
    // The circle stays the icon's size. The box is the send button's, so one
    // line does not drop it.
    expect(attach).toContain("width: 11px");
    expect(attach).toContain("height: 28px");
    const field = source.slice(
      source.indexOf("\n.choice-direct .choice-other-input {"),
      source.indexOf("}", source.indexOf("\n.choice-direct .choice-other-input {")),
    );
    expect(field).toContain("max-height: 120px");
  });

  it("keeps a mark-only count above the picture and the group thumb like a chip", () => {
    const above = source.match(/\.region-count\.is-above\s*\{[^}]*\}/)?.[0] ?? "";
    expect(above).toMatch(/margin:\s*0 0 var\(--space-6\) auto/);
    expect(above).not.toMatch(/-\d+px/);
    const thumb = source.match(/\.bubble\.md img\.region-note-thumb\s*\{[^}]*\}/)?.[0] ?? "";
    expect(thumb).toMatch(/width:\s*28px/);
    expect(thumb).toMatch(/height:\s*20px/);
    expect(thumb).toMatch(/object-fit:\s*cover/);
    expect(thumb).toMatch(/border-radius:\s*5px/);
  });

  it("shows the open picture's regions as a chip above the composer", () => {
    const chip = source.match(/\.composer-region\s*\{[^}]*\}/)?.[0] ?? "";
    expect(chip).toMatch(/height:\s*28px/);
    const thumb = source.match(/\.composer-region img\s*\{[^}]*\}/)?.[0] ?? "";
    expect(thumb).toMatch(/width:\s*30px/);
    expect(thumb).toMatch(/height:\s*21px/);
    expect(thumb).toMatch(/object-fit:\s*cover/);
    expect(thumb).toMatch(/border-radius:\s*5px/);
    const slot = source.match(/\.composer-region-slot\s*\{[^}]*\}/)?.[0] ?? "";
    expect(slot).toMatch(/height:\s*28px/);
  });

  // A half-pixel inset shadow is thicker on two sides at 1x, so a small ring
  // looks like two circles off centre. A border snaps to device pixels.
  it("draws small rings and boxes with a border, not a half-pixel inset shadow", () => {
    const small = /\.(choice-box|cmp-mark|select-box|select-radio|acct-radio|acct-check|draw-swatch|swipe-reply)\b/;
    const rules = [...source.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)]
      .filter(([, selector]) => small.test(selector!));
    expect(rules.length).toBeGreaterThan(10);
    const half = rules.filter(([, , body]) => /inset[^;]*\d\.5px/.test(body!));
    expect(half.map(([, selector]) => selector!.trim())).toEqual([]);
  });
});
