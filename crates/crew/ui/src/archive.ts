import { mediaKind } from "./markdown";

/**
 * The bot info sheet's 보관함: the links and files a bot's chat brought up, one
 * entry per address, at the first time it appeared. The daemon keeps them
 * (`archive_index.rs`) and the sheet asks for a page at a time.
 */
export type ArchiveKind = "pr" | "issue" | "release" | "doc" | "link" | "text" | "code" | "image" | "file";
export type ArchiveSection = "links" | "files";
export type ArchiveTab = "links" | "files" | "images";

export type ArchiveItem = {
  /** One per link (the address) or file (the path); also the pin key. */
  key: string;
  section: ArchiveSection;
  kind: ArchiveKind;
  title: string;
  /** Where it is: `owner/repo · PR #1`, a host, or a folder. */
  where: string;
  /** A GitHub PR's or issue's number, which the sheet labels in its language. */
  num?: string;
  /** Where a file came from: shown, attached, or named in a reply. */
  from?: "shown" | "attached" | "named";
  url?: string;
  path?: string;
  /** The first time it came up, and the line that said it. */
  ts: number;
  msgId: string;
  /** The bot whose chat it came from. */
  agent: string;
};

/** Where the page after this one starts. */
export type ArchiveCursor = { ts: number; key: string };

/** How many entries each tab holds. A search does not change them. */
export type ArchiveCounts = { links: number; files: number; images: number };

export type ArchivePage = {
  items: ArchiveItem[];
  /** The tab's pinned entries, on the first page only. */
  pinned: ArchiveItem[];
  counts: ArchiveCounts;
  next: ArchiveCursor | null;
};

export type ArchiveAsk = {
  agent: string;
  /** A lead's sheet holds what its group's bots brought up too. */
  team: boolean;
  /** `gone`: every file no longer on disk, all at once. */
  tab: ArchiveTab | "gone";
  query: string;
  after: ArchiveCursor | null;
  limit: number;
};

/** The gone-file icon's judgment: the file is not on disk. A hidden folder is not this. */
export function fileIsMissing(state: string | undefined): boolean {
  return state === "missing";
}

/**
 * What Crew's preview can show for this entry. A picture, or a clip that
 * sits with the other files. A document or a link has none.
 */
export function previewKind(item: { kind: ArchiveKind; path?: string }): "image" | "video" | "audio" | null {
  if (!item.path) return null;
  if (item.kind === "image") return "image";
  return mediaKind(item.path);
}

/**
 * The kind to show: what GitHub says a link is, when it said. A bot that
 * wrote a PR's address as `/issues/375` still gets a PR.
 */
export function shownKind(item: ArchiveItem, github?: { kind?: "pr" | "issue" }): ArchiveKind {
  return (item.kind === "pr" || item.kind === "issue") && github?.kind ? github.kind : item.kind;
}

export type ArchiveDay = "today" | "week" | "older";

export function dayOf(ts: number, now: number): ArchiveDay {
  const start = new Date(now);
  start.setHours(0, 0, 0, 0);
  if (ts >= start.getTime()) return "today";
  if (ts >= start.getTime() - 6 * 86_400_000) return "week";
  return "older";
}

/** Newest first: what the bot brought up last is what the reader looks for. */
export function newestFirst(items: readonly ArchiveItem[]): ArchiveItem[] {
  return [...items].sort((a, b) => b.ts - a.ts);
}
