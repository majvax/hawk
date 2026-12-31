// Lock, restart and the rest: what can be done, and the menu of it on a
// machine's page. The bar over its screen has the same in its own menu.
import { type JSX, useEffect, useState } from "react";

import { POWER } from "../permissions.js";
import type { Machine, PowerAction } from "../protocol.js";
import { useStepUp } from "../security/stepUp.js";
import type { Dashboard } from "../useDashboard.js";
import { isSecured } from "./Connection.js";

// The Power menu. Anything that closes apps, or that the PC may not come back
// from by itself, asks for a second click.
export const POWER_ITEMS: { action: PowerAction; label: string; warning: string | null; sent: (name: string) => string }[] = [
  {
    action: "lock",
    label: "Lock",
    warning: null,
    sent: (name) => `Locked ${name}: its sign-in screen comes up, and the session waits behind it.`,
  },
  {
    action: "sign_out",
    label: "Sign out",
    warning: "Signs out whoever is using it; unsaved work is lost.",
    sent: (name) => `Signing out of ${name}. The view stays, at its sign-in screen.`,
  },
  {
    action: "sleep",
    label: "Sleep",
    warning: "It can't be reached until someone wakes it.",
    sent: (name) => `Putting ${name} to sleep. Its apps stay open; it comes back online once it's woken.`,
  },
  {
    action: "hibernate",
    label: "Hibernate",
    warning: "It can't be reached until someone turns it on.",
    sent: (name) => `Hibernating ${name}. Its apps stay open; it comes back online once it's turned on.`,
  },
  {
    action: "restart",
    label: "Restart",
    warning: "Every app is closed, saved or not.",
    sent: (name) => `Restarting ${name}. The view comes back by itself, at its sign-in screen.`,
  },
  {
    action: "shut_down",
    label: "Shut down",
    warning: "Every app is closed, and it stays off until someone turns it on.",
    sent: (name) => `Shutting down ${name}.`,
  },
];

export function PowerMenu({ dashboard, machine }: { dashboard: Dashboard; machine: Machine }): JSX.Element | null {
  const requestStepUp = useStepUp();
  const [open, setOpen] = useState(false);
  // The one waiting for its second click, which has to come soon.
  const [armed, setArmed] = useState<PowerAction | null>(null);
  const [note, setNote] = useState<string | null>(null);
  useEffect(() => {
    if (armed === null) return;
    const timer = window.setTimeout(() => setArmed(null), 4000);
    return () => window.clearTimeout(timer);
  }, [armed]);
  useEffect(() => {
    if (note === null) return;
    const timer = window.setTimeout(() => setNote(null), 8000);
    return () => window.clearTimeout(timer);
  }, [note]);

  const { security, elevated } = dashboard;
  const ready = isSecured(dashboard, machine, dashboard.viewingId) && security?.kind === "secured";
  if (machine.power !== true || !ready) return null;
  const items = POWER_ITEMS.filter(
    ({ action }) =>
      security.permissions.has(POWER[action]) &&
      ((action !== "sleep" && action !== "hibernate") || machine[action] === true),
  );
  if (items.length === 0) return null;
  const close = (): void => {
    setOpen(false);
    setArmed(null);
  };
  const choose = ({ action, warning, sent }: (typeof POWER_ITEMS)[number]): void => {
    if (warning !== null && armed !== action) return setArmed(action);
    close();
    if (dashboard.sendPower(action)) setNote(sent(machine.name));
  };
  return (
    <div
      className="menu-of"
      onBlur={(event) => !event.currentTarget.contains(event.relatedTarget) && close()}
      onKeyDown={(event) => event.key === "Escape" && close()}
    >
      <button type="button" className="btn" aria-haspopup="menu" aria-expanded={open} onClick={() => (open ? close() : setOpen(true))}>
        Power
      </button>
      {open && (
        <div className="stage-menu" role="menu">
          {!elevated ? (
            <button type="button" role="menuitem" onClick={() => void requestStepUp().then((ok) => ok && dashboard.elevate())}>
              Confirm it's you first…
            </button>
          ) : (
            items.map((item) => (
              <button
                key={item.action}
                type="button"
                role="menuitem"
                className={armed === item.action ? "armed" : undefined}
                onClick={() => choose(item)}
              >
                {armed === item.action ? `${item.label} ${machine.name}? ${item.warning} Click again.` : item.label}
              </button>
            ))
          )}
        </div>
      )}
      {note !== null && (
        <span className="menu-note" role="status">
          {note}
        </span>
      )}
    </div>
  );
}
