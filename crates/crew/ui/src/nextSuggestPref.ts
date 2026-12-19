import { useEffect, useSyncExternalStore } from "react";
import { api } from "./api";

// On until the daemon says otherwise. One value for the window: the composer
// and settings read it here, so a change shows in both at once.
let on = true;
const listeners = new Set<() => void>();
const emit = () => listeners.forEach((l) => l());

// Read again each time a window opens on it or comes back to the front, so a
// change made on the other device shows (as `useAnswerHold` does).
let reading = false;
function load() {
  if (reading) return;
  reading = true;
  void api.getNextSuggest().then(
    (got) => {
      reading = false;
      if (typeof got === "boolean" && got !== on) {
        on = got;
        emit();
      }
    },
    () => {
      reading = false;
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
  useEffect(() => {
    load();
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  }, []);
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
