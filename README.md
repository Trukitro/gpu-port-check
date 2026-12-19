# Port Check

A small Windows app that checks that every display output (DisplayPort / HDMI) on a graphics card works. In English and Spanish.

![Port Check on an RTX 3070, asking to confirm the picture on the first port](assets/screenshot.png)

## Install

Nothing to install. Download `PortCheck.exe` (about 6 MB) from the [latest release](https://github.com/Trukitro/gpu-port-check/releases/latest) and double-click it.

- Windows 10 or 11, 64-bit. No Visual C++ runtime needed, because the C runtime is linked statically.
- Windows SmartScreen may warn that the app is unrecognized, since the exe isn't code-signed. Click **More info → Run anyway**.

## How to test the ports

1. Open **PortCheck.exe**. It finds the NVIDIA card and shows every monitor that's connected.
2. Check the drawing of the back of the card. The app fills in the usual ports for GeForce cards from the GTX 10 to the RTX 50 series, but brands differ: click **Adjust ports** to change the counts and the order, or to flip the drawing.
3. Follow **Next step**: it always shows the one thing to do now. Plug a monitor into the port highlighted in the drawing, or click another one first if you prefer to use that. Within a second it shows up under **Connected now** and gets a letter (Port A, B…). That monitor then asks **Can you see this picture?** Click it or press Enter to confirm.
4. For a closer look, click **Test pattern** to fill that monitor with colour bars. Click or press Space to cycle through solid white, red, green, blue, black, a gradient (to spot dead pixels and banding) and a motion test (a moving bar that shows flicker, sparkles or drop-outs from a bad port or cable). Press Esc to close.
   If the picture looks wrong, click **Mark problem** on that port. Ports that no longer have a monitor move to **Tested earlier**.
5. Move the cable to the next port and repeat. When the whole ring is green, the card's outputs are working.

Windows can't tell where a port is on the card, so the app assumes you used the highlighted one. A position with a **?** is a guess, for example for monitors that were already plugged in: click that port in the drawing, then its real place. The report includes the same drawing.

A port only counts as working when you confirm the picture:

- **Green:** you confirmed the picture.
- **Amber:** Windows sends a signal, but nobody has confirmed that the picture shows.
- **Red:** no picture, a problem you marked, or a dead port.

## When a port doesn't give a picture

The app looks for the problems Windows can see and explains each one on the port's card:

- **No picture.** Windows sends a signal, but nobody confirmed the picture within 20 seconds, so the monitor is probably showing "No signal". This happens when the monitor rejects the signal, the wrong input is selected, or the cable or adapter fails. You hear an error sound, so you notice it even with a single monitor. Fix the cable and plug it back in, or click **Check picture**, to try again.
- **The monitor's identity (EDID) couldn't be read.** This is usually a damaged cable, a cheap passive adapter or a loose plug.
- **The signal is below the monitor's native resolution or refresh rate**, for example 4K at 30 Hz. The cable or adapter can't carry enough bandwidth.
- **Connected through a DVI or VGA adapter.** Passive adapters often limit the resolution or give no signal at all.
- **The connection keeps dropping.** The link went up and down three or more times within a minute.
- **Detected, turned off.** Windows sees the monitor but isn't using it. Click **Display settings** and pick *Extend these displays*.
- **The monitor is on the motherboard.** If it's plugged into another graphics adapter, such as the processor's integrated graphics, the app says so and asks you to move the cable to the card.

### When nothing shows up at all

Windows only notices a port when a monitor answers on it. A cable or a passive adapter with no monitor at the other end isn't detected, and a dead port looks the same as an empty one.

Click **Plugged in a monitor and nothing shows up?** to find out why. The app waits 15 seconds for the monitor, then asks you to try the same cable and monitor on a port that works:

- **It works there:** the first port is the likely cause. It's recorded as a dead port, in the app and in the report.
- **It doesn't work there either:** the cable, adapter or monitor is the likely cause, and the port isn't recorded as failed.

**No picture? Troubleshooting** in the app lists more things to try. To stop the app from asking by itself on each new port, untick **Options → Ask on each new port**; you can still use **Check picture**. **Options → Advanced details** shows the activity log and every output the driver reports.

## More

Each port card also shows the monitor's colour depth (8-bit / 10-bit) and whether HDR is on, and the GPU header shows the driver version. The app plays a chime when a port works and an error sound when it doesn't, and flashes in the taskbar, so you can follow along from behind the PC. Turn the sounds off in **Options**.

The interface scales with the window: maximize it for larger text and buttons, or shrink it to keep it in a corner.

When you're done, click **Save report** to put an HTML summary on the Desktop (GPU, driver, every port tested and its result). It's handy for sending the result to someone.

The app follows the Windows language (Spanish or English). Switch with the button at the top, or start it with `PortCheck.exe --lang es` or `--lang en`.

## Compatibility

Detection uses standard Windows functions, not anything specific to one model, so it should work on every GeForce from the GTX 10 to the RTX 50 series. So far it has only been tested on an RTX 3070.

- The USB-C port on some RTX 20 cards can show up as one more DisplayPort. The app counts it as the USB-C port once all the DisplayPorts are tested.
- Laptops vary too much for a preset, so set the ports by hand.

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

The driver often reports more outputs than the card physically has, for example the 3070 reports 6. That's because a DisplayPort connector can also drive HDMI/DVI adapters. The type of an empty output is only a guess, so a port is tested only by plugging a monitor into it.

## Project structure

```
src/main.rs      UI
src/display.rs   output detection
src/pattern.rs   full-screen test pattern
src/nosignal.rs  guided check for ports where nothing is detected
src/guide.rs     counts the results and picks the next step
src/bracket.rs   which port in the drawing each result belongs to
src/profile.rs   usual port layout per GeForce model
src/lang.rs      English / Spanish texts
examples/        dev helpers (list outputs, pattern demo)
```

## License

[MIT](LICENSE)
