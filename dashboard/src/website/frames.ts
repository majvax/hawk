// The film's bookkeeping: which frame goes with the scroll, and which ones
// to load first.

// The first and last frame, then every 16th, 8th… down to all of them, so
// the whole film can be scrolled through early, only less smoothly.
export function loadOrder(count: number): number[] {
  const order = new Set<number>();
  if (count > 0) order.add(0).add(count - 1);
  for (let step = 16; step >= 1; step /= 2) {
    for (let index = 0; index < count; index += step) order.add(index);
  }
  return [...order];
}

export function frameAt(progress: number, count: number): number {
  return Math.round(Math.min(1, Math.max(0, progress)) * (count - 1));
}

// Decoded, a frame takes about 5 MB, and all of them a gigabyte. So only some
// are at a time: those around the one that's wanted, closest first, then a few
// along the whole film to fall back on after a jump.
const AROUND = 8;
const APART = 20;

export function worthKeeping(wanted: number, count: number): number[] {
  const kept = new Set<number>();
  for (let distance = 0; distance <= AROUND; distance++) kept.add(wanted + distance).add(wanted - distance);
  for (let index = 0; index < count; index += APART) kept.add(index);
  return [...kept].filter((index) => index >= 0 && index < count);
}

// The frame nearest to `wanted` that has loaded.
export function closest(wanted: number, count: number, has: (index: number) => boolean): number | null {
  for (let distance = 0; distance < count; distance++) {
    if (has(wanted - distance)) return wanted - distance;
    if (has(wanted + distance)) return wanted + distance;
  }
  return null;
}

// Where a picture goes to fill a box, its middle in the box's.
export function coverRect(
  imageWidth: number,
  imageHeight: number,
  width: number,
  height: number,
): { x: number; y: number; width: number; height: number } {
  const scale = Math.max(width / imageWidth, height / imageHeight);
  const [drawnWidth, drawnHeight] = [imageWidth * scale, imageHeight * scale];
  return { x: (width - drawnWidth) / 2 + 0, y: (height - drawnHeight) / 2 + 0, width: drawnWidth, height: drawnHeight };
}
