import { useEffect, useSyncExternalStore } from "react";
import { api } from "./api";

// On until the daemon says otherwise. One value for the window: the composer
// and settings read it here, so a change shows in both at once.
let on = true;
let loaded = false;
const listeners = new Set<() => void>();
const emit = () => listeners.forEach((l) => l());

function load() {
  if (loaded) return;
  loaded = true;
  void api.getNextSuggest().then(
    (got) => {
      if (typeof got === "boolean" && got !== on) {
        on = got;
        emit();
      }
    },
    () => {
      loaded = false;
    },
  );
}

/** Whether "next say" suggestions are on, and the way to change it. */
export function useNextSuggest(): [boolean, (next: boolean) => void] {
  const value = useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => void listeners.delete(cb);
    },
    () => on,
  );
  useEffect(load, []);
  const set = (next: boolean) => {
    const before = on;
    on = next;
    emit();
    void api.setNextSuggest(next).catch(() => {
      on = before;
      emit();
    });
  };
  return [value, set];
}
