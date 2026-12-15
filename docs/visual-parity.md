# Desktop visual review

The ordered inventory and interaction checklists live in `app/test/parity/screens.json`.
For a handoff, read this file and the worktree's `.parity/status.json` first. Open
`.parity/index.html` for the dashboard. Keep the ignored directory between sessions.
The inventory is versioned. Local decisions, captures and measurements stay in the worktree.

## Review one screen at a time

1. Continue the first area awaiting feedback or changes. Handle any feedback before advancing.
2. Add named states to `scenes.json`, real Electron events to `electron.cjs`, shared responses
   to `fixture.cjs` and matching native states to `app/native/tests/support/scenes.rs`.
   Mark one-sided captures with a third entry of `reference-only`.
3. Match native controls to DOM selectors in `anchors.json`. Use the desktop's shared
   controls and icon paths. Check dimensions in both sizes, artwork, typography, colors,
   active, hover and disabled states, focus, shortcuts, scrolling and failure paths.
4. Add event replay and assertions for state changes. A seeded screenshot only tests appearance.
   Check the paired images, overlay, differences, element table and icon crops. Investigate
   missing, extra and shifted elements even if the aggregate pixel difference is small.
5. Record migration progress separately from review. Use Migrated only when the checklist
   is covered. Share just that screen for review. Only enter a review decision after explicit
   user feedback. Changed evidence reopens review. Run the full set after shared UI changes.

## Shared controls

Use the button and icon helpers in `app/native/src/shell.rs`. The compact primary and
secondary faces in `compact_button` serve both Markdown suggestions and dialog actions.
Keep layout and callbacks in the calling view. Put changes to a shared control’s shape,
type, colors and interaction states in its helper. Git and configuration reviews share
`diff_rows` and `diff_line`, with each view choosing its own scrolling and wrapping.

## Running locally

Use macOS with screen capture access, Swift, Python with Pillow and the native build prerequisites.
The reference is a separate built Electron checkout. Pass its app directory with
`--reference` if it is not the sibling checkout. The runner uses an isolated profile,
fixture responses and the GPUI example without desktop services. It never pairs a machine.
Electron is only required by the comparison runner.

From the app directory run the following commands.

```sh
npm run test:parity -- --screen salty
npm run test:parity
python3 -B test/parity/test_report.py
```

Each run writes a new capture directory. The screen filter limits native capture and updates
only that screen's results. Electron still drives the full sequence. Native layout probes use
the real window. Interaction tests replay recorded input in GPUI's test window. Compare
text geometry using the real window because the test font system uses different metrics.
The dashboard reports pixels whose largest channel difference exceeds 12 out of 255.
Salty checks require exact panel and composer geometry, up to one logical pixel of text
rounding and no blank reference icon positions. Neither the pixel metric nor these checks
establishes full parity.

The dashboard keeps the original captures and shows a separate target for deliberate
changes. Both round send controls are 32 px and keep their original centers. The Servers
menu aligns with the server button inside the sidebar. Layout deltas use those targets. Icon
and hover samples follow the controls. The pixel comparison still uses the original
images. The Thinking picker uses the model's advertised efforts in order. Check the
model default, a hidden picker for a null default, and the single switch for older engines. Check the underlined Answer now action while the main chat is thinking.

The Salty reference replays a documentation search, a read and two thoughts. Check the
closed summary, expanded rows, thought and result separately. Label checks compare the
painted text ends so a clipped target cannot pass on row geometry alone. The chat checks
cover the title bar, folder selection, composer growth and both permissions choices.
The interaction replay also checks closing a menu by clicking its trigger again.

Salty’s config suggestion buttons use Electron as the reference, including hover. Compare
control fills in sRGB using the screenshot profiles. The native config review intentionally
shows one inline diff. Edit config returns to the draft. The Salty run saves separate GPUI
captures for `review-config`, `invalid-config` and `long-config` and checks that the footer
stays visible and invalid changes cannot be saved.

The sidebar replay uses the measured chat, dots, menu, dialog, navigation and server
coordinates at both widths. The fixture delivers mouse movement to its own AppKit view.
Hover checks sample both images inside the same control with a tolerance of two channel
levels. Compare the active page, compact width, long titles and server statuses separately.
The frameless reference lacks native traffic lights. Test macOS full screen separately.

Files and Git checks cover the tree, source and image views, HTML, project status,
branch and action menus, and history. Image captures wait for painted content.
Native replays exercise the asynchronous image path and stop destructive Git actions
at a confirmation or an isolated request. Files deliberately uses Salty’s “Copied.”
toast even though the Electron file viewer copies silently.

Use `python3 -B test/parity/report.py SCREEN --migration Partial --note "remaining work"`
to update progress. To record explicit feedback use the same command with
`--review Approved` or `--review "Changes requested"` in place of the migration option.
The renderer stores decisions against a fingerprint of the measured evidence.

Engine and Models share recorded states from `server-pages.cjs`. Match the responsive
request columns, visible card descriptions, hardware, version controls and diagnostics.
Replay version choices relative to the list because the test font can wrap the text above
it. The screenshot checks use absolute positions. Check import, settings, search, fit and
transfer controls independently from their rows. The fixtures cover both memory plans
and the older engine's unavailable fit preview. Test real fit results, downloads and
version changes separately on an isolated Manager before marking these flows complete.

The chat checks scroll a long Markdown reply to its final action row with Files both
open and closed. They compare the row, stack and composer bounds in real windows.
The window tests also resize the transcript, change sidebars and replay bursts of
patches, short tool preambles and terminal events without contacting a model.

For Engine, hover a long release note near the window edge and check that the tooltip
wraps. The log wheel test checks both axes, both vertical limits and scrolling outside
the log. For Benchmarks, replay the confirmation and cancel controls at Electron’s
coordinates. The progress fixture pauses on the third measure. The card comparison
uses a fixed terrain seed only in the two capture runners. The native runner also
clicks Switch style and waits for the alternate artwork. Use a separate live run to
verify timings on hardware.
