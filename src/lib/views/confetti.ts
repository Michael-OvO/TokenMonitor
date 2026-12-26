/** Paper confetti from two poppers in the bottom corners: a fast burst that air
 * drag soon stops, then a slow, tumbling fall. Lengths in CSS px, time in s. */

const GRAVITY = 480;
/** Paper is nearly all drag: it falls at GRAVITY / drag, some 130-200 px/s. */
const DRAG = [2.4, 3.7] as const;
const STEP = 1 / 120;
export const CONFETTI_SECONDS = 5;
const FADE_SECONDS = 0.7;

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
      width: shape === "ribbon" ? 2.5 * near : size,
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

function step(p: Piece, dt: number): void {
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

/** Moves every piece on by `seconds`, in small steps so a slow frame lands
 * where fast ones would. A long pause counts as a tenth of a second. */
export function advance(pieces: Piece[], seconds: number): void {
  const span = Math.min(seconds, 0.1);
  const steps = Math.ceil(span / STEP);
  for (let i = 0; i < steps; i += 1) for (const piece of pieces) step(piece, span / steps);
}

/** Whether any piece has yet to fall out of view. */
export function inPlay(pieces: Piece[], height: number): boolean {
  return pieces.some((p) => p.wait > 0 || p.vy < 0 || p.y < height + 30);
}

export function draw(ctx: CanvasRenderingContext2D, pieces: Piece[], elapsed: number): void {
  const fade = Math.min(Math.max((CONFETTI_SECONDS - elapsed) / FADE_SECONDS, 0), 1);
  for (const p of pieces) {
    if (p.wait > 0) continue;
    const facing = Math.cos(p.tumble);
    ctx.save();
    ctx.translate(p.x, p.y);
    ctx.rotate(p.angle);
    ctx.globalAlpha = fade;
    if (p.shape === "ribbon") {
      // A curl that travels along the ribbon as it turns.
      ctx.strokeStyle = p.colors[facing > 0 ? 0 : 1];
      ctx.lineWidth = p.width;
      ctx.lineCap = "round";
      ctx.beginPath();
      for (let i = 0; i <= 14; i += 1) {
        const along = i / 14;
        const x = Math.sin(along * Math.PI * 3 + p.tumble * 0.7) * 3.5;
        ctx.lineTo(x, (along - 0.5) * p.height);
      }
      ctx.stroke();
    } else {
      // Seen edge-on a paper is a thin line; its back is the darker side.
      ctx.scale(1, Math.max(Math.abs(facing), 0.08));
      ctx.fillStyle = p.colors[facing > 0 ? 0 : 1];
      ctx.beginPath();
      if (p.shape === "dot") ctx.arc(0, 0, p.width / 2, 0, Math.PI * 2);
      else ctx.rect(-p.width / 2, -p.height / 2, p.width, p.height);
      ctx.fill();
      // Light catches a paper as it turns to face the viewer.
      if (facing > 0.8) {
        ctx.globalAlpha = fade * (facing - 0.8) * 1.6;
        ctx.fillStyle = "#fff";
        ctx.fill();
      }
    }
    ctx.restore();
  }
}
