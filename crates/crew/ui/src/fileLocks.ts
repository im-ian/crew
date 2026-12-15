import { useEffect, useSyncExternalStore } from "react";
import { api } from "./api";
import { isCrewUpload } from "./uploadGone";

// The files the user locked, as the Mac keeps them. One list for the app, read
// again when the window comes back, since a phone may have changed it.
let locked: ReadonlySet<string> = new Set();
let read = false;
const listeners = new Set<() => void>();

function keep(list: string[]) {
  locked = new Set(list);
  listeners.forEach((listener) => listener());
}

export function loadLocks(): Promise<void> {
  read = true;
  return Promise.resolve(api.fileLocks?.()).then(
    (list) => {
      if (list) keep(list);
    },
    () => {},
  );
}

export async function setFileLock(path: string, on: boolean) {
  keep(await api.setFileLock(path, on));
}

const back = () => void loadLocks();

function subscribe(listener: () => void) {
  if (!listeners.size) window.addEventListener("focus", back);
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (!listeners.size) window.removeEventListener("focus", back);
  };
}

function useFirstRead(wanted: boolean) {
  useEffect(() => {
    if (wanted && !read) void loadLocks();
  }, [wanted]);
}

/** Every locked file, for a list of files. */
export function useFileLocks(): ReadonlySet<string> {
  useFirstRead(true);
  const now = () => locked;
  return useSyncExternalStore(subscribe, now, now);
}

/** Whether one file is locked. Only a file Crew keeps can be. */
export function useLocked(path: string | null | undefined): boolean {
  const own = !!path && isCrewUpload(path);
  useFirstRead(own);
  const now = () => own && locked.has(path);
  return useSyncExternalStore(subscribe, now, now);
}

/** For tests: forget what was read. */
export function resetFileLocks() {
  read = false;
  locked = new Set();
}
