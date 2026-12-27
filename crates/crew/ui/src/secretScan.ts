// Settings › 시크릿 "파일에 남은 시크릿 값": what the daemon's sweep sends, kept
// outside the screen so a search goes on while another section is shown.
// Only names, paths and counts come here: never a value or the text around it.
import { Channel } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import { invoke } from "./transport";

export type SweepHit = {
  /** `scope/name`, the same key an account has. */
  id: string;
  name: string;
  /** Masked, for showing only: under the Crew home, or absolute for another AI. */
  path: string;
  count: number;
  /** `server` is the team notes, whose original is not on this computer. */
  kind: "mask" | "report" | "server" | "ai";
  /** What `open` takes. One number per file. */
  file: number;
  /** The bot whose file it is, sent only when the path says so. */
  bot?: string;
};

export type SweepUnread = { path: string; why: "busy" | "denied" | "gone"; file: number; bot?: string };

export type SweepAi = {
  cli: string;
  status: "files" | "unchecked";
  root?: string;
  scanned: number;
  hits: number;
  skipped: number;
  left_out?: number;
};

export type SweepFound = {
  ticket: number;
  /** Files that could not be read. */
  skipped: number;
  /** Binary files, links and the like, not opened on purpose. */
  left_out?: number;
  ai_unchecked?: string[];
  /** The files behind `skipped`, the first 40 of them. */
  unread?: SweepUnread[];
};

export type SweepDone = {
  masked_files: number;
  report_only: number;
  skipped: number;
  left_out?: number;
  cancelled: boolean;
  /** Places rewritten. */
  masked: number;
  /** Chats left because a reply was still being written, the file could not be read or written, or a cancel meant they never started. */
  missed?: { chat: string; path: string; file: number }[];
};

export type SweepEvent =
  | {
      type: "sweep_progress";
      phase: "find" | "mask";
      files_seen: number;
      files_done: number;
      skipped: number;
      folder: string;
      /** Absent while not yet counted. */
      files_total?: number;
    }
  | { type: "sweep_hits"; hits: SweepHit[] }
  | ({ type: "sweep_ai" } & SweepAi)
  | ({ type: "sweep_found" } & SweepFound)
  | ({ type: "sweep_done" } & SweepDone);

export type SweepBackend = {
  /** Settles when the stream ends. */
  find: (on: (e: SweepEvent) => void) => Promise<void>;
  mask: (ticket: number, ids: string[], on: (e: SweepEvent) => void) => Promise<void>;
  cancel: () => Promise<void>;
  /** Shows a found file in Finder or File Explorer. */
  open: (ticket: number, file: number) => Promise<void>;
};

/**
 * A search or a mask over a channel. It is over when its result is here, not
 * when the command answers: Tauri fetches a large message after the fact, so
 * the answer can come first.
 */
function stream(cmd: string, args: Record<string, unknown>, on: (e: SweepEvent) => void) {
  return new Promise<void>((resolve, reject) => {
    const channel = new Channel<SweepEvent>();
    channel.onmessage = (e) => {
      on(e);
      if (e.type === "sweep_found" || e.type === "sweep_done") resolve();
    };
    invoke(cmd, { ...args, on: channel }).catch(reject);
  });
}

/** The desktop window's commands. A phone has no screen for this. */
let backend: SweepBackend = {
  find: (on) => stream("sweep_find", {}, on),
  mask: (ticket, ids, on) => stream("sweep_mask", { ticket, ids }, on),
  cancel: () => invoke("sweep_cancel"),
  open: (ticket, file) => invoke("sweep_open", { ticket, file }),
};

export function setSweepBackend(next: SweepBackend) {
  backend = next;
}

export type ScanState = {
  run: "idle" | "finding" | "found" | "masking" | "done";
  progress: { seen: number; done: number; total: number | null };
  hits: SweepHit[];
  ai: SweepAi[];
  found: SweepFound | null;
  /** Secrets the user took out of the mask. */
  unpicked: string[];
  outcome: SweepDone | null;
  error: { phase: "find" | "mask" | "open"; message: string } | null;
};

const IDLE: ScanState = {
  run: "idle",
  progress: { seen: 0, done: 0, total: null },
  hits: [],
  ai: [],
  found: null,
  unpicked: [],
  outcome: null,
  error: null,
};

let state = IDLE;
/** Events of a search or mask that was left behind are dropped. */
let turn = 0;
const listeners = new Set<() => void>();

function set(next: Partial<ScanState>) {
  state = { ...state, ...next };
  for (const fn of listeners) fn();
}

function subscribe(fn: () => void) {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

export function useSecretScan(): ScanState {
  return useSyncExternalStore(subscribe, () => state);
}

function apply(e: SweepEvent) {
  if (e.type === "sweep_progress") {
    set({ progress: { seen: e.files_seen, done: e.files_done, total: e.files_total ?? null } });
  } else if (e.type === "sweep_hits") {
    set({ hits: state.hits.concat(e.hits) });
  } else if (e.type === "sweep_ai") {
    set({ ai: [...state.ai, e] });
  } else if (e.type === "sweep_found") {
    set({ run: "found", found: e });
  } else if (state.run === "masking") {
    set({ run: "done", outcome: e });
  } else {
    // A search someone else cancelled: nothing was masked.
    set(IDLE);
  }
}

function start(phase: "find" | "mask", begin: Partial<ScanState>, call: (on: (e: SweepEvent) => void) => Promise<void>) {
  const mine = ++turn;
  const running = phase === "find" ? "finding" : "masking";
  set({ ...begin, run: running, progress: IDLE.progress, error: null });
  const failed = (message: string) => {
    if (mine !== turn) return;
    set({ ...IDLE, error: { phase, message } });
  };
  call((e) => {
    if (mine === turn) apply(e);
  })
    .then(() => {
      if (state.run === running) failed("the sweep stopped");
    })
    .catch((err) => failed(err instanceof Error ? err.message : String(err)));
}

export function findSecrets() {
  start("find", IDLE, (on) => backend.find(on));
}

export function maskSecrets(ids: string[]) {
  const ticket = state.found?.ticket;
  if (state.run !== "found" || ticket === undefined || !ids.length) return;
  start("mask", {}, (on) => backend.mask(ticket, ids, on));
}

export function openFound(file: number) {
  const ticket = state.found?.ticket;
  if (ticket === undefined) return;
  const mine = turn;
  backend.open(ticket, file).catch((err) => {
    if (mine === turn) set({ error: { phase: "open", message: err instanceof Error ? err.message : String(err) } });
  });
}

export function pickSecrets(ids: string[], on: boolean) {
  const rest = state.unpicked.filter((id) => !ids.includes(id));
  set({ unpicked: on ? rest : [...rest, ...ids] });
}

/** Stops a search. */
export function cancelSearch() {
  if (state.run !== "finding") return;
  turn += 1;
  set(IDLE);
  void backend.cancel().catch(() => {});
}

/** Settings closed: a search stops, a mask runs to its end, the rest is forgotten. */
export function closeScan() {
  if (state.run === "masking") return;
  if (state.run === "finding") return cancelSearch();
  set(IDLE);
}

/** Tests start each case with nothing searched. */
export function resetScan() {
  turn += 1;
  set(IDLE);
}
