# Port Check

A small Windows app that checks that every display output (DisplayPort / HDMI) on a graphics card works.

![Port Check showing an RTX 3070 with a DisplayPort and an HDMI monitor verified](assets/screenshot.png)

## Install

Nothing to install. Download `PortCheck.exe` (about 6 MB) from the [latest release](https://github.com/Trukitro/gpu-port-check/releases/latest) and double-click it.

- Windows 10 or 11, 64-bit. No Visual C++ runtime needed, because the C runtime is linked statically.
- Windows SmartScreen may warn that the app is unrecognized, since the exe isn't code-signed. Click **More info → Run anyway**.

## How to test the ports

1. Open **PortCheck.exe**. It finds the NVIDIA card and shows every monitor that's connected.
2. Set the port counts to match the back of the card with **−/+**. The default is 3× DisplayPort and 1× HDMI, which is the usual layout on the RTX 3070 and RTX 4060 Ti.
3. Plug a monitor into one port. Within a second it shows up under **Connected now** and gets a letter (Port A, B…). That monitor then asks **Can you see this picture?** Click it or press Enter to confirm.
4. Click **Test pattern** to fill that monitor with colour bars. Click or press Space to cycle through solid white, red, green, blue, black, a gradient (to spot dead pixels and banding) and a motion test (a moving bar that shows flicker, sparkles or drop-outs from a bad port or cable). Press Esc to close.
   If the picture looks wrong, click **Mark problem** on that port in **Tested ports**.
5. Move the cable to the next port and repeat. When the ring shows every port, the card's outputs are working.

## When a port doesn't give a picture

The app looks for the problems Windows can see and explains each one on the port's card:

- **No picture.** Windows sends a signal, but nobody confirmed the picture within 20 seconds, so the monitor is probably showing "No signal". This happens when the monitor rejects the signal, the wrong input is selected, or the cable or adapter fails. You hear an error sound, so you notice it even with a single monitor. Fix the cable and plug it back in, or click **Check picture**, to try again.
- **The monitor's identity (EDID) couldn't be read.** This is usually a damaged cable, a cheap passive adapter or a loose plug.
- **The signal is below the monitor's native resolution or refresh rate**, for example 4K at 30 Hz. The cable or adapter can't carry enough bandwidth.
- **Connected through a DVI or VGA adapter.** Passive adapters often limit the resolution or give no signal at all.
- **The connection keeps dropping.** The link went up and down three or more times within a minute.
- **Detected · no picture.** Windows sees the monitor but isn't using it. Click **Display settings** and pick *Extend these displays*.

### When nothing shows up at all

Windows only notices a port when a monitor answers on it. A cable or a passive adapter with no monitor at the other end isn't detected, and a dead port looks the same as an empty one.

Click **Plugged in a monitor and nothing shows up?** to find out why. The app waits 15 seconds for the monitor, then asks you to try the same cable and monitor on a port that works:

- **It works there:** the first port is the likely cause. It's recorded as a dead port, in the app and in the report.
- **It doesn't work there either:** the cable, adapter or monitor is the likely cause, and the port isn't recorded as failed.

**No picture? Troubleshooting** in the app lists more things to try. To skip the confirm question, untick **Confirm picture**.

## More

Each port card also shows the monitor's colour depth (8-bit / 10-bit) and whether HDR is on, and the GPU header shows the driver version. The app plays a chime when a port works and an error sound when it doesn't, and flashes in the taskbar, so you can follow along from behind the PC. Turn the sounds off with **Sound**.

The interface scales with the window: maximize it for larger text and buttons, or shrink it to keep it in a corner.

When you're done, click **Save report** to put an HTML summary on the Desktop (GPU, driver, every port tested and its result). It's handy for sending the result to someone.

## Build from source

```powershell
cargo build --release
copy target\release\gpu-port-check.exe dist\PortCheck.exe
```

Requires Rust (stable, MSVC toolchain).

## How it works

- `src/display.rs` reads the outputs with the Windows Display Configuration API (`QueryDisplayConfig`, `DisplayConfigGetDeviceInfo`). It gets GPU names from DXGI.
- `src/pattern.rs` draws a borderless Win32/GDI window that covers exactly one monitor. It's used for the test patterns and the "Can you see this picture?" prompt.
- `src/main.rs` is the egui/eframe interface. It polls once per second.

The driver often reports more outputs than the card physically has, for example the 3070 reports 6. That's because a DisplayPort connector can also drive HDMI/DVI adapters. The type of an empty output is only a guess, so a port counts as verified only when a monitor really displays a picture on it.

## Project structure

```
src/main.rs      UI
src/display.rs   output detection
src/pattern.rs   full-screen test pattern
src/nosignal.rs  guided check for ports where nothing is detected
examples/        dev helpers (list outputs, pattern demo)
```

## License

[MIT](LICENSE)
