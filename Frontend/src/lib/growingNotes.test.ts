import { afterEach, describe, expect, it, vi } from "vitest";
import { growNotes } from "./growingNotes";

function noteBox(scrollHeight: number) {
  const box = document.createElement("textarea");
  Object.defineProperty(box, "scrollHeight", { value: scrollHeight });
  document.body.append(box);
  return box;
}

afterEach(() => {
  document.body.replaceChildren();
  vi.unstubAllGlobals();
});

describe("growNotes", () => {
  it("fits a note box to its text as it is typed, until stopped", () => {
    vi.stubGlobal("CSS", { supports: () => false });
    const stop = growNotes();
    const box = noteBox(140);
    box.dispatchEvent(new Event("input", { bubbles: true }));
    expect(box.style.height).toBe("140px");
    stop();
    const other = noteBox(90);
    other.dispatchEvent(new Event("input", { bubbles: true }));
    expect(other.style.height).toBe("");
  });

  it("leaves it to the style sheet where the browser can", () => {
    vi.stubGlobal("CSS", { supports: () => true });
    const stop = growNotes();
    const box = noteBox(140);
    box.dispatchEvent(new Event("input", { bubbles: true }));
    expect(box.style.height).toBe("");
    stop();
  });
});
