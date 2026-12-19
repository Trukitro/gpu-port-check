//! Enumerates every physical display output ("target") of every GPU using the
//! Windows Display Configuration API (QueryDisplayConfig).
//!
//! `QDC_ALL_PATHS` returns every source x target combination the driver
//! supports, including outputs that have nothing plugged in. That lets us list
//! every port on the card, and tell which ones currently see a monitor.

use std::collections::BTreeMap;

use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LUID};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1};
use windows::core::Interface;

use crate::lang::tr;

pub const VENDOR_NVIDIA: u32 = 0x10DE;
pub const VENDOR_AMD: u32 = 0x1002;
pub const VENDOR_INTEL: u32 = 0x8086;
const VENDOR_MICROSOFT: u32 = 0x1414;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConnectorKind {
    DisplayPort,
    Hdmi,
    UsbC,
    Dvi,
    Vga,
    Internal,
    Other,
}

impl ConnectorKind {
    fn from_tech(t: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> Self {
        match t.0 {
            10 => Self::DisplayPort,              // DISPLAYPORT_EXTERNAL
            18 => Self::UsbC,                     // DISPLAYPORT_USB_TUNNEL
            5 => Self::Hdmi,                      // HDMI
            4 => Self::Dvi,                       // DVI
            0 => Self::Vga,                       // HD15
            6 | 11 | 13 => Self::Internal,        // LVDS / eDP / UDI embedded
            x if x == i32::MIN => Self::Internal, // INTERNAL (0x80000000)
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::DisplayPort => "DisplayPort",
            Self::Hdmi => "HDMI",
            Self::UsbC => "USB-C",
            Self::Dvi => "DVI",
            Self::Vga => "VGA",
            Self::Internal => tr("Built-in", "Integrado"),
            Self::Other => tr("Output", "Salida"),
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::DisplayPort => "DP",
            Self::Hdmi => "HDMI",
            Self::UsbC => "USB-C",
            Self::Dvi => "DVI",
            Self::Vga => "VGA",
            Self::Internal => "INT",
            Self::Other => "OUT",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActiveMode {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: f64,
    /// Desktop rectangle of this monitor in physical pixels.
    pub x: i32,
    pub y: i32,
    pub gdi_name: String,
    /// Resolution and refresh of the actual video signal on the cable.
    pub signal_width: u32,
    pub signal_height: u32,
}

/// The monitor's native ("preferred") mode, read from its EDID.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeMode {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: f64,
}

#[derive(Clone, Debug)]
pub struct Port {
    pub key: PortKey,
    pub kind: ConnectorKind,
    /// 1-based index among ports of the same kind (DisplayPort 1, 2, 3...).
    pub number: u32,
    pub connected: bool,
    pub monitor: Option<String>,
    pub active: Option<ActiveMode>,
    /// Colour depth and HDR state of the link, when a monitor is connected.
    pub color: Option<ColorInfo>,
    /// False when a monitor is connected but its EDID (identity) could not be
    /// read: a classic sign of a bad cable or a cheap passive adapter.
    pub edid_ok: bool,
    pub native: Option<NativeMode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorInfo {
    pub bits_per_channel: u32,
    pub hdr_supported: bool,
    pub hdr_enabled: bool,
}

/// Stable identifier of a physical port: (adapter LUID, target id).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PortKey {
    pub adapter: (u32, i32),
    pub target: u32,
}

#[derive(Clone, Debug)]
pub struct Gpu {
    pub adapter: (u32, i32),
    pub name: String,
    pub vendor: u32,
    pub vram_mb: u64,
    /// Driver version as Windows reports it (e.g. 32.0.16.2140).
    pub driver_version: Option<String>,
    pub ports: Vec<Port>,
}

impl Gpu {
    /// The version number the vendor uses publicly, e.g. NVIDIA "621.40".
    pub fn driver_label(&self) -> Option<String> {
        let v = self.driver_version.as_ref()?;
        if self.vendor == VENDOR_NVIDIA {
            let parts: Vec<&str> = v.split('.').collect();
            if parts.len() == 4 {
                let digits = format!("{}{:0>4}", parts[2], parts[3]);
                if digits.len() >= 5 {
                    let d = &digits[digits.len() - 5..];
                    return Some(format!("{}.{}", &d[..3], &d[3..]));
                }
            }
        }
        Some(v.clone())
    }
}

fn luid_key(l: LUID) -> (u32, i32) {
    (l.LowPart, l.HighPart)
}

fn wide_to_string(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end]).trim().to_string()
}

struct AdapterInfo {
    name: String,
    vendor: u32,
    vram_mb: u64,
    driver: Option<String>,
}

fn dxgi_adapters() -> BTreeMap<(u32, i32), AdapterInfo> {
    let mut out = BTreeMap::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return out;
        };
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            let driver = adapter
                .CheckInterfaceSupport(&IDXGIDevice::IID)
                .ok()
                .map(|v| {
                    let v = v as u64;
                    format!(
                        "{}.{}.{}.{}",
                        v >> 48,
                        (v >> 32) & 0xFFFF,
                        (v >> 16) & 0xFFFF,
                        v & 0xFFFF
                    )
                });
            if let Ok(desc) = adapter.GetDesc1() {
                out.insert(
                    luid_key(desc.AdapterLuid),
                    AdapterInfo {
                        name: wide_to_string(&desc.Description),
                        vendor: desc.VendorId,
                        vram_mb: (desc.DedicatedVideoMemory as u64) / (1024 * 1024),
                        driver,
                    },
                );
            }
        }
    }
    out
}

