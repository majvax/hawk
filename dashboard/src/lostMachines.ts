// Machines that can't be used any more, to say so to whoever was using them.
import type { Machine } from "./protocol.js";

// Those being removed from here: whoever does it knows.
const removing = new Set<string>();

export async function whileRemoving(id: string, remove: () => Promise<unknown>): Promise<void> {
  removing.add(id);
  try {
    await remove();
  } catch (error) {
    removing.delete(id);
    throw error;
  }
}

// The one of those in use that's gone from the list, if nobody here removed it.
export function lost(used: readonly Machine[], now: readonly Machine[]): Machine | null {
  const gone = used.filter(({ id }) => !now.some((machine) => machine.id === id));
  return gone.find(({ id }) => !removing.has(id)) ?? null;
}

export const lostText = (name: string): string =>
  `You can't use ${name} any more. It was removed, or your access to it ended.`;
