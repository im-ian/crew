import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { api } from "./api";
import { bubbleRuns, isMediaBlock, splitBubbles } from "./bubbles";
import { workDir } from "./fileRef";
import { mediaKind, mediaSrc, messageDefinitions, missingReason, renderMarkdown, resolveLocalPath } from "./markdown";
import { replyBody } from "./reply";
import { runPeer } from "./tools";
import { fileSrc } from "./transport";
import type { AgentInfo, ChatMessage } from "./types";
import type { Shot } from "./components/MediaPreview";

/** Where one bubble's pictures start in the conversation album. */
export type Album = {
  shots: Shot[];
  at: Map<string, number>;
};

const AlbumContext = createContext<Album | null>(null);

/** The written spelling (`%20` still in the name) of an album shot, when it may be the file. */
const literals = new WeakMap<Shot, string>();
/** A shot's picture as the message writes it, which is what a bookmark keeps. */
const sources = new WeakMap<Shot, string>();
/** Which spelling a probe already chose, keyed by the written path. */
const picked = new Map<string, string>();

/** Remember which spelling of `literal` is the file, so the viewer uses the bubble's path. */
export function rememberLocalSpelling(literal: string, path: string) {
  picked.set(literal, path);
}

/** The spelling a probe chose, or null when it has not answered yet. */
export function rememberedSpelling(literal: string | null, decoded: string | null): string | null {
  if (!literal || !decoded || literal === decoded) return decoded;
  return picked.get(literal) ?? null;
}

function chosenShot(shot: Shot): Shot {
  const literal = literals.get(shot);
  if (!literal || !shot.path) return shot;
  const chosen = picked.get(literal);
  if (!chosen || chosen === shot.path) return shot;
  return { ...shot, path: chosen, src: fileSrc(chosen) };
}

export function PictureAlbumProvider({ album, children }: { album: Album; children: ReactNode }) {
  const [source, setSource] = useState(album);
  const [resolved, setResolved] = useState(album);
  if (source !== album) {
    setSource(album);
    setResolved(album);
  }
  useEffect(() => {
    const jobs = album.shots.filter((shot) => literals.has(shot));
    if (!jobs.length) return;
    let live = true;
    void api.pathKinds(jobs.map((shot) => literals.get(shot)!)).then(
      (kinds) => {
        if (!live) return;
        jobs.forEach((shot, i) => {
          const literal = literals.get(shot);
          const decoded = shot.path;
          if (!literal || !decoded) return;
          const kind = kinds[i];
          rememberLocalSpelling(literal, kind === "file" || kind === "dir" ? literal : decoded);
        });
        setResolved({ shots: album.shots.map(chosenShot), at: album.at });
      },
      () => {},
    );
    return () => {
      live = false;
    };
  }, [album]);
  return <AlbumContext.Provider value={resolved}>{children}</AlbumContext.Provider>;
}

export function usePictureAlbum(): Album | null {
  return useContext(AlbumContext);
}

export function mediaKey(id: string, index: number): string {
  return `${id}\0media-${index}`;
}

export function partKey(id: string, index: number): string {
  return `${id}\0part-${index}`;
}

export function proseKey(id: string): string {
  return `${id}\0prose`;
}

export function peekKey(id: string, index: number): string {
  return `${id}\0peek-${index}`;
}

const CREW_MARK = /^\[crew (from:[^\]]+|routine:[^\]]+|channel:[^\]]+|system)\]$/;

/** The text a balloon draws. Assistant rows drop the crew envelope lines first. */
function shownText(message: ChatMessage): string {
  const raw = message.text || "";
  if (message.role !== "assistant") return raw;
  return raw
    .split("\n")
    .filter((line) => !CREW_MARK.test(line.trim()))
    .join("\n")
    .trim();
}

type Piece = { key: string; text: string; defs?: string; baseDir?: string };

function imageShot(el: HTMLElement, baseDir: string | undefined): Shot | null {
  const raw = el.getAttribute("src") || "";
  if (!raw || mediaKind(raw)) return null;
  const src = mediaSrc(raw, baseDir);
  if (!src) return null;
  const decoded = resolveLocalPath(raw, baseDir);
  const literal = resolveLocalPath(raw, baseDir, () => true);
  const shot: Shot = { src, alt: el.getAttribute("alt") || "", kind: "image", path: decoded ?? undefined };
  sources.set(shot, raw);
  // The bubble probes this spelling. The viewer reads the same answer.
  if (literal && decoded && literal !== decoded && missingReason(decoded) !== "hidden") {
    literals.set(shot, literal);
  }
  return shot;
}

/** Pictures in the HTML `renderMarkdown` produced, in the order the bubble draws them. */
export function imagesIn(text: string, defs?: string, baseDir?: string): Shot[] {
  if (typeof document === "undefined") return [];
  const key = `${baseDir ?? ""}\0${defs ?? ""}\0${text}`;
  const hit = imageCache.get(key);
  if (hit) return hit;
  const tmpl = document.createElement("template");
  tmpl.innerHTML = renderMarkdown(text, defs);
  const shots: Shot[] = [];
  const walk = (node: Node) => {
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    const el = node as HTMLElement;
    if (el.classList.contains("md-gallery")) {
      for (const child of Array.from(el.children)) {
        if (!(child instanceof HTMLElement) || child.tagName !== "IMG") continue;
        const shot = imageShot(child, baseDir);
        if (shot) shots.push(shot);
      }
      return;
    }
    if (el.tagName === "IMG") {
      const shot = imageShot(el, baseDir);
      if (shot) shots.push(shot);
      return;
    }
    for (const child of Array.from(el.childNodes)) walk(child);
  };
  for (const child of Array.from(tmpl.content.childNodes)) walk(child);
  imageCache.set(key, shots);
  if (imageCache.size > 200) {
    const first = imageCache.keys().next().value;
    if (first) imageCache.delete(first);
  }
  return shots;
}

