# Documentation and about pages

*Status: first pass of `/docs` built, and a website that says what Hawk is
(`dashboard/src/website`), in place of `/about`. The third-party notices are
not built.*

`/about` stays late, on purpose: it describes the finished shape, and
written now it would go stale with every feature above — and with the
project's name still open. The relay falls back to `index.html` for
unknown paths, so neither page needs anything new on the server.

**`/docs` — the full documentation, served by the dashboard (first pass
built).** It's public, and covers getting started, running the relay,
adding a machine, the machine config file, accounts and two-factor, using
and sharing a machine, the security model and troubleshooting. The pages
are Markdown in `dashboard/docs/`, turned into HTML at build time
(`vite.config.ts`) and loaded as their own chunk, so the dashboard doesn't
carry them. The login page, the top bar and *Add machine* link to it. Still
to come, from the design below: prerendering to static HTML, search,
generated reference tables, and more help links in context.

* **Written for the people using it**, not for the people building it.
  The repository's `docs/` stays the design document; the user docs cover using the
  dashboard (signing in, enrolling a machine, viewing and control,
  sharing, roles, temporary and single-view shares, sessions, MFA and
  trusted devices), running a relay (the installer, environment variables,
  TLS and the pin, frontend hosting modes, reverse proxies, backups),
  installing and removing the machine side, the security model (what the
  relay can and can't see, pinning, TPM identity, identity keys and
  owner-signed shares, E2EE and where it stops, web versus app), and
  troubleshooting the failures that actually happen — pin mismatch, a
  machine stuck offline, a black secure desktop, the MSE fallback.
* **Markdown in the repo, rendered at build time.** One `docs/` directory,
  prerendered to static HTML into the frontend build: readable without
  JavaScript, served unchanged from a static host (no SPA fallback
  needed), and indexable on a public copy. Search is a client-side index
  built at the same time — no third-party search service, for the same
  reason there's no third-party anything else.
* **Generated where it can drift.** The environment-variable reference
  comes from the relay's config definitions and the machine config
  reference from its schema (see *Synced configuration file*), so the
  tables can't disagree with the code.
* **Versioned with the build.** A relay serves the docs for the release it
  runs, so an operator on an older version reads what matches it.
* **Linked from where the questions come up.** A help link beside the
  enrollment dialog, the share form, the Admin tab and the session list
  opens the relevant section in place.
* **Public, like the login page.** Someone installing the service or
  standing up a relay needs the docs before they have an account. The
  content is static and identical for everyone, so it reveals nothing the
  login page doesn't already.

**`/about` — what the project is, for someone deciding whether to trust
it.**

* **The description**: what it does, why it exists (self-hosted, no third
  party, outbound-only), the architecture diagram and the security model
  in a paragraph, with links to the source, the license, the issue tracker
  and how to report a vulnerability.
* **Third-party notices.** The relay and the dashboard bundle Rust crates
  and npm packages whose licenses (MIT, Apache-2.0, …) require their
  notices to ship with the software. They're generated at build time
  (`cargo-about` for the relay, a license extractor for the bundle) and
  listed here, and in the native app. This part is owed from the first
  public binary release — if a release comes before the page, the notices
  ship as a file beside it.
* **Version and build** — release, commit, build date — shown only when
  signed in. An exact version on a public page is a gift to anyone
  matching relays against a vulnerability list.
