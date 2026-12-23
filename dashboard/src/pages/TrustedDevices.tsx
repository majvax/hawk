import { type JSX, useCallback, useEffect, useState } from "react";

import {
  ApiError,
  type Session,
  type TrustedDevice,
  describeUserAgent,
  forgetTrustedDevice,
  forgetTrustedDevices,
  formatTime,
  listTrustedDevices,
} from "../api.js";
import { Alert, ConfirmButton, Tag, errorMessage } from "../ui.js";

// Below the list of sessions: the browsers that sign in with the password
// alone. Nothing when there are none, or with a relay too old to have them.
// Ending a session forgets its browser, so this follows `sessions`.
export function TrustedDevices({ sessions }: { sessions: Session[] | null }): JSX.Element {
  const [devices, setDevices] = useState<TrustedDevice[]>([]);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async (): Promise<void> => {
    try {
      setDevices(await listTrustedDevices());
    } catch (caught) {
      if (!(caught instanceof ApiError && caught.status === 404)) setError(errorMessage(caught));
    }
  }, []);

  useEffect(() => {
    if (sessions !== null) void refresh();
  }, [sessions, refresh]);

  const run = (action: () => Promise<unknown>) => async (): Promise<void> => {
    setError(null);
    try {
      await action();
    } catch (caught) {
      setError(errorMessage(caught));
    }
    await refresh();
  };

  if (devices.length === 0) return <>{error !== null && <Alert>{error}</Alert>}</>;
  return (
    <>
      <h3 className="label">Trusted browsers</h3>
      <p className="field-hint">
        These sign in without a second factor. Confirming a sensitive action still asks for one.
      </p>
      {error !== null && <Alert>{error}</Alert>}
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>Browser</th>
              <th>IP address</th>
              <th>Trusted</th>
              <th>Last sign-in</th>
              <th>Until</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {devices.map((device) => (
              <tr key={device.id}>
                <td title={device.userAgent ?? undefined}>
                  <span className="cell">
                    <span className="truncate">{describeUserAgent(device.userAgent)}</span>
                    {device.current && <Tag tone="ok">This browser</Tag>}
                  </span>
                </td>
                <td className="mono">{device.ip}</td>
                <td className="num muted">{formatTime(device.createdAt)}</td>
                <td className="num muted">{formatTime(device.lastUsedAt)}</td>
                <td className="num muted">{formatTime(device.expiresAt)}</td>
                <td className="actions">
                  <button type="button" className="btn btn-sm" onClick={run(() => forgetTrustedDevice(device.id))}>
                    Forget
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <div>
        <ConfirmButton
          confirmLabel={`Forget ${devices.length} ${devices.length === 1 ? "browser" : "browsers"}`}
          onConfirm={() => void run(forgetTrustedDevices)()}
        >
          Forget all
        </ConfirmButton>
      </div>
    </>
  );
}
