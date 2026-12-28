import { isWindowsPath } from "./fileRef";
import { expandHome } from "./homeDir";
import { fileSrc } from "./transport";
import katex from "katex";
import MarkdownIt, { type Env, type StateBlock, type StateInline, type Token } from "markdown-it";

// `html: false` keeps a bot's tags as text; `breaks` keeps each typed line its own line.
const md = new MarkdownIt({ breaks: true, linkify: true });
// `README.md` and `main.rs` end in real TLDs, so only link what carries a scheme.
md.linkify.set({ fuzzyLink: false, fuzzyEmail: false });

// Bots link files on this machine, and the bubble opens them itself.
const validateLink = md.validateLink.bind(md);
md.validateLink = (url) => /^file:/i.test(url.trim()) || validateLink(url);
// A path stays as written, so `resolveLocalPath` gets the file's real name.
const normalizeLink = md.normalizeLink.bind(md);
md.normalizeLink = (url) =>
  /^[a-z][a-z0-9+.-]*:/i.test(url) && !/^file:/i.test(url) && !isWindowsPath(url)
    ? normalizeLink(url)
    : url;

// The bubble's copy button and empty-output check read the block's text, so it
// carries no trailing newline. `md-out` comes from the command rule below.
md.renderer.rules.fence = md.renderer.rules.code_block = (tokens, i) => {
  const cls = tokens[i].attrGet("class");
  return (
    "<pre" + (cls ? ' class="' + cls + '"' : "") + "><code>" +
    md.utils.escapeHtml(tokens[i].content.replace(/\n$/, "")) +
    "</code></pre>\n"
  );
};

// A paragraph that is nothing but inline code, directly above a block, is the
// command that produced it; mark the pair so the bubble can label them.
md.core.ruler.push("command_output", (state) => {
  const t = state.tokens;
  for (let i = 3; i < t.length; i++) {
    const kids = t[i - 2].children;
    // A tight list item hides its paragraph tag, so the command can't be marked.
    if (
      t[i].type === "fence" &&
      t[i - 3].type === "paragraph_open" &&
      !t[i - 3].hidden &&
      t[i - 3].level === t[i].level &&
      kids?.length === 1 &&
      kids[0].type === "code_inline"
    ) {
      t[i - 3].attrJoin("class", "md-cmd");
      t[i].attrJoin("class", "md-out");
    }
  }
});

// `- [ ]` and `- [x]` items are a checklist.
md.core.ruler.push("task_list", (state) => {
  const t = state.tokens;
  for (let i = 2; i < t.length; i++) {
    const first = t[i].children?.[0];
    const box = first?.type === "text" && /^\[([ xX])\]\s+/.exec(first.content);
    if (t[i].type !== "inline" || t[i - 2].type !== "list_item_open" || !box) continue;
    first.content = first.content.slice(box[0].length);
    const input = new state.Token("html_inline", "", 0);
    input.content = '<input type="checkbox" disabled' + (box[1] === " " ? "" : " checked") + ">";
    t[i].children!.unshift(input);
    t[i - 2].attrJoin("class", "md-task");
  }
});

// `<br>` is the one tag a bot uses to break a line, often in a table cell.
// Every other tag stays text.
const BR = /<br\s*\/?>/iy;
md.inline.ruler.before("html_inline", "br", (state, silent) => {
  BR.lastIndex = state.pos;
  if (!BR.test(state.src)) return false;
  if (!silent) state.push("hardbreak", "br", 0);
  state.pos = BR.lastIndex;
  return true;
});

