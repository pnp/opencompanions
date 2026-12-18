# Native settings menu template

The Windows Files, People and Calendar app menus use one native settings
renderer. Files is the accepted visual reference. Apply further changes through
a scoped spec and PR.

## App composition

`src/ffi/settings_definition.rs` defines each app's heading, control roles,
section boundaries and optional supporting text. `src/ffi/settings.rs` measures,
places and runs those controls. App adapters supply labels, availability,
confirmed state and action handlers.

Calendar retains its Outlook calendar, New event, Go to today, People cache,
taskbar pin and Quit actions. People retains its Outlook People, People cache,
taskbar pin and Quit actions. Neither menu contains Work IQ controls, its notice,
its Learn link or its cache action. Files retains those Files-only controls.

Calendar and People settings buttons own their pending popup in
`src/ffi/settings_menu.rs`. The shell restores app state before it enters the
native dialog loop. Painting and completion callbacks must not run while a
menu handler holds a mutable app borrow. Files uses its existing deferred
popup queue for the same boundary.

Nested cache, row-context and filter menus are separate from these app menus.

## Header entry point

Use the ellipsis for each app menu. These menus contain app actions and Quit,
not only settings. Use "More options" for the accessible name and native tooltip.
Keep the 28-DIP button beside the account picture, with the same header spacing
and native Tab navigation. `src/ffi/settings_menu.rs` owns each button and its
tooltip. Keep app-specific action dispatch and deferred popup queues unchanged.

## Typography and placement

Use the shared native font family and owned GDI font guard. Follow the existing
app type scale:

| Role | Size in DIPs | Weight |
| --- | ---: | ---: |
| Window heading | 16 | 600, semibold |
| Primary app actions, checkbox and radio labels | 14 | 400, regular |
| Supporting notice, help link and maintenance actions | 12 | 400, regular |

Use a 360-DIP preferred width for menus with supporting paragraphs. Fit other
menus to their measured heading and controls, with the same width limit.
Use 16-DIP outer padding. Bound the window to the monitor work area. Resolve
scrollbar visibility before measuring the final frame width.
Use 12-DIP section gaps and 4-DIP gaps between related rows.
Measure each label with its selected font at the target DPI. Grow rows when
text wraps. Do not truncate a notice to fit a fixed height.

Align the heading, option controls and action buttons to one outer column.
Align supporting text and its help link with the checkbox label. Derive this
inset from the native check-glyph width plus a 4-DIP gap. Give related primary
and maintenance actions one measured command-column width. Keep Quit in a
separate group.
Show a scrollbar only when the work area cannot contain the complete content.

## Interaction and accessibility

Use native controls and system colors. Keep supporting text readable; smaller
text must not mean disabled or low-contrast text. Give controls useful names.
Keep native keyboard navigation, visible focus, Escape and outside-click
behavior. Destroy child windows before releasing their fonts.

A checkbox represents a setting or confirmed state. An action button performs
an action. A help link opens documentation in the default browser. Report
launch errors. Do not use a message box as a substitute for documentation.

Show availability, charge and access notices beside the feature they explain.
Do not hide required information behind the help link. Opening a menu or
changing a local opt-in must not submit a Work IQ question or verify access.

Taskbar pinning, background residency and Keep open are different concepts.
Show only Windows-confirmed pin state. Preserve each app's published lifecycle
contract; do not infer a new lifecycle policy from this visual template.

## Reuse and evidence

Reuse `src/ffi/settings.rs`, its app definitions, the shared native control
helpers and the font ownership boundary in `src/ffi/chrome_font.rs`.
Keep app-specific actions and persistence in the app adapter. Do not copy the
renderer into each app or add a UI framework.

Cover native type hierarchy, alignment, wrapping, keyboard behavior and
overflow at 96, 144 and 192 DPI. Use synthetic data for captured evidence.
Report physical-input, screen-reader, high-contrast and platform checks that
were not run. Measure complete executable sizes and preserve the size gates.

Set `OPENCOMPANION_RENDER_DIR` to an output directory when running the native
settings rendering tests to capture their synthetic controls. Inspect those
captures as well as the geometry assertions. This does not update goldens.