fn query(
    flags: QUERY_DISPLAY_CONFIG_FLAGS,
) -> Result<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>), String> {
    unsafe {
        for _ in 0..5 {
            let (mut np, mut nm) = (0u32, 0u32);
            let r = GetDisplayConfigBufferSizes(flags, &mut np, &mut nm);
            if r != ERROR_SUCCESS {
                return Err(format!("GetDisplayConfigBufferSizes failed ({})", r.0));
            }
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
            let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
            let r = QueryDisplayConfig(
                flags,
                &mut np,
                paths.as_mut_ptr(),
                &mut nm,
                modes.as_mut_ptr(),
                None,
            );
            if r == ERROR_INSUFFICIENT_BUFFER {
                continue; // topology changed between the two calls, retry
            }
            if r != ERROR_SUCCESS {
                return Err(format!("QueryDisplayConfig failed ({})", r.0));
            }
            paths.truncate(np as usize);
            modes.truncate(nm as usize);
            return Ok((paths, modes));
        }
        Err("Display configuration kept changing, try again".into())
    }
}

struct TargetName {
    monitor: String,
    tech: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY,
    edid_valid: bool,
}

fn preferred_mode(adapter: LUID, id: u32) -> Option<NativeMode> {
    unsafe {
        let mut req = DISPLAYCONFIG_TARGET_PREFERRED_MODE::default();
        req.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_PREFERRED_MODE;
        req.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_PREFERRED_MODE>() as u32;
        req.header.adapterId = adapter;
        req.header.id = id;
        if DisplayConfigGetDeviceInfo(&mut req.header) != 0 || req.width == 0 {
            return None;
        }
        let v = req.targetMode.targetVideoSignalInfo.vSyncFreq;
        let hz = if v.Denominator != 0 {
            v.Numerator as f64 / v.Denominator as f64
        } else {
            0.0
        };
        Some(NativeMode {
            width: req.width,
            height: req.height,
            refresh_hz: hz,
        })
    }
}

fn target_name(adapter: LUID, id: u32) -> Option<TargetName> {
    unsafe {
        let mut req = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
        req.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
        req.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
        req.header.adapterId = adapter;
        req.header.id = id;
        if DisplayConfigGetDeviceInfo(&mut req.header) != 0 {
            return None;
        }
        Some(TargetName {
            monitor: wide_to_string(&req.monitorFriendlyDeviceName),
            tech: req.outputTechnology,
            // flags bit 2 = edidIdsValid
            edid_valid: req.flags.Anonymous.value & 0x4 != 0,
        })
    }
}

fn source_gdi_name(adapter: LUID, id: u32) -> String {
    unsafe {
        let mut req = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
        req.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        req.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        req.header.adapterId = adapter;
        req.header.id = id;
        if DisplayConfigGetDeviceInfo(&mut req.header) != 0 {
            return String::new();
        }
        wide_to_string(&req.viewGdiDeviceName)
    }
}

fn color_info(adapter: LUID, id: u32) -> Option<ColorInfo> {
    unsafe {
        let mut req = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
        req.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO;
        req.header.size = std::mem::size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32;
        req.header.adapterId = adapter;
        req.header.id = id;
        if DisplayConfigGetDeviceInfo(&mut req.header) != 0 || req.bitsPerColorChannel == 0 {
            return None;
        }
        let bits = req.Anonymous.value;
        Some(ColorInfo {
            bits_per_channel: req.bitsPerColorChannel,
            hdr_supported: bits & 0x1 != 0,
            hdr_enabled: bits & 0x2 != 0,
        })
    }
}

struct RawTarget {
    luid: LUID,
    connected: bool,
    tech: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY,
}

