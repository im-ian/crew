/**
 * The phone's Back button (and a browser's) closes an open overlay instead of
 * leaving the page. Opening pushes one history entry; Back pops it and calls
 * `onBack`; closing any other way pops it so Back is not left owing a step.
 * Strict Mode mounts twice, so the entry is shared and given up a tick later.
 */
const MARK = "crewBack";
let holders = 0;

export function holdBack(onBack: () => void): () => void {
  if (typeof window === "undefined") return () => {};
  holders++;
  if (!(window.history.state && window.history.state[MARK])) {
    window.history.pushState({ ...(window.history.state ?? {}), [MARK]: true }, "");
  }
  const onPop = () => {
    if (!(window.history.state && window.history.state[MARK])) onBack();
  };
  window.addEventListener("popstate", onPop);
  return () => {
    window.removeEventListener("popstate", onPop);
    holders--;
    window.setTimeout(() => {
      if (holders === 0 && window.history.state && window.history.state[MARK]) window.history.back();
    }, 0);
  };
}
