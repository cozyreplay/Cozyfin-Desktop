# CozyTheme

Cozyfin Desktop's own look for jellyfin-web: Apple TV and Netflix, but cozy.
Dark browns under warm lamplight, ivory text and buttons, copper accents, and
frosted glass for menus.

CozyTheme is intended for Jellyfin 12.4.

It is a single stylesheet with no scripts of its own, built into the app and off
by default. Its layout is based on two community themes,
[ElegantFin](https://github.com/lscambo13/ElegantFin) by lscambo13 and
[elegantfin-jf12](https://github.com/mihaif7/elegantfin-jf12) by mihaif7. Its
colours are its own.

## What is in this folder

| Path | What it is |
| --- | --- |
| `cozy-theme.css` | **The theme.** The app is built from this file |
| `README.md` | This file |

## Turning it on

Pick CozyTheme during first-run setup, or switch it on in Client Settings.

While it is on, no other custom CSS applies on this client. The server's is not
loaded, and the custom CSS fields in the display settings are locked. Your saved
CSS is kept and applies again once CozyTheme is off. Nothing on the server
changes.

## The clock

CozyTheme shows the time, such as `5:30 pm`, in a top corner. Client Settings
turns it off or moves it to the other side. It is hidden while a video plays.
`installClock` in `native-shim.js` writes the text.

## How it is based on ElegantFin and elegantfin-jf12

**ElegantFin** is a complete Jellyfin theme inspired by Jellyseerr. It restyles
nearly every page, and is where most of CozyTheme's layout and interaction ideas
come from. The version used is v26.09.05.

**elegantfin-jf12** is a companion sheet loaded on top of ElegantFin. Jellyfin 12
has a new "Modern" layout, built with MUI components, that ElegantFin does not
support. The companion makes it fit. CozyTheme uses it for the app bar, the
library toolbar and other Jellyfin 12 parts. The version used is v26.11.23.

CozyTheme does not import either one. Their ideas were adapted and rewritten into
one stylesheet for the desktop layout, so CozyTheme works without them, and new
versions of either do not change it.

### What came from where

| Part of CozyTheme | Based on |
| --- | --- |
| Library links as pills in the app bar | elegantfin-jf12 |
| Server name leading the bar, with a rule after it | elegantfin-jf12 |
| Library toolbar: second row, grouped buttons | elegantfin-jf12 |
| App bar that fades into the page | ElegantFin, fitted to Jellyfin 12 by elegantfin-jf12 |
| Number of cards per row for each window width | ElegantFin, with fewer and larger cards |
| Card hover: outline, picture zoom, passing sheen | ElegantFin |
| Play at a card's bottom left, menu at its bottom right | ElegantFin |
| Round cast pictures | ElegantFin |
| Centred item pages, with the logo as the title | ElegantFin |
| Episodes as a grid of pictures | ElegantFin |
| Boxed details and track choices on item pages | ElegantFin |
| Menus that fill the chosen entry | ElegantFin |
| Sign-in card, for typing a name and password | ElegantFin |
| Profiles as large round pictures, as on Netflix and Apple TV | CozyTheme's own |
| Seek bar below the player's buttons | ElegantFin |
| Lyrics and Live TV guide styling | ElegantFin |
| Colours, lamplight, glass, copper accents | CozyTheme's own, from before the overhaul |
| Titlebar colour and custom CSS lock | CozyTheme's own |

### What was changed or left out

- **Colours.** ElegantFin's blue-grey and indigo are replaced by CozyTheme's
  palette.
- **Fonts and icons.** ElegantFin loads Inter and Material Symbols from Google.
  CozyTheme fetches nothing and keeps jellyfin-web's own.
- **Light theme.** CozyTheme is always dark, whichever built-in theme is selected.
- **Phones and server plugins.** Their styles are left out.
- **TV mode.** It gets the colours but not the new desktop layout.

## The design

The colours and sizes are variables at the top of `cozy-theme.css`:

| Variable | Value | Used for |
| --- | --- | --- |
| `--cozy-bg` | `#14100e` | Page background |
| `--cozy-paper` | `#1f1916` | Sheets and boxed cards |
| `--cozy-raised` | `#2c2420` | Raised surfaces, empty card pictures |
| `--cozy-raised-hover` | `#3a302a` | Scrollbars, toasts |
| `--cozy-ivory` | `#f7efe6` | Text, main buttons, hover fill |
| `--cozy-copper` | `#d2946a` | Accents, progress, seek bar |
| `--cozy-ink` | `#1b1310` | Text on ivory or copper |
| `--cozy-glass`, `--cozy-blur` | translucent brown, 28px blur | Menus, dialogs, drawer, sign-in card |
| `--cozy-radius` | `.85em` | Corners of cards and panels |
| `--cozy-motion` | `.2s ease-out` | Most transitions; `0s` when reduced motion is on |
| `--cozy-titlebar` | `#14100e` | The app window's titlebar |

The same colours are also written into jellyfin-web's own `--jf-palette-*`
variables, so parts that CozyTheme does not style directly still match.

The file is divided by `/* ---- Name ---- */` comments, in this order: Page, App
bar, Side drawer, Cards, Lists, Clock, Buttons and fields, Menus and dialogs, Item
details, Sign in, Player controls, Music, Live TV guide, and the custom CSS lock.

## How the app applies it

1. `src/cozyfin_cef/src/app.rs` compiles `cozy-theme.css` into the app and puts it
   in place of `__COZY_THEME_CSS__` in `src/web/native-shim.js`.
2. When the setting is on, `installCozyTheme` in `native-shim.js` adds it to the
   page as an adopted stylesheet. Those come after all of the page's own sheets,
   so CozyTheme wins over equally specific rules.
3. `installCozyTheme` also stops the server's and the user's custom CSS from
   being applied.
4. `native-shim.js` reads `--cozy-titlebar` to colour the window's titlebar.

Related files elsewhere in the repository:

| What | Where |
| --- | --- |
| Behaviour the project owner chose | `dev/requirements/cozy-theme.md` |
| Copy of the colours, for the first-run setup card | `cozy` in `src/cozyfin_rust/src/shell/theme.rs` |
| The switch in Client Settings | `src/cozyfin_rust/src/shell/settings.rs` |
| The saved setting | `src/config/src/lib.rs` |

## Editing it

Change `cozy-theme.css`, then run `just build` from the repository root and
restart the app.

- **Keep video visible.** mpv draws behind the page, so never force a background
  on `html`, `body` or `.backgroundContainer` with `!important`.
- **No backticks, and no `$` directly before `{`.** The CSS is embedded in a
  JavaScript template literal. A test checks this.
- **No `@import`.** Adopted stylesheets ignore imports.
- **Keep `--cozy-titlebar`.** The app reads it.
- **Keep the custom CSS lock** at the end of the file.
- **Changing a colour?** Update its `--jf-palette-*` entries and the copy in
  `theme.rs` too.

## Credits and licence

- [ElegantFin](https://github.com/lscambo13/ElegantFin) by
  [lscambo13](https://github.com/lscambo13), GPL-2.0
- [elegantfin-jf12](https://github.com/mihaif7/elegantfin-jf12) by
  [mihaif7](https://github.com/mihaif7), GPL-2.0

CozyTheme adapts both, and is GPL-2.0 like them and like Cozyfin Desktop.
Keep the credit at the top of `cozy-theme.css`.
