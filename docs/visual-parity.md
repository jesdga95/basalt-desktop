# Desktop visual review

The ordered inventory and interaction checklists live in `tools/visual/screens.json`.
For a handoff, read this file and the worktree's `.parity/status.json` first. Open
`.parity/index.html` for the dashboard. Keep the ignored directory between sessions.
The inventory is versioned. Local decisions, captures and measurements stay in the worktree.

## Review one screen at a time

1. Continue the first area awaiting feedback or changes. Handle any feedback before advancing.
2. Map each saved reference scene to its screen in `scenes.json`. Load the corresponding
   state in `desktop/tests/support/scenes.rs`. Use the same fixture for interaction replay.
3. Match measured controls to the names in `anchors.json`. Use the desktop's shared
   controls and icon paths. Check dimensions in both sizes, artwork, typography, colors,
   active, hover and disabled states, focus, shortcuts, scrolling and failure paths.
4. Add event replay and assertions for state changes. A seeded screenshot only tests appearance.
   Check the paired images, overlay, differences, element table and icon crops. Investigate
   missing, extra and shifted elements even if the aggregate pixel difference is small.
5. Record migration progress separately from review. Use Migrated only when the checklist
   is covered. Share just that screen for review. Only enter a review decision after explicit
   user feedback. Changed evidence reopens review. Run the full set after shared UI changes.

## Shared controls

Use the button and icon helpers in `desktop/src/ui/shell.rs` and dialog components in
`desktop/src/ui/dialog.rs`. Use `DialogPrompt` for confirmations and small forms. Use
`action_dialog` for custom content with a fixed footer. Larger editors and pickers share
`dialog_frame` and `dialog_footer`. Keep errors above the actions. Check the Revoke
fixture for equal bottom and side insets. Keep callbacks in the calling view.
Git and configuration reviews share `diff_rows` and `diff_line`, with each view choosing its own scrolling and wrapping.

## Running locally

Use macOS with screen capture access, Swift, Python with Pillow and the native build prerequisites.
Use a saved comparison set in `.parity/reference/` or pass its directory with `--reference`.
It contains `fixture.json`, the original measurements and screenshots named
`<width>-<scene>-electron.json` and `<width>-<scene>-electron.png`. Keep the reference
set separate from the app and from new runs. The GPUI example uses fixture responses
without starting desktop services or pairing a machine.

From the workspace root run the following commands.

```sh
python3 -B tools/visual/capture.py --screen salty
python3 -B tools/visual/capture.py
python3 -B tools/visual/test_report.py
```

Each run writes a new capture directory. The screen filter limits native capture and updates
only that screen's results. Native layout probes use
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

Use `python3 -B tools/visual/report.py SCREEN --migration Partial --note "remaining work"`
to update progress. To record explicit feedback use the same command with
`--review Approved` or `--review "Changes requested"` in place of the migration option.
The renderer stores decisions against a fingerprint of the measured evidence.

Engine and Models share recorded states from `fixture.json`. Match the responsive
request columns, visible card descriptions, hardware, version controls and diagnostics.
Replay version choices relative to the list because the test font can wrap the text above
it. The screenshot checks use absolute positions. The version hexagon keeps the right
inset of the original Switch button. Check the whole row opens the same confirmation,
the progress track stays inside the card and the hexagon tooltip names the current step.
Only an installed copy with a verification record earns a VERIFIED chip.
Check import, settings, search, fit and
transfer controls independently from their rows. The fixtures cover both memory plans
and the older engine's unavailable fit preview. Test real fit results, downloads and
version changes separately on an isolated Manager before marking these flows complete.

The chat checks scroll a long Markdown reply to its final action row with Files both
open and closed. They compare the row, stack and composer bounds in real windows.
The window tests also resize the transcript, change sidebars and replay bursts of
patches, short tool preambles and terminal events without contacting a model.

For Engine, hover a long release note near the window edge and check that the tooltip
wraps. The hover-chart capture follows the running engine with idle samples. Check that
the speed returns to zero and the tooltip fits its timestamp, value and unit.
The log wheel test checks both axes, both vertical limits and scrolling outside the log. For Benchmarks, replay the confirmation and cancel controls at Electron’s
coordinates. The progress fixture pauses on the third measure. The card comparison
uses a fixed terrain seed only for screenshot comparisons. The native runner also
clicks Switch style and waits for the alternate artwork. Use a separate live run to
verify timings on hardware.
