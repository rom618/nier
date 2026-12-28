import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { QUIET_MS, snapAfterWheel } from "./scrollSnap";

class FakeBox {
  writes: number[] = [];
  scrollHeight = 900;
  clientHeight = 300;
  scrollWidth = 200;
  clientWidth = 200;
  scrollLeft = 0;
  constructor(
    private top: number,
    readonly parentElement: FakeBox | null = null,
    readonly overflowY = "auto",
    readonly overflowX = "auto",
  ) {}
  get scrollTop() {
    return this.top;
  }
  set scrollTop(v: number) {
    this.writes.push(v);
    this.top = v;
  }
}

function fire(root: EventTarget, type: string, target: FakeBox) {
  const e = new Event(type);
  Object.defineProperty(e, "target", { value: target });
  root.dispatchEvent(e);
}

const REST = QUIET_MS + 2 * 16;

describe("snapAfterWheel", () => {
  let root: EventTarget;
  let stop: () => void;
  beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal("getComputedStyle", (el: FakeBox) => el);
    vi.stubGlobal("requestAnimationFrame", (f: () => void) => setTimeout(f, 16));
    vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
    root = new EventTarget();
    stop = snapAfterWheel(root);
  });
  afterEach(() => {
    stop();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  });

  it("re-commits the position of the area around the wheeled row once quiet", () => {
    const area = new FakeBox(131);
    const row = new FakeBox(0, area, "visible", "visible");
    fire(root, "wheel", row);
    expect(area.writes).toEqual([]);
    vi.advanceTimersByTime(REST);
    expect(area.writes).toEqual([130, 131]);
    expect(row.writes).toEqual([]);
  });

  it("snaps a move too small to fire a scroll event", () => {
    const area = new FakeBox(300);
    fire(root, "wheel", area);
    vi.advanceTimersByTime(REST);
    expect(area.writes).toEqual([299, 300]);
  });

  it("never cuts a scroll still under way, however slow the machine", () => {
    const area = new FakeBox(131);
    fire(root, "wheel", area);
    vi.advanceTimersByTime(QUIET_MS + 16);
    fire(root, "scroll", area);
    vi.advanceTimersByTime(QUIET_MS + 16);
    expect(area.writes).toEqual([]);
    fire(root, "scroll", area);
    vi.advanceTimersByTime(REST);
    expect(area.writes).toEqual([130, 131]);
  });

  it("does not snap again on the scroll its own nudge causes", () => {
    const area = new FakeBox(131);
    fire(root, "wheel", area);
    vi.advanceTimersByTime(REST);
    fire(root, "scroll", area);
    vi.advanceTimersByTime(REST);
    expect(area.writes).toEqual([130, 131]);
  });

  it("leaves programmatic scrolls alone", () => {
    const area = new FakeBox(400);
    fire(root, "scroll", area);
    vi.advanceTimersByTime(REST);
    expect(area.writes).toEqual([]);
  });

  it("nudges downward at the top", () => {
    const area = new FakeBox(0);
    fire(root, "wheel", area);
    vi.advanceTimersByTime(REST);
    expect(area.writes).toEqual([1, 0]);
  });

  it("stops listening after cleanup", () => {
    const area = new FakeBox(131);
    stop();
    fire(root, "wheel", area);
    vi.advanceTimersByTime(REST);
    expect(area.writes).toEqual([]);
  });
});
