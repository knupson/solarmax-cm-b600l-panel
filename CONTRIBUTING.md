# Contributing to the Solarmax CM-B600L panel driver

Contributions are welcome. This explains how the project is put together, what is expected of
a change, and what **not** to touch.

> The project is in English: documentation, command line, tray menu, editor, messages, code
> comments and test names. Two files still carry Spanish comments -- `vmaxpanel/sensors.ps1`
> and a handful of lines elsewhere -- and some internal identifiers are Spanish, since renaming
> those is a refactor rather than a translation. Write new code in English; when editing one of
> those files, follow the language already in it.

## Contributor agreement (CLA)

By opening a pull request you agree that:

1. The contribution is yours, or you have the right to license it.
2. You grant the project's owner (Alejandro, [@knupson](https://github.com/knupson)) a
   **non-exclusive, worldwide, perpetual, irrevocable, royalty-free** copyright licence to use,
   modify, publish and relicense your contribution as part of this project.
3. You keep ownership of your contribution and can use it anywhere else you like.

This exists so the project can keep a single coherent licence, and so the owner can relicense
later without having to track down everyone who ever sent a patch. It does not ask for
exclusivity and it takes nothing away from you.

Code you contribute is covered by the [PolyForm Noncommercial 1.0.0](LICENSE) licence, like the
rest of the project.

> **Line endings.** The repo carries a `.gitattributes` (`* text=auto eol=crlf`), so your
> editor's setting does not matter -- just do not fight it. One commit renormalised every
> file; `git config blame.ignoreRevsFile .git-blame-ignore-revs` keeps it out of `git blame`.

## Getting started

```powershell
git clone https://github.com/knupson/solarmax-cm-b600l-panel
cd solarmax-cm-b600l-panel
winget install Rustlang.Rustup          # stable MSVC toolchain; reopen the console afterwards
cargo build --release --manifest-path rust/Cargo.toml
Copy-Item rust\target\release\vmaxpanel.exe .
Copy-Item rust\target\release\vmaxpanelw.exe .
cargo test --manifest-path rust/Cargo.toml
.\vmaxpanel.exe --diagnose          # what is missing on this machine
.\vmaxpanel.exe --save preview.png  # renders without touching the panel
```

**You do not need the panel to develop.** `--save` draws to a PNG and the tests never touch
hardware, so they run on any Windows machine. What *is* machine-specific is some of the
sensors, and the diagnostic tells you which.

You do not need the LibreHardwareMonitor DLLs either: without them you lose the GPU, disk
temperatures and fan RPM, and everything else works.

Two external-decoder tests in `rust/tests/video.rs` are ignored by default. With optional
ffmpeg installed (`winget install Gyan.FFmpeg`), run them explicitly with
`cargo test --manifest-path rust/Cargo.toml --test video -- --ignored`.

Keep both executables at the repo root, beside `vmaxpanel/profiles/`: profiles, status,
preferences and logs are located relative to the executable, and `--install` refuses a tree
without the profiles directory.

## The map

```
rust/src/
  cli.rs          arguments: --save / --once / --status / --install / --stop
  app.rs          wires the engine up with its dependencies
  engine.rs       the loop: read sensors -> render -> send to the panel
  tray.rs         tray app (Win32)
  editor/         layout editor (egui)
  metrics.rs      the metric catalogue: id, name, unit, range
  layout/
    schema.rs     validates the profile JSON and explains every error
    model.rs      the layout structs
    loader.rs     loading and hot reload (by content hash)
  render/
    renderer.rs   composes the frame, scales the layout to the real panel
    widgets.rs    text, label, bar, arc, graph, image, rect
    background.rs solid, gradient, image, sequence, procedural, video
    video.rs      ffmpeg as an external process
    fonts.rs      resolves families and fallback chains
  providers/
    registry.rs   resolves each metric to the highest-priority available provider
    sidecar.rs    talks to sensors.ps1
    ...
  transport/
    panel_link.rs the serial protocol, autodetection by VID/PID
rust/tests/       integration tests (unit tests also live beside the source)
vmaxpanel/
  profiles/       JSON layouts
  assets/         profile assets
  sensors.ps1     PowerShell sidecar: GSA1, PDH, LibreHardwareMonitor, SMBIOS
  lib/            optional local DLLs, not committed
```

