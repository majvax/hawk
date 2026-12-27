import type { EnrollmentCode } from "./api.js";

// What hawk-setup needs to add a machine, as a file it finds beside itself
// (installer/src/setup_file.rs reads it). Made here and not by the relay,
// which must never see the code.
export function setupFile(enrollment: EnrollmentCode, relay: string): { name: string; text: string } {
  const contents = {
    hawkSetup: 1,
    relay,
    pin: enrollment.relayPin,
    code: enrollment.code,
    expiresAt: enrollment.expiresAt,
  };
  return {
    // hawk-setup looks for this name. A port's colon can't be in one.
    name: `hawk-setup-${relay.replace(/[^A-Za-z0-9.-]+/g, "-")}.json`,
    text: `${JSON.stringify(contents, null, 2)}\n`,
  };
}

export function saveSetupFile(enrollment: EnrollmentCode, relay: string): void {
  const { name, text } = setupFile(enrollment, relay);
  saveText(name, text, "application/json");
}

export function saveText(name: string, text: string, type: string): void {
  const url = URL.createObjectURL(new Blob([text], { type }));
  const link = document.createElement("a");
  link.href = url;
  link.download = name;
  link.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