// Math. `$5 and $10` is money and `$HOME/$USER` is shell, not a formula: the
// opening `$` touches its formula, and the closing one touches it too and is
// not followed by a letter or digit. A formula never runs into a code span.
const MATH_INLINE = /\$\$([^$]+?)\$\$|\$(?=\S)((?:\\.|[^\\$`])*?[^\s`])\$(?!\w)/y;
md.inline.ruler.after("escape", "math_inline", (state, silent) => {
  if (state.src.charCodeAt(state.pos) !== 0x24 /* $ */) return false;
  MATH_INLINE.lastIndex = state.pos;
  const m = MATH_INLINE.exec(state.src);
  if (!m) return false;
  if (!silent) {
    const t = state.push("math_inline", "", 0);
    t.content = m[1] ?? m[2];
    t.markup = m[1] === undefined ? "$" : "$$";
  }
  state.pos = MATH_INLINE.lastIndex;
  return true;
});

function mathBlock(state: StateBlock, startLine: number, endLine: number, silent: boolean) {
  const lineText = (n: number) =>
    state.src.slice(state.bMarks[n] + state.tShift[n], state.eMarks[n]).trimEnd();
  const first = lineText(startLine);
  if (state.sCount[startLine] - state.blkIndent >= 4 || !first.startsWith("$$")) return false;
  let last = startLine;
  let body: string;
  if (first.length > 4 && first.endsWith("$$")) {
    body = first.slice(2, -2);
  } else {
    // A `$$` with no closing line before a blank one is text, so a stray one
    // can't swallow the paragraphs after it.
    do last += 1;
    while (last < endLine && !state.isEmpty(last) && !lineText(last).endsWith("$$"));
    if (last >= endLine || state.isEmpty(last)) return false;
    body = [
      first.slice(2),
      state.getLines(startLine + 1, last, state.tShift[startLine], false),
      lineText(last).slice(0, -2),
    ].join("\n");
  }
  if (silent) return true;
  const t = state.push("math_block", "div", 0);
  t.content = body.trim();
  t.map = [startLine, last + 1];
  t.block = true;
  state.line = last + 1;
  return true;
}
md.block.ruler.before("fence", "math_block", mathBlock, {
  alt: ["paragraph", "reference", "blockquote", "list"],
});

function tex(src: string, displayMode: boolean): string {
  try {
    return katex.renderToString(src, { displayMode, throwOnError: false });
  } catch {
    return md.utils.escapeHtml(src);
  }
}
md.renderer.rules.math_inline = (tokens, i) =>
  '<span class="md-math">' + tex(tokens[i].content, tokens[i].markup === "$$") + "</span>";
md.renderer.rules.math_block = (tokens, i) =>
  '<div class="md-math md-math-block">' + tex(tokens[i].content, true) + "</div>\n";

// Footnotes. A balloon is too short to gather notes at its foot, so a note
// stays where it was written and takes the number of its first reference.
type Notes = { defined: Record<string, true>; num: Record<string, number>; count: number };
const notes = (env: Env): Notes => (env.notes ??= { defined: {}, num: {}, count: 0 }) as Notes;
const noteNum = (env: Env | undefined, token: Token) => {
  const label = (token.meta as { label: string }).label;
  return String(notes(env ?? {}).num[label] ?? md.utils.escapeHtml(label));
};

const NOTE_DEF = /\[\^([^\]\s]+)\]:[ \t]*/y;
function footnoteDef(state: StateBlock, startLine: number, endLine: number, silent: boolean) {
  NOTE_DEF.lastIndex = state.bMarks[startLine] + state.tShift[startLine];
  const m = NOTE_DEF.exec(state.src);
  if (!m || state.sCount[startLine] - state.blkIndent >= 4) return false;
  if (silent) return true;
  // Read before the checks below run this rule again and move `lastIndex`.
  const first = state.src.slice(NOTE_DEF.lastIndex, state.eMarks[startLine]);
  // The note runs on as a paragraph does, until a blank line or another block.
  const terminators = state.md.block.ruler.getRules("paragraph");
  const parentType = state.parentType;
  state.parentType = "paragraph";
  let last = startLine + 1;
  for (; last < endLine && !state.isEmpty(last); last++) {
    if (state.sCount[last] - state.blkIndent > 3) continue;
    if (terminators.some((rule) => rule(state, last, endLine, true))) break;
  }
  state.parentType = parentType;
  notes(state.env).defined[m[1]] = true;
  const open = state.push("footnote_open", "p", 1);
  open.meta = { label: m[1] };
  open.map = [startLine, last];
  const inline = state.push("inline", "", 0);
  inline.content = (
    first +
    "\n" +
    state.getLines(startLine + 1, last, state.blkIndent, false)
  ).trim();
  inline.map = open.map;
  inline.children = [];
  state.push("footnote_close", "p", -1);
  state.line = last;
  return true;
}
md.block.ruler.before("reference", "footnote_def", footnoteDef, {
  alt: ["paragraph", "reference"],
});