## Adding things

**A new widget.** A widget type in `rust/src/layout/model.rs`, its entry in `WIDGET_TYPES` in
`rust/src/layout/schema.rs`, and a drawing function in `rust/src/render/widgets.rs`. Tests go in
`rust/tests/widgets.rs`: draw onto a canvas and assert on specific pixels, not on "it did not
crash".

**A new metric.** An entry in `rust/src/metrics.rs` (id, name, unit, minimum, maximum) and some provider
that serves it. If it comes from PowerShell, it goes in `vmaxpanel/sensors.ps1` and in
`rust/src/providers/sidecar_providers.rs`. The preference order between providers is `PROVIDER_PRIORITY`
in `rust/src/providers/registry.rs`.

**A new background.** `BACKGROUND_TYPES` in `rust/src/layout/schema.rs` and a branch in
`rust/src/render/background.rs`. If it is animated, update `BackgroundSource::animated()`.
If it opens a process or a file, it must close it in `close()`: every animated background that does not close leaves an
orphan process behind on every profile save.

## What is expected of a change

- **A failing test first.** The project was built that way and it shows: the bugs that reached
  users are exactly the ones no test was looking at. If you fix something, the test has to fail
  before the fix.
- **Look at the result, not just the test.** Four visible defects survived 590 green tests
  until someone rendered a PNG and looked at it. `--save` is cheap.
- **Avoid new dependencies.** Reuse the crates already in `rust/Cargo.toml`. The tray uses
  Win32 and the editor uses egui.
- **Comments that say why, not what.** The repo is full of comments explaining the trap that
  motivated each line. That is deliberate: they are the reason a given bug does not come back.

## What not to touch

- **`daemon/`** is the byte-identical rollback path for the previous version. Its base is the
  `daemon-base` tag, and this has to stay empty:

  ```powershell
  git diff --exit-code daemon-base -- daemon/
  ```

  CI runs it on every push and pull request. If you think you need to change something in
  there, you do not.
- **`daemon/stop.ps1` does not work for the new engine** and is not fixed, for the reason
  above. To bring the panel down: `.\vmaxpanel.exe --stop`.
- **WinRing0.** It is on the Windows vulnerable-driver blocklist -- arbitrary kernel
  read/write for any local process, signed with a certificate that expired in 2008 -- and no
  change may add a dependency on it. Note this is not hypothetical: `IsCpuEnabled` on
  LibreHardwareMonitor 0.9.3 loads it, and the project asserted otherwise for weeks because the
  service is named after the HOST process (`R0powershell`, `powershell.sys`), so looking for a
  service called "WinRing0" gave a false all-clear. Use a build that uses PawnIO;
  `--diagnose` reports which one the installed DLL is.
- **GSA1 writes.** Gigabyte's WMI interface exposes `PIOWrite`, `MEMWrite` and `PCIWrite`:
  arbitrary writes to I/O ports, physical memory and PCI space. This project uses **read
  methods only** and it stays that way.
- **Third-party fonts and DLLs.** They are not committed. Fonts are requested by family with a
  fallback chain; the DLLs are downloaded by the user.

## Reporting a bug

Open an issue with the output of `.\vmaxpanel.exe --diagnose` and, if it concerns what
gets drawn, the PNG from `.\vmaxpanel.exe --save bug.png`. Those two are almost always
enough.

If a test run goes into the background, confirm that it has actually exited, including child
processes. A timeout of the command wrapper does not prove that the test process stopped.
