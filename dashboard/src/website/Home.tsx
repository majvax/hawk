// The front page.
import { type JSX, useState } from "react";

import filesPicture from "../../docs/images/files.png";
import phonePicture from "../../docs/images/linux-phone.png";
import screenPicture from "../../docs/images/linux-screen.png";
import terminalPicture from "../../docs/images/linux-terminal.png";
import powerPicture from "../../docs/images/power-menu.png";
import { Logo } from "../ui.js";
import { Film } from "./Film.js";

const SOURCE = "https://github.com/majvax/hawk";
const HOME = import.meta.env.BASE_URL;
const DOCS = `${HOME}docs`;

export function Home({ dashboard }: { dashboard: string | null }): JSX.Element {
  return (
    <div className="site">
      <header className="site-bar">
        <a className="brand" href={HOME}>
          <Logo size={18} />
          <span className="brand-name">HAWK</span>
        </a>
        <nav aria-label="Site">
          <a href="#session">What it does</a>
          <a href="#trust">Privacy</a>
          <a className="stays" href={DOCS}>
            Docs
          </a>
          <a href={SOURCE}>Source</a>
        </nav>
        {dashboard !== null && (
          <a className="btn btn-primary" href={dashboard}>
            Dashboard
          </a>
        )}
      </header>

      <main>
        <Film>
          <section className="act">
            <h1>Your computers, wherever&nbsp;you&nbsp;are.</h1>
            <p>
              Hawk is a remote desktop you host yourself. A small relay on your own server connects your PCs to your
              browser and your phone.
            </p>
            <div className="act-actions">
              <a className="btn btn-accent" href="#install">
                Install Hawk
              </a>
              <a className="btn" href={DOCS}>
                Read the docs
              </a>
            </div>
          </section>
          <section className="act">
            <h2>Nothing to open on your router.</h2>
            <p>
              Your PC and your phone both connect out to the relay. No port forwarding, no VPN, and nothing on the PC
              that listens for strangers.
            </p>
          </section>
          <section className="act">
            <h2>The relay carries it. It can't read&nbsp;it.</h2>
            <p>
              Your screen, keys, files and terminals are sealed at one end and opened at the other. The keys never
              reach the relay, even though it's yours.
            </p>
          </section>
          <section className="act">
            <h2>Then you're at your desk.</h2>
            <p>From a phone on a train or a laptop on the sofa, it's your own desktop, with your own files.</p>
          </section>
        </Film>

        <Session />
        <Trust />
        <Platforms />
        <Install />
      </main>

      <footer className="site-foot">
        <span className="brand">
          <Logo size={16} />
          <span className="brand-name">HAWK</span>
        </span>
        <span className="muted">Free software under the AGPL, version 3.</span>
        <nav aria-label="More">
          <a href={DOCS}>Docs</a>
          <a href={`${DOCS}/security`}>Security</a>
          <a href={SOURCE}>Source</a>
        </nav>
      </footer>
    </div>
  );
}

// ---- what a session has --------------------------------------------------------------------

const TOOLS = [
  {
    name: "Screen",
    picture: screenPicture,
    alt: "A Linux desktop with two terminals, shown and controlled in Hawk",
    title: "The whole desktop, as it moves",
    text: "Up to 60 pictures a second with sound, several screens, and a quality that follows your connection. The lock screen and Windows' permission prompts are there too.",
  },
  {
    name: "Phone",
    picture: phonePicture,
    alt: "The same desktop on a phone, with a line being typed on it",
    title: "Made for a thumb",
    text: "Your finger is the trackpad, pinch to look closer, and a row of keys brings Ctrl, Alt, Esc and Tab to the phone's keyboard.",
  },
  {
    name: "Terminal",
    picture: terminalPicture,
    alt: "A terminal on a Linux machine, open in the dashboard",
    title: "A shell that waits for you",
    text: "Open one without the screen, on the slowest connection. It keeps running when you leave, and any of your devices can pick it up.",
  },
  {
    name: "Files",
    picture: filesPicture,
    alt: "Files sent to and from a PC",
    title: "Drop a file where you want it",
    text: "Drag it onto the picture and it lands in the folder or the app under your pointer. Large ones resume, and every one is checked.",
  },
  {
    name: "Power",
    picture: powerPicture,
    alt: "The power menu: lock, sign out, sleep, restart, shut down",
    title: "Restart it and come back",
    text: "Lock, sign out, sleep, restart or shut down. After a restart, Hawk is there again before anyone signs in.",
  },
] as const;

