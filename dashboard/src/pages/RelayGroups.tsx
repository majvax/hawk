import { type FormEvent, type JSX, type ReactNode, useCallback, useEffect, useState } from "react";

import {
  type RelayGroup,
  type RelayGroups,
  type User,
  addToRelayGroup,
  createRelayGroup,
  listRelayGroups,
  removeFromRelayGroup,
  removeRelayGroup,
  updateRelayGroup,
} from "../api.js";
import { EVERYTHING, type RelayPermission, mayOnRelay, tick } from "../relayGroups.js";
import { ConfirmButton, Tag } from "../ui.js";

// Who may run the relay, and which part of it. The relay says what there is
// to tick, and decides: here it's only not offered.
export function RelayGroupsSection({
  me,
  run,
  onChange,
}: {
  me: User;
  // Does it, and shows what went wrong.
  run: (action: () => Promise<unknown>) => () => Promise<void>;
  // What this account may do can have changed with it.
  onChange: () => void;
}): JSX.Element {
  const [all, setAll] = useState<RelayGroups | null>(null);
  // The group being changed; null for a new one.
  const [editing, setEditing] = useState<number | null | undefined>(undefined);

  const refresh = useCallback(async (): Promise<void> => setAll(await listRelayGroups()), []);
  useEffect(() => {
    void run(refresh)();
    // `run` is new on every render of the page.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refresh]);

  const act = (action: () => Promise<unknown>) =>
    run(async () => {
      await action();
      setEditing(undefined);
      onChange();
      await refresh();
    });

  const mayChange = mayOnRelay(me, "groups.change");
  const form = (group: RelayGroup | null): ReactNode => (
    <GroupForm
      me={me}
      permissions={all?.permissions ?? []}
      group={group}
      onCancel={() => setEditing(undefined)}
      onSave={(name, permissions) =>
        void act(() => (group === null ? createRelayGroup(name, permissions) : updateRelayGroup(group.id, name, permissions)))()
      }
    />
  );

  return (
    <section className="section" aria-label="Groups">
      <div className="section-aside">
        <h2>Groups</h2>
        <p>
          Who runs this relay, and which part of it. Nobody can give more than they have. No group here opens a machine,
          or shows what's on one: that's up to its <strong>fleet</strong>.
        </p>
      </div>
      <div className="section-main">
        {mayChange && editing === undefined && (
          <div>
            <button type="button" className="btn btn-primary" onClick={() => setEditing(null)}>
              New group
            </button>
          </div>
        )}
        {editing === null && form(null)}
        {all?.groups.map((group) =>
          editing === group.id ? (
            <div key={group.id}>{form(group)}</div>
          ) : (
            <Group
              key={group.id}
              group={group}
              permissions={all.permissions}
              // Both take all that the group may do.
              mayChange={mayChange && covers(me, group)}
              mayAdd={mayOnRelay(me, "groups.people") && covers(me, group)}
              onEdit={() => setEditing(group.id)}
              onRemove={() => void act(() => removeRelayGroup(group.id))()}
              onAdd={(email) => act(() => addToRelayGroup(group.id, email))()}
              onTakeOut={(person) => void act(() => removeFromRelayGroup(group.id, person))()}
            />
          ),
        )}
      </div>
    </section>
  );
}

const covers = (me: User, { permissions }: RelayGroup): boolean => permissions.every((id) => mayOnRelay(me, id));

// "Accounts: see them, invite people".
function inWords(permissions: readonly RelayPermission[], ids: readonly string[]): string[] {
  if (ids.includes(EVERYTHING)) return ["Everything, with whatever a later Hawk adds"];
  const parts = new Map<string, string[]>();
  for (const { id, part, label } of permissions) {
    if (ids.includes(id)) parts.set(part, [...(parts.get(part) ?? []), label.toLowerCase()]);
  }
  return [...parts].map(([part, labels]) => `${part}: ${labels.join(", ")}`);
}

function Group({
  group,
  permissions,
  mayChange,
  mayAdd,
  onEdit,
  onRemove,
  onAdd,
  onTakeOut,
}: {
  group: RelayGroup;
  permissions: readonly RelayPermission[];
  mayChange: boolean;
  mayAdd: boolean;
  onEdit: () => void;
  onRemove: () => void;
  onAdd: (email: string) => Promise<void>;
  onTakeOut: (person: number) => void;
}): JSX.Element {
  const [email, setEmail] = useState("");
  const add = (event: FormEvent): void => {
    event.preventDefault();
    void onAdd(email).then(() => setEmail(""));
  };
  return (
    <div className="block relay-group" role="group" aria-label={group.name}>
      <div className="block-head">
        <strong style={{ flex: 1 }}>{group.name}</strong>
        {mayChange && (
          <>
            <button type="button" className="btn btn-sm" onClick={onEdit}>
              Change
            </button>
            <ConfirmButton small confirmLabel="Remove it" onConfirm={onRemove}>
              Remove
            </ConfirmButton>
          </>
        )}
      </div>
      {inWords(permissions, group.permissions).map((line) => (
        <span key={line} className="field-hint">
          {line}
        </span>
      ))}
      <ul className="relay-people">
        {group.people.length === 0 && <li className="muted">Nobody yet</li>}
        {group.people.map(({ id, email: address }) => (
          <li key={id}>
            <span className="truncate">{address}</span>
            {mayAdd && (
              <ConfirmButton small confirmLabel="Take out" onConfirm={() => onTakeOut(id)}>
                Take out
              </ConfirmButton>
            )}
          </li>
        ))}
      </ul>
      {mayAdd && (
        <form className="form-row tight" onSubmit={add}>
          <input
            className="input"
            type="email"
            required
            aria-label={`Add to ${group.name}`}
            placeholder="Someone's email address"
            value={email}
            onChange={(e) => setEmail(e.target.value)}
          />
          <button type="submit" className="btn" disabled={email === ""}>
            Put in the group
          </button>
        </form>
      )}
    </div>
  );
}

function GroupForm({
  me,
  permissions,
  group,
  onCancel,
  onSave,
}: {
  me: User;
  permissions: readonly RelayPermission[];
  group: RelayGroup | null;
  onCancel: () => void;
  onSave: (name: string, permissions: string[]) => void;
}): JSX.Element {
  const [name, setName] = useState(group?.name ?? "");
  const [ticked, setTicked] = useState<readonly string[]>(group?.permissions ?? []);
  const everything = ticked.includes(EVERYTHING);
  const parts = [...new Set(permissions.map(({ part }) => part))];
  return (
    <form
      className="enroll relay-group-form"
      style={{ margin: 0 }}
      onSubmit={(event) => {
        event.preventDefault();
        onSave(name, everything ? [EVERYTHING] : [...ticked]);
      }}
    >
      <label className="field">
        <span className="label">Name</span>
        <input className="input" required maxLength={64} value={name} onChange={(e) => setName(e.target.value)} />
      </label>
      <label className="check">
        <input
          type="checkbox"
          checked={everything}
          disabled={!mayOnRelay(me, EVERYTHING)}
          onChange={(e) => setTicked(e.target.checked ? [EVERYTHING] : [])}
        />
        Everything, with whatever a later Hawk adds
      </label>
      {!everything &&
        parts.map((part) => (
          <fieldset key={part} className="relay-part">
            <legend className="label">{part}</legend>
            {permissions
              .filter((one) => one.part === part)
              .map(({ id, label }) => (
                <label key={id} className="check">
                  <input
                    type="checkbox"
                    checked={ticked.includes(id)}
                    disabled={!mayOnRelay(me, id)}
                    onChange={(e) => setTicked(tick(permissions, ticked, id, e.target.checked))}
                  />
                  {label}
                  {!mayOnRelay(me, id) && <Tag title="You can only give what you have yourself">Not yours</Tag>}
                </label>
              ))}
          </fieldset>
        ))}
      <div className="form-row tight">
        <button type="submit" className="btn btn-primary" disabled={name.trim() === "" || ticked.length === 0}>
          {group === null ? "Make the group" : "Save"}
        </button>
        <button type="button" className="btn btn-ghost" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}
