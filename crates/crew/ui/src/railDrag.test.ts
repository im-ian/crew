/**
 * @vitest-environment happy-dom
 */
import { afterEach, beforeEach, expect, it } from "vitest";
import { installRailDrag } from "./mobile";

let open = false;
let stop = () => {};
let now = 0;

function touch(type: string, target: Element, x: number, y = 300) {
  now += 16;
  const point = { clientX: x, clientY: y, target };
  const e = new Event(type, { bubbles: true, cancelable: true });
  Object.defineProperties(e, {
    touches: { value: type === "touchend" ? [] : [point] },
    changedTouches: { value: [point] },
    timeStamp: { value: now },
  });
  target.dispatchEvent(e);
  return e;
}

beforeEach(() => {
  open = false;
  document.body.innerHTML = `
    <div class="app">
      <div class="rail-scrim"></div>
      <aside><div class="row">bot</div></aside>
      <main><p class="msg">hi</p><pre class="code">x</pre><div class="peek-room"><p class="pane">p</p></div></main>
    </div>`;
  const rail = document.querySelector<HTMLElement>("aside")!;
  Object.defineProperty(rail, "offsetWidth", { value: 300 });
  stop = installRailDrag({
    app: () => document.querySelector<HTMLElement>(".app"),
    isOpen: () => open,
    setOpen: (v) => (open = v),
  });
});
afterEach(() => stop());

const app = () => document.querySelector<HTMLElement>(".app")!;
const rail = () => document.querySelector<HTMLElement>("aside")!;
const msg = () => document.querySelector(".msg")!;

it("pulls the rail out under a finger from the left edge, and opens past half", () => {
  touch("touchstart", msg(), 10);
  const move = touch("touchmove", msg(), 60);
  expect(move.defaultPrevented).toBe(true);
  expect(app().classList.contains("rail-dragging")).toBe(true);
  touch("touchmove", msg(), 175);
  expect(rail().style.transform).toBe("translateX(-45.9%)");
  // Held still, then let go: past half, so it opens.
  now += 300;
  touch("touchend", msg(), 175);
  expect(open).toBe(true);
  expect(app().classList.contains("rail-dragging")).toBe(false);
  expect(rail().style.transform).toBe("");
});

it("slides back when let go short of half without a flick", () => {
  touch("touchstart", msg(), 10);
  touch("touchmove", msg(), 40);
  touch("touchmove", msg(), 80);
  now += 300;
  touch("touchend", msg(), 80);
  expect(open).toBe(false);
});

it("opens on a quick flick even when short of half", () => {
  touch("touchstart", msg(), 10);
  touch("touchmove", msg(), 30);
  touch("touchmove", msg(), 80);
  touch("touchend", msg(), 90);
  expect(open).toBe(true);
});

it("leaves a touch away from the edge, or a scroll, to the page", () => {
  touch("touchstart", msg(), 120);
  expect(touch("touchmove", msg(), 220).defaultPrevented).toBe(false);
  touch("touchstart", msg(), 10);
  expect(touch("touchmove", msg(), 14, 360).defaultPrevented).toBe(false);
  touch("touchmove", msg(), 200, 360);
  touch("touchend", msg(), 200, 360);
  expect(open).toBe(false);
});

it("does not start on a side panel or a box that still scrolls back", () => {
  touch("touchstart", document.querySelector(".pane")!, 8);
  expect(touch("touchmove", document.querySelector(".pane")!, 80).defaultPrevented).toBe(false);
  const code = document.querySelector<HTMLElement>(".code")!;
  code.style.overflowX = "auto";
  Object.defineProperties(code, { scrollWidth: { value: 900 }, clientWidth: { value: 300 }, scrollLeft: { value: 120, writable: true } });
  touch("touchstart", code, 8);
  expect(touch("touchmove", code, 80).defaultPrevented).toBe(false);
  // At its start, a drag right has nothing to scroll: the rail comes.
  code.scrollLeft = 0;
  touch("touchstart", code, 8);
  expect(touch("touchmove", code, 80).defaultPrevented).toBe(true);
});

it("pushes the open rail back with a drag left on it", () => {
  open = true;
  app().classList.add("rail-open");
  const row = document.querySelector(".row")!;
  touch("touchstart", row, 250);
  touch("touchmove", row, 200);
  touch("touchmove", row, 60);
  now += 300;
  touch("touchend", row, 60);
  expect(open).toBe(false);
  expect(app().classList.contains("rail-open")).toBe(false);
});

it("puts the rail back when a second finger lands in the middle of the drag", () => {
  touch("touchstart", msg(), 10);
  touch("touchmove", msg(), 60);
  touch("touchmove", msg(), 120);
  expect(app().classList.contains("rail-dragging")).toBe(true);
  const e = new Event("touchstart", { bubbles: true, cancelable: true });
  const p = { clientX: 200, clientY: 300, target: msg() };
  Object.defineProperties(e, { touches: { value: [p, p] }, changedTouches: { value: [p] }, timeStamp: { value: now + 16 } });
  msg().dispatchEvent(e);
  expect(app().classList.contains("rail-dragging")).toBe(false);
  expect(rail().style.transform).toBe("");
  expect(open).toBe(false);
});
