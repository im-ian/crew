import {
  createElement,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import "katex/dist/katex.min.css";
import { injectMentionChips, sameMentionAgents } from "../mentions";
import {
  fileName,
  isLocalHref,
  mediaKind,
  mediaSrc,
  missingReason,
  renderMarkdown,
  resolveLocalPath,
  type MediaKind,
} from "../markdown";
import { api } from "../api";
import type { AgentInfo, SkillUse } from "../types";
import { useT } from "../LocaleContext";
import { fileAttrs } from "../fileMenu";
import { useLabelGroups } from "../BotLabelContext";
import {
  codePathRef,
  opensInPanel,
  parseFileRef,
  fileTarget,
  useFileOpen,
  type FileTarget,
} from "../fileRef";
import { CornerDownRight, Play, Terminal } from "../icons";
import { GALLERY_CAP, galleryExtra } from "../imageAlbum";
import { placeInAlbum, rememberedSpelling, rememberLocalSpelling, usePictureAlbum } from "../pictureAlbum";
import { CopyButton } from "./CopyButton";
import { MediaPreview, type Shot } from "./MediaPreview";
import { fileSrc } from "../transport";
import { useLocked } from "../fileLocks";
import { useUploadGone } from "../uploadGone";
import { chipLabel } from "../fileChip";
import { FileChip } from "./FileChip";
import { ShotCell, ShotMark } from "./Bookmarks";
import { MarksAgentContext, RegionMark } from "./RegionNotes";
import { LockMark } from "./LockMark";
import { MissingNote } from "./MissingNote";
import { retryCopy, useShownMedia } from "../hiddenMedia";
import { GroupChip, MentionChip } from "./MentionChip";
import { SkillBody, SkillChip } from "./SkillChip";
import { goneAgent, goneDisplayName, useGoneNames, withGoneNames } from "../goneNames";

const TAGS = new Set([
  "P",
  "BR",
  "STRONG",
  "EM",
  "A",
  "IMG",
  "CODE",
  "PRE",
  "UL",
  "OL",
  "LI",
  "H1",
  "H2",
  "H3",
  "H4",
  "H5",
  "H6",
  "BLOCKQUOTE",
  "HR",
  "S",
  "SUP",
  "SPAN",
  "TABLE",
  "THEAD",
  "TBODY",
  "TR",
  "TH",
  "TD",
]);

type Preview = {
  shots: Shot[];
  index: number;
};

type Props = {
  text: string;
  agents: AgentInfo[];
  className?: string;
  onMention?: (id: string) => void;
  baseDir?: string;
  /** `messageDefinitions` of the message `text` is a balloon of, for links and footnotes defined in another balloon. */
  defs?: string;
  /** Drawn inside the balloon before the text, like the quote a reply answers. */
  lead?: ReactNode;
  /**
   * This balloon's key in the conversation album. Set on a chat or side-chat
   * balloon; a hint or a quote leaves it unset and opens only its own pictures.
   */
  albumKey?: string;
  /** The skills picked into a sent line, for the chips its marks draw. */
  skills?: readonly SkillUse[];
  /**
   * This chat. A picture opened from the row reads the areas sent about it.
   * Left out on a hint, a transfer, or a question, which do not.
   */
  marksAgent?: string | null;
};

export function MdBody({
  text,
  agents,
  className,
  onMention,
  baseDir,
  defs,
  lead,
  albumKey,
  skills,
  marksAgent,
}: Props) {
  // The picked skill whose text is being read.
  const [openSkill, setOpenSkill] = useState<string | null>(null);
  const skillBody = skills?.find((s) => s.name === openSkill)?.body;
  const t = useT();
  const onMentionRef = useRef(onMention);
  onMentionRef.current = onMention;
  const clickable = !!onMention;
  const [preview, setPreview] = useState<Preview | null>(null);
  const closeShot = useCallback(() => setPreview(null), []);
  const album = usePictureAlbum();
  const albumRef = useRef(album);
  albumRef.current = album;
  const albumKeyRef = useRef(albumKey);
  albumKeyRef.current = albumKey;
  // A new handler would parse the balloon again. The album is read when the
  // picture is opened, so a later message does not rebuild this one.
  const openPreview = useCallback((shots: Shot[], index: number, bodyIndex = index) => {
    if (!shots.length) return;
    setPreview(placeInAlbum(albumRef.current, albumKeyRef.current, shots, index, bodyIndex));
  }, []);
  const zoomLabel = t("image.preview");
  // A new list on every poll while a bot works. Kept while the chips it draws
  // stay the same, so the parse below does not run again for it.
  const chipRef = useRef(agents);
  if (!sameMentionAgents(chipRef.current, agents)) chipRef.current = agents;
  const chipAgents = chipRef.current;
  const groups = useLabelGroups();
  const gone = useGoneNames();
  // A kept name lets `@id` draw after the bot is gone. The live roster still
  // decides which chip opens a chat.
  const named = useMemo(() => withGoneNames(chipAgents, gone), [chipAgents, gone]);
  const nodes = useMemo(() => {
    const html = injectMentionChips(renderMarkdown(text, defs), named, groups);
    // Read through the ref: a parent hands a new handler each render, and the
    // parse must not run again for that.
    const handleAgent = clickable
      ? (id: string) => onMentionRef.current?.(id)
      : undefined;
    return htmlToReact(html, chipAgents, gone, handleAgent, baseDir, openPreview, zoomLabel, setOpenSkill);
  }, [text, defs, chipAgents, named, gone, groups, clickable, baseDir, zoomLabel, openPreview]);
  return (
    <MarksAgentContext.Provider value={marksAgent ?? null}>
      <div className={className}>
        {lead}
        {nodes}
        {preview ? (
          <MediaPreview
            shots={preview.shots}
            start={preview.index}
            onClose={closeShot}
            sent={marksAgent ? { agent: marksAgent } : undefined}
          />
        ) : null}
        {openSkill && skillBody ? (
          <SkillBody name={openSkill} body={skillBody} onClose={() => setOpenSkill(null)} />
        ) : null}
      </div>
    </MarksAgentContext.Provider>
  );
}

/**
 * A table too wide for its balloon scrolls sideways. The side with more to
 * see fades out, so the cut reads as "slide for more", not as a lost column.
 */
function ScrollTable({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const mark = () => {
      const max = el.scrollWidth - el.clientWidth;
      el.toggleAttribute("data-more-left", el.scrollLeft > 1);
      el.toggleAttribute("data-more-right", el.scrollLeft < max - 1);
    };
    mark();
    el.addEventListener("scroll", mark, { passive: true });
    const watch = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(mark);
    watch?.observe(el);
    return () => {
      el.removeEventListener("scroll", mark);
      watch?.disconnect();
    };
  }, []);
  return (
    <div ref={ref} className="md-table">
      <table>{children}</table>
    </div>
  );
}

