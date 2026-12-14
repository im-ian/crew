import { createContext, useContext, type ReactNode } from "react";
import { isMediaBlock, splitBubbles } from "./bubbles";
import { workDir } from "./fileRef";
import { mediaKind, mediaSrc, messageDefinitions, renderMarkdown, resolveLocalPath } from "./markdown";
import { splitReply } from "./reply";
import { runPeer } from "./tools";
import type { AgentInfo, ChatMessage } from "./types";
import type { Shot } from "./components/MediaPreview";

/** Where one bubble's pictures start in the conversation album. */
export type Album = {
  shots: Shot[];
  at: Map<string, number>;
};

const AlbumContext = createContext<Album | null>(null);

export function PictureAlbumProvider({ album, children }: { album: Album; children: ReactNode }) {
  return <AlbumContext.Provider value={album}>{children}</AlbumContext.Provider>;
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
  const path = resolveLocalPath(raw, baseDir) ?? undefined;
  return { src, alt: el.getAttribute("alt") || "", kind: "image", path };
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
 * Pictures one chat message draws, media blocks first and then the balloons,
 * which is the order the thread paints them. A video is not a neighbour.
 */
function incomingPieces(message: ChatMessage, baseDir: string | undefined): Piece[] {
  const { body } = splitReply(shownText(message));
  const defs = messageDefinitions(body) || undefined;
  const raw = splitBubbles(body);
  const media = raw.filter((part) => isMediaBlock(part));
  const parts = raw.filter((part) => !isMediaBlock(part));
  const pieces: Piece[] = [];
  media.forEach((text, i) => pieces.push({ key: mediaKey(message.id, i), text, defs, baseDir }));
  parts.forEach((text, i) => pieces.push({ key: partKey(message.id, i), text, defs, baseDir }));
  return pieces;
}

/** A user's row: the same media blocks, then the words joined into one balloon. */
function userPieces(message: ChatMessage, baseDir: string | undefined): Piece[] {
  const { body } = splitReply(message.text || "");
  const raw = splitBubbles(body);
  const media = raw.filter((part) => isMediaBlock(part));
  const prose = raw.filter((part) => !isMediaBlock(part)).join("\n\n");
  const pieces: Piece[] = [];
  media.forEach((text, i) => pieces.push({ key: mediaKey(message.id, i), text, baseDir }));
  if (prose.trim()) pieces.push({ key: proseKey(message.id), text: prose, baseDir });
  return pieces;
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

/** The side chat draws each paragraph in order, without lifting pictures above the words. */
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
  if (!hit || !clicked || hit.src !== clicked.src) return local;
  return { shots: album.shots, index: at };
}
