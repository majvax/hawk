// Scripts that run by themselves, on the Scripts page: choosing when, and
// what every machine has.
import type { JSX } from "react";

import { asWhom } from "../accounts.js";
import type { Machine } from "../protocol.js";
import { languageLabel } from "../scripts/protocol.js";
import { bucketOf, outcome } from "../scripts/results.js";
import type { ScriptRunner } from "../scripts/runner.js";
import {
  HOURS_APART,
  type Planned,
  type ScheduleGroup,
  WEEK,
  type When,
  describeWhen,
  termsOf,
  timeOf,
} from "../scripts/schedules.js";
import { ConfirmButton, Dot, type Tone } from "../ui.js";

const when = (at: number): string => new Date(at).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });

export function WhenPicker({ value, onChange }: { value: When; onChange: (value: When) => void }): JSX.Element {
  const change = (more: Partial<When>): void => onChange({ ...value, ...more });
  const toggle = (day: number): void => {
    const days = value.days.includes(day) ? value.days.filter((one) => one !== day) : [...value.days, day];
    change({ days: days.sort((a, b) => a - b) });
  };
  return (
    <>
      <div className="form-row">
        <label className="field">
          <span className="label">How often</span>
          <select className="select" value={value.every} onChange={(event) => change({ every: event.target.value as When["every"] })}>
            <option value="days">On days of the week</option>
            <option value="month">Once a month</option>
            <option value="hours">Every few hours</option>
          </select>
        </label>
        {value.every === "hours" ? (
          <label className="field">
            <span className="label">Hours apart</span>
            <select className="select" value={value.hours} onChange={(event) => change({ hours: Number(event.target.value) })}>
              {HOURS_APART.map((hours) => (
                <option key={hours} value={hours}>
                  {hours === 1 ? "Every hour" : `Every ${hours} hours`}
                </option>
              ))}
            </select>
          </label>
        ) : (
          <label className="field">
            <span className="label">At</span>
            <input
              className="input"
              type="time"
              required
              value={timeOf(value)}
              onChange={(event) => {
                const [hour, minute] = event.target.value.split(":").map(Number);
                if (hour !== undefined && minute !== undefined) change({ hour, minute });
              }}
            />
          </label>
        )}
      </div>
      {value.every === "days" && (
        <div className="chips scripts-week" role="group" aria-label="Days">
          {WEEK.map(([day, name]) => (
            <button key={day} type="button" className="chip" aria-pressed={value.days.includes(day)} onClick={() => toggle(day)}>
              {name}
            </button>
          ))}
        </div>
      )}
      {value.every === "month" && (
        <label className="field">
          <span className="label">Day of the month</span>
          <select className="select" value={value.day} onChange={(event) => change({ day: Number(event.target.value) })}>
            {Array.from({ length: 31 }, (_, index) => index + 1).map((day) => (
              <option key={day} value={day}>
                {day > 28 ? `${day}, or the last` : day}
              </option>
            ))}
          </select>
        </label>
      )}
      {value.every === "hours" && (
        <label className="field">
          <span className="label">Minutes past the hour</span>
          <input
            className="input"
            type="number"
            min={0}
            max={59}
            required
            value={value.minute}
            onChange={(event) => change({ minute: Math.min(59, Math.max(0, Math.floor(Number(event.target.value)))) })}
          />
        </label>
      )}
    </>
  );
}

export function ScheduleList({
  groups,
  asked,
  machines,
  runner,
  onEdit,
  onRuns,
}: {
  groups: ScheduleGroup[];
  asked: boolean;
  machines: Machine[];
  runner: ScriptRunner;
  onEdit: (group: ScheduleGroup) => void;
  onRuns: (group: ScheduleGroup) => void;
}): JSX.Element {
  if (groups.length === 0) {
    return (
      <p className="empty">
        {asked
          ? "None of your machines that answered has a schedule. To make one, write a script and choose On a schedule."
          : "Schedules are kept by the machines themselves. Find them to see what runs on yours, and when."}
      </p>
    );
  }
  return (
    <div className="scripts-groups">
      {groups.map((group) => (
        <ScheduleEntry
          key={group.id}
          group={group}
          machines={machines}
          runner={runner}
          onEdit={() => onEdit(group)}
          onRuns={() => onRuns(group)}
        />
      ))}
    </div>
  );
}