function Session(): JSX.Element {
  const [open, setOpen] = useState(0);
  const tool = TOOLS[open] ?? TOOLS[0];
  return (
    <section className="part" id="session">
      <h2>One session, everything on the PC</h2>
      <div className="session">
        <div className="session-tabs" role="tablist" aria-label="What a session has">
          {TOOLS.map(({ name }, index) => (
            <button
              key={name}
              type="button"
              role="tab"
              id={`tab-${name}`}
              aria-selected={index === open}
              aria-controls="session-panel"
              tabIndex={index === open ? 0 : -1}
              onClick={() => setOpen(index)}
              onKeyDown={(event) => {
                const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
                if (step === undefined) return;
                const next = (index + step + TOOLS.length) % TOOLS.length;
                setOpen(next);
                document.getElementById(`tab-${TOOLS[next]?.name}`)?.focus();
              }}
            >
              {name}
            </button>
          ))}
        </div>
        <div className="session-panel" id="session-panel" role="tabpanel" aria-labelledby={`tab-${tool.name}`}>
          <div className="session-picture">
            <img key={tool.name} src={tool.picture} alt={tool.alt} />
          </div>
          <div className="session-text">
            <h3>{tool.title}</h3>
            <p>{tool.text}</p>
          </div>
        </div>
      </div>
    </section>
  );
}

// ---- what the relay knows ------------------------------------------------------------------

function Trust(): JSX.Element {
  return (
    <section className="part" id="trust">
      <h2>What your relay knows</h2>
      <p className="part-lead">
        A server on the internet can be broken into, yours too. So the relay is never given what it would be a pity to
        lose.
      </p>
      <div className="ledger">
        <div>
          <h3>It never has</h3>
          <ul>
            <li>What's on your screen, or what you type</li>
            <li>Your clipboard, your files, your terminals</li>
            <li>Your password</li>
            <li>A way to let someone into your PC: the PC checks your signature itself</li>
          </ul>
        </div>
        <div>
          <h3>It does have</h3>
          <ul>
            <li>Who connected to which PC, when, and how much went through</li>
            <li>The power to refuse service</li>
            <li>
              The dashboard it serves you, which a break-in could change. The app, or a dashboard you host elsewhere,
              rules that out.
            </li>
          </ul>
        </div>
      </div>
      <p>
        <a href={`${DOCS}/security`}>The whole security model</a>, with its limits.
      </p>
    </section>
  );
}

// ---- what it runs on -----------------------------------------------------------------------

const PLATFORMS: [string, string, string][] = [
  ["Windows PC", "Control it", "Screen, sound, terminal, files, clipboard, stats and power"],
  ["Linux PC", "Control it", "Terminal, files, and the screen on Hyprland, Sway and desktops like them"],
  ["Any browser", "Use it from", "Nothing to install, phones included"],
  ["Windows and Linux app", "Use it from", "The same dashboard in a window of its own"],
  ["Android app", "Use it from", "In the source, not released yet"],
  ["Linux server or container", "Relay", "One program and one database file, on the smallest server you can rent"],
];

function Platforms(): JSX.Element {
  return (
    <section className="part" id="platforms">
      <h2>What it runs on</h2>
      <table className="platforms">
        <tbody>
          {PLATFORMS.map(([name, role, detail]) => (
            <tr key={name}>
              <th scope="row">{name}</th>
              <td className="muted">{role}</td>
              <td>{detail}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </section>
  );
}

// ---- how to get it -------------------------------------------------------------------------

function Install(): JSX.Element {
  return (
    <section className="part" id="install">
      <h2>Running in three steps</h2>
      <ol className="install">
        <li>
          <h3>The relay, on your server</h3>
          <p>
            Download <span className="mono">hawk-setup</span> from the <a href={`${SOURCE}/releases`}>releases</a>. It
            asks for the address, gets the certificate and starts the relay.
          </p>
          <pre>
            <code>{"chmod +x hawk-setup-*-linux-x64\nsudo ./hawk-setup-*-linux-x64 install relay"}</code>
          </pre>
        </li>
        <li>
          <h3>Your account</h3>
          <p>The install ends with a link that works once. Open it, choose a password and add a second factor.</p>
        </li>
        <li>
          <h3>Your PC</h3>
          <p>
            Choose <b>Add machine</b> for a one-time code, then run <span className="mono">hawk-setup</span> on the PC.
            It appears a few seconds later.
          </p>
        </li>
      </ol>
      <a className="btn btn-accent" href={DOCS}>
        Start with the docs
      </a>
    </section>
  );
}
