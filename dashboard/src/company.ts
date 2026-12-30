// The company a relay was set up for (client/src/company.rs).

export interface Company {
  name: string;
  sites: string[];
}

const SHOWN = 4;

// What the fleet will have in it: "with Paris and Lyon inside".
export function withSites(sites: string[]): string {
  if (sites.length === 0) return "";
  // Never "and 1 more": there'd have been room for its name.
  const names = sites.length <= SHOWN ? sites : [...sites.slice(0, SHOWN - 1), `${sites.length - SHOWN + 1} more`];
  const last = names[names.length - 1]!;
  return `, with ${names.length === 1 ? last : `${names.slice(0, -1).join(", ")} and ${last}`} inside`;
}
