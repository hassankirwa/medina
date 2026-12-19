//! Note boxes grow with their text (styles.css, `field-sizing: content`). Browsers without
//! `field-sizing` get the same from one listener, so no screen needs code of its own.

const supported = () => typeof CSS !== "undefined" && CSS.supports?.("field-sizing", "content");

/** Fits a box to its text; the CSS minimum and maximum heights still hold. */
function fit(box: HTMLTextAreaElement) {
  box.style.height = "auto";
  const borders = box.offsetHeight - box.clientHeight;
  box.style.height = `${box.scrollHeight + borders}px`;
}

/** Starts the fallback where it is needed; returns how to stop it. */
export function growNotes(root: Document = document): () => void {
  if (supported()) return () => {};
  const onEdit = (e: Event) => {
    if (e.target instanceof HTMLTextAreaElement) fit(e.target);
  };
  // `focusin` fits a box that opened with text already in it.
  root.addEventListener("input", onEdit);
  root.addEventListener("focusin", onEdit);
  return () => {
    root.removeEventListener("input", onEdit);
    root.removeEventListener("focusin", onEdit);
  };
}