function ScheduleEntry({
  group: { id, schedule, machines: planned },
  machines,
  runner,
  onEdit,
  onRuns,
}: {
  group: ScheduleGroup;
  machines: Machine[];
  runner: ScriptRunner;
  onEdit: () => void;
  onRuns: () => void;
}): JSX.Element {
  const having = planned.filter((one) => one.schedule !== null).map(({ machineId }) => machineId);
  const online = having.filter((one) => machines.find((machine) => machine.id === one)?.online === true);
  const paused = planned.some((one) => one.schedule?.paused === true);
  const ran = planned.some((one) => (one.schedule?.latest ?? null) !== null);
  const on = online.length === 1 ? "1 machine" : `${online.length} machines`;
  return (
    <section className="scripts-group" aria-label={schedule.name}>
      <div className="scripts-schedule-head">
        <div className="pane-title">
          <h2 className="truncate">{schedule.name}</h2>
          <span className="sub">
            {describeWhen(schedule.when)} · {languageLabel(schedule.language)}
            {asWhom(schedule.account, schedule.language)}
            {schedule.catchUp && " · made up for if missed"}
          </span>
        </div>
        <div className="pane-actions">
          {ran && (
            <button type="button" className="btn btn-sm" onClick={onRuns}>
              See its last run
            </button>
          )}
          <button type="button" className="btn btn-sm" disabled={online.length === 0} onClick={onEdit}>
            Change
          </button>
          <button
            type="button"
            className="btn btn-sm"
            disabled={online.length === 0}
            onClick={() => runner.pause(id, !paused, online, machines)}
          >
            {paused ? "Resume" : "Pause"}
          </button>
          <ConfirmButton
            small
            disabled={online.length === 0}
            confirmLabel={`Remove from ${on}?`}
            onConfirm={() => runner.unschedule(id, online, machines)}
          >
            Remove
          </ConfirmButton>
        </div>
      </div>
      <ul className="scripts-planned">
        {planned.map((one) => (
          <PlannedRow
            key={one.machineId}
            planned={one}
            differs={one.schedule !== null && termsOf(one.schedule) !== termsOf(schedule)}
            offline={machines.find((machine) => machine.id === one.machineId)?.online !== true}
          />
        ))}
      </ul>
    </section>
  );
}

function toneOf({ schedule, message }: Planned): Tone {
  if (message !== null) return "err";
  const latest = schedule?.latest ?? null;
  if (latest === null) return "idle";
  const bucket = bucketOf({ phase: latest.state, code: latest.code });
  return bucket === "failed" ? "err" : bucket === "running" ? "accent" : "ok";
}

function PlannedRow({ planned, differs, offline }: { planned: Planned; differs: boolean; offline: boolean }): JSX.Element {
  const { schedule, machine, message, busy } = planned;
  const latest = schedule?.latest ?? null;
  return (
    <li>
      <Dot tone={toneOf(planned)} />
      <b className="truncate">{machine}</b>
      <span className="muted">
        {latest !== null && `${outcome({ phase: latest.state, code: latest.code, away: false })}, ${when(latest.started ?? latest.sent)}`}
        {latest === null && schedule !== null && "Hasn't run yet"}
      </span>
      <span className="faint">
        {message ??
          (busy
            ? "Telling it…"
            : offline
              ? "offline"
              : schedule === null
                ? ""
                : schedule.paused
                  ? "paused"
                  : schedule.next === null
                    ? ""
                    : `next ${when(schedule.next)}`)}
        {differs && message === null && schedule !== null && ` · differs: ${describeWhen(schedule.when)}. Change it to have the same on all.`}
      </span>
    </li>
  );
}
