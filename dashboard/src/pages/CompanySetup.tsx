// The fleet of the company a relay was set up for. The first administrator
// makes it, here: people sign what's in a fleet, so the relay can't.
import { type JSX, useEffect, useState } from "react";

import { forgetCompany, getCompany } from "../api.js";
import { type Company, withSites } from "../company.js";
import type { Identity } from "../security/keys.js";
import { setUpCompany } from "../security/lists.js";
import { errorMessage } from "../ui.js";

export function CompanyBanner({ identity, onMade }: { identity: Identity; onMade: () => void }): JSX.Element | null {
  const [company, setCompany] = useState<Company | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let gone = false;
    // Asked again the next time, if it can't be read now.
    getCompany().then((found) => gone || setCompany(found), () => {});
    return () => {
      gone = true;
    };
  }, [identity]);

  if (company === null) return null;
  const run = async (action: () => Promise<void>): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      await action();
      setCompany(null);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="banner" role="status">
      <span>
        This relay is for {company.name}: make its fleet{withSites(company.sites)}, for its machines. It's yours until you
        hand it over.{error !== null && ` (${error})`}
      </span>
      <button
        type="button"
        className="btn btn-primary btn-sm"
        disabled={busy}
        onClick={() => void run(() => setUpCompany(identity, company).then(onMade))}
      >
        {busy ? "One moment…" : "Make it"}
      </button>
      <button type="button" className="btn btn-ghost btn-sm" disabled={busy} onClick={() => void run(forgetCompany)}>
        I'd rather not
      </button>
    </div>
  );
}
