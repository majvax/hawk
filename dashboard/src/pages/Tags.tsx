// Tags on machines, and finding machines by them.
import { type FormEvent, type JSX, useId, useState } from "react";

import { tagMachine } from "../api.js";
import { type MachineFilter, NO_FILTER, isFiltering, tagCounts, toggleTag } from "../machineFilter.js";
import type { Machine } from "../protocol.js";
import { errorMessage } from "../ui.js";

// With fewer than this and no tags, there's nothing to look for.
const MANY = 6;
const MAX_TAG = 32; // relay/src/machines.rs

export function FilterBar({
  machines,
  filter,
  onChange,
}: {
  machines: Machine[];
  filter: MachineFilter;
  onChange: (filter: MachineFilter) => void;
}): JSX.Element | null {
  const tags = tagCounts(machines);
  if (machines.length < MANY && tags.length === 0 && !isFiltering(filter)) return null;
  const chosen = (tag: string): boolean => filter.tags.some((other) => other.toLowerCase() === tag.toLowerCase());
  return (
    <div className="rail-filter" role="search">
      <input
        className="input"
        type="search"
        placeholder="Find a machine"
        aria-label="Find a machine by name, owner or tag"
        value={filter.text}
        onChange={(event) => onChange({ ...filter, text: event.target.value })}
        onKeyDown={(event) => event.key === "Escape" && onChange(NO_FILTER)}
      />
      {tags.length > 0 && (
        <div className="chips">
          {tags.map(({ tag, count }) => (
            <button
              key={tag}
              type="button"
              className="chip"
              aria-pressed={chosen(tag)}
              onClick={() => onChange({ ...filter, tags: toggleTag(filter.tags, tag) })}
            >
              {tag} <span className="num">{count}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

// A machine's own, under its name.
export function TagEditor({ machine, machines }: { machine: Machine; machines: Machine[] }): JSX.Element | null {
  const [adding, setAdding] = useState(false);
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const list = useId();
  const { tags } = machine;
  if (tags === undefined) return null; // an older relay

  const save = async (next: string[]): Promise<boolean> => {
    setError(null);
    try {
      await tagMachine(machine.id, next); // the new ones come with the machine
      return true;
    } catch (caught) {
      setError(errorMessage(caught));
      return false;
    }
  };
  const add = (event: FormEvent): void => {
    event.preventDefault();
    const tag = text.trim();
    if (tag === "") setAdding(false);
    else void save([...tags, tag]).then((saved) => saved && setText(""));
  };
  const others = tagCounts(machines).filter(({ tag }) => !tags.some((own) => own.toLowerCase() === tag.toLowerCase()));

  return (
    <div className="chips">
      {tags.map((tag) => (
        <button
          key={tag}
          type="button"
          className="chip chip-own"
          title={`Take "${tag}" off`}
          aria-label={`Take the tag ${tag} off`}
          onClick={() => void save(toggleTag(tags, tag))}
        >
          {tag} <span aria-hidden>×</span>
        </button>
      ))}
      {adding ? (
        <form onSubmit={add}>
          <input
            className="input chip-input"
            aria-label="New tag, seen only by you"
            placeholder="Tag, then Enter"
            maxLength={MAX_TAG}
            list={list}
            autoFocus
            value={text}
            onChange={(event) => setText(event.target.value)}
            onKeyDown={(event) => event.key === "Escape" && setAdding(false)}
            onBlur={() => text.trim() === "" && setAdding(false)}
          />
          <datalist id={list}>
            {others.map(({ tag }) => (
              <option key={tag} value={tag} />
            ))}
          </datalist>
        </form>
      ) : (
        <button type="button" className="chip chip-add" title="Only you see your tags" onClick={() => setAdding(true)}>
          + Tag
        </button>
      )}
      {error !== null && (
        <span className="chip-error" role="alert">
          {error}
        </span>
      )}
    </div>
  );
}