/** A command that printed nothing still ran; say so instead of an empty box. */
function EmptyBlock({ isOut }: { isOut: boolean }) {
  const t = useT();
  return (
    <div className={"code-wrap" + (isOut ? " md-out" : "")}>
      {isOut ? <CornerDownRight className="md-mark" size={14} /> : null}
      <pre>
        <span className="md-empty">{t("thread.emptyOutput")}</span>
      </pre>
    </div>
  );
}

/** What the walk carries along: the next picture's place, and what a skill chip opens. */
type Cursor = { n: number; onSkill?: (name: string) => void };

function htmlToReact(
  html: string,
  agents: AgentInfo[],
  gone: ReadonlyMap<string, string>,
  onMention: ((id: string) => void) | undefined,
  baseDir: string | undefined,
  onOpen: (shots: Shot[], index: number, bodyIndex: number) => void,
  zoomLabel: string,
  onSkill: (name: string) => void,
): ReactNode[] {
  const tmpl = document.createElement("template");
  tmpl.innerHTML = html;
  return nodesToReact(tmpl.content.childNodes, agents, gone, "m", onMention, baseDir, onOpen, zoomLabel, {
    n: 0,
    onSkill,
  });
}

function nodesToReact(
  nodes: NodeListOf<ChildNode>,
  agents: AgentInfo[],
  gone: ReadonlyMap<string, string>,
  prefix: string,
  onMention: ((id: string) => void) | undefined,
  baseDir: string | undefined,
  onOpen: (shots: Shot[], index: number, bodyIndex: number) => void,
  zoomLabel: string,
  cursor: Cursor,
): ReactNode[] {
  const out: ReactNode[] = [];
  Array.from(nodes).forEach((node, i) => {
    const child = nodeToReact(
      node,
      agents,
      gone,
      prefix + "-" + i,
      onMention,
      baseDir,
      onOpen,
      zoomLabel,
      cursor,
    );
    if (child !== null && child !== undefined && child !== "") out.push(child);
  });
  return out;
}

