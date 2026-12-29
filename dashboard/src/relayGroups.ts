// What an account may do on the relay itself (relay/src/relay_groups.rs). The
// relay says what there is, and decides: this is for what to show.

export const EVERYTHING = "*";

export interface RelayPermission {
  id: string;
  part: string; // "Accounts"
  label: string; // "Invite people"
  needs: string | null; // the one it's no use without
}

export const mayOnRelay = ({ relay }: { relay: readonly string[] }, permission: string): boolean =>
  relay.includes(EVERYTHING) || relay.includes(permission);

// One brings what it's no use without, and goes with it.
export function tick(
  permissions: readonly RelayPermission[],
  ticked: readonly string[],
  id: string,
  on: boolean,
): string[] {
  const needs = permissions.find((one) => one.id === id)?.needs ?? null;
  if (on) return [...new Set([...ticked, id, ...(needs === null ? [] : [needs])])];
  return ticked.filter((one) => one !== id && permissions.find((other) => other.id === one)?.needs !== id);
}
