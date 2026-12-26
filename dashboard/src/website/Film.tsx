// The opening: one shot, rendered in Blender (website/film), that the scroll
// moves through. The text is ordinary page content passing over it.
import { type JSX, type ReactNode, useEffect, useRef } from "react";

import { closest, coverRect, frameAt, loadOrder, worthKeeping } from "./frames.js";

const urls = (modules: Record<string, unknown>): string[] =>
  Object.keys(modules)
    .sort()
    .map((path) => modules[path] as string);

// Two cuts of the same film, one framed for a phone held upright.
const WIDE = urls(import.meta.glob("./film/wide/*.avif", { eager: true, query: "?url", import: "default" }));
const TALL = urls(import.meta.glob("./film/tall/*.avif", { eager: true, query: "?url", import: "default" }));

// How many frames are fetched at once, and decoded.
const LANES = 6;
const DECODERS = 3;

const stillWanted = (): boolean => window.matchMedia("(prefers-reduced-motion: reduce)").matches;

export function Film({ children }: { children: ReactNode }): JSX.Element {
  const film = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);

  useEffect(() => {
    const [root, screen] = [film.current, canvas.current];
    const context = screen?.getContext("2d", { alpha: false });
    if (root === null || screen === null || !context) return;

    let stopped = false;
    let cut: string[] = [];
    let files: (Blob | undefined)[] = [];
    let frames: (ImageBitmap | undefined)[] = [];
    const decoding = new Set<number>();
    let shown = 0; // where the film is, catching up with the scroll
    let drawn = -1;
    let request = 0;

    const wanted = (): number => {
      const box = root.getBoundingClientRect();
      const length = box.height - window.innerHeight;
      const progress = length <= 0 ? 0 : -box.top / length;
      if (!stillWanted()) return progress;
      // No moving camera: a still for each part instead.
      const parts = Math.max(1, root.querySelectorAll(".act").length - 1);
      return Math.round(progress * parts) / parts;
    };

    const draw = (): void => {
      request = 0;
      const target = Math.min(1, Math.max(0, wanted()));
      const gap = target - shown;
      shown = stillWanted() || Math.abs(gap) < 0.0005 ? target : shown + gap * 0.18;
      const index = closest(frameAt(shown, cut.length), cut.length, (at) => frames[at] !== undefined);
      const frame = index === null ? undefined : frames[index];
      if (index !== null && frame !== undefined && index !== drawn) {
        const at = coverRect(frame.width, frame.height, screen.width, screen.height);
        context.drawImage(frame, at.x, at.y, at.width, at.height);
        drawn = index;
      }
      if (shown !== target) redraw();
      tend();
    };
    const redraw = (): void => {
      if (request === 0 && !stopped) request = requestAnimationFrame(draw);
    };

    // Decodes what's worth keeping around the scroll, and lets go of the rest.
    const tend = (): void => {
      const mine = frames;
      const kept = worthKeeping(frameAt(wanted(), cut.length), cut.length);
      const keep = new Set(kept);
      mine.forEach((frame, index) => {
        if (keep.has(index)) return;
        frame?.close();
        delete mine[index];
      });
      for (const index of kept) {
        const file = files[index];
        if (decoding.size >= DECODERS) return;
        if (file === undefined || mine[index] !== undefined || decoding.has(index)) continue;
        decoding.add(index);
        createImageBitmap(file)
          .then((bitmap) => {
            if (stopped || frames !== mine) return bitmap.close();
            mine[index] = bitmap;
            // A closer frame than the one on screen may have come.
            redraw();
          })
          // Its neighbours stand in for it.
          .catch(() => delete files[index])
          .finally(() => {
            decoding.delete(index);
            if (!stopped) tend();
          });
      }
    };

    const load = async (urls: string[]): Promise<void> => {
      const mine: (Blob | undefined)[] = [];
      cut = urls;
      files = mine;
      frames = [];
      drawn = -1;
      const queue = loadOrder(urls.length);
      const lane = async (): Promise<void> => {
        for (let index = queue.shift(); index !== undefined; index = queue.shift()) {
          if (stopped || files !== mine) return;
          try {
            const response = await fetch(urls[index] ?? "");
            if (!response.ok) continue;
            mine[index] = await response.blob();
            if (!stopped && files === mine) tend();
          } catch {
            // Its neighbours stand in for it.
          }
        }
      };
      await Promise.all(Array.from({ length: LANES }, lane));
    };

    const fit = (): void => {
      const density = Math.min(window.devicePixelRatio, 2);
      screen.width = Math.round(screen.clientWidth * density);
      screen.height = Math.round(screen.clientHeight * density);
      const next = screen.clientHeight > screen.clientWidth && TALL.length > 0 ? TALL : WIDE;
      if (next !== cut) {
        for (const frame of frames) frame?.close();
        void load(next);
      }
      drawn = -1;
      redraw();
    };

    const resized = new ResizeObserver(fit);
    resized.observe(screen);
    window.addEventListener("scroll", redraw, { passive: true });
    return () => {
      stopped = true;
      resized.disconnect();
      window.removeEventListener("scroll", redraw);
      cancelAnimationFrame(request);
      for (const frame of frames) frame?.close();
    };
  }, []);

  return (
    <div className="film" ref={film}>
      <div className="film-screen" aria-hidden>
        <canvas ref={canvas} />
        <i className="tick tl" />
        <i className="tick tr" />
        <i className="tick bl" />
        <i className="tick br" />
      </div>
      <div className="film-acts">{children}</div>
    </div>
  );
}
