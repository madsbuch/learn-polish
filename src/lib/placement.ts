/**
 * The placement interview's steps (placement.json): which level to ask
 * next, how many items, and what the answers say. Kept apart from the
 * screen so it can be tested.
 */

/** `placement.brackets`, lowest first, with their place on the scale. */
// Spec: PLC-1
export const BRACKETS: [string, number][] = [
  ["Pre-A1", 0],
  ["A1", 1],
  ["A2", 2],
  ["A2+", 2.5],
  ["B1", 3],
  ["B1+", 3.5],
  ["B2", 4],
  ["B2+", 4.5],
  ["C1", 5],
  ["C2", 6],
];

/** The levels the interview steps through, A1 (1) to C2 (6). */
export const LEVELS = ["A1", "A2", "B1", "B2", "C1", "C2"];

/** `placement.pass-share`. */
export const PASS_SHARE = 0.75;
/** `placement.confirm-items`. */
export const CONFIRM_ITEMS = 3;
/** Items in a step of a competence not yet settled. */
export const STEP_ITEMS = 4;

export function levelName(level: number): string {
  return LEVELS[Math.min(6, Math.max(1, Math.round(level))) - 1];
}

export function bracketValue(bracket: string): number {
  return BRACKETS.find(([name]) => name === bracket)?.[1] ?? 0;
}

/** Where a competence's steps start: its level from practice, A1 at least. */
export function startLevel(theta: number): number {
  return Math.min(6, Math.max(1, Math.floor(theta + 1e-9)));
}

/** One step asked: its level and how it went. */
export interface StepResult {
  level: number;
  right: number;
  total: number;
}

/**
 * The next level to ask, or null when done. A settled competence is asked
 * once, at its level. Any other is asked a level up while it passes, and a
 * level down while it fails, until it meets a level already asked or the
 * scale's end.
 */
// Spec: PLC-7
export function nextLevel(history: StepResult[], start: number, settled: boolean): number | null {
  if (history.length === 0) return start;
  if (settled) return null;
  const last = history[history.length - 1];
  const passed = last.total > 0 && last.right / last.total >= PASS_SHARE;
  const asked = new Set(history.map((step) => step.level));
  const next = passed ? last.level + 1 : last.level - 1;
  if (next < 1 || next > 6 || asked.has(next)) return null;
  return next;
}

/** The highest level passed, if any. */
export function highestPassed(history: StepResult[]): number | null {
  const passed = history.filter((step) => step.total > 0 && step.right / step.total >= PASS_SHARE);
  return passed.length ? Math.max(...passed.map((step) => step.level)) : null;
}

/**
 * How many items a step may ask, out of what is left, keeping enough for
 * the parts still to come; 0 when there is no room.
 */
// Spec: PLC-7
export function stepSize(wanted: number, left: number, partsAfter: number): number {
  const room = left - partsAfter * CONFIRM_ITEMS;
  return Math.max(0, Math.min(wanted, room));
}

/** A typed word against the word said, as the core scores it first: exactly, ignoring case. */
export function typedRight(expected: string, given: string): boolean {
  return expected.trim().toLowerCase() === given.trim().toLowerCase();
}