/// Returns every GPU with all of its outputs, sorted (DisplayPort first, then HDMI...).
pub fn enumerate() -> Result<Vec<Gpu>, String> {
    let adapters = dxgi_adapters();

    // 1. Every target (physical output) the drivers expose.
    let (all_paths, _) = query(QDC_ALL_PATHS)?;
    let mut targets: BTreeMap<PortKey, RawTarget> = BTreeMap::new();
    for p in &all_paths {
        let t = &p.targetInfo;
        let key = PortKey {
            adapter: luid_key(t.adapterId),
            target: t.id,
        };
        let e = targets.entry(key).or_insert(RawTarget {
            luid: t.adapterId,
            connected: false,
            tech: t.outputTechnology,
        });
        e.connected |= t.targetAvailable.as_bool();
    }

    // 2. Which targets are actively showing a desktop, and in which mode.
    let mut active: BTreeMap<PortKey, ActiveMode> = BTreeMap::new();
    if let Ok((paths, modes)) = query(QDC_ONLY_ACTIVE_PATHS) {
        for p in &paths {
            if p.flags & 0x1 == 0
            /* DISPLAYCONFIG_PATH_ACTIVE */
            {
                continue;
            }
            let t = &p.targetInfo;
            let key = PortKey {
                adapter: luid_key(t.adapterId),
                target: t.id,
            };
            let idx = unsafe { p.sourceInfo.Anonymous.modeInfoIdx } as usize;
            let (mut w, mut h, mut x, mut y) = (0, 0, 0, 0);
            if let Some(m) = modes.get(idx) {
                if m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
                    let s = unsafe { m.Anonymous.sourceMode };
                    (w, h, x, y) = (s.width, s.height, s.position.x, s.position.y);
                }
            }
            let tidx = unsafe { p.targetInfo.Anonymous.modeInfoIdx } as usize;
            let (mut sw, mut sh) = (w, h);
            if let Some(m) = modes.get(tidx) {
                if m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_TARGET {
                    let a = unsafe { m.Anonymous.targetMode.targetVideoSignalInfo.activeSize };
                    (sw, sh) = (a.cx, a.cy);
                }
            }
            let rr = t.refreshRate;
            let hz = if rr.Denominator != 0 {
                rr.Numerator as f64 / rr.Denominator as f64
            } else {
                0.0
            };
            active.insert(
                key,
                ActiveMode {
                    width: w,
                    height: h,
                    refresh_hz: hz,
                    x,
                    y,
                    gdi_name: source_gdi_name(p.sourceInfo.adapterId, p.sourceInfo.id),
                    signal_width: sw,
                    signal_height: sh,
                },
            );
            // An active target is by definition connected.
            if let Some(rt) = targets.get_mut(&key) {
                rt.connected = true;
            }
        }
    }

    // 3. Resolve names and group per GPU.
    let mut gpus: BTreeMap<(u32, i32), Gpu> = BTreeMap::new();
    for (key, rt) in targets {
        let info = target_name(rt.luid, key.target);
        let tech = match &info {
            Some(i) if i.tech.0 != -1 => i.tech,
            _ => rt.tech,
        };
        let kind = ConnectorKind::from_tech(tech);
        let edid_ok = !rt.connected || info.as_ref().map(|i| i.edid_valid).unwrap_or(false);
        let native = if rt.connected {
            preferred_mode(rt.luid, key.target)
        } else {
            None
        };
        let monitor = info
            .map(|i| i.monitor)
            .filter(|m| !m.is_empty() && rt.connected)
            .or_else(|| {
                rt.connected
                    .then(|| tr("Unknown monitor", "Monitor desconocido").to_string())
            });

        let gpu = gpus.entry(key.adapter).or_insert_with(|| {
            let a = adapters.get(&key.adapter);
            Gpu {
                adapter: key.adapter,
                name: a
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| "Display adapter".into()),
                vendor: a.map(|a| a.vendor).unwrap_or(0),
                vram_mb: a.map(|a| a.vram_mb).unwrap_or(0),
                driver_version: a.and_then(|a| a.driver.clone()),
                ports: Vec::new(),
            }
        });
        gpu.ports.push(Port {
            key,
            kind,
            number: 0,
            connected: rt.connected,
            monitor,
            active: active.get(&key).cloned(),
            edid_ok,
            native,
            color: if rt.connected {
                color_info(rt.luid, key.target)
            } else {
                None
            },
        });
    }

    // An NVIDIA card the display driver lists no outputs for (e.g. every monitor is on
    // the motherboard) still has to show up.
    for (key, a) in adapters {
        if a.vendor == VENDOR_NVIDIA && !gpus.contains_key(&key) {
            gpus.insert(
                key,
                Gpu {
                    adapter: key,
                    name: a.name,
                    vendor: a.vendor,
                    vram_mb: a.vram_mb,
                    driver_version: a.driver,
                    ports: Vec::new(),
                },
            );
        }
    }

    let mut out: Vec<Gpu> = gpus
        .into_values()
        .filter(|g| {
            g.vendor != VENDOR_MICROSOFT && (g.vendor == VENDOR_NVIDIA || !g.ports.is_empty())
        })
        .collect();
    for g in &mut out {
        // Target ids follow the driver's connector order; keep that within each kind.
        g.ports.sort_by_key(|p| (p.kind, p.key.target));
        let mut counters: BTreeMap<ConnectorKind, u32> = BTreeMap::new();
        for p in &mut g.ports {
            let c = counters.entry(p.kind).or_insert(0);
            *c += 1;
            p.number = *c;
        }
    }
    // Discrete GPUs (NVIDIA / AMD) first.
    out.sort_by_key(|g| match g.vendor {
        VENDOR_NVIDIA => 0,
        VENDOR_AMD => 1,
        VENDOR_INTEL => 2,
        _ => 3,
    });
    Ok(out)
}
