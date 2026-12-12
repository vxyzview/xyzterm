# Setup flow redesign: Quiet Expressive

## Intent

The first-run flow (terms → permissions → install → success) and its loading/error
states are functionally complete but visually loud: ambient circles, a morphing step
rail, tonal cards, and ad-hoc layouts for each state. The goal is a calmer, more
confident flow that keeps the Material 3 Expressive personality (springy motion, soft
shapes, tonal color) but spends it in one place per screen.

## Goals

- One idea per screen, one primary action per screen, anchored at the bottom.
- A single shared visual language for every state, including failures and loading.
- Minimal chrome: hairline step progress, one soft backdrop shape, few cards.
- Preserve all existing behavior, gating, and accessibility semantics.

## Non-goals

- No changes to install logic, permission logic, or navigation decisions.
- No new themes or typography systems.
- No changes outside the setup/setup-complete/install-state surfaces.

## Constraints

- `SetupShell(step = ...)` is used from `Terminal.kt` in several state branches; keep a
  compatible entry point or update every call site.
- Translations: only `values/strings.xml` (English) is edited. Other locales fall back.
- Cannot build locally (project rule): code must be written carefully to compile on CI.

## Design

### Shared frame (`SetupShell.kt`, `SetupStepRail.kt`)

- Replace the expanding pill rail with a **hairline 3-segment progress line** plus a
  small `Step n of 3` label. Current segment fills with a spring; done segments are
  full primary; upcoming segments are `surfaceContainerHighest`.
- Backdrop: **one** oversized tonal shape clipped at the top-right edge (down from
  three circles). Static.
- Phone layout: brand row (compact), progress line, then a scrollable content column
  with the primary action last. Expanded layout: progress + step label in a narrow
  sidebar, content in a max-560dp column.
- New shared components in `core/components`:
  - `SetupPrimaryAction` (pill, min 56dp) and `SetupSecondaryAction` (text button).
  - `SetupStateHero` (icon in a tonal squircle + title + message) for loading,
    unsupported CPU, install failure, service error, and success.
- Motion: step changes cross-fade with a small vertical drift instead of horizontal
  slides. No animation on the backdrop.

### Terms (`DisclaimerScreen.kt`)

- Title + one-line intro, then terms as **prose rows** separated by hairline dividers
  (bold title, body text). Warnings keep a small inline amber icon, not icon tiles.
- Consent becomes a plain checkbox row (no filled card). A subtle tint appears only
  when checked.
- Accept stays gated on (scrolled to end AND consent checked). Hint collapses to one
  line that switches to a positive "ready" state. Decline stays a text button.
- Primary: `I Accept` pill at the bottom.

### Permissions (`SetupFlow.kt`, `PermissionStep`)

- Heading + one-line description.
- Two flat rows (icon 24dp, label, trailing status chip `Allow` / check) inside one
  card separated by a hairline divider. No 44dp tiles.
- Progress: two hairline segments + `n of m` only while partial; becomes `All set`
  when complete.
- Primary `Continue` is always enabled (permissions are optional). A `Not now`
  text button appears only while something is missing.
- Keep the lifecycle observer and notification launcher exactly as they are.

### Install (`Terminal.kt` → extracted into `SetupFlow.kt`)

- Centered alpine mark in a tonal squircle with a soft pulsing halo while copying.
- Large tabular percentage, thin linear progress bar, `x MB / y MB` as a muted label.
- One calm line of copy replaces the warning card: the install happens once and the
  app should stay open.
- `InstallStage.Checking` keeps rendering nothing.

### Failure / unsupported / service error

- All use `SetupStateHero`: warning or error icon in a tonal squircle, title,
  message, one primary action (`Retry` / `Close`). No separate card layouts.

### Success (`SetupCompleteScreen`)

- Single check in a tonal squircle (drop the outer halo circle).
- `headlineMedium` title, one short sentence, a muted alpine note as plain text.
- Primary `Open terminal`, secondary text button `Back to home`.
- One spring entrance for the hero, nothing else animated.

## Approaches considered

- **A. Quiet Expressive (chosen)** - keep M3 Expressive personality, remove chrome.
- B. Pure minimal - monochrome, typography-led; loses the app's playful identity.
- C. Guided cards - keep rail and cards, polish only; least disruptive, least change.

## Verification

- Unit tests for install state mapping remain untouched and passing.
- Manual: walk first run on a clean install; walk retry/failure by forcing a bad
  asset; check light, dark, AMOLED, and dynamic color; check expanded width.
