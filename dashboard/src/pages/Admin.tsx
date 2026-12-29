import { type JSX, useCallback, useEffect, useState } from "react";

import {
  type AdminUserRow,
  type CreatedInvite,
  type PendingInvite,
  type Policy,
  type User,
  clearUserNetworks,
  createInvite,
  deleteInvite,
  formatTime,
  getPolicy,
  inviteUrl,
  listInvites,
  listUsers,
  resetUserMfa,
  setPolicy,
  setUserDisabled,
} from "../api.js";
import { CAN_BE_STRICTER, nameOf, recommending } from "../recommended.js";
import { mayOnRelay } from "../relayGroups.js";
import { ActivityTable } from "./Activity.js";
import { RelayGroupsSection } from "./RelayGroups.js";
import { Alert, CodeBlock, ConfirmButton, Dot, Metric, Segmented, Tag, errorMessage } from "../ui.js";

// In days; 0 turns it off. The relay takes any number up to 30.
const TRUST_CHOICES: readonly (readonly [string, string])[] = [
  ["0", "Never"],
  ["1", "1 day"],
  ["7", "7 days"],
  ["30", "30 days"],
];

// Running the relay: each part for those who may (relay/src/relay_groups.rs).
export function AdminPage({ me, onAccountChanged }: { me: User; onAccountChanged: () => void }): JSX.Element {
  const may = (permission: string): boolean => mayOnRelay(me, permission);
  const [seesUsers, invitesPeople, seesSettings] = [may("accounts.see"), may("accounts.invite"), may("settings.see")];
  const [users, setUsers] = useState<AdminUserRow[] | null>(null);
  const [invites, setInvites] = useState<PendingInvite[] | null>(null);
  const [created, setCreated] = useState<CreatedInvite | null>(null);
  const [policy, setPolicyShown] = useState<Policy | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async (): Promise<void> => {
    try {
      const [nextUsers, nextInvites, nextPolicy] = await Promise.all([
        seesUsers ? listUsers() : null,
        invitesPeople ? listInvites() : null,
        seesSettings ? getPolicy() : null,
      ]);
      setUsers(nextUsers);
      setInvites(nextInvites);
      setPolicyShown(nextPolicy);
    } catch (caught) {
      setError(errorMessage(caught, "failed to load"));
    }
  }, [seesUsers, invitesPeople, seesSettings]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const run = (action: () => Promise<unknown>) => async (): Promise<void> => {
    setError(null);
    try {
      await action();
    } catch (caught) {
      setError(errorMessage(caught));
    }
    await refresh();
  };

  const active = users?.filter((user) => !user.disabled).length ?? 0;
  const operators = users?.filter((user) => user.operator).length ?? 0;
  const withMfa = users?.filter((user) => user.mfa).length ?? 0;

  return (
    <div className="page">
      <div className="page-head">
        <h1>Admin</h1>
      </div>
      <div className="strip" style={{ marginBottom: 4 }}>
        <Metric label="Users">{users?.length ?? "—"}</Metric>
        <Metric label="Active">{users === null ? "—" : active}</Metric>
        <Metric label="Disabled" dim={users === null || users.length === active}>
          {users === null ? "—" : users.length - active}
        </Metric>
        <Metric label="Run the relay">{users === null ? "—" : operators}</Metric>
        <Metric label="Two-factor" dim={users === null || withMfa === 0}>
          {users === null ? "—" : `${withMfa}/${users.length}`}
        </Metric>
        <Metric label="Pending invites" dim={invites === null || invites.length === 0}>
          {invites?.length ?? "—"}
        </Metric>
      </div>
      {error !== null && (
        <div style={{ paddingTop: 16 }}>
          <Alert>{error}</Alert>
        </div>
      )}

      {invitesPeople && (
        <section className="section" style={{ marginTop: 16 }}>
          <div className="section-aside">
            <h2>Invites</h2>
            <p>Accounts are by invitation only. Each link creates one account, once.</p>
          </div>
          <div className="section-main">
            <div>
              <button
                type="button"
                className="btn btn-primary"
                onClick={run(async () => setCreated(await createInvite()))}
              >
                New invite link
              </button>
            </div>
            {created !== null && (
              <div className="enroll" style={{ margin: 0 }}>
                <div className="block-head">
                  <span className="prose" style={{ flex: 1, maxWidth: "none" }}>
                    Send this link to the person you're inviting. It works once and expires at{" "}
                    <span className="num">{formatTime(created.expiresAt)}</span>. It won't be shown again.
                  </span>
                  <button type="button" className="btn btn-sm" onClick={() => setCreated(null)}>
                    Done
                  </button>
                </div>
                <CodeBlock value={inviteUrl(created.token)} />
              </div>
            )}
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    <th>Created</th>
                    <th>Expires</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {invites !== null && invites.length === 0 && (
                    <tr>
                      <td colSpan={3} className="muted">
                        No pending invites.
                      </td>
                    </tr>
                  )}
                  {invites?.map((invite) => (
                    <tr key={invite.id}>
                      <td className="num">{formatTime(invite.createdAt)}</td>
                      <td className="num muted">{formatTime(invite.expiresAt)}</td>
                      <td className="actions">
                        <ConfirmButton small confirmLabel="Confirm" onConfirm={() => void run(() => deleteInvite(invite.id))()}>
                          Revoke
                        </ConfirmButton>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </section>
      )}

      {seesSettings && (
        <section className="section">
          <div className="section-aside">
            <h2>Two-factor policy</h2>
            <p>
              Required, an account without a second factor can only set one up after signing in. Turn it on once your
              own account has one. A trusted browser signs in without it; shortening that applies to those already
              trusted.
            </p>
          </div>
          <div className="section-main">
            <label className="cell" style={{ gap: 8 }}>
              <input
                type="checkbox"
                checked={policy?.requireMfa ?? false}
                disabled={policy === null || !may("settings.security")}
                onChange={(e) => {
                  const requireMfa = e.target.checked;
                  void run(async () => setPolicyShown(await setPolicy({ requireMfa })))();
                }}
              />
              Require two-factor authentication for every account
            </label>
            {policy?.trustedDeviceDays !== undefined && may("settings.security") && (
              <div className="field" style={{ alignItems: "flex-start" }}>
                <span className="label">Browsers can be trusted for</span>
                <Segmented
                  label="Browsers can be trusted for"
                  options={TRUST_CHOICES}
                  value={String(policy.trustedDeviceDays)}
                  onChange={(days) =>
                    void run(async () => setPolicyShown(await setPolicy({ trustedDeviceDays: Number(days) })))()
                  }
                />
              </div>
            )}
          </div>
        </section>
      )}

      {seesSettings && (
        <section className="section">
          <div className="section-aside">
            <h2>New machines</h2>
            <p>
              What setup recommends to whoever adds a machine to this relay. It can only be stricter than Hawk's own, they
              can still choose otherwise, and machines already here keep what they have.
            </p>
          </div>
          <div className="section-main">
            {!may("settings.machines") && <p className="prose">You can't change these.</p>}
            {policy !== null &&
              may("settings.machines") &&
              CAN_BE_STRICTER.map(({ key, label, values, hawk }) => (
                <div key={key} className="field" style={{ alignItems: "flex-start" }}>
                  <span className="label">{label}</span>
                  <Segmented
                    label={label}
                    options={[[hawk, "As Hawk does"], ...values.map(([value, name]): [string, string] => [value, name])]}
                    value={policy.recommended[key] ?? hawk}
                    onChange={(value) =>
                      void run(async () =>
                        setPolicyShown(await setPolicy({ recommended: recommending(policy.recommended, key, value) })),
                      )()
                    }
                  />
                  <span className="field-hint">Hawk: {nameOf(key, hawk).toLowerCase()}.</span>
                </div>
              ))}
          </div>
        </section>
      )}

      {seesUsers && (
        <section className="section">
          <div className="section-aside">
            <h2>Users</h2>
            <p>
              Disabling an account signs it out everywhere, closes its open dashboards and cuts off any live view.
              Resetting two-factor is for someone who lost every authenticator and recovery code: it removes them all and
              signs the account out, so its owner can sign in with the password and set up again.
            </p>
          </div>
          <div className="section-main">
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    <th>Email</th>
                    <th>Role</th>
                    <th>Joined</th>
                    <th>Two-factor</th>
                    <th>Status</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {users?.map((user) => (
                    <tr key={user.id}>
                      <td>
                        <span className="cell">
                          <span className="truncate">{user.email}</span>
                          {user.id === me.id && <Tag>You</Tag>}
                        </span>
                      </td>
                      <td className={user.operator ? undefined : "muted"}>{user.operator ? "Runs the relay" : "User"}</td>
                      <td className="num muted">{formatTime(user.createdAt)}</td>
                      <td className={user.mfa ? undefined : "muted"}>{user.mfa ? "On" : "Off"}</td>
                      <td>
                        <span className="cell">
                          <Dot tone={user.disabled ? "err" : user.emailVerified ? "ok" : "warn"} />
                          {user.disabled ? "Disabled" : user.emailVerified ? "Active" : "Email not confirmed"}
                        </span>
                      </td>
                      <td className="actions">
                        {user.id !== me.id && user.mfa && !user.above && may("accounts.two-factor") && (
                          <ConfirmButton small confirmLabel="Reset it" onConfirm={() => void run(() => resetUserMfa(user.id))()}>
                            Reset two-factor
                          </ConfirmButton>
                        )}
                        {user.id !== me.id && user.networks && !user.above && may("accounts.networks") && (
                          <ConfirmButton
                            small
                            confirmLabel="Allow everywhere"
                            onConfirm={() => void run(() => clearUserNetworks(user.id))()}
                          >
                            Clear networks
                          </ConfirmButton>
                        )}
                        {user.id !== me.id &&
                          !user.above &&
                          may("accounts.disable") &&
                          (user.disabled ? (
                            <button type="button" className="btn btn-sm" onClick={run(() => setUserDisabled(user.id, false))}>
                              Enable
                            </button>
                          ) : (
                            <ConfirmButton
                              small
                              confirmLabel="Confirm"
                              onConfirm={() => void run(() => setUserDisabled(user.id, true))()}
                            >
                              Disable
                            </ConfirmButton>
                          ))}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </section>
      )}

      {may("groups.see") && (
        <RelayGroupsSection
          me={me}
          run={run}
          onChange={onAccountChanged}
        />
      )}

      {may("activity.see") && (
        <section className="section">
          <div className="section-aside">
            <h2>Activity</h2>
            <p>
              Every account's sign-ins, views and actions on this relay, including failed sign-ins for addresses with
              no account. Content is never recorded: the relay can't read it.
            </p>
          </div>
          <div className="section-main">
            <ActivityTable all />
          </div>
        </section>
      )}
    </div>
  );
}