const NOTE_REF = /\[\^([^\]\s]+)\]/y;
function footnoteRef(state: StateInline, silent: boolean) {
  NOTE_REF.lastIndex = state.pos;
  const m = state.src.charCodeAt(state.pos + 1) === 0x5e /* ^ */ && NOTE_REF.exec(state.src);
  if (!m || !notes(state.env).defined[m[1]]) return false;
  if (!silent) {
    const n = notes(state.env);
    n.num[m[1]] ??= ++n.count;
    state.push("footnote_ref", "sup", 0).meta = { label: m[1] };
  }
  state.pos = NOTE_REF.lastIndex;
  return true;
}
md.inline.ruler.before("link", "footnote_ref", footnoteRef);

// An upload lives under "Application Support", so the path contains spaces.
// A bare destination ends at the first space and the picture stays as text.
function isFileDest(dest: string): boolean {
  return (
    dest.startsWith("/") ||
    /^~[^/\s]*[\\/]/.test(dest) ||
    (/^file:/i.test(dest) && /[\\/]/.test(dest)) ||
    isWindowsPath(dest)
  );
}

function spacedDest(state: StateInline, silent: boolean): boolean {
  const src = state.src;
  const max = state.posMax;
  let pos = state.pos;
  const bang = src.charCodeAt(pos) === 0x21; /* ! */
  if (bang) {
    if (src.charCodeAt(pos + 1) !== 0x5b) return false;
  } else if (src.charCodeAt(pos) !== 0x5b) return false;
  const labelStart = pos + (bang ? 2 : 1);
  // Image alt text may contain a link. A link label may not.
  const labelEnd = state.md.helpers.parseLinkLabel(state, pos + (bang ? 1 : 0), !bang);
  if (labelEnd < 0) return false;
  pos = labelEnd + 1;
  if (pos >= max || src.charCodeAt(pos) !== 0x28) return false;
  pos += 1;
  while (pos < max && (src.charCodeAt(pos) === 32 || src.charCodeAt(pos) === 10)) pos += 1;
  // Angle brackets are already a destination the stock rule accepts.
  if (pos >= max || src.charCodeAt(pos) === 0x3c) return false;
  const destStart = pos;
  let level = 0;
  let sawSpace = false;
  for (; pos < max; pos++) {
    const code = src.charCodeAt(pos);
    if (code === 10) return false;
    if (code === 32) sawSpace = true;
    else if (code === 0x28) level += 1;
    else if (code === 0x29) {
      if (level === 0) break;
      level -= 1;
    }
  }
  if (!sawSpace || level !== 0 || pos >= max || src.charCodeAt(pos) !== 0x29) return false;
  let dest = src.slice(destStart, pos).trim();
  // A title after a path with no space belongs to the stock rule.
  // A quote inside a path that already has a space is part of the name.
  const titled = dest.match(/^(.*\S)\s+(["'])(?:(?!\2).)*\2\s*$/);
  if (titled) {
    if (!/\s/.test(titled[1])) return false;
    dest = titled[1];
  }
  if (!dest || !isFileDest(dest)) return false;
  const href = state.md.normalizeLink(dest);
  if (!state.md.validateLink(href)) return false;
  if (!silent) {
    const content = src.slice(labelStart, labelEnd);
    if (bang) {
      const kids: Token[] = [];
      state.md.inline.parse(content, state.md, state.env, kids);
      const token = state.push("image", "img", 0);
      token.attrs = [["src", href], ["alt", ""]];
      token.children = kids;
      token.content = content;
    } else {
      const oldMax = state.posMax;
      state.pos = labelStart;
      state.posMax = labelEnd;
      const open = state.push("link_open", "a", 1);
      open.attrs = [["href", href]];
      state.linkLevel++;
      state.md.inline.tokenize(state);
      state.linkLevel--;
      state.push("link_close", "a", -1);
      state.posMax = oldMax;
    }
  }
  state.pos = pos + 1;
  return true;
}
md.inline.ruler.before("link", "spaced_dest", spacedDest);

// `\\` in a link destination is an escape, so `\\server\share\a.png` would
// arrive as `\server\share\a.png`. A share is kept as it was written.
function uncDest(state: StateInline, silent: boolean): boolean {
  const src = state.src;
  const max = state.posMax;
  if (!src.slice(state.pos, max).includes("\\\\")) return false;
  let pos = state.pos;
  const bang = src.charCodeAt(pos) === 0x21; /* ! */
  if (bang) {
    if (src.charCodeAt(pos + 1) !== 0x5b) return false;
  } else if (src.charCodeAt(pos) !== 0x5b) return false;
  const labelStart = pos + (bang ? 2 : 1);
  const labelEnd = state.md.helpers.parseLinkLabel(state, pos + (bang ? 1 : 0), !bang);
  if (labelEnd < 0) return false;
  pos = labelEnd + 1;
  if (pos >= max || src.charCodeAt(pos) !== 0x28) return false;
  pos += 1;
  while (pos < max && (src.charCodeAt(pos) === 32 || src.charCodeAt(pos) === 10)) pos += 1;
  let dest: string;
  if (pos < max && src.charCodeAt(pos) === 0x3c) {
    const start = pos + 1;
    let end = start;
    while (end < max && src.charCodeAt(end) !== 0x3e && src.charCodeAt(end) !== 10) end += 1;
    if (end >= max || src.charCodeAt(end) !== 0x3e) return false;
    dest = src.slice(start, end);
    pos = end + 1;
  } else {
    const start = pos;
    let level = 0;
    for (; pos < max; pos++) {
      const code = src.charCodeAt(pos);
      if (code === 10 || code === 32) break;
      if (code === 0x28) level += 1;
      else if (code === 0x29) {
        if (level === 0) break;
        level -= 1;
      }
    }
    if (level !== 0 || pos === start) return false;
    dest = src.slice(start, pos);
  }
  if (!dest.startsWith("\\\\") || !isWindowsPath(dest)) return false;
  while (pos < max && (src.charCodeAt(pos) === 32 || src.charCodeAt(pos) === 10)) pos += 1;
  if (pos < max && (src.charCodeAt(pos) === 0x22 || src.charCodeAt(pos) === 0x27)) {
    const quote = src.charCodeAt(pos);
    pos += 1;
    while (pos < max && src.charCodeAt(pos) !== quote && src.charCodeAt(pos) !== 10) pos += 1;
    if (pos >= max || src.charCodeAt(pos) !== quote) return false;
    pos += 1;
    while (pos < max && (src.charCodeAt(pos) === 32 || src.charCodeAt(pos) === 10)) pos += 1;
  }
  if (pos >= max || src.charCodeAt(pos) !== 0x29) return false;
  const href = state.md.normalizeLink(dest);
  if (!state.md.validateLink(href)) return false;
  if (!silent) {
    const content = src.slice(labelStart, labelEnd);
    if (bang) {
      const kids: Token[] = [];
      state.md.inline.parse(content, state.md, state.env, kids);
      const token = state.push("image", "img", 0);
      token.attrs = [["src", href], ["alt", ""]];
      token.children = kids;
      token.content = content;
    } else {
      const oldMax = state.posMax;
      state.pos = labelStart;
      state.posMax = labelEnd;
      const open = state.push("link_open", "a", 1);
      open.attrs = [["href", href]];
      state.linkLevel++;
      state.md.inline.tokenize(state);
      state.linkLevel--;
      state.push("link_close", "a", -1);
      state.posMax = oldMax;
    }
  }
  state.pos = pos + 1;
  return true;
}
md.inline.ruler.before("link", "unc_dest", uncDest);

md.renderer.rules.footnote_ref = (tokens, i, _o, env) =>
  '<sup class="md-fnref">' + noteNum(env, tokens[i]) + "</sup>";
md.renderer.rules.footnote_open = (tokens, i, _o, env) =>
  '<p class="md-footnote"><sup>' + noteNum(env, tokens[i]) + "</sup> ";
md.renderer.rules.footnote_close = () => "</p>\n";

// Several pictures in a row are one album. A single picture stays in its
// paragraph so it keeps its own shape.
function imagesOnly(token: Token): Token[] | null {
  if (token.type !== "inline" || !token.children?.length) return null;
  const images: Token[] = [];
  for (const child of token.children) {
    if (child.type === "image") {
      // A video or sound file stays its own card, not an album cell.
      const src = child.attrGet("src");
      if (typeof src === "string" && mediaKind(src)) return null;
      images.push(child);
    }
    else if (child.type === "softbreak" || child.type === "hardbreak") continue;
    else if (child.type === "text" && child.content.trim() === "") continue;
    else return null;
  }
  return images.length ? images : null;
}

function paragraphImages(tokens: Token[], index: number): { images: Token[]; next: number } | null {
  if (tokens[index]?.type !== "paragraph_open") return null;
  if (tokens[index + 1]?.type !== "inline") return null;
  if (tokens[index + 2]?.type !== "paragraph_close") return null;
  const images = imagesOnly(tokens[index + 1]);
  if (!images) return null;
  return { images, next: index + 3 };
}

md.core.ruler.after("inline", "image_gallery", (state) => {
  const src = state.tokens;
  const out: Token[] = [];
  for (let i = 0; i < src.length; ) {
    const first = paragraphImages(src, i);
    if (!first) {
      out.push(src[i]);
      i += 1;
      continue;
    }
    let run = first.images;
    let next = first.next;
    for (;;) {
      const more = paragraphImages(src, next);
      if (!more) break;
      run = run.concat(more.images);
      next = more.next;
    }
    if (run.length < 2) {
      out.push(src[i]);
      i += 1;
      continue;
    }
    const open = new state.Token("image_gallery_open", "div", 1);
    open.block = true;
    open.attrSet("class", "md-gallery");
    open.attrSet("data-count", String(run.length));
    out.push(open);
    for (const image of run) out.push(image);
    const close = new state.Token("image_gallery_close", "div", -1);
    close.block = true;
    out.push(close);
    i = next;
  }
  state.tokens = out;
});

// A link to a picture or a video is shown as one. A paragraph that is
// nothing but such links shows them where they are, several pictures as an
// album. In a paragraph with words, a link inside a sentence stays a link
// (marked `md-media-ref`, so MdBody does not turn it into a player either),
// a link alone on its line leaves the text, and the paragraph's pictures and
// videos follow right under it. `![]()` is left as written. Code is not
// parsed for links, so a path in a code block stays text. An svg is never
// drawn (#371).
const PICTURE_EXT = new Set(["png", "jpg", "jpeg", "gif", "webp"]);

export function isPictureHref(href: string): boolean {
  const s = href.trim();
  if (!/^https?:\/\//i.test(s) && !resolveLocalPath(s)) return false;
  const base = s.split(/[?#]/)[0];
  const m = base.match(/\.([a-z0-9]+)$/i);
  return !!m && PICTURE_EXT.has(m[1].toLowerCase());
}

function isMediaHref(href: string): boolean {
  return isPictureHref(href) || (!!mediaKind(href) && (/^https?:\/\//i.test(href.trim()) || !!resolveLocalPath(href)));
}

type MediaLink = { href: string; alt: string };

/** A line's tokens, and whether it holds nothing but media links. */
function mediaOnly(line: Token[]): boolean {
  let links = 0;
  for (let i = 0; i < line.length; i++) {
    const t = line[i];
    if (t.type === "text" && t.content.trim() === "") continue;
    if (t.type !== "link_open") return false;
    const end = line.findIndex((u, j) => j > i && u.type === "link_close");
    if (end < 0 || !isMediaHref(String(t.attrGet("href") ?? ""))) return false;
    links += 1;
    i = end;
  }
  return links > 0;
}

function mediaLinks(line: Token[]): { link: Token; media: MediaLink }[] {
  const out: { link: Token; media: MediaLink }[] = [];
  for (let i = 0; i < line.length; i++) {
    if (line[i].type !== "link_open") continue;
    const end = line.findIndex((u, j) => j > i && u.type === "link_close");
    const href = String(line[i].attrGet("href") ?? "");
    if (end < 0 || !isMediaHref(href)) continue;
    const alt = line.slice(i + 1, end).map((t) => t.content).join("");
    out.push({ link: line[i], media: { href, alt } });
    i = end;
  }
  return out;
}

md.core.ruler.before("image_gallery", "media_links", (state) => {
  const Tok = state.Token;
  const image = (m: MediaLink) => {
    const t = new Tok("image", "img", 0);
    t.attrs = [["src", m.href], ["alt", ""]];
    const label = new Tok("text", "", 0);
    label.content = m.alt;
    t.children = [label];
    t.content = m.alt;
    return t;
  };
  const paragraph = (open: Token, kids: Token[]) => {
    const p = new Tok("paragraph_open", "p", 1);
    p.block = true;
    p.hidden = open.hidden;
    p.level = open.level;
    const inline = new Tok("inline", "", 0);
    inline.level = open.level + 1;
    inline.content = "";
    inline.children = kids;
    const close = new Tok("paragraph_close", "p", -1);
    close.block = true;
    close.hidden = open.hidden;
    close.level = open.level;
    return [p, inline, close];
  };
  const out: Token[] = [];
  const src = state.tokens;
  for (let i = 0; i < src.length; i++) {
    const open = src[i];
    const inline = src[i + 1];
    if (open.type !== "paragraph_open" || inline?.type !== "inline" || src[i + 2]?.type !== "paragraph_close" || !inline.children) {
      out.push(open);
      continue;
    }
    // The paragraph's lines, each with the break that ended it.
    const lines: { toks: Token[]; br: Token | null }[] = [{ toks: [], br: null }];
    for (const t of inline.children) {
      if (t.type === "softbreak" || t.type === "hardbreak") {
        lines[lines.length - 1].br = t;
        lines.push({ toks: [], br: null });
      } else lines[lines.length - 1].toks.push(t);
    }
    const found = lines.flatMap((l) => mediaLinks(l.toks));
    if (!found.length) {
      out.push(open);
      continue;
    }
    if (lines.every((l) => l.toks.length === 0 || mediaOnly(l.toks))) {
      // Nothing but media: in place. A picture becomes the picture; a video
      // link stays a link, which MdBody draws as its player.
      const kids = inline.children;
      for (let j = 0; j < kids.length; j++) {
        const href = String(kids[j].attrGet("href") ?? "");
        if (kids[j].type !== "link_open" || !isPictureHref(href)) continue;
        const end = kids.findIndex((u, k) => k > j && u.type === "link_close");
        const alt = kids.slice(j + 1, end).map((u) => u.content).join("");
        kids.splice(j, end - j + 1, image({ href, alt }));
      }
      out.push(open);
      continue;
    }
    // Words with media: the words stay, the media follow.
    const kept = lines.filter((l) => !(l.toks.length && mediaOnly(l.toks)));
    const children: Token[] = [];
    kept.forEach((l, j) => {
      children.push(...l.toks);
      if (j < kept.length - 1 && l.br) children.push(l.br);
    });
    for (const f of found) f.link.attrJoin("class", "md-media-ref");
    inline.children = children;
    out.push(open, inline, src[i + 2]);
    i += 2;
    const pictures = found.filter((f) => isPictureHref(f.media.href));
    if (pictures.length) out.push(...paragraph(open, pictures.map((f) => image(f.media))));
    for (const f of found) {
      if (!isPictureHref(f.media.href)) out.push(...paragraph(open, [image(f.media)]));
    }
  }
  state.tokens = out;
});

md.renderer.rules.image_gallery_open = (tokens, idx, options, _env, self) =>
  self.renderToken(tokens, idx, options);
md.renderer.rules.image_gallery_close = (tokens, idx, options, _env, self) =>
  self.renderToken(tokens, idx, options);

const DEFINITION = /^ {0,3}\[[^\]]+\]:/m;

/**
 * A message's link and footnote definitions and footnote numbers, for its
 * balloons to share, or "" when it defines none. It is a string so a balloon
 * renders again only when they change, not on every streamed token.
 */
export function messageDefinitions(source: string): string {
  if (!DEFINITION.test(source)) return "";
  const env: Env = {};
  md.parse(source, env);
  return JSON.stringify(env);
}

/** `defs` is `messageDefinitions` of the whole message `text` is a balloon of. */
export function renderMarkdown(text: string, defs = ""): string {
  return md.render(String(text || ""), defs ? JSON.parse(defs) : {});
}

/** The path as written, with `file://` and `~` and the bot's folder applied.
 * Percent escapes are still in it: a name can really contain `%20`. */
function writtenLocalPath(src: string, baseDir?: string): string | null {
  const s = src.trim();
  if (!s || s.startsWith("#")) return null;
  // Any scheme but `file:` (http, data, blob, mailto, asset, tauri...) is not
  // a path. `C:\` is a drive, not a scheme.
  if (/^[a-z][a-z0-9+.-]*:/i.test(s) && !/^file:/i.test(s) && !isWindowsPath(s)) {
    return null;
  }
  let path = s;
  if (path.startsWith("file://")) {
    const rest = path.slice("file://".length).replace(/^localhost/i, "");
    // A stray `%` (progress-100%.md) is not an escape. Throwing here runs
    // during render and takes the whole window down with the bubble.
    try {
      path = decodeURIComponent(rest);
    } catch {
      path = rest;
    }
  }
  if (path.startsWith("~")) {
    return expandHome(path);
  }
  if (path.startsWith("/") || isWindowsPath(path)) {
    return path;
  }
  if (baseDir) {
    const rel = path.replace(/^\.\//, "");
    return baseDir.replace(/\/$/, "") + "/" + rel;
  }
  return null;
}

function hexValue(code: number): number {
  if (code >= 48 && code <= 57) return code - 48;
  if (code >= 65 && code <= 70) return code - 55;
  if (code >= 97 && code <= 102) return code - 87;
  return -1;
}

/** One `%HH` byte, or null when `%` is not followed by two hex digits. */
function percentByte(path: string, i: number): number | null {
  if (path.charCodeAt(i) !== 37 || i + 2 >= path.length) return null;
  const hi = hexValue(path.charCodeAt(i + 1));
  const lo = hexValue(path.charCodeAt(i + 2));
  if (hi < 0 || lo < 0) return null;
  return (hi << 4) | lo;
}

/** One UTF-8 character starting at `bytes[j]`, or null when those bytes are
 * not one. Overlong encodings and half of a character are not a character. */
function utf8Char(bytes: number[], j: number): { text: string; need: number } | null {
  const b0 = bytes[j];
  let need = 0;
  let cp = 0;
  if (b0 < 0x80) {
    need = 1;
    cp = b0;
  } else if ((b0 & 0xe0) === 0xc0) {
    need = 2;
    cp = b0 & 0x1f;
  } else if ((b0 & 0xf0) === 0xe0) {
    need = 3;
    cp = b0 & 0x0f;
  } else if ((b0 & 0xf8) === 0xf0) {
    need = 4;
    cp = b0 & 0x07;
  } else {
    return null;
  }
  if (j + need > bytes.length) return null;
  for (let k = 1; k < need; k++) {
    const b = bytes[j + k];
    if ((b & 0xc0) !== 0x80) return null;
    cp = (cp << 6) | (b & 0x3f);
  }
  if (cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) return null;
  if (need === 2 && cp < 0x80) return null;
  if (need === 3 && cp < 0x800) return null;
  if (need === 4 && cp < 0x10000) return null;
  return { text: String.fromCodePoint(cp), need };
}

/**
 * `%HH` in a file path, as the bytes of the name. `+` is a plus, not a space.
 * A `%` that is not an escape, and bytes that are not UTF-8, stay as written.
 * One pass: `%2520` is the characters `%20`, not a space.
 */
function decodePathPercents(path: string): string {
  let out = "";
  for (let i = 0; i < path.length; ) {
    if (percentByte(path, i) === null) {
      out += path[i];
      i += 1;
      continue;
    }
    const start = i;
    const bytes: number[] = [];
    while (percentByte(path, i) !== null) {
      bytes.push(percentByte(path, i)!);
      i += 3;
    }
    let at = start;
    for (let j = 0; j < bytes.length; ) {
      const ch = utf8Char(bytes, j);
      if (ch) {
        out += ch.text;
        j += ch.need;
        at += ch.need * 3;
      } else {
        out += path.slice(at, at + 3);
        j += 1;
        at += 3;
      }
    }
  }
  return out;
}

/**
 * A local path a bot wrote. `%20` is a space when no file has that spelling;
 * `exists` says the written spelling is a real file or folder, and then that
 * name wins. Omit `exists` to take the spelled path (the file with the space).
 * A `file://` url is decoded once already and is not decoded again.
 */
export function resolveLocalPath(
  src: string,
  baseDir?: string,
  exists?: (path: string) => boolean,
): string | null {
  const written = writtenLocalPath(src, baseDir);
  if (written == null) return null;
  if (/^file:/i.test(src.trim())) return written;
  const decoded = decodePathPercents(written);
  if (decoded === written || exists?.(written)) return written;
  return decoded;
}

export function mediaSrc(src: string, baseDir?: string): string {
  const local = resolveLocalPath(src, baseDir);
  if (!local) return src;
  try {
    return fileSrc(local);
  } catch {
    return src;
  }
}

/**
 * Why a file on this Mac did not show. A folder whose name starts with a dot
 * (`~/.grok/…`) is never served: the window's file scope and the phone's
 * server both leave such folders out, wherever the file really is.
 */
export function missingReason(path: string): "hidden" | "missing" {
  return path.split("/").some((part) => part.startsWith(".") && part !== "." && part !== "..")
    ? "hidden"
    : "missing";
}

/** The last part of a path, for the note shown where a file did not load. */
export function fileName(path: string): string {
  if (!isWindowsPath(path)) return path.replace(/\/+$/, "").split("/").pop() || path;
  return path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || path;
}

export function isLocalHref(href: string, baseDir?: string): boolean {
  return resolveLocalPath(href, baseDir) !== null;
}

const VIDEO_EXT = new Set(["mp4", "m4v", "mov", "webm", "ogv", "mkv"]);
const AUDIO_EXT = new Set(["mp3", "m4a", "aac", "wav", "ogg", "oga", "flac", "aiff", "aif"]);

export type MediaKind = "video" | "audio";

/** A MIME type wins. Otherwise the name's extension, ignoring a query or fragment. */
export function mediaKind(name: string, mime?: string): MediaKind | null {
  const type = (mime || "").toLowerCase().split(";")[0].trim();
  if (type.startsWith("video/")) return "video";
  if (type.startsWith("audio/")) return "audio";
  if (type.startsWith("image/")) return null;
  const base = name.trim().split(/[?#]/)[0];
  const m = base.match(/\.([a-z0-9]+)$/i);
  const ext = m ? m[1].toLowerCase() : "";
  if (VIDEO_EXT.has(ext)) return "video";
  if (AUDIO_EXT.has(ext)) return "audio";
  return null;
}
