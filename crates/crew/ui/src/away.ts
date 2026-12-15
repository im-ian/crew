/**
 * `html.is-away` while the page is hidden (minimized, on another space, covered
 * by other windows), so nothing loops for nobody: styles.css holds the looping
 * animations and orbitRoll.ts stops rolling. A window that only lost focus is
 * still on screen and still read, so its dots, spinners and faces keep moving;
 * pollPace.ts asks the same question for the polling. Returns the way out.
 */
export function watchAway(doc: Document = document): () => void {
  const update = () => {
    doc.documentElement.classList.toggle("is-away", doc.hidden);
  };
  update();
  doc.addEventListener("visibilitychange", update);
  return () => {
    doc.removeEventListener("visibilitychange", update);
    doc.documentElement.classList.remove("is-away");
  };
}

export function isAway(): boolean {
  return typeof document !== "undefined" && !!document.documentElement?.classList.contains("is-away");
}
