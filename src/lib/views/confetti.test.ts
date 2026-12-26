import { describe, expect, it } from "vitest";
import { advance, burst, CONFETTI_SECONDS, inPlay, type Piece } from "./confetti.js";

const W = 360;
const H = 520;

/** A repeatable stand-in for Math.random. */
function seeded(seed = 7) {
  return () => (seed = (seed * 16807) % 2147483647) / 2147483647;
}

function run(pieces: Piece[], seconds: number, fps = 60) {
  for (let i = 0; i < seconds * fps; i += 1) advance(pieces, 1 / fps);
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
    expect(inPlay(run(pieces, 5), H)).toBe(false);
  });

  it("takes the same path at any frame rate, and a pause does not skip it", () => {
    const slow = run(burst(W, H, 20, seeded()), 1, 30);
    for (const fps of [60, 144, 240]) {
      const smooth = run(burst(W, H, 20, seeded()), 1, fps);
      smooth.forEach((p, i) => expect(Math.abs(p.y - slow[i].y)).toBeLessThan(8));
    }
    const paused = burst(W, H, 20, seeded());
    advance(paused, 60);
    expect(inPlay(paused, H)).toBe(true);
  });
});