function nodeToReact(
  node: Node,
  agents: AgentInfo[],
  gone: ReadonlyMap<string, string>,
  key: string,
  onMention: ((id: string) => void) | undefined,
  baseDir: string | undefined,
  onOpen: (shots: Shot[], index: number, bodyIndex: number) => void,
  zoomLabel: string,
  cursor: Cursor,
): ReactNode {
  if (node.nodeType === Node.TEXT_NODE) {
    // markdown-it puts a newline between block tags; it is layout, not text.
    const text = node.textContent || "";
    return /^\s*\n\s*$/.test(text) ? null : text;
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return null;
  const el = node as HTMLElement;
  const tag = el.tagName;
  if (el.classList.contains("md-math")) {
    // KaTeX's own markup, positioned by its inline styles. markdown-it escaped
    // the bot's text before KaTeX saw it, so nothing here came from the bot as HTML.
    return createElement(tag.toLowerCase(), {
      key,
      className: el.className,
      dangerouslySetInnerHTML: { __html: el.innerHTML },
    });
  }
  if (tag === "INPUT") {
    return (
      <input
        key={key}
        type="checkbox"
        checked={el.hasAttribute("checked")}
        disabled
        readOnly
      />
    );
  }
  if (el.classList.contains("mention-chip")) {
    const skill = el.getAttribute("data-skill");
    if (skill) return <SkillChip key={key} name={skill} onClick={() => cursor.onSkill?.(skill)} />;
    // Old transcripts can still carry a room chip. Show the name; do not open a room.
    const channelId = el.getAttribute("data-channel") || "";
    if (channelId) return <span key={key}>#{channelId}</span>;
    const groupId = el.getAttribute("data-group") || "";
    if (groupId) {
      return <GroupChip key={key} id={groupId} name={el.getAttribute("data-label") || groupId} />;
    }
    const id = el.getAttribute("data-mention") || "";
    const agent = agents.find((a) => a.id === id);
    if (agent) {
      return <MentionChip key={key} agent={agent} onClick={onMention} />;
    }
    // The chat was kept, so the name is still known. There is no chat to open.
    const kept = goneDisplayName(gone, id);
    if (kept) return <MentionChip key={key} agent={goneAgent(id, kept)} />;
    return id ? <span key={key}>@{id}</span> : null;
  }
  if (tag === "BR") return <br key={key} />;
  if (el.classList.contains("md-gallery")) {
    const entries = galleryEntries(el, baseDir);
    const shots = entries.map((entry) => entry.shot);
    const base = cursor.n;
    cursor.n += shots.length;
    const shown = entries.slice(0, GALLERY_CAP);
    const extra = galleryExtra(shots.length);
    return (
      <div key={key} className="md-gallery" data-count={String(shots.length)}>
        {shown.map((entry, i) => (
          <AlbumImage
            written={extra > 0 && i === shown.length - 1 ? entries.slice(i).map((e) => e.written) : [entry.written]}
            key={`${entry.shot.src}-${i}`}
            shot={entry.shot}
            literal={entry.literal}
            label={entry.shot.alt || zoomLabel}
            more={extra > 0 && i === shown.length - 1 ? extra : 0}
            onOpen={(path, src) =>
              onOpen(
                entries.map((entry, j) => {
                  const shot = entry.shot;
                  if (j === i) return { ...shot, path: path ?? shot.path, src };
                  const chosen = rememberedSpelling(entry.literal, shot.path ?? null);
                  if (!chosen || chosen === shot.path) return shot;
                  return { ...shot, path: chosen, src: fileSrc(chosen) };
                }),
                i,
                base + i,
              )
            }
          />
        ))}
      </div>
    );
  }
  const kids = nodesToReact(el.childNodes, agents, gone, key, onMention, baseDir, onOpen, zoomLabel, cursor);
  if (!TAGS.has(tag)) return kids;
  if (tag === "PRE") {
    const isOut = el.classList.contains("md-out");
    const text = el.textContent || "";
    if (!text.trim()) return <EmptyBlock key={key} isOut={isOut} />;
    return (
      <div key={key} className={"code-wrap" + (isOut ? " md-out" : "")}>
        {isOut ? <CornerDownRight className="md-mark" size={14} /> : null}
        <pre>{kids}</pre>
        <CopyButton text={text} className="code-copy" />
      </div>
    );
  }
  if (tag === "TABLE") {
    // The wrapper scrolls; a table restyled to scroll itself stops reading as a table.
    return (
      <ScrollTable key={key}>{kids}</ScrollTable>
    );
  }
  if (tag === "IMG") {
    const raw = el.getAttribute("src") || "";
    const alt = el.getAttribute("alt") || "";
    const src = mediaSrc(raw, baseDir);
    const local = resolveLocalPath(raw, baseDir);
    const literal = resolveLocalPath(raw, baseDir, () => true);
    const clip = mediaKind(raw);
    if (clip && src) {
      return (
        <MediaCard
          key={key}
          kind={clip}
          src={src}
          name={mediaLabel(alt, raw)}
          path={local || undefined}
          literal={literal}
          onOpen={(shots, index) => onOpen(shots, index, -1)}
        />
      );
    }
    const mine = src ? cursor.n : -1;
    if (src) cursor.n += 1;
    return (
      <ShotCell key={key} written={raw}>
        <LocalImg
          path={local}
          literal={literal}
          marks="above"
          name={alt || (local ? fileName(local) : raw)}
          alt={alt}
          aria-label={alt || zoomLabel}
          title={el.getAttribute("title") || undefined}
          src={src}
          role={src ? "button" : undefined}
          tabIndex={src ? 0 : undefined}
          openWith={
            src
              ? (path, chosen) => onOpen([{ src: chosen, alt, kind: "image", path: path ?? undefined }], 0, mine)
              : undefined
          }
        />
      </ShotCell>
    );
  }
  if (tag === "A") {
    const href = el.getAttribute("href") || "";
    const title = el.getAttribute("title") || undefined;
    // A link inside a sentence stays a link: its player is under the paragraph.
    const inSentence = el.classList.contains("md-media-ref");
    const clip = inSentence ? null : title === "video" || title === "audio" ? title : mediaKind(href);
    if (clip) {
      const src = mediaSrc(href, baseDir);
      if (src) {
        return (
          <MediaCard
            key={key}
            kind={clip}
            src={src}
            name={mediaLabel(el.textContent || "", href)}
            path={resolveLocalPath(href, baseDir) || undefined}
            literal={resolveLocalPath(href, baseDir, () => true)}
            onOpen={(shots, index) => onOpen(shots, index, -1)}
          />
        );
      }
    }
    if (isLocalHref(href, baseDir)) {
      return (
        <LocalLink key={key} href={href} path={resolveLocalPath(href, baseDir)} baseDir={baseDir}>
          {kids}
        </LocalLink>
      );
    }
    // Only the web and mail open outside the app. `#section`, a relative path
    // with no folder to resolve it, or an unknown scheme has nowhere to go.
    if (!/^(https?|mailto):/i.test(href)) {
      return (
        <span key={key} title={title}>
          {kids}
        </span>
      );
    }
    return (
      <a
        key={key}
        href={href}
        title={title}
        target="_blank"
        rel="noopener noreferrer"
        onClick={(e) => {
          // WKWebView drops target=_blank. The app hands the link to `open`.
          if (!("__TAURI_INTERNALS__" in window)) return;
          e.preventDefault();
          void api.openUrl(href);
        }}
      >
        {kids}
      </a>
    );
  }
  if (tag === "CODE" && el.parentElement?.tagName !== "PRE") {
    const text = el.textContent || "";
    const ref = codePathRef(text);
    const target = ref ? fileTarget(ref, baseDir) : null;
    if (target) return <PathCode key={key} text={text} target={target} />;
  }
  const cls = el.getAttribute("class");
  if (cls === "md-cmd") {
    return (
      <p key={key} className={cls}>
        <Terminal className="md-mark" size={14} />
        {kids}
      </p>
    );
  }
  return createElement(
    tag.toLowerCase(),
    {
      key,
      className: cls || undefined,
      // A list that picks up after a code block keeps counting.
      start: tag === "OL" && el.hasAttribute("start") ? Number(el.getAttribute("start")) : undefined,
      style: el.style.textAlign ? { textAlign: el.style.textAlign } : undefined,
    },
    ...kids,
  );
}

function mediaLabel(name: string, href: string): string {
  if (name.trim()) return name.trim();
  const base = href.trim().split(/[?#]/)[0].split(/[\\/]/).pop() || "";
  try {
    return decodeURIComponent(base);
  } catch {
    return base;
  }
}

function MediaCard({
  kind,
  src: written,
  name,
  path,
  literal,
  onOpen,
}: {
  kind: MediaKind;
  src: string;
  name: string;
  path?: string;
  /** The path with `%20` still in it, when that spelling may be the file's name. */
  literal?: string | null;
  onOpen: (shots: Shot[], index: number) => void;
}) {
  const t = useT();
  const [posterFailed, setPosterFailed] = useState(false);
  const chosen = useChosenPath(literal ?? null, path ?? null);
  const usePath = chosen.path ?? path;
  // A video under a hidden folder plays from the copy the Mac makes.
  const shown = useShownMedia(kind === "video" ? usePath : null);
  const gone = useUploadGone(usePath);
  const locked = useLocked(usePath);
  const src =
    shown.state === "copy" ? fileSrc(shown.path) : chosen.path && chosen.path !== path ? fileSrc(chosen.path) : written;
  if (usePath && gone) return <MissingNote path={usePath} name={name} />;
  if (usePath && shown.state === "refused") return <MissingNote path={usePath} name={name} reason={shown.reason} />;
  if (chosen.pending || shown.state === "pending") {
    return <span className="md-media md-media-video md-img-wait" aria-busy="true" />;
  }
  const open = () => onOpen([{ src, alt: name, kind, path: usePath }], 0);
  const label = name ? `${t("media.play")}: ${name}` : t("media.play");
  const press = (e: { preventDefault: () => void; stopPropagation: () => void }) => {
    e.preventDefault();
    e.stopPropagation();
    open();
  };
  const marks = fileAttrs(usePath ? { path: usePath } : null);
  if (kind === "audio") {
    return (
      <button type="button" {...marks} className="md-media md-media-audio" aria-label={label} onClick={press}>
        <span className="md-media-mark">
          <Play size={14} className="md-media-play" />
        </span>
        <span className="md-media-name">{name || t("media.audio")}</span>
        {locked ? <LockMark /> : null}
      </button>
    );
  }
  const poster = src.includes("#") ? src : `${src}#t=0.1`;
  return (
    <button type="button" {...marks} className="md-media md-media-video" aria-label={label} onClick={press}>
      {posterFailed ? (
        <span className="md-media-fallback" />
      ) : (
        <video
          src={poster}
          muted
          playsInline
          preload="metadata"
          tabIndex={-1}
          onError={() => setPosterFailed(true)}
        />
      )}
      <span className="md-media-badge">
        <Play size={18} className="md-media-play" />
      </span>
      {locked ? <LockMark corner /> : null}
    </button>
  );
}

function galleryEntries(el: HTMLElement, baseDir: string | undefined): { shot: Shot; literal: string | null; written: string }[] {
  const entries: { shot: Shot; literal: string | null; written: string }[] = [];
  for (const child of Array.from(el.children)) {
    if (!(child instanceof HTMLElement) || child.tagName !== "IMG") continue;
    const raw = child.getAttribute("src") || "";
    const src = mediaSrc(raw, baseDir);
    if (!src) continue;
    const path = resolveLocalPath(raw, baseDir) ?? undefined;
    entries.push({
      shot: { src, alt: child.getAttribute("alt") || "", kind: "image", path },
      literal: resolveLocalPath(raw, baseDir, () => true),
      written: raw,
    });
  }
  return entries;
}

function AlbumImage({
  shot,
  literal,
  label,
  more,
  written,
  onOpen,
}: {
  /** The pictures this cell stands for, as the message writes them. */
  written: string[];
  shot: Shot;
  literal: string | null;
  label: string;
  more: number;
  onOpen: (path: string | null, src: string) => void;
}) {
  return (
    <span className="md-shot" data-shot={JSON.stringify(written)}>
      <RegionMark path={shot.path ?? null} literal={literal} place="corner" />
      <LocalImg
        path={shot.path ?? null}
        literal={literal}
        name={shot.alt || (shot.path ? fileName(shot.path) : label)}
        alt={shot.alt}
        aria-label={more > 0 ? `${label}, +${more}` : label}
        src={shot.src}
        role="button"
        tabIndex={0}
        openWith={onOpen}
      />
      {more > 0 ? (
        <span className="md-gallery-more" aria-hidden="true">
          +{more}
        </span>
      ) : null}
      <ShotMark written={written} />
    </span>
  );
}


/**
 * A picture. One on this Mac that does not load becomes a note saying which
 * file and where it was looked for, not a broken-image icon: a bot that wrote
 * a path relative to another folder then shows why. One under a hidden folder
 * is shown from the copy the Mac makes, or a note says why it cannot be.
 */
function LocalImg({
  path,
  literal,
  name,
  openWith,
  marks = "none",
  ...img
}: {
  path: string | null;
  name: string;
  /** The path with `%20` still in it, when that spelling may be the file's name. */
  literal?: string | null;
  /** Enlarge, at the path the picture actually loaded. */
  openWith?: (path: string | null, src: string) => void;
  /** Where a mark-only count sits. A gallery draws its own, on the cell. */
  marks?: "above" | "none";
} & React.ImgHTMLAttributes<HTMLImageElement>) {
  const chosen = useChosenPath(literal ?? null, path);
  const usePath = chosen.path ?? path;
  const shown = useShownMedia(usePath);
  const src =
    shown.state === "copy" ? fileSrc(shown.path) : chosen.path && chosen.path !== path ? fileSrc(chosen.path) : img.src;
  const [failed, setFailed] = useState(false);
  // A picture already on screen stays in the window's cache after its file is deleted.
  const gone = useUploadGone(usePath);
  const locked = useLocked(usePath);
  useEffect(() => setFailed(false), [src]);
  const show = openWith
    ? (e: { preventDefault: () => void; stopPropagation: () => void }) => {
        e.preventDefault();
        e.stopPropagation();
        openWith(usePath, typeof src === "string" ? src : "");
      }
    : undefined;
  const picture = (
    <img
      {...img}
      {...fileAttrs(usePath ? { path: usePath } : null)}
      src={src}
      onClick={show ?? img.onClick}
      onKeyDown={
        show
          ? (e) => {
              if (e.key !== "Enter" && e.key !== " ") return;
              show(e);
            }
          : img.onKeyDown
      }
      onError={
        usePath
          ? () => {
              // A copy cleared in Settings is made again, once.
              if (shown.state === "copy" && retryCopy(usePath)) return;
              setFailed(true);
            }
          : undefined
      }
    />
  );
  const drawn = locked ? (
    <span className="md-locked">
      {picture}
      <LockMark corner />
    </span>
  ) : (
    picture
  );
  // The count stays when the file cannot be drawn: it belongs to the message.
  const body =
    usePath && gone ? (
      <MissingNote path={usePath} name={name} />
    ) : usePath && shown.state === "refused" ? (
      <MissingNote path={usePath} name={name} reason={shown.reason} />
    ) : chosen.pending || shown.state === "pending" ? (
      <span className="md-img-wait" aria-busy="true" aria-label={name} />
    ) : failed && usePath ? (
      <MissingNote path={usePath} name={name} />
    ) : (
      drawn
    );
  if (marks !== "above") return body;
  return (
    <>
      <RegionMark path={path} literal={literal ?? null} place="above" />
      {body}
    </>
  );
}

/**
 * A link to a file on this Mac. A text or code file opens beside the chat; a
 * folder, a picture or a document opens in its own app, as it always did.
 */
function LocalLink({
  href,
  path,
  baseDir,
  children,
}: {
  href: string;
  path: string | null;
  baseDir?: string;
  children: ReactNode;
}) {
  const openFile = useFileOpen();
  const [missing, setMissing] = useState(false);
  const literal = resolveLocalPath(href, baseDir, () => true);
  const chosen = useChosenPath(literal, path);
  // Until the spelling is known, the link uses the path the escapes spell.
  const usePath = chosen.path ?? path;
  const gone = useUploadGone(usePath);
  const locked = useLocked(usePath);
  // A relative link keeps how it was written, for the search under the bot's folder.
  const written = usePath ? fileTarget(parseFileRef(href.replace(/^file:\/\//, "")), baseDir) : null;
  const target = usePath ? { ...(written ?? { path: usePath }), path: usePath } : null;
  // The link's own words name the file better than the name it was saved under.
  const knownGone = !!(usePath && gone);
  return (
    <FileChip
      name={chipLabel(children, usePath)}
      path={usePath}
      gone={knownGone || missing}
      locked={locked && !knownGone}
      href={knownGone ? undefined : href}
      target={target}
      onClick={(e) => {
        e.preventDefault();
        if (!usePath || !target) return;
        if (openFile && opensInPanel(target.path)) openFile.open(target);
        else void api.openPath(usePath).then(() => setMissing(false), () => setMissing(true));
      }}
    />
  );
}

/**
 * Which spelling to open. The written path (`%20` still in the name) wins when
 * that file or folder is there. Otherwise the escapes are the name (`%20` is a
 * space). A decoded path under a hidden folder is never the written spelling:
 * `%2e` must not skip the check that refuses that folder.
 */
function useChosenPath(literal: string | null, decoded: string | null): { path: string | null; pending: boolean } {
  const differs =
    !!literal && !!decoded && literal !== decoded && missingReason(decoded) !== "hidden";
  const key = differs ? `${literal}\0${decoded}` : "";
  const [settled, setSettled] = useState<{ key: string; path: string } | null>(null);
  useEffect(() => {
    if (!differs || !literal || !decoded) return;
    let live = true;
    void api.pathKinds([literal]).then(
      (kinds) => {
        if (!live) return;
        const kind = kinds[0];
        const path = kind === "file" || kind === "dir" ? literal : decoded;
        rememberLocalSpelling(literal, path);
        setSettled({ key, path });
      },
      () => {
        if (!live) return;
        rememberLocalSpelling(literal, decoded);
        setSettled({ key, path: decoded });
      },
    );
    return () => {
      live = false;
    };
  }, [differs, literal, decoded, key]);
  if (!differs) return { path: decoded, pending: false };
  if (!settled || settled.key !== key) return { path: null, pending: true };
  return { path: settled.path, pending: false };
}

/** Inline code that names a file, `src/foo.ts:53`: a click shows it beside the chat. */
function PathCode({ text, target }: { text: string; target: FileTarget }) {
  const openFile = useFileOpen();
  const t = useT();
  if (!openFile) return <code>{text}</code>;
  return (
    <code
      className="md-path"
      {...fileAttrs(target)}
      role="button"
      tabIndex={0}
      title={t("file.show")}
      onClick={(e) => {
        e.preventDefault();
        e.stopPropagation();
        openFile.open(target);
      }}
      onKeyDown={(e) => {
        if (e.key !== "Enter" && e.key !== " ") return;
        e.preventDefault();
        openFile.open(target);
      }}
    >
      {text}
    </code>
  );
}
