import { describe, expect, test } from "bun:test";

import { nextLevel, startLevel, stepSize, highestPassed } from "../src/lib/placement";

describe("the interview's steps", () => {
  // Spec: PLC-7
  test("a competence goes up while it passes, then down once to confirm", () => {
    expect(nextLevel([], 2, false)).toBe(2);
    expect(nextLevel([{ level: 2, right: 4, total: 4 }], 2, false)).toBe(3);
    expect(nextLevel([{ level: 2, right: 4, total: 4 }, { level: 3, right: 1, total: 4 }], 2, false)).toBe(null);
    expect(nextLevel([{ level: 2, right: 1, total: 4 }], 2, false)).toBe(1);
    expect(nextLevel([{ level: 2, right: 1, total: 4 }, { level: 1, right: 4, total: 4 }], 2, false)).toBe(null);
    expect(nextLevel([{ level: 6, right: 4, total: 4 }], 6, false)).toBe(null);
    expect(highestPassed([{ level: 2, right: 4, total: 4 }, { level: 3, right: 1, total: 4 }])).toBe(2);
  });

  // Spec: PLC-7
  test("a settled competence is asked once, at its level", () => {
    expect(nextLevel([], 3, true)).toBe(3);
    expect(nextLevel([{ level: 3, right: 0, total: 3 }], 3, true)).toBe(null);
    expect(startLevel(0)).toBe(1);
    expect(startLevel(3.4)).toBe(3);
  });

  // Spec: PLC-7
  test("a step leaves room for the parts after it", () => {
    expect(stepSize(4, 80, 3)).toBe(4);
    expect(stepSize(4, 10, 3)).toBe(1);
    expect(stepSize(4, 9, 3)).toBe(0);
  });
});
