import { useCallback, useMemo, useRef, useState } from "react";

import * as api from "../api.js";
import { type Identity, unlock } from "../security/keys.js";
import { type Saved, type Terms, type Unreadable, loadSaved, newSavedId, sealSaved } from "./saved.js";

export interface SavedScripts {
  // "locked": this browser signed in before it had what opens them, and needs
  // the password once. "unsupported": the relay is too old to keep any.
  status: "loading" | "locked" | "unsupported" | "ready";
  saved: Saved[];
  unreadable: Unreadable[];
  problem: string | null; // why they couldn't be read
  key: () => CryptoKey | undefined; // what opens them, once this browser has it
  load: () => Promise<void>;
  unlock: (password: string) => Promise<void>;
  // In place of `replaces`, or as a new one. Gives back its id.
  save: (terms: Terms, replaces: Saved | null) => Promise<string>;
  remove: (id: string) => Promise<void>;
}

const NONE: Pick<SavedScripts, "status" | "saved" | "unreadable" | "problem"> = {
  status: "loading",
  saved: [],
  unreadable: [],
  problem: null,
};

export function useSaved(identity: Identity): SavedScripts {
  const [state, setState] = useState(NONE);
  const key = useRef(identity.storeKey);
  const asked = useRef(0);

  const load = useCallback(async (): Promise<void> => {
    const mine = ++asked.current;
    const now = (next: Partial<typeof NONE>): void => {
      if (mine === asked.current) setState((before) => ({ ...before, problem: null, ...next }));
    };
    try {
      const found = await loadSaved(key.current ?? null);
      if (found === null) now({ status: "unsupported" });
      else now(key.current === undefined ? { status: "locked" } : { status: "ready", ...found });
    } catch (error) {
      now({ problem: error instanceof Error ? error.message : String(error) });
    }
  }, []);

  const actions = useMemo(
    () => ({
      key: () => key.current,
      load,
      unlock: async (password: string): Promise<void> => {
        key.current = (await unlock({ id: identity.userId, email: identity.email }, password)).storeKey;
        await load();
      },
      save: async (terms: Terms, replaces: Saved | null): Promise<string> => {
        if (key.current === undefined) throw new Error("Enter your password first, under Saved.");
        const id = replaces?.id ?? newSavedId();
        try {
          await api.saveScript(id, await sealSaved(key.current, id, terms, Date.now()), replaces?.version ?? null);
        } catch (error) {
          if (!(error instanceof api.ApiError && error.status === 409)) throw error;
          await load();
          throw new Error("It was changed on another device meanwhile. Open it again under Saved, or save this as a new one.");
        }
        await load();
        return id;
      },
      remove: async (id: string): Promise<void> => {
        await api.removeSavedScript(id);
        await load();
      },
    }),
    [identity, load],
  );
  return { ...state, ...actions };
}
