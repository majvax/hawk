/// <reference types="vite/client" />

// The build-time settings this dashboard reads (see relay.ts).
interface ImportMetaEnv {
  // "1" for a dashboard not served by a relay: the desktop app, a static host.
  readonly VITE_HAWK_STANDALONE?: string;
  // Where the docs are, for one that comes with its own. Unset, the relay's.
  readonly VITE_HAWK_DOCS?: string;
  // Where the website's dashboard is, when no relay is there to say.
  readonly VITE_HAWK_DASHBOARD?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}
