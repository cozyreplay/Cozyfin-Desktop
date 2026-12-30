# Project Notes

Cozyfin Desktop is a Jellyfin desktop client based on
[Jellium Desktop](https://github.com/andrewrabert/jellium-desktop). The About
panel, `--help`, the README and the Linux app listing say so; keep that
attribution.

The client and CozyTheme are intended for Jellyfin 12.4; both READMEs say so.

## Build / Run
All app code is Rust; the cargo workspace lives in `src/` and produces the `cozyfin-desktop` binary. Everything is driven through `just` — recipes are OS-gated via `[macos]`/`[linux]`/`[windows]` attributes, so the same command works everywhere:
```
just deps      # one-time: CEF download, submodules (macOS and Windows only), macOS brew packages
just build     # build + stage a runnable tree in build/ (+ .app bundle on macOS)
just test      # run the workspace test suite (depends on build)
just run       # run with debug logging → logs to build/run.log
just install-desktop # [linux] launcher entry + icon for this checkout's build
just test-js   # JS unit tests (node; not part of `just test`)
just clean     # remove build/ and dist/, cargo clean
just fmt        # format the workspace (cargo fmt)
just fmt-check  # check formatting without writing
just clippy     # clippy with -D warnings + unwrap/expect/panic denies
just lint       # fmt-check + clippy
just strict-lint # lint + clippy pedantic/nursery
just appimage build # [linux] build AppImage
just flatpak build  # [linux] build Flatpak bundle
just dmg            # [macos] build Apple Disk Image (.dmg)
```
Platform-specific entry points live in `dev/linux/`, `dev/macos/`, `dev/windows/`, imported by the top-level justfile.

Without `just`, run what its recipes run: `cargo xtask fetch-cef`,
`cargo xtask build`, then `cargo test`, `cargo fmt` and `cargo clippy` with
`--manifest-path src/Cargo.toml` (flags are in the `justfile`). The built binary
is `build/cozyfin-desktop`.

## Before Committing
Run `just fmt` and `just lint` before every commit; both must pass clean (lint runs `fmt-check` + `clippy`, and CI rejects unformatted or lint-failing code).

## Constants
Every timing, interval or threshold derives from a value the system reports or
from a value a requirements note records. A plan that is silent on a value the
work needs is a blocker back to planning: stop and ask. Inventing the value and
writing a justification for it is the failure mode, not the mitigation.

## Legacy Patterns
The codebase contains the seven patterns below. Each is debt, not precedent:
its presence in surrounding code does not make another instance acceptable. A
change that adds or extends one is a regression at any scope — a one-line fix
counts the same as a new crate.

1. **Globals in place of ownership.** Callbacks and singletons live in `static` /
   `OnceLock<Mutex<Option<..>>>` slots and `AtomicPtr<()>` function pointers
   (`exec_js`, `idle_inhibit_sink`, `lifecycle`). No signature shows who owns or calls them. The
   sound form is a constructed value with one owner, passed through signatures.
2. **The `Platform` god trait.** One leaked `&'static dyn Platform` carries
   dozens of methods and is reached through `unsafe fn get()` under a prose
   safety contract; lease/access types re-create lifetime tracking by hand.
   Every added method or `get()` / `try_get()` call site deepens it. The sound
   form is a narrow trait, injected into the code that needs it.
3. **Side effects and upward dependencies in core crates.** `playback` depends on
   `mpv` and `platform_abi`; `input` depends on `playback`; `macos` depends on `cozyfin_cef`. The
   sound form is core logic that takes inputs and returns events/actions, with
   the effect performed by the caller that owns mpv, CEF or the platform. A
   crate dependency pointing from core toward an adapter is this pattern.
4. **Flat structs and bool sets where an enum belongs.** `PlaybackEvent` carries
   `kind` plus fields that are meaningless for most kinds;
   `PlaybackStateMachine` encodes its state as independent bools. Illegal
   combinations compile. The sound form is one enum variant per case with
   exactly its payload. A field valid only for some values of another field is
   this pattern.
5. **C-shaped APIs between Rust crates.** `pub unsafe fn cozyfin_mpv_*` take
   `*const c_char`; domain types hold `c_int`; free functions carry a C-style
   `cozyfin_` prefix; modules set `#![allow(non_snake_case)]`. The sound form keeps
   raw pointers and C integer types inside the binding that crosses the C ABI;
   what a Rust caller sees is safe, typed and idiomatically named.
6. **Ceremony over structure.** Concerns each get their own crate, error type or
   lifecycle phase struct; errors nest in generic wrappers; `clippy.toml` bans
   methods one by one where a wrapper type would do; files run to thousands of
   lines. A new crate, error type or wrapper is warranted only when no existing
   one can carry the case, and an oversized file that grows is this pattern.
7. **Many concurrency mechanisms.** The condvar `mailbox` and raw
   wake fds coexist with tokio; `std::mpsc`, crossbeam and calloop are the same
   pattern if reintroduced. The sound form is
   tokio alone (see Concurrency); a further use of any of the others, or a new
   mechanism, is this pattern.

## Concurrency
tokio is the concurrency mechanism: its runtimes, tasks, channels and timers
carry all same-thread and cross-thread work, asynchronously and without
blocking.

Publish/subscribe is built from two tokio channels. State — a value where only
the latest matters, such as the playback snapshot — travels on `watch`.
Discrete events, each of which must arrive exactly once, travel on one
unbounded `mpsc` per subscriber. `broadcast` is not used: it drops events for
a slow subscriber and its capacity is a constant no requirements note records.

Where work runs follows three rules:

1. **Shared by default.** One multi-thread runtime runs every task that has no
   reason to run elsewhere.
2. **An own thread only for a reason.** A component has a private
   current-thread runtime only when it is thread-affine — its objects cannot
   move between threads — or when it blocks.
3. **Blocking never reaches the shared runtime.** A thread that blocks (a GPU
   present, a synchronous FFI call) owns that one resource and nothing else, and
   exchanges messages with the rest of the program over tokio channels.

Components talk through channels in every case, so which runtime a component
runs on is a local property of its spawn site.

A function that waits is `async`, and its callers await it, up to the task
that runs them. `block_on`, `blocking_recv` and `blocking_send` appear in two
places only:

1. The entry of a thread that runs its work on a runtime — one call, for the
   life of the thread. The process's main thread is one such thread.
2. The interop edge of a message loop the project does not choose, where that
   loop's own thread hands a message to tokio or takes one from it.

A blocking wait anywhere else is the legacy form. It holds a thread in order to
wait, and it panics when reached from inside a task, so the code that calls it
cannot itself become a task.

Message loops the project does not choose — CEF, Win32, AppKit, mpv's event
queue — keep running as they are. Each has an interop layer that carries
messages between that loop and tokio; code on either side of the layer sees
only its own mechanism. A blocking thread under rule 3 is the same shape.

tokio is the only crate for this in code the project owns. The Wayland and X11
loops are the project's own: each keeps its own thread and runs there as tokio
tasks on a private current-thread runtime, and calloop is legacy. Other
executors, such as `pollster`, are legacy likewise.

## Naming and Branding
- The project's own names are `cozyfin` (`cozyfin_` / `cozyfin-` / `Cozyfin`);
  the app ID is `io.github.cozyreplay.CozyfinDesktop`; settings, cache and logs
  use `cozyfin-desktop` directories; environment variables are
  `COZYFIN_DESKTOP_*`.
- "Jellyfin" names the server and jellyfin-web, including `src/jellyfin`
  (`cozyfin-jellyfin`). Do not rename those. The `jmp*` JS names are inherited
  from Jellyfin Media Player.
- Upstream references stay: the mpv submodule branch `jellium-desktop`, the
  commit link in `src/linux_util/src/mesa.rs`, the wiki link in the bug report
  template, and `LICENSE`.
- Artwork sources are in `media/`. The shipped assets derived from them are
  `resources/linux/*.svg`, `resources/win/cozyfin.ico`,
  `resources/macos/AppIcon.icns`, `src/cozyfin_rust/src/shell/assets/logo.png`
  and `src/cozyfin_cef/src/brand_{logo,icon}.b64`. No script regenerates them:
  change the artwork and the derived files together.
- On Linux the taskbar and titlebar icon come from the installed `.desktop`
  file matching the app ID, not from the binary.

## Requirements Notes
`dev/requirements/` records the values and behaviour the project owner chose
(see Constants). Tests also cite
`the-display-scale-every-consumer-overrules.md`, which is not in the repository.

## Client Features
- **Settings** live in `src/config`; the native panel is
  `src/cozyfin_rust/src/shell/settings.rs`; the page receives them as
  `_savedSettings` (`cli_json`) in `src/web/native-shim.js`, at page load. A new
  setting touches the file schema, `CliSettings`, the panel, its control-order
  test and the JSON contract test.
- **First-run setup** (`src/cozyfin_rust/src/shell/setup.rs`): asks for the look
  and the client's own settings before the connect screen. It is pending when
  there is no settings file, and `firstRunSetupPending` keeps it so until a look
  is chosen; a file without that key never asks. The page gets its settings when
  its browser is created, so `web_overlay.rs` holds the browser back until then.
  The web surface is up all the same: X11 takes the app's pointer input on it.
  Each look has its own toggles, saved only when that look is chosen. Hardware
  decoding is given to mpv at boot, so it alone waits for the next start. The
  card's colours are `cozy` in `theme.rs`, a copy of those in `cozy-theme.css`.
  To see the setup again, start with an empty `--config-dir`.
- **Click to play** (on by default): `native-shim.js` takes clicks anywhere on an
  episode card or row and calls `window._playbackManager.play`; an info button
  or jellyfin-web's own opens details. Desktop list rows carry no `itemAction`
  class, so jellyfin-web's shortcuts cannot be relied on for this.
- **Player controls** (`input-plugin.js`): `N` next episode, `S` cycle
  subtitles, wheel volume. jellyfin-web already binds seek, volume, mute and
  Shift+N/P; do not bind those twice.
- **Cancelling a load** (`load-canceller.js`): Escape, Backspace, a click or
  leaving the page calls off a video before its first frame. It follows one load
  through jellyfin-web's `playbackManager` by the moments it reads
  `options.fullscreen`; a jellyfin-web change there leaves late answers able to
  start a cancelled video. Cancelled steps are left pending, never rejected: a
  rejection shows an error or retries as a transcode.
- **Passwordless sign-in** (`passwordless-login.js`, on by default): servers from 12.0 on report
  every profile as having a password, so a click on a profile tries an empty one
  and then repeats the click for jellyfin-web to sign in or show its form. A
  refusal counts towards the server's lockout limit; refused names are kept in
  `localStorage` and not tried again.
- **Tracks per show** (`mpv-video-player.js`, `input-plugin.js`, on by default): remembered in
  the page's `localStorage`, which is in the cache directory. Not applied to
  transcodes.
- **CozyTheme** (off by default): styles in `CozyTheme/cozy-theme.css`, adopted by
  `installCozyTheme` in `native-shim.js`, which also keeps custom CSS out:
  jellyfin-web renders the server's and the user's as `<style>` children of
  `#reactRoot` (`#cssBranding` up to 10.10). A jellyfin-web change there
  silently ends that. The theme must leave the page transparent during video.
  Its clock (`installClock` in `native-shim.js`, on by default, top right or
  left) is the one script that goes with it. It is hidden during video, and the
  theme pads the top bar to keep buttons clear of it.
  The sign-in page's round profiles are CSS over jellyfin-web's `#loginPage`,
  `#divUsers` and `.visualLoginForm`; a change to those there silently undoes
  them. The name-and-password form keeps its card.
  The app's own connect screen follows the setting too (`connect.rs`): copper
  spinner, buttons and field focus, using `cozy` from `theme.rs`.
- **Preloading**: `native-shim.js` widens jellyfin-web's lazy-loader
  `IntersectionObserver`, recognised by its `'50%'` margin; a jellyfin-web
  change there silently disables it.
- **Branding in jellyfin-web**: CSS in `native-shim.js` replaces the server's
  stock logos. It is adopted as the script runs: the splash logo is in the
  page's HTML and paints before `DOMContentLoaded`.
- **Connection timeout** (`connection.rs`, 30s by default, at most 60): an
  attempt still on the logo and spinner then shows the failure view. This
  covers the saved server and typed addresses, and is set under Advanced in the
  client settings. It ends with the first presented page; what jellyfin-web does
  after that is its own.
- **Updates** (`src/cozyfin_rust/src/update`, automatic by default): the app reads
  `latest.json` from the newest GitHub release, never the GitHub API. An
  AppImage is replaced in place; on Windows and macOS the update waits in
  `.cozyfin-update` beside the app and the next start swaps it in. Flatpaks and
  source builds only open the release page. `cargo xtask manifest` writes the
  file and `release.yml` attaches it to a draft; `src/xtask/testdata/latest.json`
  holds both sides to one format. The names in `SYSTEMS` must match those the
  build scripts give the downloads. To try it out, build with
  `COZYFIN_UPDATE_MANIFEST_URL` set to a local server.
  `latest.json.sig` is an Ed25519 signature by the owner's key, made with
  `cargo xtask sign` on their computer. Never move signing into a workflow or
  the key to GitHub: it guards against someone who has the account. Replacing
  `signing-key.pub` cuts off every installed app.
- **Window**: size, maximized and fullscreen are restored. Position is not
  available on Wayland.

## Checking the Web UI
`cargo test` does not load jellyfin-web. To check injected JS against a real
page, start the app with `--remote-debug-port <port>` and evaluate over the
Chrome DevTools protocol. It drives the signed-in account: replace
`window._playbackManager` with a recorder before clicking, so nothing plays or
changes watch history.

To leave the user's account alone, start with a throwaway `--config-dir` and
`--cache-dir` whose `settings.json` sets `serverUrl` to
`https://demo.jellyfin.org/stable`. Its `demo` user has no password, and it ran
12.4.0 on 2026-12-29.

## Architecture
- **CEF** (Chromium Embedded Framework) — hosts jellyfin-web as an embedded browser; handles JS-to-Rust IPC for player control commands and renders the UI as an overlay texture above the video layer. Multi-process: browser process (main app, owns CefBrowser), renderer process (V8/Blink), GPU process. IPC via `CefProcessMessage`. Bindings via `cef-dll-sys`; project glue lives in `src/cozyfin_cef`. Injected page scripts are in `src/web`.
- **mpv** (fork in `third_party/mpv`, macOS and Windows only) — video playback; the desktop client injects native shims to override browser media playback. mpv owns its own window + GPU; libmpv is used only for the control plane (properties/commands/events).
- Wayland subsurface for video layer (Linux). Platform crates: `src/macos`, `src/windows`, plus Wayland/X11 paths under `src/`.

## mpv Integration
- **Never call sync mpv API (`mpv_get_property`, etc.) from event callbacks** - causes deadlock during video init. Use property observation or async variants instead.

## mpv Event Flow
mpv is the authoritative source of playback state. All state (position, speed, pause, seeking, etc.) flows from mpv property observations outward to the JS UI and OS media sessions. The JS UI and MPRIS/macOS media sessions are consumers — they never determine playback state, they only reflect what mpv reports. This means things like rate changes, seek completion, and position updates come from mpv, not from JS round-trips or manual bookkeeping.
