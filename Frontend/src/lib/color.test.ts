import { describe, expect, it } from "vitest";
import {
  brandVars,
  contrast,
  DEFAULT_BRAND_COLOR,
  INK,
  isHex,
  parseHex,
  textOn,
  tint,
  titleOn,
} from "./color";

describe("brand colour", () => {
  it("reads #rrggbb only", () => {
    expect(parseHex("#0B4FD1")).toEqual([11, 79, 209]);
    for (const bad of ["0b4fd1", "#0b4fd", "#zz4fd1", "blue", ""]) expect(isHex(bad)).toBe(false);
  });

  it("measures WCAG contrast", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 1);
    expect(contrast("#ffffff", "#ffffff")).toBeCloseTo(1, 5);
    expect(contrast(DEFAULT_BRAND_COLOR, "#ffffff")).toBeGreaterThanOrEqual(4.5);
  });

  it("puts white on a dark brand and ink on a light one, whichever contrasts more", () => {
    expect(textOn(DEFAULT_BRAND_COLOR)).toBe("#ffffff");
    expect(textOn("#3957a6")).toBe("#ffffff");
    expect(textOn("#ffd600")).toBe(INK);
    expect(textOn("#00a86b")).toBe(INK);
    for (const c of ["#0b4fd1", "#3957a6", "#ffd600", "#00a86b", "#e11d48"]) {
      expect(contrast(c, textOn(c))).toBeGreaterThanOrEqual(4.5);
    }
    // A mid grey reaches neither 4.5:1: the better one, and the editor shows it fails AA.
    expect(textOn("#777777")).toBe("#ffffff");
    expect(contrast("#777777", "#ffffff")).toBeLessThan(4.5);
  });

  it("keeps a light brand out of titles", () => {
    expect(titleOn(DEFAULT_BRAND_COLOR)).toBe(DEFAULT_BRAND_COLOR);
    expect(titleOn("#ffd600")).toBe(INK);
  });

  it("tints toward white like the PDF", () => {
    expect(tint("#0b4fd1", 9)).toBe("#e9effb");
    expect(tint("#000000", 0)).toBe("#ffffff");
    expect(tint("#0b4fd1", 100)).toBe("#0b4fd1");
  });

  it("falls back to the default colour", () => {
    expect(brandVars(null)["--doc-brand"]).toBe(DEFAULT_BRAND_COLOR);
    expect(brandVars("nonsense")["--doc-brand"]).toBe(DEFAULT_BRAND_COLOR);
    expect(brandVars("#3957A6")["--doc-stripe"]).toBe("rgba(57, 87, 166, 0.09)");
    expect(brandVars("#ffd600")["--doc-on-brand"]).toBe(INK);
  });
});
