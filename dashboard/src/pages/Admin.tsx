import { Fragment, type JSX, useCallback, useEffect, useState } from "react";

import {
  type AdminUserRow,
  type AskingRow,
  type CreatedInvite,
  type ListedMachine,
  type PendingInvite,
  type User,
  approveAsking,
  clearUserNetworks,
  createInvite,
  deleteInvite,
  formatAgo,
  formatTime,
  inviteUrl,
  listAsking,
  listEveryMachine,
  listInvites,
  listUsers,
  refuseAsking,
  resetUserMfa,
  setUserDisabled,
} from "../api.js";
import { mayOnRelay } from "../relayGroups.js";
import { ActivityTable } from "./Activity.js";
import { RelayGroupsSection } from "./RelayGroups.js";
import { AccountLimits, RelaySettingsSections } from "./RelaySettings.js";
import { Alert, CodeBlock, ConfirmButton, Dot, Metric, Tag, errorMessage } from "../ui.js";

// Running the relay: each part for those who may (relay/src/relay_groups.rs).
export function AdminPage({ me, onAccountChanged }: { me: User; onAccountChanged: () => void }): JSX.Element {
  const may = (permission: string): boolean => mayOnRelay(me, permission);
  const [seesUsers, invitesPeople, seesSettings] = [may("accounts.see"), may("accounts.invite"), may("settings.see")];
  const [users, setUsers] = useState<AdminUserRow[] | null>(null);
  const [invites, setInvites] = useState<PendingInvite[] | null>(null);
  const approves = may("accounts.approve");
  const [asking, setAsking] = useState<{ open: boolean; asking: AskingRow[] } | null>(null);
  const seesMachines = may("activity.machines");
  const [machines, setMachines] = useState<ListedMachine[] | null>(null);
  // Goes up with every change, for the activity to ask again.
  const [changes, setChanges] = useState(0);
  const [created, setCreated] = useState<CreatedInvite | null>(null);
  const [error, setError] = useState<string | null>(null);
  // Whose limits are open.
  const [limiting, setLimiting] = useState<number | null>(null);

  const refresh = useCallback(async (): Promise<void> => {
    try {
      const [nextUsers, nextInvites, nextMachines, nextAsking] = await Promise.all([
        seesUsers ? listUsers() : null,
        invitesPeople ? listInvites() : null,
        seesMachines ? listEveryMachine() : null,
        approves ? listAsking() : null,
      ]);
      setUsers(nextUsers);
      setInvites(nextInvites);
      setMachines(nextMachines);
      setAsking(nextAsking);
    } catch (caught) {
      setError(errorMessage(caught, "failed to load"));
    }
  }, [seesUsers, invitesPeople, seesMachines, approves]);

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
    setChanges((count) => count + 1);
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
        {asking !== null && (asking.open || asking.asking.length > 0) && (
          <Metric label="Asking to join" dim={asking.asking.length === 0}>
            {asking.asking.length}
          </Metric>
        )}
      </div>
      {error !== null && (
        <div style={{ paddingTop: 16 }}>
          <Alert>{error}</Alert>
        </div>
      )}

      {asking !== null && (asking.open || asking.asking.length > 0) && (
        <section className="section" style={{ marginTop: 16 }} aria-label="Asking to join">
          <div className="section-aside">
            <h2>Asking to join</h2>
            <p>
              They can't do anything until you let them in. Anyone can type any name: check that it's who you think.
              Refusing deletes what they entered.
            </p>
          </div>
          <div className="section-main">
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    <th>Email</th>
                    <th>Who they say they are</th>
                    <th>Asked</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {asking.asking.length === 0 && (
                    <tr>
                      <td colSpan={4} className="muted">
                        Nobody waits for an answer.
                      </td>
                    </tr>
                  )}
                  {asking.asking.map((one) => (
                    <tr key={one.id}>
                      <td>
                        <span className="cell">
                          <span className="truncate">{one.email}</span>
                          {!one.confirmed && <Tag tone="warn">Not confirmed</Tag>}
                        </span>
                      </td>
                      <td className="muted">{one.note ?? "—"}</td>
                      <td className="num muted">{formatAgo(one.askedAt)}</td>
                      <td className="actions">
                        <button type="button" className="btn btn-sm" onClick={run(() => approveAsking(one.id))}>
                          Approve
                        </button>
                        <ConfirmButton small confirmLabel="Refuse them" onConfirm={() => void run(() => refuseAsking(one.id))()}>
                          Refuse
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

      {invitesPeople && (
        <section className="section" style={{ marginTop: 16 }}>
          <div className="section-aside">
            <h2>Invites</h2>
            <p>Each link makes one account, once, and nobody has to approve it.</p>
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

      {seesSettings && <RelaySettingsSections run={run} />}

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
                    <Fragment key={user.id}>
                      <tr>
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
                          {!user.above && may("accounts.limits") && (
                            <button
                              type="button"
                              className="btn btn-sm"
                              aria-expanded={limiting === user.id}
                              onClick={() => setLimiting(limiting === user.id ? null : user.id)}
                            >
                              {user.limits ? "Own limits" : "Limits"}
                            </button>
                          )}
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
                      {limiting === user.id && (
                        <tr>
                          <td colSpan={6} aria-label={`Limits of ${user.email}`}>
                            <AccountLimits user={user.id} run={run} />
                          </td>
                        </tr>
                      )}
                    </Fragment>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </section>
      )}

      {machines !== null && (
        <section className="section" aria-label="Machines">
          <div className="section-aside">
            <h2>Machines</h2>
            <p>
              Everyone's on this relay, because its settings show them. Seeing one here doesn't open it: that's up to
              its fleet.
            </p>
          </div>
          <div className="section-main">
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    <th>Machine</th>
                    <th>Whose</th>
                    <th>Seen</th>
                    <th>Version</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {machines.length === 0 && (
                    <tr>
                      <td colSpan={5} className="muted">
                        No machines yet.
                      </td>
                    </tr>
                  )}
                  {machines.map((machine, index) => (
                    <tr key={index}>
                      <td>
                        <span className="truncate">{machine.name}</span>
                      </td>
                      <td className="muted">
                        <span className="truncate">{machine.owner}</span>
                      </td>
                      <td>
                        <span className="cell">
                          <Dot tone={machine.online ? "ok" : "idle"} />
                          {machine.online
                            ? "Online"
                            : machine.lastSeenAt === null
                              ? "Never connected"
                              : formatAgo(machine.lastSeenAt, Date.now())}
                        </span>
                      </td>
                      <td className="num muted">{machine.version ?? "—"}</td>
                      <td className="muted">{machine.viewers !== null && machine.viewers > 0 && `${machine.viewers} watching`}</td>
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
              Every account's sign-ins, failed ones for addresses with no account included, and what's done on this
              relay. Views and actions on machines too, if its settings show them, but never what was in them: the
              relay can't read it.
            </p>
          </div>
          <div className="section-main">
            <ActivityTable all reload={changes} />
          </div>
        </section>
      )}
    </div>
  );
}
