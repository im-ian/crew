/**
 * `html.is-away` while the page is hidden or another window is in front, so nothing
 * loops for nobody: styles.css holds the looping animations and orbitRoll.ts stops
 * rolling. Returns the way out.
 */
export function watchAway(doc: Document = document, win: Window = window): () => void {
  const update = () => {
    doc.documentElement.classList.toggle("is-away", doc.hidden || !doc.hasFocus());
  };
  update();
  win.addEventListener("focus", update);
  win.addEventListener("blur", update);
  doc.addEventListener("visibilitychange", update);
  return () => {
    win.removeEventListener("focus", update);
    win.removeEventListener("blur", update);
    doc.removeEventListener("visibilitychange", update);
    doc.documentElement.classList.remove("is-away");
  };
}

export function isAway(): boolean {
  return typeof document !== "undefined" && !!document.documentElement?.classList.contains("is-away");
}
