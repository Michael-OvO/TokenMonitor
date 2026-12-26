/** Paper confetti from two poppers in the bottom corners: a fast burst that air
 * drag soon stops, then a slow, tumbling fall. Lengths in CSS px, time in s. */

const GRAVITY = 480;
/** Paper is nearly all drag: it falls at GRAVITY / drag, some 130-200 px/s. */
const DRAG = [2.4, 3.7] as const;
export const STEP = 1 / 120;
export const CONFETTI_SECONDS = 5;
export const FADE_SECONDS = 0.7;

/** Front and back of each paper. */
const PAPERS = [
  ["#E08563", "#B4593A"],
  ["#F0BE7E", "#C8924C"],
  ["#8CC493", "#5E9566"],
  ["#7FACE0", "#4F7DB3"],
  ["#C3A0D8", "#9570AD"],
] as const;

export interface Piece {
  shape: "paper" | "dot" | "ribbon";
  colors: readonly [string, string];
  width: number;
  height: number;
  x: number;
  y: number;
  vx: number;
  vy: number;
  drag: number;
  /** Seconds until it leaves the popper. */
  wait: number;
  /** In-plane angle and the tumble around the paper's own axis. */
  angle: number;
  spin: number;
  tumble: number;
  tumbleSpeed: number;
  /** Side-to-side glide as it falls. */
  sway: number;
  swayPhase: number;
}

export function burst(width: number, height: number, count: number, random = Math.random): Piece[] {
  const between = (min: number, max: number) => min + random() * (max - min);
  return Array.from({ length: count }, (_, i) => {
    const fromLeft = i % 2 === 0;
    const shape = i % 11 === 5 ? "ribbon" : i % 7 === 3 ? "dot" : "paper";
    // Nearer pieces are larger, and fall a little faster.
    const near = between(0.7, 1.25);
    const drag = between(...DRAG) / Math.sqrt(near);
    // Drag stops a piece about speed / drag px away, less what gravity takes.
    const speed = drag * height * between(0.45, 1.25);
    const aim = between(48, 86) * (Math.PI / 180);
    const size = shape === "dot" ? between(4.5, 6) * near : between(5, 7) * near;
    return {
      shape,
      colors: PAPERS[Math.floor(random() * PAPERS.length)],
      width: shape === "ribbon" ? 9 * near : size,
      height: shape === "ribbon" ? between(20, 30) * near : shape === "dot" ? size : size * between(1.2, 1.9),
      x: fromLeft ? -6 : width + 6,
      y: height + 6,
      vx: Math.cos(aim) * Math.min(speed, drag * width * 1.6) * (fromLeft ? 1 : -1),
      vy: -Math.sin(aim) * speed,
      drag,
      wait: between(0, 0.18),
      angle: between(0, Math.PI * 2),
      spin: between(-3, 3),
      tumble: between(0, Math.PI * 2),
      tumbleSpeed: between(5, 12) * (random() < 0.5 ? -1 : 1),
      sway: between(60, 190),
      swayPhase: between(0, Math.PI * 2),
    };
  });
}

export function step(p: Piece, dt: number): void {
  if (p.wait > 0) {
    p.wait -= dt;
    return;
  }
  // The glide comes from falling flat: none while the burst still rises.
  const falling = Math.min(Math.max(p.vy * p.drag / GRAVITY, 0), 1);
  p.swayPhase += dt * 3.4;
  p.vx += (Math.sin(p.swayPhase) * p.sway * falling - p.vx * p.drag) * dt;
  p.vy += (GRAVITY - p.vy * p.drag) * dt;
  p.x += p.vx * dt;
  p.y += p.vy * dt;
  p.angle += (p.spin + p.vx * 0.006) * dt;
  p.tumble += p.tumbleSpeed * dt;
}

/** The whole flight of a piece as keyframes for one animation, worked out
 * ahead so the compositor can play it: at the display's own rate (WebKit runs
 * scripted frames at 60 Hz even on a 120 Hz screen) and whatever the page is
 * busy with. It ends where the piece falls out of view. */
export function flight(piece: Piece, height: number): { keyframes: Keyframe[]; delay: number; duration: number } {
  const p = { ...piece, wait: 0 };
  const transforms = [transform(p)];
  const times = [0];
  let time = 0;
  while (time < CONFETTI_SECONDS && (p.vy < 0 || p.y < height + 30)) {
    // Straight lines between keyframes: close together while drag bends the
    // burst sharply, further apart once it only drifts.
    const steps = time < 1 ? 4 : 10;
    for (let i = 0; i < steps; i += 1) step(p, STEP);
    time += steps * STEP;
    transforms.push(transform(p));
    times.push(time);
  }
  return {
    keyframes: transforms.map((t, i) => ({ transform: t, offset: Math.min(times[i] / time, 1) })),
    delay: piece.wait * 1000,
    duration: time * 1000,
  };
}

/** The same functions in the same order every time, so angles past half a turn
 * interpolate as turns. A ribbon spins around its length, like a coil. */
function transform(p: Piece): string {
  const flip = p.shape === "ribbon" ? "rotateY" : "rotateX";
  return `translate3d(${p.x.toFixed(1)}px, ${p.y.toFixed(1)}px, 0) rotate(${p.angle.toFixed(3)}rad) ${flip}(${p.tumble.toFixed(3)}rad)`;
}
