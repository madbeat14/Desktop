# Mouse Chording Feature Specification

> **Document Scope:** This specification defines **what** the Mouse Chording feature must achieve from a user, product, and maintainability perspective. It intentionally avoids prescribing technical implementation mechanisms or specific internal approaches.

---

## 1. Purpose & Overview

Add a **100% local Middle-Click Chording & Macro** feature to OpenMouse Desktop for Windows.

Many mice—such as the **Teevolution Terra Pro**—do not support multi-button hardware chording in on-board memory. The goal of this feature is to let the **Middle Click (scroll wheel press)** act as a holdable modifier button: while keeping the wheel pressed down, clicking other mouse buttons triggers configurable productivity or media shortcuts without sacrificing native scrolling, normal middle-click behavior, or button reliability.

---

## 2. Chord Combinations & Default Actions

When **Middle Click** is physically held down, pressing another mouse button triggers a configured action instead of that button's usual standalone behavior:

| Chord Input (`Hold Middle Click` + ...) | Default Action | Standalone Behavior (When Middle Click Is Released) |
| :--- | :--- | :--- |
| **Right Click** | Close Tab / Window (`Ctrl + W`) | Normal Right Click (context menu) |
| **Button 4** *(Bottom Thumb / Back)* | Volume Down | Normal Button 4 behavior (e.g., Page Down / `AvPág` / Browser Back) |
| **Button 5** *(Top Thumb / Forward)* | Volume Up | Normal Button 5 behavior (e.g., Page Up / `RePág` / Browser Forward) |
| **Left Click** *(Optional 4th combo)* | Disabled *(by default)* | Normal Left Click (select, drag, click) |

### Configurable Action Choices
Each combination must be freely assignable (or disabled) by the user, supporting actions such as:
- Close Tab (`Ctrl + W`)
- Volume Down
- Volume Up
- Mute Volume
- Previous Tab (`Ctrl + Shift + Tab`)
- Next Tab (`Ctrl + Tab`)
- Reopen Closed Tab (`Ctrl + Shift + T`)
- Media Play / Pause
- Copy (`Ctrl + C`) / Paste (`Ctrl + V`)
- Disabled (no chord action; pass normal click through)

---

## 3. Core Behavioral Requirements & Edge Cases

These rules define the exact observable experience required during everyday use:

### 3.1 Uninterrupted Wheel Scrolling
- Rolling the scroll wheel up or down must remain 100% smooth, native, and responsive at all times.
- Listening for chord inputs must **never** delay, block, or stutter normal scrolling—whether scrolling alone or scrolling while holding Middle Click.

### 3.2 Native Middle Click & Hold-to-Autoscroll Preservation
- **Quick Middle Click (No Chord):** Tapping Middle Click alone must retain standard middle-click behavior (e.g., opening links in new background tabs, closing browser tabs when clicking tab headers).
- **Hold Middle Click (No Chord):** Pressing and maintaining the wheel alone must immediately allow normal scroll-hold / autoscroll behavior so you can pan pages as expected.
- **Autoscroll Interruption on Chord:** Once Middle Click is being maintained (with autoscroll active), clicking a configured chord button must cleanly dismiss/exit autoscroll and run the macro without leaving autoscroll active afterward.

### 3.3 Suppression of the Secondary Button's Normal Action
- While Middle Click is held and a chord button is pressed:
  - Only the configured chord action should execute.
  - The secondary button's normal action must **not** leak through (e.g., clicking Right Click must not open a context menu; clicking Button 4/5 must not scroll/jump with `AvPág` / `RePág` or navigate browser history).

### 3.4 Repeated Multi-Tap Within a Single Hold
- As long as the user physically keeps Middle Click pressed down, every tap of a chord button must continue to register the chord macro.
- **Critical Expectation:** For example, holding Middle Click and pressing Button 4 (or Button 5) five times in a row must lower (or raise) the volume five separate times. Dismissing autoscroll on the first tap must **never** make the system treat Middle Click as released while the user is still physically holding the wheel down—and subsequent taps must **not** fall back to `AvPág` / `RePág`.
- The same applies to closing multiple tabs with repeated Right Clicks during a single Middle Click hold.

### 3.5 Immediate Recovery Upon Release
- The moment the user physically releases Middle Click, the chord layer disengages immediately, and all buttons (`Right`, `Left`, `Button 4`, `Button 5`) immediately resume their ordinary standalone behavior.

### 3.6 Zero Locked or Stuck Mouse Buttons
- No mouse button (`Left Click`, `Right Click`, `Middle Click`, or side buttons) may ever remain stuck in a pressed, dragging, or unresponsive state—regardless of:
  - How fast buttons are pressed or released.
  - Releasing Middle Click before releasing the secondary button (or vice versa).
  - Switching window focus or closing the active tab/window (e.g., via `Ctrl + W`) mid-chord.
- Normal Left Click dragging and selecting must never be locked when Left Click chording is disabled (or after executing other chords).

---

## 4. Hardware & Application Compatibility

- **Side Button Key-Mapping Support:** Must work reliably not only for mice whose side buttons report as standard mouse buttons (Mouse Button 4 / Mouse Button 5), but also for mice (such as the **Teevolution Terra Pro**) whose side buttons emit keyboard/navigation signals like `Page Down` (`AvPág`), `Page Up` (`RePág`), `Browser Back`, or `Browser Forward`.
- **High Polling Rate Support:** Must introduce no perceptible cursor lag or input delay on high-polling-rate gaming mice.
- **Target Applications:** Configured shortcuts (such as `Ctrl + W` and media/volume controls) must register reliably across Windows desktop shells, Chromium/Electron browsers, file explorers, and standard desktop apps.

---

## 5. Configuration, UI & Local-Only Operation

- **100% Local & Offline:** All chording behavior and user preferences operate completely locally on the machine with no cloud services or external network dependencies.
- **Integrated In-App Settings UI:** Configuration must be built cleanly into the OpenMouse Desktop Settings UI with clear controls to:
  - Enable or disable the entire chording feature globally.
  - Inspect and change the mapped action for each chord combination.
- **Rich UX, Minimal Code Footprint:** The in-app configuration experience should feel complete and native to OpenMouse (not stripped down), while keeping the integration footprint minimal in upstream OpenMouse code.
- **Instant Effect & Persistence:** Any change made in the Settings UI must take effect immediately without requiring an app restart and persist automatically across sessions.

---

## 6. Maintainability Constraint (Minimal Upstream Conflicts)

- **Future-Update Safety:** Any additions or integration points within the `openmouse-desktop` repository should be structured cleanly and isolated as much as possible from core upstream files, so future commits, updates, or version pulls from upstream OpenMouse cause zero or minimal merge conflicts.

---

## 7. Future / Extensibility Goals (Stretch Targets)

Once the core feature set above is rock solid, future iterations may expand capabilities to achieve:
- **Custom Keybinding / Macro Recorder:** Allow binding arbitrary user-defined key combinations beyond preset actions.
- **Optional Hold-to-Repeat:** Holding Button 4 or Button 5 down during a Middle-Click hold continuously steps volume smoothly at a steady rate instead of requiring individual taps.
- **Wheel-Roll Chords:** Optional bindings for rolling the scroll wheel up/down while holding Middle Click (e.g., wheel tilt/roll volume or tab switching).
- **Per-Application / Per-Game Profiles:** Trigger different chord mappings automatically depending on the active foreground application or game.
