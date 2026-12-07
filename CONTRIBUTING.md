# Kipukas — Contributing Guide

## State of Project
This project is in purly alpha state. As such, keeping the code base as clean/lean and agile to adaptation as possible is crucial. When working on the project do not plan on user migration steps. We have no users yet and we would rather embrace new constructs fully than mitigate breakage.


> Practices, architecture, proven patterns, and workflow for the Kipukas card game platform.

---

## Table of Contents

1. [Practices, Principles & Philosophies](#practices-principles--philosophies)
2. [Full Stack Architecture](#full-stack-architecture)
3. [Proven Patterns](#proven-patterns)
4. [Technology Stack & Licenses](#technology-stack--licenses)
5. [Development Workflow](#development-workflow)
6. [Desired Next Features](#desired-next-features)
7. [Completed Sprint: Player Document & GameState → Yrs Consolidation](#completed-sprint-player-document--gamestate--yrs-consolidation)

---

## Practices, Principles & Philosophies

### Offline-First / PWA-First

The site works without internet after the first load. Workbox **injectManifest** mode gives full control over the service worker lifecycle. Updates use a user-controlled flow — a toast notification appears when new content is deployed, and the user chooses when to apply it. No surprise reloads.

### Decentralized Architecture

Game logic runs **100% client-side** in WebAssembly. There is no backend server processing game state. The only hosted component is a small WebSocket relay (a Cloudflare Worker, `signaling-server/`) that forwards game messages between two players. It never inspects message payloads — it simply passes them to the other player in the room. What it stores is who is in each room (a room code, a room name and two player ids), never game state.

### The Engine Draws Game State, Not a Framework

Instead of React, Vue, or Svelte, anything on a page that shows game state is rendered as HTML by the game engine, a Rust WASM module running in a Web Worker inside the browser, and patched into the page. The page asks the engine for a view, sends it the player's taps, and keeps no copy of the state. This fits Jekyll's static HTML model: a view is one element with a `data-engine-view` attribute. See [Pattern 13](#pattern-13-engine-owned-views).

The site used HTMX for this at first (the engine as a "server" answering `fetch()` calls through the service worker). That is gone: views ask the engine's worker directly, and nothing on the site makes a network request to `/api/…`.

### Alpine.js and the Engine: Who Holds What

| Layer | Technology | Examples |
|-------|-----------|----------|
| **Purely visual state** (the engine has no interest in it) | Alpine.js | The applet drawer, a dialog being open, a folded section, CSS class swaps, transitions |
| **Showing game state** (always in the DOM, or inside a dialog) | Engine-owned view (Rust renders, page patches) | Damage tracker, turn timer, fists in a room, affinity panel, type matchup calculator, binder, hand page, room dialog, status pill, device sync, QR scanner, settings page. See [Pattern 13](#pattern-13-engine-owned-views) |
| **Game state authority** | Rust WASM | All game logic, damage state, turn tracking, combat resolution, type matchups, the multiplayer connection, what is stored |
| **What only a page or a worker can do** | A small script that decides nothing | Writing localStorage, holding a socket and its timers, running the camera, holding the model and the reader the QR scanner's frames are given to |

Alpine opens and closes things and never fetches data or reads game state. Rust is the single source of truth: anything that needs game state is an engine-owned view of it. Where the engine needs something done that it cannot do itself (store a value, open a socket, load another page), it says so and a script carries it out as told; see ["The handover"](#the-handover-what-the-engine-asks-for) under Pattern 13.

### Type Safety via Rust

Game logic has been ported from JavaScript to Rust, compiled to WASM. The Rust type system catches bugs at compile time that JavaScript hides. The engine has **over 500 unit tests** covering route handlers, game logic, matchup tables, combat outcomes, the views' markup, the multiplayer connection, what is stored, and edge cases.

### The Cards Are Compiled into the Engine

Every card is one file in `cards/`, named after the card's address (`/timebattle/` is `cards/timebattle.html`), holding YAML front matter and nothing else. The engine reads those files when it is compiled: its build script (`kipukas-server/build.rs`) turns them into a static array of `Card` structs (`kipukas-server/src/catalog.rs`). No runtime data fetching, no JSON loading, no IndexedDB — just compiled-in data.

Cargo runs the build script again whenever a card file changes, so an engine is always compiled from the card files as they are, whether for the browser (`deno task build:wasm`) or for the site build (`card-pages`). There is no separate step and no generated source in the repository.

The catalog holds everything a card shows, not only what the game logic reads, so the engine can render a card by itself.

How a card file is read is in its own small crate, `kipukas-server/catalog/`:

- **The field decides the type.** A text field takes its value as written, whatever it looks like (`404`, `no` and `1e3` stay text). A number field must hold a whole number, a yes-or-no field `true` or `false`.
- **A card file that is wrong stops the build**, with every problem listed by file (and line): a missing `permalink`, `title`, `layout` or `img_name`; a file not named after its address; a short code that is not 4 characters, or missing on a card the binder shows; two cards with one address or one short code; a number, flag or `thumbnail` that is not one; YAML that does not parse. Nothing is skipped quietly.
- **Long text may be written the house way**: in quotes over several lines, with the later lines starting at the left edge. Strict YAML wants those lines indented, and the parser (`yaml-rust2`) holds to it, so the reader indents them itself before parsing. Indented or not, the value is the same.

Jekyll does not read the card files (`cards/` is excluded in `_config.yml`). Their front matter keeps its Jekyll key names: `layout` is the card's type, `permalink` its address, `redirect_from` its short code. `minted` is the day the card was added (`YYYY-MM-DD`). It is a record for people: nothing reads it, and a card's page carries no date. Jekyll needs nothing from the cards: even the number of cards in the binder's filter menu is the engine's to say.

### Card Pages Are Written by the Engine

Every card has a page at a fixed address (`/timebattle/`), a short address that redirects to it (`/yDLL`, the QR code printed on the card), and a sitemap entry. They are plain files, so the host serves them as they are, search engines and link previews read them without running scripts, and an address with no file is a real 404.

The engine writes those files. The same Rust code that renders a card in the browser is built natively and run after every Jekyll build:

| Part | Where |
|---|---|
| The card shell: the page every card is shown in (scripts, styles, toolbar, the frame around the art), with holes where the card goes | `card-shell.html`, rendered once by Jekyll |
| What goes in the holes: head tags, slug, art, the detail panel | `kipukas-server/src/site.rs` |
| Each card's preview picture for link shares | `kipukas-server/src/preview.rs` |
| The data file the service worker reads: the list of art fetched for offline play | `kipukas-server/src/site.rs` |
| Reading and writing the files, and keeping the preview pictures it has made | `kipukas-server/src/bin/card-pages.rs` |
| Running it after every Jekyll build, and keeping the shell out of the site | `_plugins/card_pages.rb` |

A hole is written `[[card.<name>]]`. Anything that differs between cards must come through a hole: Jekyll knows nothing about any one card. The build fails if the shell has a hole the engine does not know, lacks one it needs, or if a file that is not the card's page already exists at a card's address.

The panel in the served page is the engine's render with no player state. In the browser the panel is an engine-owned view (Pattern 13): the engine renders it again with the player's state and the difference is patched in. A crawler, a link preview and a browser whose scripts have not run yet all see the whole card, keal means included.

The site's not-found page is a card page too: `cards/404.html` is in the catalog as a hidden card and is written to `/404.html`.

`card-pages` also keeps Kippa's copy of the catalog, `kipukas-server/cards_catalog.json` (`src/kippa.rs`), up to date. That file is in the repository and is handed to Kippa by hand; it is not part of the site. It is rewritten only when the catalog changes, so commit it when it shows up as modified.

`site.rs`, `preview.rs` and `kippa.rs` are left out of the browser's engine (`#[cfg(not(target_arch = "wasm32"))]`).

#### Preview pictures

When a card's address is pasted into a chat or a post, the app showing it reads the page's head for a picture (`og:image`). Those apps read JPEG; the card art is JPEG XL only. So the build writes one JPEG per card, `/assets/previews/<slug>.jpg`, and each card page names its own.

- **What it shows:** the whole art, never cropped, scaled to fit a 1200 × 630 canvas (the shape link previews are shown in) and centred on a mat of the art's own average colour, darkened. Every preview is that size.
- **Who fetches it:** only the app building a link preview. It is named in a head tag, not shown on the page, and it matches no pattern in the service worker's precache list (`workbox-config.cjs`). Keep it that way: a visitor should never download previews.
- **When it is made:** `card-pages` reads the art from the built site (`_site/assets/images/`), so nothing is added to the source tree. Making a preview is slow next to everything else the build does, so each one is kept in Jekyll's cache folder (`.jekyll-cache/card-previews/`) under a name derived from the art's bytes and the recipe (`preview::cache_key`). A build makes only the previews that are not there: after new or changed art, after a change to the constants in `preview.rs`, or after the cache is emptied (`jekyll clean`). Making all of them takes about 8 seconds; with them cached, `card-pages` adds well under a second to a build.
- **Changing how previews look:** edit `preview.rs`. A change to its constants renames every preview by itself; for any other change to what is drawn, raise `RECIPE` so the old ones are not reused.

### Card Schema: Types as Compositions of Fields

What a card shows is defined once, in `kipukas-server/src/game/card_panel.rs`:

- **`Field`** is the complete set of fields a card can show (variation, movement, die rolls, combat, history, …).
- **A card type is a composition**, not a template of its own: an ordered list of reusable groups of rows. Every type opens with the identity group and closes with the provenance group; Character and Species share the combatant group. A row gives a field the label that type uses for it.
- **`CARD_TYPES`** lists every type. Its `name` is the `layout` in the card's file.

| To… | Do this |
|---|---|
| Add a field the game counts with and no page shows (`tameability`, `loyalty_days`) | Add it to the card file's front matter, to `Card` in `src/catalog.rs` and to the reader and writer in the `catalog/` crate |
| Add a field | Add it to the card file's front matter, to `Card` in `src/catalog.rs`, to the reader and writer in the `catalog/` crate (`parse_card`, `emit`), to `Field` (with how to read it), and to the group(s) that show it |
| Show an existing field on another type | Add a row to one of that type's groups |
| Retire a field | Delete its `Field` variant; the compiler lists every group that used it |
| Add or retire a type | Add or delete its entry in `CARD_TYPES` |

A row is optional by nature: a card with no text for a field does not get the row. The Trap type's "game effects" row is there for the one trap that has that text.

An item that comes precrafted (the rules' Equipment and Omens) is not a type of its own. Its `layout` is `Item`, so the binder's filter and the rules treat it as one, and its `card_variation` names what it is ("Good Omen") where an item that waits for a recipe says "Item". That is how the panel tells them apart (`is_precrafted`): a precrafted item's effects are shown as "game effects", since "uncrafted use" would be wrong for a card that needs no crafting.

The tests in that file fail if a card has a `layout` with no type, if a type has no cards, or if a card file has text its type never shows (which is how Timebattle's unseen `play_style` was found).

This schema is the only description of what a card shows. The card pages, the hand view and the browser all render from it.

### Three-Store State Model

All data is tracked across three distinct stores. Rust is the single source of truth: what the page shows of them is drawn by the engine, never read from JavaScript or the DOM:

| Scope | Store | Persistence | Synced? | Examples |
|-------|-------|-------------|---------|----------|
| **Player** (permanent) | `PLAYER_DOC` (yrs Doc) | `kipukas_player_doc` in localStorage (base64 binary), written when it changes | Yes: a game is moved to another of the player's devices through the relay, sealed with a key the relay never sees (the Player Data page) | Card damage, turn alarms, settings, affinity, loyalty, the merges made and their sum |
| **Room** (who and where) | `RoomState` (RefCell) | `kipukas_room` in localStorage: `{v, code, name, creator, playerId, peerId, ts}`, forgotten after 12 h without use | No — each player's own | Room code and name, this player's id in the room, the opponent's id, whether the opponent is reachable |
| **Room** (shared game state) | `ROOM_DOC` (yrs Doc) | `kipukas_room_doc` in localStorage (base64), written when it changes | Yes — yrs sync protocol | Shared turn timers (`timers`, each player's dated version of each timer) and fists combat (`fists`, one entry per round per player), and copies of cards on their way from one player to the other (`handed`) |

A choice about the device itself is in none of the three: the QR scanner's choices and the settings page's switches are each kept under a key of their own (Pattern 10), so they are not synced to another device. A backup carries the settings page's switches beside the player's state, and nothing else of these.

A feature defaults to `PLAYER_DOC` unless it explicitly requires cross-player visibility. Anything both players must agree on goes in `ROOM_DOC`: it is the only thing that is synced, persisted across page loads and repaired after a dropped connection. `RoomState.fists` is just a cache of the current round for the renderers. Single-player behavior is completely unaffected by multiplayer code.

**The engine decides what is stored and when** (`kipukas-server/src/store.rs`). It runs in a Web Worker and cannot reach localStorage, so the page does the reading and writing and nothing else: at load it hands the engine everything stored under the engine's keys in one request, and after any change the engine names the keys to write or remove. See [Pattern 10](#pattern-10-what-is-stored-and-one-tab-at-a-time).

### Minimal Infrastructure

- **Hosting:** GitHub Pages (free, static)
- **Game logic:** In-browser WASM (zero server cost)
- **Multiplayer networking:** WebSocket relay
- **Relay:** Cloudflare Workers free tier — one Worker plus one Durable Object per room (`signaling-server/`)
- **No database, no authentication, no paid services**

### Formatting & Linting

`deno fmt` and `deno lint` enforce consistent style on scripts and JavaScript assets. Run `deno task check` to verify both in a single command. Configuration lives in `deno.json` under `fmt` and `lint` keys. --PLEASE RUN deno fmt and deno lint/ deno lint --fix FOR CODE QUALITY-- --ATTEMPT TO FIX LINTING ERRORS AS THEY ARE FOUND--

---

## Full Stack Architecture

### Request Flow

```
A view is shown:  <div data-engine-view="/api/room/status">
        │
        ▼
   kipukas-view.js posts { method, pathname, search, body } and a
   MessagePort to the engine's worker
        │
        ▼
   kipukas-worker.js calls the engine: handle_request("GET", "/api/room/status", "", "")
        │
        ▼
   Rust router (matchit) dispatches to a handler → returns an HTML string
        │
        ▼
   The reply comes back on the port, and kipukas-view.js patches it into
   the view (Idiomorph), changing only what differs
```

A tap on a control in a view is the same with `POST`, followed by the view being drawn again. After every `POST` the worker also takes **the handover**: what the engine wants done that it cannot do itself (keys to store, views to draw again, sockets to open). No request leaves the browser: `/api/…` is the engine's address space, not the network's.

The service worker (`sw-src.js`) takes no part in this. It caches the site for offline use and hands card art (JPEG XL) to the page's pool of decode workers.

### Multiplayer Architecture

```
Player A's Browser                     Player B's Browser
┌───────────────────────┐              ┌───────────────────────┐
│  page ←→ engine       │              │       engine ←→ page  │
│  (views)  (in a worker,              │  (in a worker, (views)│
│            holds the game            │   holds the game      │
│            and the connection)       │   and the connection) │
│              │        │              │        │              │
│         WebSocket ────┼──────────────┼─── WebSocket          │
└──────────────┼────────┘              └────────┼──────────────┘
               │                                │
               └── Relay (one object per room) ─┘
                    (forwards game messages)
```

The relay server handles room management (create/join/rejoin) and message forwarding. It never inspects game message payloads — game logic stays 100% client-side in WASM.

The connection is the engine's (`kipukas-server/src/game/connection.rs`): what to ask the relay for, what to say to the other player, when to give a socket up and when to try again. The engine cannot open a socket or wait, so its worker holds the socket and the timers by the names the engine gives them and reports what they do (`assets/js/kipukas-wire.js`). It decides nothing.

**Every page change is a full page load**, which restarts the engine's worker and with it the socket. Multiplayer is built to make that harmless rather than to avoid it:

- All shared state is in `ROOM_DOC`, stored whenever it changes and handed back to the engine before the first drawing of the next page (`POST /api/start`).
- Whenever the two players (re)connect they exchange yrs state vectors, so anything either missed while away arrives then. Nothing depends on a one-off message being delivered.
- The socket belongs to one small state machine (`kipukas-server/src/link.rs`) that retries for as long as the player is in a room.

### Key Files

| File | Role |
|------|------|
| `kipukas-server/src/lib.rs` | Engine entry point (`handle_request`) + route registration |
| `kipukas-server/wasm/` | The engine wrapped as the WASM module the browser loads. A crate of its own so link-time optimisation still runs (see the note in `kipukas-server/Cargo.toml`) |
| `kipukas-server/src/site.rs` | The card pages of the built site: head tags, filling the card shell, short-address pages, sitemap entries. Build time only |
| `kipukas-server/src/preview.rs` | A card's preview picture for link shares: the art scaled onto a 1200 × 630 canvas, as a JPEG. Build time only |
| `kipukas-server/src/bin/card-pages.rs` | The native program that writes the card pages and preview pictures into `_site/` |
| `card-shell.html` | The card shell: the one page Jekyll renders for all cards, with `[[card.…]]` holes |
| `_plugins/card_pages.rb` | Jekyll hook: runs `card-pages` after every build |
| `kipukas-server/src/routes/*.rs` | Route handlers (type matchup, QR, cards, game, room, player, shared utils) |
| `kipukas-server/src/routes/player.rs` | Player routes — affinity, loyalty |
| `kipukas-server/src/routes/backup.rs` | The Player Data page's backup section: making a backup of the player's data and restoring from one |
| `kipukas-server/src/routes/room_status.rs` | The room dialog and the status pill, drawn from the connection |
| `kipukas-server/src/routes/device_sync.rs` | The Player Data page's sync section, drawn from the move: its questions, the invitation's QR code, what came of it |
| `kipukas-server/src/routes/qr.rs` | The QR scanner: whether it is open, its switches, where a scanned code leads, and which files its reader, its model and the model's runner are |
| `kipukas-server/src/settings.rs` | The settings page: the player's choices about this device, each a switch, and where they are stored |
| `kipukas-server/src/scan.rs` | What is done to a camera frame around the model and the reader: the model's input, its boxes, each box cut out, the threshold, and the order the reader is offered pictures in |
| `kipukas-server/src/game/player_doc.rs` | **Authoritative player data store** — yrs CRDT Doc for damage, alarms, settings, affinity, loyalty |
| `kipukas-server/src/game/crypto.rs` | What protects a backup: the HMAC-SHA256 signature inside it and the seal a backup file is (AES-256-GCM under a PBKDF2 key), and the file format |
| `kipukas-server/src/game/backup.rs` | Backups: what the backup section shows, making a backup file, restoring from one |
| `kipukas-server/src/game/*.rs` | Damage rendering, turn logic, room state, CRDT sync |
| `kipukas-server/src/game/crdt.rs` | The room document (`ROOM_DOC`): shared timers, persistence, sync handshake |
| `kipukas-server/src/game/fists.rs` | Fists combat in the room document — pure functions over a `Doc`, tested with two documents |
| `kipukas-server/src/page.rs` | The handover: what the engine asks for after a post. Views to draw again, keys to store, whether the player is in a room, a page to go to or load again |
| `kipukas-server/src/store.rs` | What is kept in the browser's storage: the one request at load, what to write after a change, and which tab holds the room |
| `kipukas-server/src/link.rs` | One connection to the relay as a state machine: one socket, one retry, backoff, heartbeat. Holds no socket and no clock, so its tests drive it with fakes |
| `kipukas-server/src/wire.rs` | What the engine asks of its worker (open, send on and close a socket; start and forget a wait) and the worker's reports |
| `kipukas-server/src/game/connection.rs` | The room's connection: create, join, leave, what the relay and the other player say, and what the dialog and pill show |
| `kipukas-server/src/game/device_sync.rs` | Moving a game from one of the player's devices to another: the invitation, the sealed exchange through the relay |
| `kipukas-server/src/game/card_panel.rs` | The card schema (fields, and card types as compositions of them) and the card detail panel renderer |
| `kipukas-server/src/catalog.rs` | The card catalog: `Card`, and the cards themselves, included from the build script's output |
| `kipukas-server/build.rs` | Build script: reads `cards/` into the catalog each time the engine is compiled |
| `kipukas-server/catalog/` | How a card file is read and checked, and how the catalog is written as Rust. Runs at build time only |
| `kipukas-server/src/kippa.rs` | The catalog as Kippa reads it (`cards_catalog.json`). Build time only |
| `kipukas-server/src/game/matchup.rs` | The type matchup calculator: what is picked, the boxes and the result |
| `kipukas-server/src/game/recipes.rs` | The recipe lookup: the recipes, what is picked, the boxes, the result and the picked items' pictures |
| `kipukas-server/src/routes/hand.rs` | The hand page: a pane per card named in the address |
| `kipukas-server/src/clock.rs` | The time, for what the engine does by the clock (a finished timer fading, the day of an affinity declaration). Read at route handlers and passed down |
| `assets/js/kipukas-api.js` | Starts the engine's worker and does for the engine what only a page can: hands it what is stored at load, writes what it names, reports storage changes and the page coming back into view, registers `Alpine.store('room')`. Also starts the JPEG XL decode pool |
| `assets/js/kipukas-worker.js` | The engine's worker: loads the WASM module and answers requests with it; passes the QR scanner's frames between the engine, the model and the reader |
| `assets/js/yolo-inference.js` | Runs the model that finds QR codes (ONNX Runtime Web) on what the engine gives it |
| `assets/js/zxing-decode.js` | Fetches and starts the QR reader (zxing-cpp as a WASM module) and reads a picture with it |
| `assets/js/engine-build.js` | Names the build of the engine the browser can run: with SIMD, or without for a browser that lacks it |
| `assets/js/kipukas-wire.js` | The worker's side of the handover: holds the engine's sockets and timers, and passes the page its part. Also used by the relay's tests to hold an engine without a browser |
| `assets/js/kippa-chat.js` | Kippa's chat (`kippaChat`, an Alpine component): the conversation, its history in IndexedDB, a connection opened for each question, and the answers drawn as Markdown with marked and DOMPurify, fetched the first time the chat opens. Its markup is `_includes/kippa_chat.html`, which loads it; the toolbar puts that at the bottom right of the binder home and every card page (`kippa=true`), inside the toolbar's wrapper so its button fades with the tiles but beside the tiles' fixed column, not in it (a fixed element inside another fixed one snapped into place after the address bar slid away on a phone, 2026-12-04), and the rules book's build puts it into the rules book. Part of the rules book's own script until 2026-12-04 |
| `assets/js/kipukas-view.js` | Engine-owned views: draws `data-engine-view` elements from the engine when they are shown, sends taps and forms to it, patches the result in place |
| `_includes/room_status.html` | The status pill's view, on every page |
| `assets/js/qr-camera.js` | The QR scanner's camera: runs it while the scanner's video is drawn, and hands frames to the worker (lazy-loaded) |
| `sw-src.js` | Service worker source (Workbox injectManifest) |
| `signaling-server/src/worker.js` | The relay's entry point (Cloudflare Worker): hands each connection to its room |
| `signaling-server/src/room-object.js` | One room (Durable Object): sockets, storage, presence, expiry |
| `signaling-server/src/room.js` | The room rules (who may enter, taking over a place, leaving) as pure functions |
| `signaling-server/test/` | Tests for the rules and for the whole relay running locally |
| `signaling-server/wrangler.jsonc` | Relay deployment config: address, allowed sites, room lifetime |
| `scripts/bundle-alpine.ts` | Bundles Alpine.js + plugins via esbuild |
| `scripts/fetch-onnxruntime.ts` | Puts ONNX Runtime Web among the site's files: its release from npm, held to a recorded hash |
| `.tmuxinator.yml` | Multi-pane dev environment config |

---

## Proven Patterns

These are patterns that have been tested and work well. Understanding **why** they work prevents future regressions.

### Patterns 1–7 and 12: ~~HTMX and Alpine holding game state~~ → Superseded by Pattern 13

> **⚠️ Superseded.** The site was first built on HTMX: the engine answered `fetch()` calls that the service worker relayed to it, and HTMX swapped the returned HTML in. Alpine held the visible state of some tools. These patterns described how to make that work, and none of them applies now. They are kept as one note so that the reasons are not lost.

| Was | What it did | Why it went |
|---|---|---|
| **1. HTMX + WASM bridge** | `hx-get`/`hx-post` → `fetch()` → service worker → page → worker → engine → HTML swapped in | Two hops through the service worker for every request, a fallback path for pages it did not control yet, and state that lived wherever the last swap left it. Views ask the worker directly |
| **2. Sentinel div for hidden state** | The engine rendered a hidden marker; Alpine's `x-effect` watched for it after each swap | Per-button Alpine `:class` bindings beside static Tailwind classes made a CSS specificity race that Firefox-based browsers resolved differently, and every tap updated twice |
| **3. Alpine × HTMX coexistence** | Alpine called `htmx.ajax()`; HTMX swaps were watched with `x-effect` | Replaced by the split in "Alpine.js and the Engine: Who Holds What" |
| **4. `x-effect` for modal refresh** | Re-fetched a dialog's contents each time Alpine opened it, because `hx-trigger="load"` fires once | A view is drawn each time it comes to be displayed |
| **5. Engine state → DOM sync (`refreshKealTracker`)** | Wrote engine state into an existing Alpine scope after the engine changed it by itself | A repair for a problem the design created: two holders of one state. Replacing the markup and re-initialising Alpine was unreliable on Firefox, Trivalent, DuckDuckGo and Cromite |
| **6. `postToWasmWithCallback`** | Page scripts posted to the worker and acted on the reply (send to the peer, update several targets) | The engine now does what those scripts did with the reply. `kipukasViews.post()` and `.send()` are what is left for a page script that must tell the engine something |
| **7. Inline script re-execution (`execScripts`)** | Cloned `<script>` tags in swapped-in HTML so they ran | What the engine renders has no scripts. Where it needs the page to do something it says so in the handover |
| **12. Alpine fire-and-forget** | A tap flipped Alpine's copy at once and told the engine without waiting | Alpine's copy was right only while every change came through a tap on that page |

### Pattern 8: thread_local! + RefCell for WASM State

**The pattern:** WASM state uses `thread_local!` + `RefCell` for safe mutable globals. The three stores each use their own `thread_local!`:

```rust
// PLAYER_DOC — persistent player data (yrs CRDT Doc)
thread_local! {
    static PLAYER_DOC: RefCell<Doc> = RefCell::new(new_player_doc());
}

// RoomState — ephemeral multiplayer state (serde struct)
thread_local! {
    static ROOM: RefCell<RoomState> = RefCell::new(RoomState::default());
}

// ROOM_DOC — shared multiplayer CRDT (yrs Doc, synced between peers)
thread_local! {
    static CRDT_DOC: RefCell<Doc> = RefCell::new(Doc::new());
}
```

**Why it works:** The WASM module runs in a single Web Worker thread. `thread_local!` provides safe global state without `unsafe`. Each store has its own lifecycle: PLAYER_DOC is stored for good; RoomState and ROOM_DOC exist for as long as the player is in a room, are stored, and are rebuilt from storage on every page load.

Everything else the engine holds is kept the same way: the room's connection and its link (`game/connection.rs`), a game moving between devices (`game/device_sync.rs`), the QR scanner (`routes/qr.rs`), what storage holds (`store.rs`), and the queues of the handover (`page.rs`, `wire.rs`).

**The one thing to watch:** a `RefCell` borrowed twice panics. Do not call into another module from inside a `with(|…| …)` closure if that module might come back to the cell you hold. The connection is the case in point: its link asks its owner questions (the relay address, whether to retry), so nothing of the connection's own state is borrowed while the link is being driven (`link()` in `game/connection.rs`).

### Pattern 9: WebSocket Relay Protocol

**The pattern:** Peers exchange JSON messages through the relay. Each game message is wrapped in `{ type: "relay", data: { type: "...", ... } }` for transport. The relay forwards `relay` messages to the other peer without inspection. The inner `data.type` field determines how the client processes the message:

| Message Type | Direction | Payload | Purpose |
|-------------|-----------|---------|---------|
| `hello` | Both → peer | `{ proto: 5, playerId }` | Sent when the opponent appears: this player's id in the room and the room-document format they speak |
| `yrs_sv` | Both → peer | `{ sv: base64 }` | Yrs CRDT state vector (sync handshake step 1) |
| `yrs_sv_reply` | Both → peer | `{ sv: base64 }` | Yrs CRDT state vector reply (sync handshake step 2) |
| `yrs_update` | Both → peer | `{ update: base64 }` | Yrs CRDT binary update (a change to timers or fists combat) |

There are no per-feature messages. A feature changes `ROOM_DOC` and the resulting update is relayed; the opponent applies it. If the update is lost (the relay drops messages for a player whose socket is gone, and a page change closes the socket), the state-vector handshake that runs on every `peer_joined` delivers it.

**Why JSON over binary:** With 56 cards and simple turn-based interactions, message frequency is ~1-2 per combat round. JSON is human-readable for debugging and trivially parsed. Binary would add complexity for negligible performance gain.

**Protocol version:** `hello.proto` is bumped when the room document's shape changes. Site updates are applied when each user accepts the update prompt, so two players can be on different copies. A player whose opponent sends no `hello` (an older copy) or a different `proto` sees "Opponent needs to update" in the status pill; timers and combat do not sync until both are current.

That is enforced, not only said (`agreed` in `game/connection.rs`): the engine applies nothing of the room document from an opponent, and sends them nothing of it, until they have said hello in its own protocol since they last appeared. An update in one format applied by a copy that expects another changes what that player sees: a timer that the newer copy has rewritten the way protocol 3 keeps it disappears from the list of a copy that speaks protocol 2. Meanwhile each player's document goes its own way, and the handshake that follows the next matching hello brings the two together. An opponent's hello is the first thing they send on a connection, and both players say it on every (re)connect of either, so nothing is missed by waiting for it. (Copies of the site up to protocol 2 do not hold back; the newer side holding back is enough.)

**Copies handed over, in the document:** the `handed` map holds `give:<id>`, written by the player who hands a copy of a card to the other, and `took:<id>`, written by the one who takes it (`game/handed.rs`; see Affinity, loyalty and control).

**Fists combat in the document:** the `fists` map holds one entry per round per player, keyed `<round>:<playerId>` and written only by that player (`game/fists.rs`).

- The current round is the highest round present. Starting a new round is writing an empty entry at `round + 1`, so cancelling never needs the opponent's cooperation, and two players doing it at once converge.
- Earlier rounds stay. A player who was away when a round ended still finds its outcome and applies it, even if the opponent has already moved on.
- "Did you win?" is recorded as `attacker_won` in the answering player's entry. Each player applies a finished round once on their own device (the defender's card takes the damage) and records `settled` in their entry, so a reload, a reconnect or both players answering cannot mark damage twice. Conflicting answers are shown as disputed and mark nothing.
- Closing the fists dialog only hides it. "Cancel round" in the waiting view starts a new round for both players.
- What a player has picked and not locked in is not in the document. It is that player's engine's alone (`FistsChoice` in `game/room.rs`); the opponent learns of a choice when it is locked in.
- Nothing polls. A player who is waiting sees the result when the opponent's update arrives: applying it asks for the dialog to be drawn again (see "Changes that must reach the other player" under Pattern 13).

**Shared timers in the document: the latest change wins.** The players are often apart (a page change, a locked phone, one of them leaving the room and joining again), and each can change a timer meanwhile. When they meet again, the version changed last is the one both keep (`game/crdt.rs`).

A yrs map does not decide that by itself. Two values written to one key by players who had not seen each other's are settled by comparing the ids of their documents, which are random: either may win, and the loser is gone. A value written knowing of the other always replaces it, which covers a phone that was offline and came back, but not a player who left and joined again, whose timers are written into a new document. So no key is written by two players:

- **Each player writes a timer under a key of their own**, `<timer id>:<player id>`, so both versions survive a merge. A version is the timer (`remaining`, `name`, `color_set`, `seq` for display order) with `at`, when it was changed, and `gone` if the change was its removal.
- **The timer is its latest version.** Both players hold the same versions after a merge and so pick the same one. Two with the same date are settled by the players' ids.
- **A change is dated by the clock, or just after the version it replaces if the clock says no later** (`state::dated`). A change made knowing of another is therefore always the later one, whatever the two phones' clocks say. Only changes made apart are ordered by the clocks.
- **Whoever writes a version removes the older ones it replaces**, so a timer is usually one entry. A removal stays for the life of the room.
- **The date travels with the timer.** A player's own timers carry `changed` (set by every change made alone, and copied from the room). Both players bring their own timers into a room on create and join; the same timer held by both lands on one timer id, and the copy changed last is the room's.
- **A removal travels too.** A timer removed alone (by hand, by running out, or by New Game) or in a room is remembered in the player's own state for a day (`retired`), and brought into the next room as a removal. A copy the other player still holds does not bring the timer back, unless they changed it after the removal.
- A key with no player id was written before protocol 3 and is read as the oldest version.

What this does not do: add up advances. Two players who each advance a timer while apart end with one advance, not two (the later version wins whole). And two phones whose clocks disagree by more than the time between two changes made apart can keep the earlier one. New Game in a room leaves the room's timers alone.

**Connection lifecycle:** a link (`kipukas-server/src/link.rs`) wants one socket and one retry at a time: capped exponential backoff that never gives up while the player is in a room, a connect timeout, a 20 s ping, and an immediate retry when the tab becomes visible, the network returns, or the page is restored. Every socket has a generation number, and what is reported of any socket but the current one is ignored. A reconnect is always a *return*: only a create or join the player asked for starts the room's shared state.

The link holds no socket and no clock. It asks for them (`Ask`: open, send, close, set a wait, clear one) and is told what they do. In the browser the engine's worker carries that out (`wire.rs`, `kipukas-wire.js`); in the link's tests a fake socket holder and a clock moved by hand do.

**Talking to the relay:** the engine says what it wants in the address it connects to, because the relay hands each connection to its room (one Durable Object per room code) before any message flows:

```
/ws?action=create&name=<room name>&player=<id>
/ws?action=join&code=<code>&name=<room name>&player=<id>
/ws?action=rejoin&code=<code>&name=<room name>&player=<id>
```

| From the relay | Meaning |
|---|---|
| `room_created` / `room_joined` `{ code, name, v, peer, resumed, recreated }` | The reply to the request. `peer` is `present`, `away` or `none` |
| `peer_joined` `{ peerId }` | Both players are connected. Sent to both on every (re)connect of either; it is what starts the handshake |
| `peer_away` | The other player's connection closed (a page change, a locked phone). They keep their place |
| `peer_left` | The other player left the room for good |
| `superseded` | This player connected again elsewhere; this socket is being closed and must not reconnect |
| `error` `{ code, message }` | The request was refused (`not_found`, `name_mismatch`, `full`, …); the socket is then closed |

The engine sends `relay` (pass this to the other player), `leave` (give up my place) and `ping`. The ping is always exactly `{"type":"ping"}`: the relay answers those bytes without waking the room.

**A player's place outlives their connection.** The relay keys each of a room's two places by the player's id, not by a socket. Returning with the same id always gets the same place back, and the newest connection for an id replaces any older one. A room with nobody connected is kept for 12 hours. After that, or if the relay ever loses a room, a `rejoin` simply recreates it under the same code: the players hold all the game state, so nothing is lost. A player who lost their saved session can join again with the room name and takes over their own old place, provided it is away; a connected player is never displaced.

**Across a page change:** the page's first message to the new engine is what is stored (`POST /api/start`: the room, the ids, the room document). The engine puts itself back in the room and asks for a socket to `rejoin` before anything is drawn, so the new page draws in room mode with shared state from the start. On `peer_joined` both sides say `hello` and run the handshake.

### Pattern 10: What Is Stored, and One Tab at a Time

**The pattern:** the engine decides what is kept in localStorage and when (`kipukas-server/src/store.rs`). The page reads and writes for it and decides nothing.

| Key | Contents | Written |
|-----|----------|---------|
| `kipukas_player_doc` | The player's own state (base64) | When it changes |
| `kipukas_room` | `{ v, code, name, creator, playerId, peerId, ts }` — forgotten after 12 hours without use | On entering or returning to a room, and when the opponent becomes known; removed on leaving |
| `kipukas_room_doc` | The room document (base64) | When it changes; removed on leaving |
| `kipukas_room_tab` | Id of the tab that holds the room connection | With `kipukas_room` |
| `kipukas-cv-enabled`, `kipukas-scanner-light`, `kipukas-scanner-camera` | What the QR scanner keeps as it was left (`routes/qr.rs`): whether codes are found by computer vision and whether the screen light is on (`true` or `false`), and the camera the player chose, as the browser described it (JSON: `id`, `label`, `facing`) | When the player makes the choice: for the camera, when they change to another, or when the first one runs |
| `qr-privacy-accepted`, `kipukas-scanner-status`, `kipukas-kippa-speed` | The switches of the settings page (`settings.rs`): `true` while one is on. One key for each setting. The first is also turned on by the scanner's privacy notice, and written by the privacy policy page's Accept link. The last is read by Kippa's chat itself (`rules-book.js`) | When the switch is turned |
| `kipukas_relay_url` | A relay address for local work | Never by the site: a developer sets it |

How it works:

1. **At load** the page hands the engine everything stored under these keys in one message (`START` → `POST /api/start`), ahead of any other request. The engine restores the player's state, returns to the room if it has been used within 12 hours, and claims the room for this tab.
2. **After every post** the engine names the keys to write and to remove, as part of the handover (`SAVE`). It works that out by comparing what it holds with what storage holds, so no route has to ask for a save and nothing is written when nothing changed.
3. **The page reports** what it sees: another tab writing one of the engine's four own keys or one of the player's single choices (a setting, one of the scanner's), the page coming back into view, the page restored from the back/forward cache (`PAGE` → `POST /api/page`). What follows is the engine's to say.

**The Back button.** A browser may keep a page it leaves and bring it back whole on Back (the back/forward cache). Its engine comes back with it, as it was, and saw nothing of what the pages in between stored. So the page hands over what is stored now, and the engine compares:

- Nothing was stored meanwhile: the page is kept as it is. This is the usual case, and what lets Back return to the binder where it was left.
- Only the player's own state moved on (a timer made or damage marked on the card page in between): the engine takes it up and has every view drawn again (`REFRESH`). The page is still kept, and is current.
- The room's keys moved on (every page load in a room takes the room for itself), or the state cannot be read: the page is loaded again.

Whatever else, a page that is kept takes up the settings and the scanner's choices as they are stored now (`settings::came_back`, `routes::qr::came_back`), and a scanner that was open when the page was left is closed, as on a page just loaded. These are single keys the engine is handed at load, so without this a page that comes back holds what they were when it loaded. That is what brought the front camera back on an iPhone after the player had changed to a rear one: Safari keeps every page, going back is a swipe, and a card page loaded before the change asked for the camera changed from. It is also why the scanner is closed: every code that is read leaves its page with the scanner open, the camera does not come back with the page, and its last picture stayed in the scanner, still. The page stops its camera when it is left (`pagehide` in `qr-camera.js`).

Firefox does not keep a page that is left while its art is still loading, nor the very first page of a first visit; those are loaded anew, which is always correct.

**Why localStorage (not sessionStorage):** sessionStorage is per tab. A card opened from the phone's camera app lands in a new tab, which then had no room. localStorage is shared by every tab of the browser, so the new tab returns to the same room as the same player.

**Why one tab at a time:** the relay gives each player one connection (a newer one replaces an older one, which is told `superseded`), and each tab runs its own engine started from storage. Entering or returning to a room claims it for this tab (`kipukas_room_tab`). Another tab's engine hears of that through its page, closes its socket and shows "Open in another tab". A tab that no longer holds the room does not write the room's keys. Any tab whose stored state was changed by another tab is out of date, and asks to be loaded again (`RELOAD`) the next time it is shown instead of carrying on from what it had. Showing a tab, or tapping its "Open in another tab" pill, is therefore what hands the room to it.

**A choice made in another tab.** A setting or one of the scanner's choices (the camera, the light, computer vision) is a single key, and writing one does not make another tab out of date: that tab is not loaded again for it. It takes the choice up instead (`settings::changed_elsewhere`, `routes::qr::changed_elsewhere`), twice over. The browser reports the write to every other tab as it happens. And a tab that comes back into view hands its engine all of them as they are stored then, because a phone may have put it to sleep meanwhile. Nothing is written again, and a scanner that is open stays open on the camera it is running: the camera chosen elsewhere is the one asked for the next time. One thing is not carried over as it stands: the camera privacy notice accepted in another tab does not start the camera of a scanner that shows the notice in this one, which may be a tab nobody is looking at. Taken back in another tab, it does stop a camera here.

**Limits:** an iOS home-screen app and Safari do not share storage, so a camera-app scan (which opens Safari) cannot resume a room that lives in the installed app. The same holds on Android when the default browser is not the one that installed the app. Use the in-site scanner there.

**Testing note:** two tabs of one browser are one player. To play both sides on one machine, use a private window or a second browser profile for the second player.

### Pattern 11: A Tool Is an Alpine Shell Around an Engine-Owned View

**The pattern:** each interactive tool lives in a single `_includes/*.html` file with two layers: an Alpine `x-data` flag that opens and closes it, and one `data-engine-view` element for what it holds (Pattern 13). Tailwind utilities do all the styling. No external CSS, no separate script, no state of the tool's own.

**Reference implementation:** `_includes/multiplayer.html`, the room dialog.

```html
<!-- 1. Alpine: the tool's own visual state, and telling the engine of a closing
        where the engine cares (here: what the dialog said is not said again) -->
<div x-data="{ showMultiplayer: false }" class="contents"
     @kipukas-applet.window="if ($event.detail === 'multiplayer') showMultiplayer = true"
     x-init="$watch('showMultiplayer', value => { if (!value) kipukasViews.post('/api/room/status', 'action=close'); })">

    <!-- 2. Opened from Multiplayer in the applet drawer, which asks for it by name -->

    <!-- 3. The dialog: Tailwind for layout, Alpine for show/hide, focus, Escape,
            and the page behind it held still -->
    <div x-show="showMultiplayer" x-cloak role="dialog" aria-modal="true" aria-label="Multiplayer room"
        x-trap.inert.noscroll="showMultiplayer" @keydown.escape.window="showMultiplayer = false"
        class="fixed inset-0 flex items-center justify-center z-50" x-transition.duration.350ms>

        <div class="absolute inset-0 bg-slate-300 opacity-75 touch-none" @click="showMultiplayer = false"></div>

        <div class="bg-amber-50 z-50 rounded-lg shadow-xl w-full max-w-sm max-h-[85vh] overflow-y-auto overscroll-contain relative">
            <!-- 4. What it holds: an engine-owned view, drawn each time the dialog opens -->
            <div id="room-status" data-engine-view="/api/room/status"></div>

            <button @click="showMultiplayer = false" class="...">Close</button>
        </div>
    </div>
</div>
```

| Layer | Technology | Role in the component |
|-------|-----------|----------------------|
| **Open or closed** | Alpine `x-data`, `@click`, `x-show` | A local boolean like `showMultiplayer` — purely visual, never stored |
| **Whether the tool is offered** | `$store.room.inRoom` | The one shared fact: whether the player is in a room, which decides whether the solo or the room's tools show. `kipukas-api.js` registers the store before Alpine starts, from what is stored, and the engine keeps it current (`ROOM` in the handover). Read at initialisation, so a tool is right from the first render after a page change |
| **Contents** | Engine-owned view | Drawn by the engine each time the tool opens; its controls post to the engine |
| **Styling** | Tailwind utilities | Inline classes, in the include and in what the engine renders (Tailwind scans `kipukas-server/src/**/*.rs`) |

**The page behind a dialog holds still.** Every dialog's trap is `x-trap.inert.noscroll`: `noscroll` stops the page scrolling while it is open, and `inert` hides the rest of the page from a screen reader. Two more for Safari on older iPhones, which can scroll the page under a touch anyway: the dialog's scrolling panel is `overscroll-contain`, so reaching its end does not carry on into the page, and its backdrop is `touch-none`, so a drag on it moves nothing (a tap still closes it). A tool with a solo and a room version closes the solo dialog when a room starts, so a hidden dialog never holds the page still. Added 2026-12-04, when the dialogs grew long enough to scroll.

**Opened from the applet drawer.** The drawer (`_includes/applet_drawer.html`) is the toolbar's top tile, in the place the site menu had until 2026-12-04. It holds each applet as an icon over a one-word label: the site's pages as links, and tools. A tool opened from it does not live in it: the drawer closes and dispatches `kipukas-applet` with the tool's name, and the tool's dialog answers on the window (`@kipukas-applet.window="if ($event.detail === 'recipes') ..."`). So a dialog does not depend on where its tile sits. Since 2026-12-04 every game tool opens this way: the drawer's Play group (`_includes/applet_play.html`, on the binder home and card pages) holds Fists (the binder home only: a card page keeps its fists tile, since it fights with the card shown), Affinity, Timers, Rogues, Multiplayer and Reset (New Game, on both: it was kept off the binder's toolbar only to save room). `toolbar.html` decides which items show from the page's flags and puts the dialogs after the tiles; a dialog's wrapper is `display: contents`, so it takes no place among them (a zero-height flex item would still add a gap). A tool with a solo and a room version (fists, the turn timer) has both answer the same name, each only while its version is the one in use. The toolbar keeps navigation (the drawer, home, QR), what belongs to the page (search and the filter; fists and the view toggle) and the install button; with so few tiles the show/hide pill went too. The drawer's items are `.drawer-item`, not `.toolbar-tile`, so a tap on one is never swallowed by the toolbar waking. The rules book has the same drawer: its build (`kipukas_rules_book/scripts/build.ts`) puts the drawer and the dialogs it opens into its page in place of `<!-- applet-drawer -->`, so those files hold no Liquid and their links are absolute.

**Why it works:**

- **Local state stays local.** A tool's own UI state is scoped to its `x-data` block. `$store.room.inRoom` is the same fact for every tool on the page, and reading it from a store means a tool is correct when it initialises. (It used to arrive as window events, which a tool created after the event had fired never saw; every page change began with the multiplayer tools hidden.)
- **Fresh on every open.** A view is drawn when it comes to be displayed, so a dialog opens on what is true now, and costs nothing on pages where nobody opens it.
- **Single-file portability.** The whole component is one partial with nothing beyond the site's Alpine bundle, `kipukas-view.js` and Tailwind.

**To add a tool:** copy the shell above, point its view at a new route, add the route's handlers in `kipukas-server/src/routes/` and register them in `lib.rs`. The route's `GET` renders the tool; its `POST` takes the controls' taps and forms.

**Key constraints:**
- **Alpine owns visibility, the engine owns everything shown.** Don't fetch or compute in Alpine. Don't open or close a dialog from the engine.
- **Tell the engine of a closing only if it changes something there** (`kipukasViews.post`): the room dialog forgets what it said, fists moves on from a finished round.
- **Prefer window events for opening a tool from elsewhere**: a control outside the tool dispatches an event (`$dispatch('open-…')`), and the tool listens with `@open-….window`.

### Pattern 13: Engine-Owned Views

**The pattern:** A part of the page that shows game state is rendered by the engine and owned by it. The page keeps no copy of the state.

```html
<!-- The attribute is the engine route that renders the view. -->
<div data-engine-view="/api/card/panel?card=brox_the_defiant"></div>
```

```html
<!-- What the engine renders: the state is in the markup itself, and each
     control names the change a tap asks for. -->
<button type="button" class="mr-2 damage-slot" data-slot="2" aria-pressed="true"
        aria-label="Chain Raid damage 1 of 2"
        data-engine-post="/api/game/damage" data-engine-body="card=brox_the_defiant&slot=2">
  <svg class="damage-heart" viewBox="0 0 60 60" aria-hidden="true" focusable="false">
    <path class="damage-heart-half damage-heart-left" d="…"/>
    <path class="damage-heart-half damage-heart-right" d="…"/>
    <path class="damage-heart-whole" d="…"/>
  </svg>
</button>
```

A damage slot is a heart: whole and red while the keal means stands, broken and pale once it is marked. The heart's markup is the same either way. The stylesheet shows the whole heart or the broken one from the button's `aria-pressed` (`.damage-heart` in `assets/css/input.css`), so marking a slot changes one attribute on an element the patch keeps, and the change plays as a transition. Where a state can be shown by a rule on an attribute the engine already writes, prefer that to a second set of classes: there is less to render, and nothing for the two to disagree about.

The outlines are the drawings in `assets/utility_images/` (`whole_heart.svg`, `broken_heart.svg`), read when the engine is compiled (`game/damage.rs`): redraw a heart there, rebuild, and it is the heart on every card. Only the outlines are taken. The line (1.5px at any size) and the colours are the stylesheet's.

`assets/js/kipukas-view.js` does these things:

1. **Draws** every `data-engine-view` element from its route when it is shown: when the page loads, when one is added later (the hand view adds a pane per card), and each time one that was not displayed comes to be (a dialog opening). A view inside a closed dialog is not drawn at all until the dialog opens, so it opens on what is true now and costs nothing on pages where nobody opens it. A view may arrive already filled: a card page is served with its panel rendered, and drawing it only patches in the player's state.
2. **On a tap** on a `data-engine-post` control inside a view, sends the change to the engine, then draws the view again from its route.
3. **On a form's submit** (its button or the Enter key), does the same, sending the form's fields after its `data-engine-body`, and clears the form:

   ```html
   <form data-engine-post="/api/game/turns" data-engine-body="action=add">
     <input type="text" name="name"> <input type="number" name="turns" value="1">
     <button type="submit">New Timer</button>
   </form>
   ```

   A control with its own `data-engine-post` inside such a form must be `type="button"`, or its tap would also submit the form.

   A form with more than one submit button says which was pressed: the button's `name` and `value` are sent with the fields. The device sync dialog's first screen has one passphrase field and two buttons, `<button name="action" value="create">` and `<button name="action" value="code">`.

   A file chosen in a form (`<input type="file" name="file">`) is sent as its text, under the field's name: the engine reads files, the page only hands them over. A form marked `data-engine-stay` is not cleared when it is sent, for one the engine may refuse: the chosen file stays chosen, and the engine draws what was typed back into its fields (it holds it for that; see the device sync and Player Data dialogs). While a form waits for the engine's answer it carries `aria-busy="true"`, and the stylesheet holds its buttons.

   A form with `data-engine-live="<milliseconds>"` is sent as it is typed in, that long after the typing pauses, and keeps what is typed. A form need not be inside a view: the binder's search field is in the toolbar, and posting it draws the views of the route it posts to.
4. **Draws related views again:** after a post, every other displayed view of the route that was posted to. The timer form posts to `/api/game/turns`; the list of timers is a view of `/api/game/turns?display=alarms`, so it shows the new timer. Give a view a route of its own when it should *not* be drawn again by its neighbour's taps: the timer form is at `/api/game/turns/form`, so a tap in the list does not clear what is being typed.
5. **Sends what the engine asks to be sent later:** an element with `data-engine-after="<milliseconds>"` beside its `data-engine-post` is sent by itself after that long, as a tap would be, and the view is drawn again. Each drawing replaces what was waiting with what the new drawing asks for. This is how something happens by the clock without the page keeping time: the engine reads the clock (`kipukas-server/src/clock.rs`), decides what the picture is now, and says how long until it next changes.

   ```html
   <!-- Inside a timer that has run out: look again in 15 seconds. -->
   <span hidden data-engine-post="/api/game/turns" data-engine-body="action=expire" data-engine-after="15000"></span>
   ```

   The element is `hidden` so that it is not also something to tap.
6. **Fills in what only the page knows:** `{hash}` in a view's route becomes what follows the `#` in the page's address, each time the view is drawn, and the view is drawn again when that changes. The hand page is `data-engine-view="/api/hand?codes={hash}"`. `{columns}` becomes how many columns the view's own CSS grid has just now. Add to `PAGE_VALUES` in `kipukas-view.js` for another such value; the time is not one (the engine reads the clock).
7. **Sends a post when its element scrolls into view:** an element with `data-engine-seen` beside its `data-engine-post` is sent once enough of it is in view, and the view is drawn again. If it is still in view after that, it is sent again. This is how the binder grows as it is read (below).
8. **Leaves alone what is not the view's to change:** when a view is drawn again, a view inside it and any element marked `data-engine-keep` stay exactly as they are (see "Views inside views" below).
9. **Patches** the new markup into the page with Idiomorph, changing only what differs. Elements keep their identity, so focus stays put and `transition-colors` animates the change.
10. **Draws again the views the engine names.** A post can change what a view elsewhere shows: a lost round of fists marks damage on a card's panel; the other player's move changes the fists dialog and the timers; the relay answering changes the room dialog and the pill. The engine says so with `page::redraw("/api/card/panel")` (`kipukas-server/src/page.rs`), the engine's worker passes it on after the post as a `REDRAW` message, and the displayed views of that route are drawn again, whatever their query. No page script has to know what a change touches.

When a page script changes the engine's state from outside a view, it calls `kipukasViews.refresh()` (every view) afterwards; New Game does. Views that are not displayed are skipped; they are drawn when shown.

**Reference implementations:**

- A card's detail panel: `kipukas-server/src/game/card_panel.rs` → `render_card_panel()`. On a card page it is in the served HTML (written at build time by the same function, see "Card Pages Are Written by the Engine") and taken over as a view when the page loads. In the hand view each pane holds one (below).
- The damage tracker inside it: `kipukas-server/src/game/damage.rs` → `render_damage_tracker()`.
- The turn timer, two views that work together, alone and in a room: `kipukas-server/src/game/turns.rs` → `render_turn_panel()` (a form) and `render_alarm_list()`; template `_includes/turn_tracker.html`. A timer that has run out says "Complete!" for 15 seconds, fades, and is gone: the engine remembers when this device first saw it run out and draws it by how long ago that was (shown, then with `opacity-0` on the same element so the transition runs, then not at all), asking to be looked at again each time. A page change in between changes nothing. This applies to a room's timers as well, each player's page by its own clock; a room's run-out timer is only left undrawn, and stays in the room document until the next advance removes it.
- The affinity panel, a view inside an Alpine dialog: `kipukas-server/src/routes/player.rs`; template `_includes/affinity_tool.html`.
- Rogue souls, a view inside an Alpine dialog opened from Rogues in the applet drawer: `kipukas-server/src/game/rogues.rs`; template `_includes/rogue_tool.html`. The player puts a rogue down by name in a base camp, and each tap of "Move 1 stand" takes one of the paths from its stand, each as likely as any other. How far it goes is the player's to know. The rogues are kept in the player's own document (`rogues`), so they outlast a page change, and New Game clears them; in a room each player keeps their own. Whether the form for a new rogue is open is the engine's too (a post), and the form stays in the markup, hidden while closed. The map is `kipukas-server/maps/main_play_map.txt`, one stand a line in the owner's notation (`4a(10,3a,4)`: a plain number is a base camp, a letter a movement stand of that territory), read when the engine is compiled. The engine's tests refuse a map with a path listed from one end only, a stand named without a line, or a stand that cannot be reached.
- Fists in a room, a view inside an Alpine dialog that both players' moves change: `kipukas-server/src/routes/room.rs` (from `handle_fists_get`); template `_includes/multiplayer_fists_tool.html`. One route draws this player's side of the round (the form, waiting, the result with "Did you win?", the outcome) and takes every tap. The engine holds what is picked before it is locked in, so the form can be drawn again at any moment (the opponent locking in adds a note to it) and still shows the picks; a radio button is a post, checked by the engine's next drawing. Locking in with something still to pick is refused by the engine, which says what is missing in its next drawing. Alpine opens and closes the dialog, and tells the engine of the closing (`kipukasViews.post`), because a round that is over then gives way to the next.
- The type matchup calculator, three views of one route that are drawn together: `kipukas-server/src/game/matchup.rs`; template `_includes/local_fists_tool.html`. The engine holds what is picked, as a scratch pad that lasts until the page is left. A checkbox is a post; the page does not check it, the engine's next drawing does, and that drawing also disables the rest of a side that has its three. Alpine only folds the two sections.
- The recipe lookup, a view inside an Alpine dialog that keeps things it is not showing: `kipukas-server/src/game/recipes.rs`; template `_includes/recipe_tool.html`, opened from Recipes in the applet drawer, on every page with the drawer and in the rules book. The engine holds the recipes and what is picked; the picks outlast closing the dialog, not a page change. Every item's picture is in the markup all along, with the `hidden` attribute unless the item is picked, so the pictures are loaded once and picking an item only shows what is there (the `appear` class fades it in each time). The dialog sits near the top of the screen, not in its middle, so the boxes stay put when pictures appear below them. The lookup was a page until 2026-12-04; `/recipes` (`sections/recipes.html`) now forwards to `/#recipes`, which opens the dialog on the binder home (only there: elsewhere `#recipes` is a section's anchor). Rules beside it in the drawer is a plain link to the rules book.
- The binder: its grid, its filter menu and its search, all of one route. `kipukas-server/src/routes/cards.rs` holds what the binder shows: the boxes ticked in the menu, whether a search is on and what is typed, and how many tiles are on the page so far. The menu's parts (`_includes/filter.html`) are views of `/api/cards?menu=…`, so ticking a box draws the menu and the grid again; Alpine only opens the menu and folds its groups. The search field (`_includes/toolbar.html`) is a form sent as it is typed in; an open search shows the cards matching what is typed and nothing while nothing is typed, and closing it gives back what the menu says. The grid is a list that grows as it is read: in `index.html`, one element, `data-engine-view="/api/cards?columns={columns}"`. The engine holds which cards the binder shows and how many are on the page so far. It renders those tiles, at least a first batch of three rows, and after them a marker (`data-engine-seen`) that asks for the next batch when it scrolls into view. "More" is a change of the engine's state followed by a redraw, like any tap; because every tile is kept (`data-engine-keep`, with an id), the redraw only adds the new tiles, and a tile that stays through a change of filter keeps its loaded art. The request says how many to show in all, so asking twice does it once.
- The hand page, a view that holds a view per card: `kipukas-server/src/routes/hand.rs`; template `hand.html`, which is one element. The engine reads the cards from the address and renders a pane for each. A hand opens offline for cards never viewed before, because the engine has every card.
- The room dialog and the status pill, two views of the room's connection that nothing on the page drives: `kipukas-server/src/routes/room_status.rs`; templates `_includes/multiplayer.html` and `_includes/room_status.html`. Create and join are forms, so Enter submits them. What the relay answers changes what they show, and the engine has them drawn again: it compares what the dialog would show now with what it last asked to be drawn, and what the pill should show with what it shows. Something being waited for (reconnecting, the opponent away) is put on the pill only once it has lasted 1.5 seconds, by a wait the engine asks its worker for, because every page change reconnects for a moment.
- Player Data, a page of two sections, each a view: template `sections/player_data.html`, reached from the menu.
  - Backup hands the player a file and takes one back: `kipukas-server/src/routes/backup.rs` and `src/game/backup.rs`. Making a backup, the engine signs and encrypts the player's state (`game/crypto.rs`) and queues the file for the page (`page::download`). Restoring, the import form's file field arrives as the file's text; the engine opens it, checks the signature, takes its state over (`player_doc::take_over`, below) and has every view drawn again (`page::refresh`), so nothing is reloaded. The settings page's switches are sealed in the file beside the state (`settings::for_backup`), and restoring puts each as the backup has it (`settings::from_backup`); a backup made before they were carried changes none. A refused form keeps its file (`data-engine-stay`) and its passphrase (drawn back by the engine, which forgets it when the player goes back to the section's first screen).
  - Sync moves a game to another of the player's devices: `kipukas-server/src/routes/device_sync.rs` and `src/game/device_sync.rs`. See Moving a game to another device, below.
- The settings page, a list of switches on a page of its own: `kipukas-server/src/settings.rs`; template `sections/settings.html`, reached from Settings in the applet drawer. A setting is a choice about this device, on or off, off until the player turns it on. It is not synced to another device, and a backup of the player's data carries it. The engine holds each, draws it with its switch (`role="switch"`, whose `aria-checked` is also what colours it and moves its knob) and has it stored under a key of its own when the switch is turned (`store::put`). What a setting changes is the business of the module it is about, which asks `settings::is_on`; a page script the engine does not draw reads the setting's key from storage instead. To add one: a `Setting` in `settings.rs`, its key in `CHOICES` in `kipukas-api.js` (the keys handed to the engine at load and watched for another tab's change), and the asking. There are three. That the camera privacy notice has been accepted (`CAMERA_PRIVACY`) is the choice the QR scanner's own notice asks for: its Accept turns the setting on (`settings::set`), under the key the notice has always written, and the switch is how a player takes it back without clearing the site's data. Turned off, an open scanner goes back to its notice and the next opening shows it. The second is whether the QR scanner shows what its frames take (see The QR scanner's frames). The third, Kippa's speed (`KIPPA_SPEED`), is read by Kippa's chat in the rules book (`kipukas_rules_book/js/rules-book.js`), which the engine does not draw: while it is on, the chat asks Kippa's server for each answer's pace (the `tokens` and `tokensPerSecond` of the stream's last chunk) and shows it under the answer. The chat reads the key at load, when the page comes back into view, and when another tab writes it.
- The QR scanner, a view the page and the worker both serve: `kipukas-server/src/routes/qr.rs`; template `_includes/qr_scanner.html`. The engine holds whether it is open and its two switches. The camera is the page's: `qr-camera.js` runs it for as long as the element the engine marks `data-qr-camera` is drawn, into the video in it, which is marked `data-engine-keep` so that turning the screen light on does not disturb the picture. Which of the device's cameras is the page's too. The button marked `data-qr-switch` changes between the camera that faces the player and one that faces away, and leaves the browser to choose which of those; where the running camera does not say which way it faces (a computer's), or the browser turns out to have none that faces the other way, it goes round the device's cameras instead. The page tells the scanner which one it is running, in the browser's words, and the size of its picture (`action=camera`). The engine decides from that whether the picture is mirrored (`data-mirrored`): yes for a camera that faces the player or that nothing is known of, no for one that faces away. What it keeps is the player's choice: the camera they changed to (the page says `chosen=true`) or, before any change, the first that ran. A camera the browser started in place of the one wanted does not take its place, so the one wanted is asked for again the next time. The engine writes the choice on the scanner (`data-camera-id`, `data-camera-facing`), and the page asks the browser for it when it next starts the camera: by its id where the browser shows, before any camera runs, that it still has one of that id, and otherwise only by the way it faces, leaving the browser to choose which. An iPhone names no camera until one has been allowed on the page, so there the scanner asks for "the rear camera" and iOS chooses the lens, which it changes by itself as a card comes near. (Seen on an iPhone 14 Pro Max with iOS 26, November 2026: asked this way, Safari gives "Back Triple Camera", the one that changes lens. It lists seven cameras there, six of them rear lenses, and a button that went round them all was cumbersome and confusing to the owner, which is why it changes between the two ways a camera can face. The front camera that kept coming back on that phone was not Safari's doing: see The Back button, under Pattern 10.) The video and the canvas over it are kept elements, which are not drawn again, so they follow the attribute on what holds them by a class (`group-data-mirrored/camera:`). The screen light is kept as it was left as well. The frames go to the engine by way of its worker (see The QR scanner's frames, below), and what a code says is posted to the scanner, which decides where it leads and has the page go there (`GO` in the handover), or says in the scanner why it leads nowhere.

#### The handover: what the engine asks for

The engine only answers requests. It cannot write to storage, open a socket, wait, or change the page's address. What it wants done it queues, and after every `POST` its worker takes the queue (`POST /api/handover`, `kipukas-server/src/page.rs`) and sees it done (`assets/js/kipukas-wire.js`). The worker does its own part and passes the page the rest:

| Part | For | Meaning |
|---|---|---|
| `wire` | the worker | Sockets to open, send on and close, and waits to start and forget (`wire.rs`). The worker reports what each does with `POST /api/wire` |
| `qr` | the worker | Get the QR decoder ready; `cv` says whether codes are found by computer vision first, `reader`, `model` and `runner` are the addresses of the reader's file, the model's and that of what runs the model, `status` whether the worker is to report what each frame takes |
| `save` → `SAVE` | the page | Storage keys to write (a string) or remove (null) |
| `room` → `ROOM` | the page | Whether the player is in a room, for `$store.room.inRoom` |
| `redraw` → `REDRAW` | the page | Routes whose views are to be drawn again |
| `refresh` → `REFRESH` | the page | Draw every view again (the engine's state changed as a whole) |
| `go` → `GO` | the page | A path on this site to go to (a scanned code) |
| `reload` → `RELOAD` | the page | Load the page again (this engine is out of date) |
| `download` → `DOWNLOAD` | the page | A file for the player to keep, `{ name, text }`: a backup of their data. The browser saves it with its downloads |

Each part is left out when there is nothing of it. Neither the worker nor the page decides anything: a script that finds itself choosing between two things to do has taken on something that belongs in the engine.

To have the engine do something new of this kind: queue it in the module that wants it (`page::redraw`, `page::go`, `store::put`, `wire::set`), add it to the handover in `page.rs` if it is a new part, and carry it out in `kipukas-wire.js` (worker) or `kipukas-api.js` (page).

**Changes that must reach the other player.** In a room some state is shared (the room document, `game/crdt.rs`), and a change one player makes has to be sent to the other:

1. The engine route makes the change to the room document and queues the resulting update: `crdt::queue_for_peer(update)`.
2. Before each handover the room's connection takes what is queued and sends each update to the other player in the message the players already exchange (`yrs_update`), through the wire (`connection::send_updates`).
3. When an update arrives from the other player, the worker reports the socket's message, and the engine applies it and asks for the views that show the room to be drawn again (`page::redraw`, item 10 above): the timers, the fists dialog, and a card's panel if the update brought a lost round. Anything to send back (that a finished round was applied here) is queued as in step 1.

A view's control is therefore the same in a room as out of one: the turn timer's form and buttons post to `/api/game/turns` either way, and `game/turns.rs` decides whether the change is to the player's own timers or the room's. And nothing in a room polls: a player waiting on the other sees the change when it arrives. An update that cannot be sent just now (the other player is away, or this player's connection is down) is made up for by the exchange of state the players do whenever they connect.

**Views inside views.** Usually compose in Rust: the panel contains the damage tracker by rendering it inline, not by holding another `data-engine-view`, and a tap on the tracker redraws the panel it sits in.

A view may hold other views where each inner one should be drawn by itself: the hand holds a panel per card, and a tap on one card's damage draws that panel, not the whole hand. The rules:

- **An inner view is its own.** The outer view decides that it exists; after that the outer view's drawings leave it alone, whatever they render inside it. Render its contents there anyway (as `render_pane` does), so it arrives filled.
- **`data-engine-keep`** does the same for any other element the page has changed since it was drawn and the engine cannot know about. A pane's art fades in once it has loaded (`onload` removes `opacity-0`); kept, it is not sent back to transparent when the hand is drawn again.
- **Kept things are still removed** when the outer view no longer renders them. Give what holds them an `id` if there can be several (`hand-pane-0-KVph`), so that the same thing in the same place is matched to itself and a different one is replaced, not morphed into.

**Why it works:**

- **One holder of the state.** The page shows what the engine last rendered. A tap, a lost round, New Game and another device all end in the same redraw from the same state, so there is nothing to keep in sync and no per-case repair code.
- **Nothing to initialise.** The markup has no `x-data`, no bindings and no scripts, so a view can be injected anywhere without re-initialising a framework. This is what was unreliable on Firefox and its relatives. State that a form needs before it is sent lives in the form's own fields: the timer's color is a group of radio buttons styled with `peer-checked:`, not an Alpine variable.
- **Fast enough to wait for.** Requests go straight to the engine's worker. A tap is drawn in a few milliseconds (measured at 1–4 ms on a laptop), so nothing is toggled ahead of the engine.
- **Order is preserved.** The worker handles requests in the order they were sent, so quick repeated taps cannot overtake each other.
- **The same markup can be produced ahead of time.** Because a view is a pure function of engine state, the engine renders it at build time too. Card pages are static HTML from the same Rust code, taken over in the browser. Nothing moves when that happens: the tracker is already in the page, so the rows below it do not jump when the engine answers.

**Rules for a view's markup:**

- The same state must always render to the same markup (patching compares markup). The time counts as state where a view depends on it; such a view takes the time as an argument (`render_alarm_list_at(now)`) so it can be tested at any moment.
- Anything that is not the engine's own words goes through `escape_html`: what the other player can influence (a timer's name, a room's name), what the relay says, what the browser says (why a camera did not start), what the player typed.
- Keep elements that should stay put (art, focusable controls) present in every state and change their attributes, rather than adding and removing them.
- No `id` attributes on what a view renders unless the page can only ever hold one copy. The timer form is rendered twice on a page (alone, and in the room's dialog), and controls that looked each other up by `id` read the wrong copy. A form's controls reach each other through the form.

**When to use this pattern:**
- Content that shows game state the engine owns, whether it is always in the DOM or inside a dialog.

**When NOT to use it:**
- Purely visual state the engine has no interest in (a menu or dialog being open): Alpine.

---

## Technology Stack & Licenses

### Frontend

| Technology | Version | License | Purpose |
|---|---|---|---|
| [Jekyll](https://jekyllrb.com/) | ~4.3.4 | MIT | Static site generator |
| [Tailwind CSS](https://tailwindcss.com/) | v4 | MIT | Utility-first CSS framework |
| [Alpine.js](https://alpinejs.dev/) | 3.14.9 | MIT | Purely visual state: dialogs and menus opening, folded sections, transitions |
| [Idiomorph](https://github.com/bigskysoftware/idiomorph) | 0.7 | 0BSD | Patches what the engine renders into the page, changing only what differs (`assets/js/idiomorph.min.js`, committed) |
| [Workbox](https://developer.chrome.com/docs/workbox) | 7.3.0 | MIT | Service worker tooling / PWA caching |
| [marked](https://marked.js.org/) | 17 | MIT | Turns `kipukas_rules_book/rules.md` into the rules book's page when it is built, and formats Kippa's answers in the browser (`game_rules/js/vendor/`, fetched the first time Kippa's chat is opened) |
| [DOMPurify](https://github.com/cure53/DOMPurify) | 3 | MPL-2.0 / Apache-2.0 | Cleans the HTML marked makes, at build time and in the browser |

**Alpine.js plugins bundled:** persist, intersect, focus, anchor, collapse

### WASM Layer

| Technology | Version | License | Purpose |
|---|---|---|---|
| [Rust](https://www.rust-lang.org/) | Edition 2024 | MIT / Apache-2.0 | Game logic, routing, type safety |
| [wasm-bindgen](https://rustwasm.github.io/wasm-bindgen/) | 0.2 | MIT / Apache-2.0 | Rust ↔ JavaScript interop |
| [matchit](https://crates.io/crates/matchit) | 0.8 | MIT | Radix-tree URL router (same engine as Axum) |
| [serde](https://serde.rs/) + serde_json | 1.x | MIT / Apache-2.0 | State serialization (localStorage + WebSocket relay) |
| [yrs](https://crates.io/crates/yrs) | 0.25 | MIT | Yjs CRDT port — conflict-free replicated data types for multiplayer sync |
| [base64](https://crates.io/crates/base64) | 0.22 | MIT / Apache-2.0 | Binary ↔ base64 encoding for yrs update transport |
| [hmac-sha256](https://crates.io/crates/hmac-sha256) | 1.1 | MIT / Apache-2.0 | HMAC-SHA256 signing for tamper-resistant player data exports. At build time, names the cached preview pictures |
| [aes-gcm](https://crates.io/crates/aes-gcm) | 0.10 | MIT / Apache-2.0 | Encrypts the player's backups, and a game sent from one device to another (`src/game/crypto.rs`) |
| [qrcodegen](https://crates.io/crates/qrcodegen) | 1.8 | MIT | Draws the QR code one device shows another to hand its game over (`src/routes/device_sync.rs`) |
| [getrandom](https://crates.io/crates/getrandom) | 0.2 | MIT / Apache-2.0 | The browser's random numbers, for a backup's salt and nonce |
| [fastrand](https://crates.io/crates/fastrand) | 2 | MIT / Apache-2.0 | Ids for turn timers. Already in the module through yrs |
| [js-sys](https://crates.io/crates/js-sys) | 0.3 | MIT / Apache-2.0 | The browser's clock (`src/clock.rs`). WASM build only |
| [jxl-oxide](https://github.com/tirr-c/jxl-oxide) | 0.12.6 | MIT / Apache-2.0 | Decodes the card art and the articles' pictures (JPEG XL) in the browser |
| [jpeg-encoder](https://crates.io/crates/jpeg-encoder) | 0.7 | (MIT / Apache-2.0) and IJG | Writes the cards' preview pictures. Build time only, not in the WASM module |
| [yaml-rust2](https://crates.io/crates/yaml-rust2) | 0.13 | MIT / Apache-2.0 | Reads the card files' front matter when the engine is compiled. Build time only, not in the WASM module |
| [zxing-cpp](https://github.com/zxing-cpp/zxing-cpp) | 3.2.0-rc1 | Apache-2.0 | Reads QR codes. A WASM module of its own, built by `zxing-reader/build.sh` (see The QR reader) |
| [ONNX Runtime Web](https://onnxruntime.ai/docs/tutorials/web/) | 1.21.0 | MIT | Runs the model that finds QR codes, on WebGPU or WASM. The release's own files, served by the site (`scripts/fetch-onnxruntime.ts`) and fetched when computer vision is first turned on |
| [YOLO26n](https://docs.ultralytics.com/models/yolo26/), trained on the card photos | Ultralytics 8.4.19 | AGPL-3.0 (Ultralytics' licence for its models and what is trained from them) | Finds QR codes in a camera frame when computer vision is on (see The model that finds codes). Published with its training scripts at [lah-rb/kipukas-qr-model](https://github.com/lah-rb/kipukas-qr-model) |

### Server & Runtime

| Technology | License | Purpose |
|---|---|---|
| [Deno](https://deno.land/) | MIT | Task runner, build scripts |
| [Cloudflare Workers](https://developers.cloudflare.com/workers/) (workerd) | Apache-2.0 | Relay runtime: a Worker and one Durable Object per room |
| [Ruby](https://www.ruby-lang.org/) + Bundler | BSD 2-Clause / MIT | Jekyll runtime |

### Build Tooling

| Tool | License | Purpose |
|---|---|---|
| [esbuild](https://esbuild.github.io/) | MIT | Bundle Alpine.js + plugins into single minified file |
| [wasm-pack](https://rustwasm.github.io/wasm-pack/) | MIT / Apache-2.0 | Compile Rust crate → WASM package |
| cargo (native) | MIT / Apache-2.0 | Build and run the engine's `card-pages` program after each Jekyll build |
| [Workbox CLI](https://developer.chrome.com/docs/workbox/modules/workbox-cli) | MIT | Generate precache manifest into service worker |
| [@tailwindcss/cli](https://tailwindcss.com/) | MIT | Compile Tailwind CSS |
| [jsdom](https://github.com/jsdom/jsdom) | MIT | A page for DOMPurify to work in while the rules book is built |
| [SVGO](https://svgo.dev/) | MIT | Slims the SVG artwork (`deno task build:svg`) |
| [libjxl](https://github.com/libjxl/libjxl) (`cjxl`) | BSD 3-Clause | Encodes the card art as JPEG XL (`deno task build:images`) |
| [Emscripten](https://emscripten.org/) | MIT / NCSA | Compiles zxing-cpp to WASM, from its container image (see The QR reader) |
| [WeasyPrint](https://weasyprint.org/) | BSD 3-Clause | Makes the rules book's PDF |
| [pillow-jxl-plugin](https://pypi.org/project/pillow-jxl-plugin/) | GPL-3.0-or-later | Lets WeasyPrint read the rules book's JPEG XL pictures. Runs only while the PDF is made; nothing of it is in the site |
| [tmuxinator](https://github.com/tmuxinator/tmuxinator) | MIT | Multi-pane terminal dev environment |
| [puppeteer-core](https://pptr.dev/) | Apache-2.0 | Drives a browser for the checks in `tests/devices/browser/`. Run through Deno; nothing of it is in the site |
| [pymobiledevice3](https://github.com/doronz88/pymobiledevice3) | GPL-3.0 | Reads Safari on an iPhone for the scripts in `tests/devices/phone/`. Run through `uvx`, which keeps it in its own cache; nothing of it is in the site or the repository |

### Jekyll Plugins

| Plugin | License | Purpose |
|---|---|---|
| jekyll-paginate | MIT | Pagination |
| jekyll-seo-tag | MIT | SEO meta tags of the pages Jekyll builds. The engine writes the cards' |
| jekyll-sitemap | MIT | Sitemap of the pages Jekyll builds. The engine adds the cards |
| jekyll-redirect-from | MIT | Writes `redirects.json`. The engine writes the cards' short-address pages and adds them to it |
| `_plugins/card_pages.rb` (this repo) | — | Runs the engine's `card-pages` after every build |

---

## Development Workflow

### Prerequisites

| Tool | Install |
|------|---------|
| **Ruby** (3.x) + Bundler | `gem install bundler` |
| **Deno** | [deno.land](https://deno.land/) |
| **Rust** + wasm-pack | `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \| sh` then `cargo install wasm-pack` |
| **tmuxinator** (optional) | `gem install tmuxinator` |

### Initial Setup

```bash
# Install Ruby dependencies (Jekyll + plugins)
bundle install

# Run a full build to generate all artifacts
deno task build
```
### Full Build Pipeline

The complete build runs in this order (executed by `deno task build`):

```
1. build:wasm          → wasm-pack compile kipukas-server/wasm → assets/js-wasm/kipukas-server-pkg/
                         (the engine's build script reads the card files first).
                         Twice: with SIMD (build:wasm:simd) and without (build:wasm:plain)
2. build:css           → Tailwind compile + minify → assets/css/output.css
3. build:alpine        → esbuild bundle Alpine + plugins → assets/js/alpine.bundle.min.js
4. build:onnxruntime   → ONNX Runtime Web's release → assets/js-wasm/onnxruntime-web-<version>/
5. build:rules         → Build rules book subproject → game_rules/
6. jekyll build        → Generate _site/ from all sources. As its last step,
                         _plugins/card_pages.rb has the engine write the card
                         pages, their preview pictures and the cards' data file
7. build:sw            → scripts/offline-pages.ts → _site/offline-pages.json (the pages
                         the service worker fetches in the background), then Workbox
                         injectManifest → sw.js with the precache manifest (the shell only)
8. build:minify        → Minify the site's JavaScript
```

Step 4 takes three files out of the `onnxruntime-web` package as npm released it: the runner's script, and the script and the WebAssembly module it loads from beside itself (24 MB together, about 6 MB as they travel). The package is fetched from the npm registry the first time and kept in `.cache/`, and is held to the hash recorded in `scripts/fetch-onnxruntime.ts` every time, so what the site serves is what was released. Neither the folder nor the package is committed. The folder's name carries the version, the engine names the folder to its worker (`RUNNER` in `routes/qr.rs`), and the script stops the build if the two disagree. To move to another release, follow the note at the top of the script.

Step 6 runs `cargo run --bin card-pages` in `kipukas-server/`, a native build of the engine. The first run compiles it; later runs start in a fraction of a second. The first run with an empty preview cache also makes every card's preview picture (about 8 seconds). The same happens on every rebuild of `jekyll serve` and `jekyll build --watch`, because Jekyll removes files it did not write itself at the start of each build.

**The engine is built twice.** Once with WebAssembly's SIMD instructions (`.cargo/config.toml`), which make decoding a card's art about 1.9 times as fast, and once without (`build:wasm:plain`, which leaves `kipukas_server_plain_bg.wasm` beside the first). A browser without SIMD cannot load the first at all: it stops with "WebAssembly.Module doesn't parse". That is Safari before 16.4, so every iPhone that stops at iOS 15. `assets/js/engine-build.js` asks the browser whether it knows SIMD and names the build to fetch, for the engine's worker and for the workers that decode art. The two builds are of the same source and share one script (`kipukas_server.js`): the build task stops if theirs would differ. The service worker fetches the first for every visitor and leaves the second to the browsers that ask for it, for which it asks the network first each time, so that the build is the one that goes with the script (`sw-src.js`).

The second build and the QR reader hold nothing beyond what Safari 15.2 has of WebAssembly (checked with a validator held to those features). ONNX Runtime Web needs SIMD, so in such a browser computer vision cannot be loaded and the scanner reads without it.

Individual build tasks can be run separately:

```bash
deno task build:wasm       # Rebuild WASM only (includes card catalog): both builds
deno task build:wasm:simd  # Only the build with SIMD, the one most browsers load
deno task build:css        # Rebuild Tailwind CSS only
deno task build:alpine     # Rebuild Alpine.js bundle only
deno task build:onnxruntime  # ONNX Runtime Web's files again, from the kept package
deno task build:sw         # Rebuild service worker only (after jekyll build)
```

### Testing

**Rust unit tests:**

```bash
cd kipukas-server && cargo test
```

These cover the game, the views' markup, and the connection: the link's state machine on a fake socket and a clock moved by hand (`src/link.rs`), the room protocol and a game's move to another device by playing the relay's and the other side's parts (`src/game/connection.rs`, `src/game/device_sync.rs`), and what is stored (`src/store.rs`).

**Relay tests** (the room rules, and the whole relay running locally and driven over real WebSockets):

```bash
deno task build:wasm                      # once, and after changing the engine
cd signaling-server && deno task test
```

The last step plays two of the site's engines against the local relay, each held by `kipukas-wire.js` as the site's worker holds it: create, join, a shared timer, a dropped socket, a change made while away, leaving, and then leaving and joining again several times with a timer advanced or removed on one side meanwhile (the later change must win every time). It needs the built engine, hence the first line.

**Browser integration checks** (DevTools console):

| Message | Confirms |
|---------|----------|
| `[kipukas-worker] WASM server initialized` | The engine loaded in its worker |
| `[kipukas-worker] The model that finds codes is ready (webgpu, …ms)` | With computer vision on: the model is loaded, and on which backend. Until then, and with it off, frames are read whole |
| `[qr-camera] Camera started (FaceTime HD Camera), a frame every 100 ms at most` | Camera + scan loop running, and which camera |
| `[kipukas-worker] Could not read all that is stored:` | Something in localStorage could not be restored at load; what, follows |

The connection logs nothing. Where it stands is on the page: the room dialog and the status pill.

**Checks that need a browser or a phone** are in `tests/devices/`, with a README of their own. `deno task browser` there drives Chrome through the scanner on the built site or the live one: a page come back to with Back, the switch-camera button on pretend cameras, a choice made in one tab taken up by another, and a game moved between two browsers (which runs the relay locally when it checks the built site). The scripts under `phone/` read Safari on an iPhone that is plugged in, and record what its scanner asks of the phone and is given. Nothing runs them automatically: run them after a change to the scanner, to what is stored, or to the Player Data page.

**Multiplayer testing:**
- One machine: a normal window and a private window (two tabs of one browser are the same player — see Pattern 10)
- To use a local relay instead of the deployed one, see "The relay" below
- Two devices on same network
- Two devices on different networks (works everywhere — WebSocket relay traverses all firewalls/NATs)

### The relay

The relay lives in `signaling-server/` and runs on Cloudflare Workers. Cloudflare's command-line tool (`wrangler`) is run through Deno like the other build tools, so nothing else needs installing.

**Run it locally:**

```bash
cd signaling-server && deno task dev      # ws://localhost:8787/ws
```

Then, in the console of each browser window, point the site at it and reload:

```js
localStorage.setItem('kipukas_relay_url', 'ws://localhost:8787/ws')   // remove the item to go back
```

**Deploy it** (needs a Cloudflare account that holds the `kipukas.us` zone):

```bash
cd signaling-server
deno task login      # once per machine: opens the browser to authorise
deno task deploy
```

`wrangler.jsonc` holds what is deployed:

- `routes`: the relay's address, `signal.kipukas.us`. Cloudflare creates the DNS record. The same name is in the engine (`RELAY` in `kipukas-server/src/game/connection.rs`); change both together.
- `ALLOWED_ORIGINS`: the sites whose pages may use the relay. Local copies of the site are always allowed.
- `ROOM_TTL_SECONDS`: how long a room with nobody connected is kept.
- `migrations`: declares the `Room` Durable Object. The free plan offers the SQLite-backed kind, which is what is used.

The relay and the site must be deployed together when the messages between them change (`PROTOCOL_VERSION` in `signaling-server/src/room.js`; what the engine expects of the relay is in `kipukas-server/src/game/connection.rs`). `deno task logs` shows the deployed relay's live log.

### The QR scanner's frames

The page draws the part of the camera's picture that the scanner shows into a 640 by 640 canvas and hands the pixels to the engine's worker (`QR_FRAME`, `qr-camera.js`). The scanner's video fills a square, so a picture that is not square is shown with its middle in view and its sides cut off; a frame is that middle and no more (`shownPart`). What the player aims at is what is read, a code keeps its shape, and the boxes the model finds are drawn where they are in the picture. (Until November 2026 the whole picture was squeezed into the square: codes the player could not see were read, a code was stretched by as much as the picture was wider than high, and the boxes were drawn out of place. On the 70 card photos, which are 1280 by 720, squeezing read 19 of the 41 whose code is inside the middle square and the middle square read 23; `YOLO_rqrr/eval/frame_shapes.ts` measures it.) How often is the scanner's to say: `EVERY_MS` in `routes/qr.rs`, 100 ms, drawn on the scanner as `data-qr-every`. That is the least time from the taking of one frame to the taking of the next. The page takes the next only when the worker says it is done with the last (`QR_DONE`), so where a frame needs longer, as it may with the model on a slow device, frames follow one another as fast as they are done and none is taken only to be let go. (Until November 2026 a frame was taken every 500 ms whatever the last had needed, a pace left from the first reader, jsQR on the page's own thread.) From there:

1. The worker gives the frame to the engine (`scan_frame`, `kipukas-server/src/scan.rs`).
2. With computer vision on and the model loaded, the worker runs the model on the input the engine makes of the frame (`scan_model_input`) and hands the output back (`scan_found`). The engine reads the boxes out of it, and the worker posts them to the page to draw over the picture (`QR_BBOX`).
3. The worker asks the engine for pictures (`scan_next`) and gives each to the reader until one is read. Without the model that is the whole frame; with it, each box cut out with a margin, the surest first. Each is offered thresholded first and then as it is.
4. What a code says is posted to the scanner (`action=found`, `routes/qr.rs`).

The model and the reader are not the engine's: ONNX Runtime Web and zxing-cpp are modules of their own, and the worker holds them (`yolo-inference.js`, `zxing-decode.js`). The site serves both itself, as it does every script: nothing the scanner uses comes from another origin. Everything else is in `scan.rs`: the frame scaled into the model's square, the model's output made into boxes (those it is at least 0.25 sure of, and of two that overlap much only the surer), the margin a box is cut out with, the threshold (black where a pixel is darker than the 43 by 43 pixels about it by more than 10), and the order of the pictures. These were scripts before (`adaptive-threshold.js`, `postprocess.js`, and part of `yolo-inference.js`). The engine's versions give the same bytes, boxes and reads as those did on the 220 pictures of the dataset, in Chrome and Firefox, and the threshold takes about half the time.

**What the frames take.** A player who turns Scanner status on in the settings (`settings::SCANNER_STATUS`) sees a line over the camera's picture: what the last frame took and, in brackets, the average since the scanner opened, for the engine's part (steps 1 to 3 above, less the reader), the reader's, and the model's when it was run. Above it are the size of the camera's picture, as the page says it, and how many frames a second are being looked at, from when the worker began on the first frame of the count and on the last. Only the worker can time a frame, so the handover tells it the line is wanted (`status` in `qr`), and it then posts each frame's times to the scanner (`action=frame`), which keeps the count and draws the line. With the setting off nothing is reported and nothing is drawn. The count starts again when the scanner opens and when computer vision is turned on or off.

**Without a connection.** What the scanner needs is fetched when it is first needed and kept from then on:

| What | Fetched | Kept by the service worker (`sw-src.js`) |
|---|---|---|
| The reader (`READER`) | When the scanner first opens, and when the site is installed as an app (`OFFLINE_EXTRA`) | With the site's other scripts (`kipukas-assets`) |
| The model (`MODEL`) and its runner (`RUNNER`), ONNX Runtime Web | When computer vision is first turned on: about 8.5 MB and 6 MB to download | By address, never asked for again (`kipukas-vision`) |

So computer vision works without a connection once it has been used with one. Until the model and the runner have been fetched, frames are read whole, as they are with computer vision off, and the scanner says so: the worker tells it where the model stands (`action=finder`, `routes/qr.rs`). The worker asks for the model again when the scanner is opened or computer vision turned on, when the browser says the network is back, and when a frame arrives ten seconds or more after it last failed. A runner whose own files could not be fetched does not start a second time (ONNX Runtime answers "previous call to 'initWasm()' failed"), and Firefox does not ask again for a script an import of it failed on. So the next try takes a fresh copy of the runner: its script, and the script that one imports, under addresses the browser has not been given before (`yolo-inference.js`). The service worker keeps and looks up the files without the query that makes an address new. If the reader itself cannot be fetched no frame can be read, and the scanner says that instead.

### The QR reader

The scanner reads codes with [zxing-cpp](https://github.com/zxing-cpp/zxing-cpp), compiled to WebAssembly: `assets/js-wasm/zxing-3.2.0-rc1.wasm` (356 KB), built from that release by `zxing-reader/build.sh`. It took the place of a build of zxing-cpp 2.2.1 made by hand in 2024, which was 1,020 KB with every barcode format in it and had a 106 KB loader script beside it.

**Building one.** `sh zxing-reader/build.sh v3.2.0-rc1` fetches that release of zxing-cpp, compiles it with `zxing-reader/reader.cpp` in front, and writes `assets/js-wasm/zxing-3.2.0-rc1.wasm`. It needs git and Docker: the compiler is Emscripten, run from its official container image at a fixed version (`EMSDK_IMAGE` in the script), so nothing is installed on the machine. A release is held to the commit recorded for it in the script, and a new one is added there.

To put another build in use, name its file in `READER` (`kipukas-server/src/routes/qr.rs`) and remove the old file. The engine hands the name to its worker, which fetches and starts the file (`assets/js/zxing-decode.js`), and to the list of what is fetched for offline play (`OFFLINE_EXTRA` in `site.rs`). The service worker leaves `zxing-*.wasm` out of what every visitor fetches (`workbox-config.cjs`).

What such a build is (`zxing-reader/CMakeLists.txt`):

- zxing-cpp's reader of QR codes and nothing else: no other format, no writer, no decoding of image files.
- One `.wasm` file that stands alone. C++ exceptions are WebAssembly's own, so there is no loader script: `zxing-decode.js` fetches the file, starts it, and calls its three functions (`qr_picture`, `qr_read`, `qr_text`).
- It needs a browser with WebAssembly exception handling (Chrome 95, Firefox 100, Safari 15.2) and bulk memory. It uses neither threads nor SIMD.
- `tryDenoise` is compiled in (it is behind zxing-cpp's experimental API flag) and asked for at each read (`DENOISE` in `zxing-decode.js`). With it the reader looks a second time at each picture after closing small gaps in its dark parts.

**Why this build** (tried in November 2026, with 2.2.1 and a build of 3.1.1 beside it, each newer one with denoise and without):

| Build | Pictures read, of 220 | Of the 70 card photos among them | A frame on a phone |
|---|---|---|---|
| 2.2.1 | 145 | 35 | about 17 ms |
| 3.1.1 | 148 | 35 | 12 ms |
| 3.2.0-rc1 | 145 | 33 | 10.5 ms |
| 3.1.1 with denoise | 152 | 38 | 25 ms |
| 3.2.0-rc1 with denoise | 149 | 36 | 25 ms |

- The pictures are those the model below was trained on, each given whole to the reader after the scanner's threshold. Chrome and Firefox read the same ones.
- Held to a phone's camera in poor light, the two with denoise read clearly better than the others and much like each other. 3.2.0-rc1 was kept for its smaller file (356 KB against 453 KB).
- The 2.2.1 build reads as if denoise is off in it: codes speckled white are read by the newer builds with denoise, and by neither 2.2.1 nor the newer builds without.

### The model that finds codes

With computer vision on (the scanner's chip button), a YOLO model finds the codes in a frame and the reader is given each box cut out of it. The model is `assets/js-wasm/yolo26n-qr-wide.onnx` (10.4 MB): YOLO26n, Ultralytics' model of January 2026, trained on the card photos. ONNX Runtime Web runs it (`assets/js/yolo-inference.js`), on WebGPU where the browser has it and on WASM where not. It took the place of a YOLOv12n trained in March 2026.

To put another model in use, name its file in `MODEL` (`kipukas-server/src/routes/qr.rs`) and remove the old file. Give it a name of its own: the service worker keeps a model by its address and does not ask for that address again.

**Why wider boxes.** The first model drew its box where the boxes it learned from were drawn: on the outer edge of the code's finder patterns. That left the reader no margin, and a box that was a little off cut into the code. This model learned from the same boxes grown by 0.15 of their size on each side, which is about four modules of a card's code, the quiet zone a QR code is meant to have. When a box is cut out for the reader a margin of 0.05 is added to it (0.15 was added to the first model's).

**What was measured** (18 November 2026). The 70 card photos, each put through the scanner's own steps in Chrome: squeezed to a 640 square, the model, each box cut out, thresholded and read. A box is counted as cutting into the code when it falls inside the box drawn by hand at the code's edge on any side. YOLOv12n was trained again on the wider boxes as well, to tell what the boxes changed from what the model did.

| Model | Codes found | Boxes that cut into the code | Margin on the box's tightest side, median | Photos read with a margin of 0 / 0.05 / 0.15 | A frame on WebGPU | A frame on WASM |
|---|---|---|---|---|---|---|
| YOLOv12n, boxes at the code's edge (the first model) | 73 of 73 | 31 | 0% of the code | 28 / 33 / 37 | 21 ms | 226 ms |
| YOLOv12n, wider boxes | 73 of 73 | 5 | 13% | 36 / 39 / 38 | 21 ms | 224 ms |
| YOLO26n, wider boxes (the model in use) | 73 of 73 | 1 | 16% | 39 / 38 / 39 | 18 ms | 159 ms |

- The reads are by a build of zxing-cpp 3.1.1 with denoise. With no model at all, given the whole frame, it reads 38 of the 70: on these photos a model spares the reader work and does not read more.
- The times are an M1 Ultra's, the WASM ones on one thread as the worker runs it. A phone is slower in both.
- The two trained on wider boxes learned from 56 of the 70 photos, and the first model from nearly all of them. On the 14 they did not see, the boxes cut into the code on 7 of 15 codes (the first model), none and none.
- On the validation pictures (those 14 photos with their nine variants each, and 41 pictures from the public set) they score: YOLOv12n mAP50 0.995 and mAP50-95 0.828; YOLO26n 0.995 and 0.858.
- The margins were tried with the scripts the scanner had then. `YOLO_rqrr/eval/site_eval.ts` measures any models named to it through the scanner as it is now: how the boxes sit, the photos read from them with the margin the engine uses, the photos read with no model, and the time a frame.

**Where its source is published.** The model is trained with Ultralytics YOLO, which is under the AGPL-3.0, and the site serves it to its visitors. So the model, the scripts that train it and a copy of the scanner's files that touch it are public at [lah-rb/kipukas-qr-model](https://github.com/lah-rb/kipukas-qr-model), under the AGPL-3.0, and the site's Open Stack page (`_about/open_stack.html`) says so beside the model's licence. The card photos are not published. When a model is trained again, or the scanner's files change in a way that matters to it, publish there as well: the model and weights in its `models/`, the scripts in its `train/`, and the files its `scanner/README.md` lists.

**Training one.** The pictures, scripts and runs are in `YOLO_rqrr/`, which is not in the repository. From that folder, with `uv`:

```bash
# 1. The training set again, with wider boxes (reads the originals, writes data-wide/)
uv run python train/widen_and_merge.py --grow 0.15

# 2. Train (100 epochs on Apple silicon's GPU; about an hour and a half)
uv run python train/train_wide.py --model yolo26n.pt --name yolo26n

# 3. Export for the site, in the output format the engine reads
uv run python train/export_wide.py --run yolo26n --out models/yolo26n-qr-wide.onnx
cp models/yolo26n-qr-wide.onnx ../assets/js-wasm/
```

- `widen_and_merge.py` keeps a card photo and its nine augmented variants on the same side of the train/validation split (14 of the 70 photos are held out), so the validation scores are of photos the model has not seen in any form. The earlier `augment.py` shuffled them apart.
- `train_wide.py` uses the settings of the first training (`train.py`), so that two runs differ in the model and the boxes alone.
- A YOLO26 model has an end-to-end head whose output is `[1, 300, 6]`. `export_wide.py` leaves it out (`end2end=False`), which gives `[1, 5, 8400]` (centre, size and confidence for each of 8,400 places), the output a YOLOv12 model gives and the one the engine reads (`boxes` in `scan.rs`).
- None of these scripts writes over anything: each refuses a folder or file that exists.

### Formatting & Linting

```bash
# Check formatting + lint (CI-friendly, no changes)
deno task check

# Auto-format
deno task fmt

# Lint only
deno task lint
```

Scope: `scripts/` and `assets/js/` (excluding vendored/generated files).

### Key Conventions

**Adding or changing a card:**
1. Create or edit `cards/card_name.html` (YAML front matter only), named after the card's address: `/card_name/` is `cards/card_name.html`. Give a new card `minted: YYYY-MM-DD`, the day it is added (a record only; nothing reads it). `layout` is the card's type and must be one of the types in `card_panel.rs`
2. Run `deno task build:wasm` — it rebuilds the browser's engine, which reads the card files as it compiles. A card file that is wrong stops here, with what is wrong and where
3. Build the site (`deno task build`), or let a running `jekyll serve` rebuild: it picks up the new engine files and writes the card's page and its preview picture

Do not skip step 2. The site build compiles its own engine from the card files, so the served page shows the change either way, but the browser's engine is the one built in step 2: until it is rebuilt it redraws the panel from the cards it was compiled with.

**Adding a new `/api/*` route:**
1. Create or extend a route handler in `kipukas-server/src/routes/`
2. Register the route in `kipukas-server/src/lib.rs` (the `matchit` router)
3. Add unit tests in the same file
4. Rebuild WASM: `deno task build:wasm`

**Alpine, a view, or a script:**
- Use **Alpine** for: purely visual state — a dialog or menu being open, a folded section, transitions
- Use an **engine-owned view** for: anything that shows game state, the connection, or a tool's progress (see Pattern 13). Rust renders it, a tap asks Rust for a change, the page patches in the result
- Write **page or worker script** only for what the engine cannot do itself (storage, sockets, the camera), and have it do as the engine says through the handover. It decides nothing
- **Rust is the single source of truth** — nothing reads game state from localStorage or JS variables

**A picture in an about article (`_about/`):**
- The picture is a JPEG XL file in `kipukas_rules_book/images/`. The rules book's build copies that folder to `game_rules/images/`, which is where the site serves it from
- Link it as `/game_rules/images/<name>.jxl?d=1024`. A browser is never sent the `.jxl` as it is: the service worker decodes it, and `?d=` is the longest side it is made, in pixels (never larger than the file). A link to a `.png` or `.jpg` of the same name is a broken picture
- Make the file from a PNG with `cjxl <name>.png <name>.jxl -d 0.6`
- `QR_scanner.jxl` is a photograph taken through the scanner and needs a real camera to take again; the others are screenshots of the site

**Jekyll exclusions:**
Non-Jekyll directories must be listed in `_config.yml` under `exclude:` to prevent Jekyll from processing them (especially `kipukas-server/target/` which contains thousands of Rust build files). The card files (`cards/`) are listed there too: Jekyll must not build pages from them.

**Generated files (do not edit manually):**
- `kipukas-server/cards_catalog.json` — Kippa's copy of the catalog, rewritten by the site build when the cards change
- `assets/js/alpine.bundle.min.js` — regenerated by `deno task build:alpine`
- `sw.js` / `sw.js.map` — regenerated by `deno task build:sw`
- `assets/css/output.css` — regenerated by `deno task build:css`

---

## Desired Next Features

Features are grouped by priority. Items marked *post-launch* require the game to be publicly available first.

### Near-Term

#### 1. QR Room Join
Embed the room code in a QR code so scanning joins the room directly. This connects two existing features (QR scanner + multiplayer) with minimal new code. The flow: Player A creates a room → room code appears as both text and a QR. Player B scans the QR → auto-joins the room. The QR URL format could be `kpks.us/join?code=ABCD#room=myroom` with a redirect that passes the code to the multiplayer module.

#### 2. Deck Builder / Hand Management
**Requires:** Decentralized Identity & Authentication for persistent deck storage.

Allow players to compose multiple named decks (e.g., "Main Deck", "Dragon Rush") and cycle through cards during a match without page navigation.

**Key Features:**
- **Deck Composer**: Add/remove cards from the catalog grid; visual deck list sidebar
- **Deck Switcher**: Select active deck from toolbar; persists across sessions
- **Hand Cycling**: During fists combat, quickly switch between cards in the active deck
- **Deck Limits**: Enforce deck size constraints (e.g., 30 cards + 1 personal effect)

**Technical Implementation:**
- New WASM routes: `/api/deck/list`, `/api/deck/create`, `/api/deck/update`, `/api/deck/delete`, `/api/deck/active`
- UI Components: deck sidebar in card grid, deck selector in toolbar, card "add to deck" buttons
- State stored in yrs `YMap` keyed by deck name; active deck reference in separate yrs root type

#### 3. Combat History Log
Persist combat results in yrs document so players can review past rounds across sessions. Each outcome (attacker, defender, keal means used, modifier, who won) stored as a `CombatRecord` in a `YArray`.

**UI**: Scrollable log modal accessible from toolbar, filterable by date range or opponent (if identity known).

**Technical**: Append-only `YArray` in yrs document; automatic synchronization if cross-device sync enabled.

### Long-Term

#### 4. Replace ZXing with Rust QR Decoder
Eliminate the third-party ZXing WASM dependency (356 KB since it is built from zxing-cpp 3.2.0 for QR codes alone; about 1.1 MB before) by compiling a Rust QR decoder into `kipukas-server`. **Caveat:** This has been explored. `rxing` (Rust port of ZXing) produces a ~6MB WASM binary — too large. `rqrr` is small but struggles with Kipukas' anti-cheat camouflaged QR codes, which require robust error correction and perspective distortion handling. This feature is blocked until either `rxing` becomes smaller/more WASM-friendly or `rqrr` improves its decoding of difficult QR patterns. **NOTE:** It was also attempted to improve rqrr detection, but the results were overall worse that ZXing with greater complication and dimishing returns on space saved. Many strategies were attempted, but only adaptive_threshold had any effect. When feature discussions come up ask to check on state of the libs (robustness to detection is the primary concern).

#### 5. Infinite Scroll with Content-Visibility
Replace the batch-by-batch loading on the index page with a true rolling infinite scrolling system including position tracking and DOM replacements. Card count need to be around 150 to consider the feature. The engine already holds how many tiles the binder shows (`routes/cards.rs`), which is where position tracking would go.

#### 6. Card Trading
Propose an NFT brokered trade of cards marked in deck. Requires the game to be publicly available with a real player base to validate the mechanic. Also, requires the store website to be online (kipukas.com).

#### 7. Spectator Mode
Allow a third peer to observe a match via a read-only WebSocket connection. Architecturally simple (receive-only relay, no submissions) but requires rooms to support >2 peers. Low priority until competitive, streaming, or particularly compelling (active, visual, and exciting) use cases emerge.

#### 8. Provide Kippa More Tools
Expand Kippa's understanding of the game by allowing it to assist users in using site features, gathering specific card data, and resolving issues.

#### 9. Incubation Bonus & Tameability Refinement
(Taming is being rebuilt to the owner's framework: see [Affinity, loyalty and control](#affinity-loyalty-and-control). What is said here of a progress bar is how it was.) The core tameability infrastructure shipped in the Player Document sprint: `tamability` field on all Species cards, loyalty tracking per card, affinity tracking per archetype, and a tameability progress bar on card pages showing `(loyalty + matching affinity) / threshold`. What remains is integrating the **incubation egg card bonus** into the computation, adding an `is_tamed()` helper combining all three bonus sources, and UI polish (tameability progress on card grid, tamed badge on index page).

---

## Moving a game to another device

The Player Data page's sync section (`sections/player_data.html`, `src/game/device_sync.rs`, `src/routes/device_sync.rs`). What it does was settled with the owner on 2026-11-20, after the first version (a merge of everything, kept live) left no clear answer to what two different games merged should be.

**The contract.** The player's document holds two things, and they are moved by opposite rules:

- **The game in progress** is damage, timers, what is retired and the affinity declared: everything New Game clears. If the game is being played against someone, the player's place in that room is part of it. Two games have no sensible union, so a game is only ever taken whole. It goes one way, from the device that starts the sync (the sender) to the other (the receiver), and takes the place of the receiver's game.
- **The player's record** outlives every game: each card's loyalty, the merges below with their sum, and the ids of the history let go. Each device adds what it knows to what the other holds. Both end with the same record, nothing either held is lost, and nothing is counted twice: loyalty is the days a card was played on, kept by date, so a day both devices counted is one day, and syncing again changes nothing.

A backup that is restored is taken over by the same rule (`player_doc::take_over` does both), so the two ways of moving a player's data cannot drift apart. Nothing is mirrored between devices after the move.

**The flow.**

1. Sender: Player Data, "Sync a new device". A question says the other device loses its game. Yes makes a room on the relay and shows an invitation: the room's code and a secret the sender drew, as a QR code and as text.
2. Receiver: is handed the invitation one of three ways. The QR code carries `https://www.kipukas.cards/player_data#sync=<code>-<secret>`, which a phone's camera app opens (what follows the `#` is sent to no server; the view's route carries it to the engine, `?link={hash}`). The site's scanner reads the same code (`routes::qr::found` takes the invitation up directly, because going to an address that differs only after its `#` loads nothing). Or the player types the code.
3. Receiver: a question says what game it would lose. Nothing has moved yet, and nothing moves by an address being opened: a link sent by someone else must not be able to replace a game. Yes joins the room.
4. The receiver asks for the game, the sender sends its whole state (and its place in a room, if it is in one), the receiver takes it over and sends back what it added to the record, the sender takes that in and says so. Each then gives up its place in the room, which ends it: a code works once. One nobody uses ends after ten minutes.

**What the relay sees.** The room's code, a room name, two random ids, and sealed messages. Everything the two devices say is sealed with AES-256-GCM under a key made from the secret (`crypto::Pairing`), each message for one direction, so a message that opens was sealed by a device that was shown the invitation and nothing else has to prove it. The room's name, which the relay asks of whoever joins, is made from the secret too and says nothing of the key: a stranger who guesses the four-character code is turned away by the relay. The relay needs no change for any of this.

**A history is let go, and its ids are kept.** The document that takes the place of the receiver's is the sender's, with the sender's history: the changes the receiver made that the sender never saw go with the game they made. Their ids stay. A document's history is summed up by its state vector, which says how many changes each writer made (every page load writes under an id of its own), and comparing two histories uses nothing else. So before its document is let go, the receiver writes the ids of what it alone held into the record of the one it takes (`let_go`, one state vector as a string), with those either device had let go before, and the sender gets them with the rest of what the receiver added. A device's whole history, its id, is what its document holds together with what it has let go.

- Nothing that happens to a device makes its id smaller, and whoever takes a state over carries the ids of everything in it from then on. So a record cannot be parted from the history that made it by taking over an empty game (the simulation below found that it could, before this), and two ids that have ever met show it by what they share: the whole of the smaller one, if one took the other in.
- Only what the document does not itself hold is kept, so a device that takes a game from the one last played on keeps nothing. In the simulation a careless player's season let about 3,300 changes go, whose ids added 2 kB to a document of 36 kB, and the most any history added was 13 kB (six records taken in): a few bytes for each page load that changed something and was let go.
- It is the ids and not the changes. Keeping the changes would mean merging the two documents and writing the sender's game over the result on both devices, which is the merging of two games this design exists to avoid, for nothing a comparison uses.

**Merges: a history, kept and not judged.** Each time a state is taken over that holds something new to the device, the two ids are compared and the comparison is kept in the document (`merges`): how many changes the state taken has ever held that the device never had (`gained`), how many the device has ever held that the state taken never had (`held`), and how many both have held (`shared`). Beside them are the same two counts of the two records alone, in days of play (`days_gained`, `days_held`). A change is one step of a device's count in the document's state vector, so the first two numbers are the two halves of the difference between the histories, and the three together say all there is to say of the two histories' sizes and of how far they overlap: whatever is asked of a merge later can be worked out again from them. (A merge kept before `shared` was reads as sharing nothing.) A new device taking a game over holds next to nothing; two records that grew apart, or were never one player's, each hold much the other lacks. Nothing is decided by these numbers and no sync is refused: they are kept so that a later rule (a tournament's, or an account's) has today's history to read. Small numbers are not meaningful: every new document makes one change, and looking at a card for the first time makes a few.

**The sync sum: the merges added up.** The owner's idea is that a player's history can stand for an account: a sync between a player's own devices should cost nothing, and two players' records put together should cost a great deal. So each merge has a distance (`Merge::distance`): the changes only one side held, times how alike the two sides were in size.

```text
distance = (gained + held) × smaller of the two ÷ larger of the two
```

| The two histories | gained | held | distance |
|---|---|---|---|
| A new device takes a game | 900 | 1 | 1 |
| A device that only receives | 40 | 0 | 0 |
| One device was played on, the other looked at a card | 300 | 4 | 4 |
| Two records of a size that share nothing | 1000 | 1000 | 2000 |
| A small record put into a large one | 1000 | 50 | 52 |

The document keeps the merges added up under `sync_sum`: `{ merges, gained, held, distance }`, for a judgement that needs none of the detail. The sum is always worked out from the merges (`SyncSum::of`) and written down when they change, never added to: two devices that hold the same merges hold the same sum, whatever order they met in. Where two histories share nothing the ratio is that of their whole sizes; where they share much it is that of what each added since, which is why going back and forth between two devices stays cheap.

Nothing reads the sum yet and no player is shown it. To read it, open the Player Data page as `/player_data#history`: a third view there (`/api/player/history`, `src/routes/player.rs`) lists the merges and the sum, and draws nothing under any other address. The numbers are in the player's own data, so they are what an honest device reports and no proof of anything.

**Trying a formula on made-up histories.** `src/game/history_sim.rs` plays a dozen ways of using the site, normal and odd, with real documents and real take-overs, puts every take-over through each formula under trial, and prints what each adds up to. It is an ignored test, run when asked for: `cargo test --release --lib history_sim -- --ignored --nocapture` (about two minutes). A formula is one function in `FORMULAS`, a way of using the site one function in `PERSONAS`. It keeps an account of its own of every change each device has ever held, and holds the engine's count to it at every take-over. It is where the keeping of ids came from: counted by what each document held alone (`unkept` there), two records pooled cost a thirtieth of their size if one had first taken over an empty game. It also showed the owner's formula in bits to be flat (two histories of a size that share nothing come to 2 bits however large they are, and a player's own twenty syncs to more), and that no count tells one player on two devices at once from two players on one account.

**To check it:** `cargo test` plays the relay and the other device (`game::device_sync`), and `tests/devices/browser/sync.ts` moves a game between two browsers through a relay run locally, handing the invitation over each of the three ways. The QR code is held up to a pretend camera there, so the site's own reader reads it.

**A place in a room goes with the game.** A sender that is in a room sends its place with the game: the room's code and name, the player's id in it, and the room's document (`connection::Seat`). The receiver takes it up by returning to the room under that id, exactly as a page load does (`connection::game_taken`). The relay already gives a player's place to that player's newest connection, so it needed no change, and the opponent sees the player come back and nothing else: the two exchange what each lacks of the room's document, as after every return. A round of fists in progress goes with it, since the room's document holds it by player id.

- The receiver says whether it took the place up (`"seat": true` with the record). Only then does the sender forget the room, and it does not leave it: the player is still there. A device on an earlier copy of the site says nothing of the place, and the sender keeps it.
- The room the receiver was in, if any, was part of the game it had. It leaves that room when it takes the game, and keeps none of its timers. (Before this, a device in a room that took a game kept its room, and the room's timers replaced the taken game's at the room's next change.)
- If the receiver takes the game and the sender never hears, the relay closes the sender's connection to the room, because the player has come back elsewhere. The sender takes that as the word it missed, for thirty seconds after sending its place (`device_sync::seat_taken_up`), and says the other device has the game. At any other time it means another tab took the room, as before.
- A tab that does not hold the room (another tab of the same browser does) sends no place: it may not have the room as it is now.

## Affinity, loyalty and control

The owner's framework of November 2026, which the engine is being built to in steps. It replaces what the Player Document sprint shipped (Phases B and C below) and what the rules book says of affinity growing: the rules book is to be rewritten against the result.

**The stack.** A species has a tameability from 0 to 10. What its player brings to it is a stack of three parts, 10 at most, and the species is under the player's control when the stack comes to its tameability (equal is enough) and rogue when it does not:

| Part | Points | Whose | From |
|---|---|---|---|
| Affinity | 0 or 3 | The game's | The adaptation declared at the start of the game is the species' own. Flat: it does not grow from game to game |
| Card effects | 0 to 3 | The game's | Cards in play. The binder cannot see the table, so the player sets it, a point at a time, on the species' page |
| Loyalty | 0 to 4 | The player's record | The days the player has played that card on while it was under their control (`count_loyalty` in `src/routes/room.rs`: a rogue builds none), a point at each quarter of the days the card takes (`loyalty_days` in its file, or `control::LOYALTY_DAYS`). No page shows that number |

A tameability of 0 needs no taming. One above 10 can never be met, which is how a species that is always rogue is written until a card file can say ∞. Characters need no taming and have no tameability. What follows from the numbers is meant: a new player can bring 6 at most, so the last four points are the reward of history with a card, and a species outside the declared archetype can be brought 7 at most. Since 2026-12-06 loyalty grows only while the card is under its holder's control (`count_loyalty` in `src/routes/room.rs`), so that history is made only with a card the player already controls: a species above 6 cannot be brought under control from a fresh start. The owner was told so and kept the rule.

**The roll bonus.** A soul of the adaptation its player declared has +3 on every roll made for it in a fight, attacking or defending, Final Blows included (`control::roll_bonus`; any soul, a character as much as a species). In a room each player's declared archetype goes with what they lock in (`affinity` in `FistsSubmission` and `FinalBlowsSubmission`), and each screen works a card's bonus out from its own player's declaration, so the two always agree. The result adds the attacker's to the Attack Die Modifier, and shows a Defense Die Modifier beside it when the defender has one. What the opponent says they declared is only ever compared with their card's archetype and is never drawn. This is room protocol 4: an engine of protocol 3 gave its own player's affinity to whichever card attacked, at +1, so the two are kept apart.

**A Final Blow in a room.** By the rules a Final Blow is rolled as a KEAL means bout is, with the cards' own dice, between the two cards' core adaptations. So its result is drawn as a KEAL means result is (`render_final_blows_result` in `src/routes/room.rs`): each card with the die it rolls in its role (`die_for`), and an Attack Die Modifier of the core adaptations' matchup as the chart has it, 10 more if the motives interact, and the attacker's affinity (`typing::final_blow_modifier`; the line beneath says how it comes about). Until November 2026 a Final Blow was a D20 for each player and the core adaptations' matchup was doubled to count on that scale; both went with the rule. What the motives do is said in the rules' words (`type_matchup` in `src/typing.rs`): a Society attacker nullifies the defender's first win, a Support defender nullifies the attacker's, a Self defender may attempt a retreat after the dice fall. A first win nullified is not "best two of three": the other side still needs only one win. Habitat is not in the tool: by the rules it does not modify battle rolls (it shapes movement and storm damage).

**Where it is.** `src/game/control.rs` is the stack and the standing it gives, with each number a constant, since the owner means them to be settled by play. `damage::render_control` draws it on a species' page (the damage tracker's view): a bar of ten squares in the three parts' colours with a mark at the tameability, and the three parts beneath, card effects with its two buttons (`action=effects&by=1` or `-1` to `/api/game/damage`). The points from card effects are in the card's game state (`effects`), so New Game clears them with its damage and a game moved to another device takes them along.

**Copies of a card in play.** A player may have the same soul on the board twice. Each copy is kept as a card in play of its own (`src/game/copies.rs`): the first under the card's name, as a card always was, the others under the name and their number (`brox_the_defiant~2`). That written form is a card's key, and it travels wherever a card's name did, in a view's buttons and in what they post, so the damage tracker and the fists dialog work on a copy without knowing of copies: looking a card up reads the name out of the key, and the player's document keeps what is kept under the whole.

- Which copy a page shows is in its address, after the `#` (`/brox_the_defiant/#2`), and nowhere else. The views that show a copy are given it (`&copy={hash}`: the card panel, the fists dialog, the copies view), so turning to another copy is following a link and writes nothing to the player's document. An address that asks for a copy there is not shows the first.
- The copies view (`/api/card/copies`, `src/routes/copies.rs`) is fixed at the lower left of a card's page, above the room's status pill when that is shown. The toolbar places it (`_includes/toolbar.html`), so its tiles fade with the toolbar's when it idles and a first tap wakes them as it wakes the rest. One copy: a button that adds another. More: a tile that says which copy is shown and turns to the next, a button that takes the shown copy out of play (asked about first, since its damage goes with it), and the button that adds. Adding and taking out are posts, after which the engine asks the page for the address of the copy to show. Copies stay numbered from one with none missing: taking one out moves the later ones up.
- The rules allow a deck one of a character and two of a species (Card Copy Limits). The binder holds no player to that: a soul can be stolen or crafted in play, and a table may have its own rules. Once more copies are in play than that, the button that adds one is red and says "over limit" (`copies::over_limit`), and goes on adding, up to the nine the binder counts to.
- A round of fists is fought with the copy on the page. What is locked in names the card by its own name, as before, and the copy beside it (`copy`, not written for the first, so a round with one copy is byte for byte what it was and an engine that knows nothing of copies reads it as it always did). Damage from a lost round is marked on that copy.
- Loyalty and affinity are the card's, whichever copy it is. Card effects are the copy's own. Copies are the game's: New Game clears them, and a game moved to another device takes them along.

**A copy handed to the other player.** A soul can change sides in play: stolen, or tamed by the other player. In a room, with the opponent there, the copies view has a button that hands the copy shown to them, which is asked about first. The copy leaves the giver's cards as it is, damage and card effects with it (`copies::hand_out`), and comes into play among the opponent's (`copies::arrive`), marked a guest: its page says "From your opponent". Handed back, it is its owner's own again. The stack is worked out anew for whoever holds it, since affinity and loyalty are the holder's own.

- The room's document carries it (`src/game/handed.rs`): the giver writes `give:<id>` in the `handed` map with the copy as it is, and the taker writes `took:<id>` once it is among their cards. Each key has one writer, as with fists, so a copy is taken once, and one handed over while the opponent's page was changing is there for them when it has. This is room protocol 5: an engine of protocol 4 would never take a copy.
- A copy that arrives takes the place of the card's one copy if nothing has happened to that one, since a card that was only looked at is kept the same way as one in play and is far the likelier. Beside a copy that has been played with, it is a further copy.
- A copy nobody took comes back to its giver when nobody is left to take it: the giver leaves the room, or the opponent leaves it for good (`routes::room::reclaim_handed`). Until it is taken the giver's page says it is on its way.
- What arrives is the other player's to have written. It is fitted to the card (as many damage slots as the card has, no more card effects than they can give), names a card by its own name, and none of it is drawn as text.

**Built:** the stack on a species' page, the roll bonus in a room, copies, and handing a copy over. **Still to do:** the rules book's sections on affinity, loyalty and taming, which say what was true before this and are the owner's to approve.

## Completed Sprint: Player Document & GameState → Yrs Consolidation

> **Philosophy:** Kipukas is not meant to lock down the game after purchase. If Kipukas the company ceases to exist, gameplay experience should be unaffected. A player's progression data (affinity, loyalty, damage, decks) lives on *their* device in a conflict-free, exportable format. When a dedicated store account is available, backup/restore becomes a service — not a requirement.

**All 5 phases shipped.** The old serde_json `GameState` has been fully replaced by `PLAYER_DOC`, a persistent yrs CRDT document that owns all local player data. Legacy code, migration paths, and dead routes have been removed.

### PLAYER_DOC Structure (Final)

| Root key | yrs type | Contents |
|----------|----------|----------|
| `"cards"` | `YMap<key, YMap>` | `{ slots: YArray<bool>, wasted: bool, effects: f64 }` per card in play, keyed by the card's name, or by name and number for a further copy of it (`brox_the_defiant~2`); with `guest: true` on a copy the other player handed over: `effects` is the points card effects in play add towards controlling a species (see Affinity, loyalty and control) |
| `"alarms"` | `YArray<YMap>` | `{ id: String, remaining: i32, name: String, color_set: String, changed: f64 }` (`changed`: when it was last changed, ms) |
| `"retired"` | `YMap<timer id, f64>` | When each timer removed in the last day was removed (ms) |
| `"settings"` | `YMap` | `{ show_alarms: bool }` |
| `"affinity"` | `YMap<archetype, YMap>` | `{ level: i64, last_declared: String }`: the one archetype declared for this game. `level` is always 1 and nothing reads it: affinity is flat |
| `"loyalty"` | `YMap<slug, YMap>` | `{ days: YMap<date, true>, earlier: i64, total_plays: i64, last_played: String }`: the days the card was played on, each by its date; `earlier`, plays counted before the days were kept; the last two, all an entry once held, kept in step with the rest |
| `"merges"` | `YMap<id, YMap>` | `{ at: f64, by: String, gained: i64, held: i64, shared: i64, days_gained: i64, days_held: i64 }`: each state taken over from another device (`by: "device"`) or a backup (`"file"`), see Moving a game to another device |
| `"sync_sum"` | `YMap` | `{ merges: i64, gained: i64, held: i64, distance: i64 }`: the merges added up, written whenever they change |
| `"let_go"` | `YMap` | `{ ids: String }`: the ids of the history let go at take-overs, a state vector (base64), holding only what the document does not hold itself |

### Phase Summary

| Phase | What Shipped |
|-------|-------------|
| **A — Player Document Infrastructure** | `PLAYER_DOC` (yrs CRDT Doc) as sole authoritative store. (Saving and restoring it, and exporting and importing it unsigned, were routes; storage is now the engine's own doing, see Pattern 10, and a backup is always signed and sealed, see Phase D.) Old `GameState` serde struct and `kipukas_game_state` localStorage key fully removed. |
| **B — Affinity Tracking** | Declare archetypal affinity once per day via toolbar panel (`_includes/affinity_tool.html`). Level grows with each declaration. +1 roll bonus shown in fists combat result when attacker's `genetic_disposition` matches active affinity. Routes: `/api/player/affinity` GET/POST. The panel is an engine-owned view (Pattern 13). |
| **C — Loyalty Tracking** | Per-card play counter increments on fists combat submission (once per day per card). Loyalty badge on card pages. Species cards show tameability progress bar: `(loyalty + matching affinity) / tamability threshold`. `tamability` field added to all Species card YAML. |
| **D — Signed & Encrypted Export/Import** | Two layers, both the engine's (`game/crypto.rs`): the player's state is signed with HMAC-SHA256, and the signed state is sealed with AES-256-GCM under a key made from the passphrase by PBKDF2 (100,000 rounds of HMAC-SHA256). `.kipukas` file format, unchanged since the seal was the page's (Web Crypto, `kipukas-crypto.js`, now gone): a test holds a file made then. The Player Data page's backup section, an engine-owned view of `/api/player/backup` (Pattern 13). Restoring takes the backup's game and merges the record, as a sync does (Phase E). |
| **E — Cross-Device Sync** | First shipped as a merge of the whole PLAYER_DOC between two devices paired by a room code and a passphrase, kept live while paired. Rebuilt on 2026-11-20 as a one-way move of the game with a merge of the record: see Moving a game to another device. |

### Guiding Constraints (Retained)

- **Tests first.** Each phase included unit tests for new player_doc functions before wiring routes.
- **UI is separate from infrastructure.** Each phase added UI incrementally via self-contained `_includes/*.html` components (Pattern 11).
- **Single-player unaffected.** Affinity/loyalty tracking is purely local. Multiplayer features (ROOM_DOC, fists combat) remain independent. The only cross-cutting concern is the loyalty increment hook in fists submission.
