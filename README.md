# Port Check

A small Windows app that checks that every display output (DisplayPort / HDMI) on a graphics card works.

![Port Check showing an RTX 3070 with a DisplayPort and an HDMI monitor verified](assets/screenshot.png)

## Install

Nothing to install. Copy `dist\PortCheck.exe` (about 5.5 MB) to the PC and double-click it.

- Windows 10 or 11, 64-bit. No Visual C++ runtime needed, because the C runtime is linked statically.
- Windows SmartScreen may warn that the app is unrecognized, since the exe isn't code-signed. Click **More info → Run anyway**.

## How to test the ports

1. Open **PortCheck.exe**. It finds the NVIDIA card and shows every monitor that's connected.
2. Set the port counts to match the back of the card with **−/+**. The default is 3× DisplayPort and 1× HDMI, which is the usual layout on the RTX 3070 and RTX 4060 Ti.
3. Plug a monitor into one port. Within a second it shows up under **Connected now**, gets a letter (Port A, B…) and is marked verified.
4. Click **Test pattern** to fill that monitor with colour bars. Click or press Space to cycle through solid white, red, green, blue, black, a gradient (to spot dead pixels and banding) and a motion test (a moving bar that shows flicker, sparkles or drop-outs from a bad port or cable). Press Esc to close.
   If the picture looks wrong, click **Mark problem** on that port in **Verified ports**.
5. Move the cable to the next port and repeat. When the ring shows every port, the card's outputs are working.

Each port card also shows the monitor's colour depth (8-bit / 10-bit) and whether HDR is on, and the GPU header shows the driver version. When a new port is verified the app plays a chime and flashes in the taskbar, so you can hear it from behind the PC. Turn it off with **Sound**.

When you're done, click **Save report** to put an HTML summary on the Desktop (GPU, driver, every port tested and its result). It's handy for sending the result to someone.

If a monitor shows **Detected · no picture**, Windows sees it but isn't using it. Click **Display settings** and pick *Extend these displays*.

## Build from source

```powershell
cargo build --release
copy target\release\gpu-port-check.exe dist\PortCheck.exe
```

Requires Rust (stable, MSVC toolchain).

## How it works

- `src/display.rs` reads the outputs with the Windows Display Configuration API (`QueryDisplayConfig`, `DisplayConfigGetDeviceInfo`). It gets GPU names from DXGI.
- `src/pattern.rs` draws a borderless Win32/GDI window that covers exactly one monitor.
- `src/main.rs` is the egui/eframe interface. It polls once per second.

The driver often reports more outputs than the card physically has, for example the 3070 reports 6. That's because a DisplayPort connector can also drive HDMI/DVI adapters. The type of an empty output is only a guess, so a port counts as verified only when a monitor really displays a picture on it.

## Project structure

```
src/main.rs      UI
src/display.rs   output detection
src/pattern.rs   full-screen test pattern
examples/        dev helpers (list outputs, pattern demo)
```

## License

[MIT](LICENSE)
