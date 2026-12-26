import { describe, expect, it } from "vitest";
import { burst, CONFETTI_SECONDS, flight, step, STEP, type Piece } from "./confetti.js";

const W = 360;
const H = 520;

/** A repeatable stand-in for Math.random. */
function seeded(seed = 7) {
  return () => (seed = (seed * 16807) % 2147483647) / 2147483647;
}

function run(pieces: Piece[], seconds: number) {
  for (let i = 0; i < seconds / STEP; i += 1) for (const piece of pieces) step(piece, STEP);
  return pieces;
}

describe("confetti", () => {
  it("bursts up from both corners and spreads over the popover", () => {
    const pieces = burst(W, H, 90, seeded());
    expect(pieces.every((p) => p.y > H && p.vy < 0)).toBe(true);
    for (const right of [false, true]) {
      expect(pieces.filter((p) => p.shape === "ribbon" && p.x > 0 === right).length).toBeGreaterThan(2);
    }
    run(pieces, 0.8);
    expect(Math.min(...pieces.map((p) => p.y))).toBeLessThan(H * 0.25);
    for (const third of [0, 1, 2]) {
      const inThird = pieces.filter((p) => p.x >= (third * W) / 3 && p.x < ((third + 1) * W) / 3);
      expect(inThird.length).toBeGreaterThan(10);
    }
  });

  it("then flutters down slowly, as paper does", () => {
    const pieces = run(burst(W, H, 90, seeded()), 2);
    for (const p of pieces) {
      expect(p.vy).toBeGreaterThan(80);
      expect(p.vy).toBeLessThan(240);
    }
  });

  it("has nearly all fallen by the time it fades", () => {
    const pieces = run(burst(W, H, 90, seeded()), CONFETTI_SECONDS);
    expect(pieces.filter((p) => p.y < H).length).toBeLessThan(9);
  });

  it("plays each flight as ordered keyframes that end out of view or at the fade", () => {
    for (const piece of burst(W, H, 90, seeded())) {
      const before = { ...piece };
      const { keyframes, duration } = flight(piece, H);
      expect(piece).toEqual(before);
      const offsets = keyframes.map((k) => k.offset as number);
      expect(offsets[0]).toBe(0);
      expect(offsets.at(-1)).toBe(1);
      expect(offsets.every((o, i) => i === 0 || o > offsets[i - 1])).toBe(true);
      expect(duration).toBeLessThanOrEqual((CONFETTI_SECONDS + 0.1) * 1000);
      // One list of functions throughout, or browsers interpolate matrices.
      const shape = (k: Keyframe) => String(k.transform).replace(/-?[\d.]+(?=px|rad)/g, "#");
      expect(new Set(keyframes.map(shape)).size).toBe(1);
      const y = Number(/, (-?[\d.]+)px, 0/.exec(String(keyframes.at(-1)!.transform))![1]);
      expect(y > H + 25 || duration >= CONFETTI_SECONDS * 1000 - 1).toBe(true);
    }
  });

  it("keeps the straight lines between keyframes within a pixel or two of the path", () => {
    for (const piece of burst(W, H, 30, seeded())) {
      const { keyframes, duration } = flight(piece, H);
      const at = (k: Keyframe) => /\((-?[\d.]+)px, (-?[\d.]+)px/.exec(String(k.transform))!.slice(1).map(Number);
      const p = { ...piece, wait: 0 };
      let k = 0;
      for (let t = STEP; t * 1000 < duration; t += STEP) {
        step(p, STEP);
        const where = (t * 1000) / duration;
        while ((keyframes[k + 1].offset as number) < where) k += 1;
        const [from, to] = [keyframes[k], keyframes[k + 1]];
        const share = (where - (from.offset as number)) / ((to.offset as number) - (from.offset as number));
        const [a, b] = [at(from), at(to)];
        expect(Math.hypot(a[0] + (b[0] - a[0]) * share - p.x, a[1] + (b[1] - a[1]) * share - p.y)).toBeLessThan(2);
      }
    }
  });
});