const imageCache = new Map<string, Shot[]>();

function buildAlbum(pieces: Piece[]): Album {
  const shots: Shot[] = [];
  const at = new Map<string, number>();
  for (const piece of pieces) {
    const found = imagesIn(piece.text, piece.defs, piece.baseDir);
    if (!found.length) continue;
    at.set(piece.key, shots.length);
    shots.push(...found);
  }
  return { shots, at };
}

/**
 * Pictures one chat message draws, in the order written, which is the order the
 * thread paints them. A video is not a neighbour.
 */
function incomingPieces(message: ChatMessage, baseDir: string | undefined): Piece[] {
  const body = replyBody(shownText(message));
  const defs = messageDefinitions(body) || undefined;
  return bubbleRuns(splitBubbles(body)).flatMap((run) =>
    run.parts.map((text, i) => ({
      key: (run.media ? mediaKey : partKey)(message.id, run.at + i),
      text,
      defs,
      baseDir,
    })),
  );
}

/** A user's row: media blocks first, then the words joined into one balloon. */
function userPieces(message: ChatMessage, baseDir: string | undefined): Piece[] {
  const body = replyBody(message.text || "");
  const raw = splitBubbles(body);
  const media = raw.filter((part) => isMediaBlock(part));
  const prose = raw.filter((part) => !isMediaBlock(part)).join("\n\n");
  const pieces: Piece[] = [];
  media.forEach((text, i) => pieces.push({ key: mediaKey(message.id, i), text, baseDir }));
  if (prose.trim()) pieces.push({ key: proseKey(message.id), text: prose, baseDir });
  return pieces;
}

/**
 * The pictures a block of a message draws, each as a reply names it: its path,
 * its web address, or its name.
 */
export function pictureRefs(text: string, defs?: string, baseDir?: string): string[] {
  return imagesIn(text, defs, baseDir).map(refOf).filter(Boolean);
}

function refOf(found: Shot): string {
  const shot = chosenShot(found);
  return shot.path ?? (/^https?:\/\//i.test(shot.src) ? shot.src : shot.alt);
}

/** The same pictures as the message writes them, each once, for their bookmarks. */
export function pictureSources(text: string, defs?: string, baseDir?: string): string[] {
  return [...new Set(imagesIn(text, defs, baseDir).map((shot) => sources.get(shot)!))];
}

/** The written spelling of the picture a reply would name `ref`. */
export function pictureSource(ref: string, text: string, defs?: string, baseDir?: string): string | undefined {
  const found = imagesIn(text, defs, baseDir).find((shot) => refOf(shot) === ref);
  return found && sources.get(found);
}

/**
 * The open conversation's pictures, in message order. Bot notes that open in
 * the side chat are that chat's pictures, not these. A room's notes stay,
 * because the thread unfolds them here.
 */
export function chatAlbum(
  messages: readonly ChatMessage[],
  opt: { agents: readonly AgentInfo[]; current: AgentInfo | null; sideNotes: boolean },
): Album {
  const pieces: Piece[] = [];
  for (const message of messages) {
    if (message.answer || message.secret_event) continue;
    if (
      message.kind === "file" ||
      message.kind === "tool" ||
      message.kind === "login" ||
      message.kind === "login_done"
    ) {
      continue;
    }
    if (message.from === "crew") continue;
    const peer = runPeer(message, opt.agents);
    if (peer && opt.sideNotes && !peer.startsWith("#")) continue;
    if (message.role === "system" && message.from !== "user" && !peer) continue;
    const base =
      message.role === "user"
        ? workDir(opt.current)
        : workDir(opt.agents.find((agent) => agent.id === message.from) ?? opt.current);
    const list = message.role === "user" ? userPieces(message, base) : incomingPieces(message, base);
    pieces.push(...list);
  }
  return buildAlbum(pieces);
}

/** The side chat draws each paragraph in order, pictures inside their balloons. */
export function peekAlbum(
  rows: readonly ChatMessage[],
  dir: (message: ChatMessage) => string | undefined,
): Album {
  const pieces: Piece[] = [];
  for (const message of rows) {
    const baseDir = dir(message);
    const defs = messageDefinitions(message.text || "") || undefined;
    splitBubbles(message.text || "").forEach((text, i) => {
      pieces.push({ key: peekKey(message.id, i), text, defs, baseDir });
    });
  }
  return buildAlbum(pieces);
}

/**
 * The clicked picture's place in the conversation. A mismatch keeps the
 * bubble's own list, so a choice card or a quote is never widened.
 */
export function placeInAlbum(
  album: Album | null,
  key: string | undefined,
  shots: Shot[],
  index: number,
  bodyIndex: number,
): { shots: Shot[]; index: number } {
  const local = { shots, index: Math.min(Math.max(index, 0), Math.max(shots.length - 1, 0)) };
  if (!album || !key || bodyIndex < 0 || !shots.length) return local;
  const start = album.at.get(key);
  if (start == null) return local;
  const at = start + bodyIndex;
  const hit = album.shots[at];
  const clicked = shots[index];
  if (!hit || !clicked) return local;
  const shown = chosenShot(hit);
  // The bubble may already have picked the written name. Compare that too.
  if (shown.src !== clicked.src && hit.src !== clicked.src) return local;
  return { shots: album.shots.map(chosenShot), index: at };
}
