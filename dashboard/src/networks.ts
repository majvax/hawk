// A list of networks as typed: one per line, or separated by commas or
// spaces. The relay checks what each one is.
export function parseNetworks(text: string): string[] {
  return [...new Set(text.split(/[\s,]+/).filter((entry) => entry !== ""))];
}
