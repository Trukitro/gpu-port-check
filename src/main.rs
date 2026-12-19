#![windows_subsystem = "windows"]

mod nosignal;

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::{PI, TAU};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Button, Color32, CornerRadius, FontId, Frame, Layout, Margin, RichText,
    Sense, Shape, Stroke, Vec2, vec2,
};
use gpu_port_check::display::{self, ActiveMode, ConnectorKind, Gpu, Port, PortKey, VENDOR_NVIDIA};
use gpu_port_check::pattern::{self, ConfirmResult};

use nosignal::{NoSignal, Step, Swap};

// ---------- palette ----------
const BG: Color32 = Color32::from_rgb(12, 14, 18);
const PANEL: Color32 = Color32::from_rgb(21, 24, 31);
const PANEL_2: Color32 = Color32::from_rgb(28, 32, 41);
const BORDER: Color32 = Color32::from_rgb(38, 43, 54);
const TEXT: Color32 = Color32::from_rgb(234, 236, 241);
const MUTED: Color32 = Color32::from_rgb(138, 146, 163);
const FAINT: Color32 = Color32::from_rgb(88, 95, 110);
const GREEN: Color32 = Color32::from_rgb(74, 222, 128);
const AMBER: Color32 = Color32::from_rgb(251, 191, 36);
const RED: Color32 = Color32::from_rgb(248, 113, 113);
const ACCENT: Color32 = Color32::from_rgb(118, 214, 120);

/// Window size the layout is designed for; other sizes scale from here.
const DESIGN_SIZE: Vec2 = vec2(1020.0, 780.0);
const MIN_ZOOM: f32 = 0.75;
const MAX_ZOOM: f32 = 2.0;
const POLL_EVERY: Duration = Duration::from_millis(1000);
/// How long the "Can you see this picture?" prompt waits before assuming no picture.
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(20);
/// Connects/disconnects within this window that mean the link is unstable.
const FLAP_WINDOW: Duration = Duration::from_secs(60);

fn kind_color(k: ConnectorKind) -> Color32 {
    match k {
        ConnectorKind::DisplayPort => Color32::from_rgb(96, 165, 250),
        ConnectorKind::Hdmi => Color32::from_rgb(192, 132, 252),
        ConnectorKind::UsbC => Color32::from_rgb(45, 212, 191),
        ConnectorKind::Dvi => Color32::from_rgb(251, 146, 60),
        _ => MUTED,
    }
}

fn mode_text(m: &ActiveMode) -> String {
    format!(
        "{} × {}  ·  {:.0} Hz",
        m.width,
        m.height,
        m.refresh_hz.round()
    )
}

/// e.g. "10-bit colour · HDR on" (empty when unknown).
fn color_text(p: &Port) -> String {
    match p.color {
        Some(c) if c.hdr_enabled => format!("{}-bit colour  ·  HDR on", c.bits_per_channel),
        Some(c) => format!("{}-bit colour", c.bits_per_channel),
        None => String::new(),
    }
}

fn now_hms() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

fn letter(i: usize) -> String {
    char::from(b'A' + (i % 26) as u8).to_string()
}

/// What we know about the picture on a port that Windows drove a signal through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PortState {
    /// Windows sends a signal; nobody confirmed the picture (e.g. already plugged at start).
    Unconfirmed,
    /// The "Can you see this?" prompt is open on that monitor.
    Waiting,
    /// The user confirmed the picture.
    Confirmed,
    /// Windows sends a signal but nobody confirmed a picture: the monitor probably
    /// shows "no signal" (rejected mode, bad cable/adapter, wrong input selected).
    NoPicture,
    /// The user saw a picture but marked it as bad.
    Problem,
}

impl PortState {
    fn counts(self) -> bool {
        matches!(self, Self::Unconfirmed | Self::Confirmed)
    }
    fn bad(self) -> bool {
        matches!(self, Self::NoPicture | Self::Problem)
    }
    fn label(self) -> &'static str {
        match self {
            Self::Unconfirmed => "signal sent",
            Self::Waiting => "waiting for answer",
            Self::Confirmed => "picture confirmed",
            Self::NoPicture => "no picture",
            Self::Problem => "problem",
        }
    }
    fn color(self) -> Color32 {
        match self {
            Self::Unconfirmed | Self::Confirmed => GREEN,
            Self::Waiting => AMBER,
            Self::NoPicture | Self::Problem => RED,
        }
    }
}

/// Signs of a cable / adapter / monitor problem that Windows can see.
fn diagnose(p: &Port, flaps: usize) -> Vec<String> {
    let mut out = Vec::new();
    if p.connected && !p.edid_ok {
        out.push(
            "The monitor's identity (EDID) couldn't be read. Usually a damaged cable, a cheap passive \
             adapter or a loose plug."
                .to_string(),
        );
    }
    if matches!(p.kind, ConnectorKind::Dvi | ConnectorKind::Vga) {
        out.push(format!(
            "Connected through a {} adapter. Passive adapters often limit the resolution or give no signal at all.",
            p.kind.label()
        ));
    }
    if let (Some(m), Some(n)) = (&p.active, &p.native) {
        let mut parts = Vec::new();
        if (m.signal_width as u64) * (m.signal_height as u64) < (n.width as u64) * (n.height as u64)
        {
            parts.push(format!(
                "the signal is {}×{}, below the monitor's native {}×{}",
                m.signal_width, m.signal_height, n.width, n.height
            ));
        }
        if n.refresh_hz > 0.0 && m.refresh_hz + 1.5 < n.refresh_hz {
            parts.push(format!(
                "{:.0} Hz is below the monitor's {:.0} Hz",
                m.refresh_hz.round(),
                n.refresh_hz.round()
            ));
        }
        if !parts.is_empty() {
            let mut t = parts.join(" and ");
            t[..1].make_ascii_uppercase();
            out.push(format!(
                "{t}. A cable or adapter without enough bandwidth often causes this (or it was lowered in Windows settings)."
            ));
        }
    }
    if flaps >= 3 {
        out.push(format!(
            "The connection dropped {flaps} times in the last minute. Reseat or replace the cable/adapter."
        ));
    }
    out
}

struct Verified {
    order: usize,
    kind: ConnectorKind,
    monitor: String,
    mode: String,
    color: String,
    state: PortState,
    /// Cable/adapter warnings seen on this port during the test.
    warnings: Vec<String>,
    at: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Alert {
    Good,
    Bad,
}

struct LogLine {
    at: String,
    text: String,
    color: Color32,
}

/// A port where nothing was detected although the same cable and monitor work elsewhere.
/// Windows can't see such a port, so it has no `PortKey`.
struct DeadPort {
    adapter: (u32, i32),
    kind: ConnectorKind,
    at: String,
}

const DEAD_NOTE: &str = "Nothing detected; the same cable and monitor worked on another port.";

struct App {
    gpus: Vec<Gpu>,
    error: Option<String>,
    last_poll: Instant,
    selected: (u32, i32),
    show_all_gpus: bool,
    verified: BTreeMap<PortKey, Verified>,
    expected: BTreeMap<ConnectorKind, u32>,
    seen: BTreeMap<PortKey, String>,
    log: Vec<LogLine>,
    first_poll: bool,
    sound: bool,
    alerts: Vec<Alert>,
    /// Ask "Can you see this picture?" on each newly connected port.
    confirm_each: bool,
    pending: Vec<(PortKey, Receiver<ConfirmResult>)>,
    /// Recent connect/disconnect times per port, to spot unstable links.
    flaps: BTreeMap<PortKey, Vec<Instant>>,
    dead: Vec<DeadPort>,
    /// The "nothing shows up" guided check, while it's open.
    no_signal: Option<NoSignal>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_style(&cc.egui_ctx);
        let mut app = Self {
            gpus: Vec::new(),
            error: None,
            last_poll: Instant::now() - POLL_EVERY * 2,
            selected: (0, 0),
            show_all_gpus: false,
            verified: BTreeMap::new(),
            // Typical GeForce RTX 30/40 layout: 3× DisplayPort + 1× HDMI.
            expected: BTreeMap::from([(ConnectorKind::DisplayPort, 3), (ConnectorKind::Hdmi, 1)]),
            seen: BTreeMap::new(),
            log: Vec::new(),
            first_poll: true,
            sound: true,
            alerts: Vec::new(),
            confirm_each: true,
            pending: Vec::new(),
            flaps: BTreeMap::new(),
            dead: Vec::new(),
            no_signal: None,
        };
        app.poll();
        app
    }

    fn push_log(&mut self, text: String, color: Color32) {
        self.log.insert(
            0,
            LogLine {
                at: now_hms(),
                text,
                color,
            },
        );
        self.log.truncate(60);
    }

    fn visible_gpus(&self) -> Vec<&Gpu> {
        let has_nvidia = self.gpus.iter().any(|g| g.vendor == VENDOR_NVIDIA);
        self.gpus
            .iter()
            .filter(|g| self.show_all_gpus || !has_nvidia || g.vendor == VENDOR_NVIDIA)
            .collect()
    }

    fn poll(&mut self) {
        self.last_poll = Instant::now();
        match display::enumerate() {
            Ok(gpus) => {
                self.error = None;
                self.gpus = gpus;
            }
            Err(e) => {
                self.error = Some(e);
                return;
            }
        }
        if !self.gpus.iter().any(|g| g.adapter == self.selected) {
            if let Some(g) = self.visible_gpus().first() {
                self.selected = g.adapter;
            }
        }

        // Diff against the previous poll to produce activity + verification.
        let mut now: BTreeMap<PortKey, String> = BTreeMap::new();
        let mut events = Vec::new();
        let mut to_confirm: Vec<Port> = Vec::new();
        let cutoff = Instant::now() - FLAP_WINDOW;
        for times in self.flaps.values_mut() {
            times.retain(|t| *t > cutoff);
        }
        let ports: Vec<Port> = self
            .gpus
            .iter()
            .flat_map(|g| g.ports.iter().cloned())
            .collect();
        for p in &ports {
            if !p.connected {
                continue;
            }
            let name = p.monitor.clone().unwrap_or_default();
            now.insert(p.key, name.clone());
            let newly = !self.first_poll && !self.seen.contains_key(&p.key);
            if newly {
                events.push((
                    format!("Monitor connected on {}: {}", p.kind.label(), name),
                    TEXT,
                ));
                self.flaps.entry(p.key).or_default().push(Instant::now());
            }
            let flaps = self.flaps.get(&p.key).map(|t| t.len()).unwrap_or(0);
            let warnings = diagnose(p, flaps);
            let Some(m) = p.active.as_ref().filter(|m| m.width > 0) else {
                continue;
            };
            match self.verified.get_mut(&p.key) {
                None => {
                    let order = self.verified.len();
                    let ask = self.confirm_each && !self.first_poll;
                    self.verified.insert(
                        p.key,
                        Verified {
                            order,
                            kind: p.kind,
                            monitor: name.clone(),
                            mode: mode_text(m),
                            color: color_text(p),
                            state: if ask {
                                PortState::Waiting
                            } else {
                                PortState::Unconfirmed
                            },
                            warnings: warnings.clone(),
                            at: now_hms(),
                        },
                    );
                    if ask {
                        events.push((
                            format!(
                                "Port {} ({}): signal sent, asking on that monitor whether the picture shows",
                                letter(order),
                                p.kind.label()
                            ),
                            AMBER,
                        ));
                        to_confirm.push(p.clone());
                    } else {
                        events.push((
                            format!(
                                "Port {} verified · {} · {}",
                                letter(order),
                                p.kind.label(),
                                mode_text(m)
                            ),
                            GREEN,
                        ));
                        if !self.first_poll {
                            self.alerts.push(Alert::Good);
                        }
                    }
                }
                Some(v) => {
                    for w in &warnings {
                        if !v.warnings.contains(w) {
                            v.warnings.push(w.clone());
                        }
                    }
                    // Re-plugged after a failed check: ask again.
                    if newly && v.state == PortState::NoPicture && self.confirm_each {
                        v.state = PortState::Waiting;
                        to_confirm.push(p.clone());
                    }
                }
            }
        }
        for p in to_confirm {
            self.start_confirm(&p);
        }
        if !self.first_poll {
            for (k, name) in &self.seen {
                if !now.contains_key(k) {
                    let kind = self
                        .verified
                        .get(k)
                        .map(|v| v.kind.label())
                        .unwrap_or("a port");
                    events.push((format!("Monitor disconnected from {kind} ({name})"), MUTED));
                    self.flaps.entry(*k).or_default().push(Instant::now());
                }
            }
        }
        for (t, c) in events {
            self.push_log(t, c);
        }
        if self.first_poll {
            self.push_log("Scan started — watching all outputs".into(), MUTED);
        }
        self.seen = now;
        self.first_poll = false;
    }
}

impl App {
    /// Opens the full-screen "Can you see this picture?" prompt on that port's monitor.
    fn start_confirm(&mut self, p: &Port) {
        let Some(m) = p.active.as_ref().filter(|m| m.width > 0) else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let order = self.verified.get(&p.key).map(|v| v.order).unwrap_or(0);
        if let Some(v) = self.verified.get_mut(&p.key) {
            v.state = PortState::Waiting;
        }
        pattern::open(pattern::PatternRequest {
            x: m.x,
            y: m.y,
            width: m.width,
            height: m.height,
            title: format!(
                "{} · Port {}  ·  {}",
                p.kind.label(),
                letter(order),
                p.monitor.clone().unwrap_or_default()
            ),
            subtitle: String::new(),
            start_mode: 0,
            confirm: Some((tx, CONFIRM_TIMEOUT)),
        });
        self.pending.retain(|(k, _)| *k != p.key);
        self.pending.push((p.key, rx));
    }

    /// Collects answers from open confirm prompts.
    fn check_confirms(&mut self) {
        let mut results = Vec::new();
        self.pending.retain(|(k, rx)| match rx.try_recv() {
            Ok(r) => {
                results.push((*k, Some(r)));
                false
            }
            Err(TryRecvError::Disconnected) => {
                results.push((*k, None));
                false
            }
            Err(TryRecvError::Empty) => true,
        });
        for (k, r) in results {
            let connected = self.seen.contains_key(&k);
            let Some(v) = self.verified.get_mut(&k) else {
                continue;
            };
            let port = format!("Port {} ({})", letter(v.order), v.kind.label());
            let (state, msg, color, alert) = match r {
                Some(ConfirmResult::Yes) => (
                    PortState::Confirmed,
                    format!("{port}: picture confirmed"),
                    GREEN,
                    Some(Alert::Good),
                ),
                Some(ConfirmResult::Problem) => (
                    PortState::Problem,
                    format!("{port}: picture shows but looks wrong"),
                    RED,
                    Some(Alert::Bad),
                ),
                Some(ConfirmResult::Timeout) if connected => (
                    PortState::NoPicture,
                    format!("{port}: no answer, the monitor is probably not showing the signal"),
                    RED,
                    Some(Alert::Bad),
                ),
                // Unplugged before answering, or the prompt was closed.
                _ => (
                    PortState::Unconfirmed,
                    format!("{port}: picture not confirmed"),
                    MUTED,
                    None,
                ),
            };
            v.state = state;
            self.push_log(msg, color);
            if let Some(a) = alert {
                self.alerts.push(a);
            }
        }
    }
}

/// UI scale for a window of `size` (in OS points, i.e. before our own zoom).
/// Rounded to 5% steps so fonts aren't re-rendered on every pixel of a resize.
fn zoom_for(size: Vec2) -> f32 {
    let fit = (size.x / DESIGN_SIZE.x).min(size.y / DESIGN_SIZE.y);
    ((fit * 20.0 + 0.01).floor() / 20.0).clamp(MIN_ZOOM, MAX_ZOOM)
}

/// Scales the whole UI with the window, so it grows when maximized and shrinks
/// in a small window.
fn fit_to_window(ctx: &egui::Context) {
    // The current size is in already-zoomed points: undo that to get OS points.
    let size = ctx.viewport_rect().size() * ctx.zoom_factor();
    if size.x < 100.0 || size.y < 100.0 {
        return; // minimized
    }
    let zoom = zoom_for(size);
    if (zoom - ctx.zoom_factor()).abs() > 0.001 {
        ctx.set_zoom_factor(zoom);
    }
}

fn setup_style(ctx: &egui::Context) {
    // The zoom follows the window size (see `fit_to_window`), not Ctrl +/-.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.extreme_bg_color = Color32::from_rgb(16, 18, 24);
    v.override_text_color = Some(TEXT);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.inactive.weak_bg_fill = PANEL_2;
    v.widgets.inactive.bg_fill = PANEL_2;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(36, 41, 52);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(60, 67, 82));
    v.widgets.active.weak_bg_fill = Color32::from_rgb(44, 50, 63);
    v.selection.bg_fill = Color32::from_rgb(40, 74, 52);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(8);
    }
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.visuals = v;
        s.spacing.item_spacing = vec2(10.0, 10.0);
        s.spacing.button_padding = vec2(14.0, 7.0);
        s.spacing.interact_size.y = 30.0;
    });
}

// ---------- small widgets ----------

fn card(fill: Color32) -> Frame {
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(14)
        .inner_margin(Margin::same(18))
}

fn pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    Frame::new()
        .fill(color.gamma_multiply(0.16))
        .corner_radius(20)
        .inner_margin(Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(color).strong());
        });
}

fn dot(ui: &mut egui::Ui, color: Color32, filled: bool) {
    let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
    if filled {
        ui.painter().circle_filled(r.center(), 5.0, color);
    } else {
        ui.painter()
            .circle_stroke(r.center(), 4.5, Stroke::new(1.5, FAINT));
    }
}

fn section_title(ui: &mut egui::Ui, title: &str, hint: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(15.0).strong());
        if !hint.is_empty() {
            ui.label(RichText::new(hint).size(12.5).color(MUTED));
        }
    });
}

fn progress_ring(ui: &mut egui::Ui, done: u32, total: u32) {
    let size = 128.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let r = size / 2.0 - 9.0;
    p.circle_stroke(c, r, Stroke::new(10.0, PANEL_2));
    let frac = if total == 0 {
        0.0
    } else {
        (done as f32 / total as f32).min(1.0)
    };
    if frac > 0.0 {
        let n = 96;
        let pts: Vec<_> = (0..=n)
            .map(|i| {
                let a = -PI / 2.0 + TAU * frac * i as f32 / n as f32;
                c + vec2(a.cos(), a.sin()) * r
            })
            .collect();
        let col = if done >= total { GREEN } else { ACCENT };
        p.add(Shape::line(pts, Stroke::new(10.0, col)));
    }
    p.text(
        c - vec2(0.0, 7.0),
        Align2::CENTER_CENTER,
        format!("{done}/{total}"),
        FontId::proportional(30.0),
        TEXT,
    );
    p.text(
        c + vec2(0.0, 20.0),
        Align2::CENTER_CENTER,
        "ports OK",
        FontId::proportional(12.0),
        MUTED,
    );
}

fn warning_list(ui: &mut egui::Ui, warnings: &[String]) {
    for w in warnings {
        Frame::new()
            .fill(AMBER.gamma_multiply(0.10))
            .corner_radius(8)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.label(RichText::new(w).size(12.0).color(AMBER));
            });
    }
}

fn desktop_dir() -> std::path::PathBuf {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            if !s.is_empty() {
                return s.into();
            }
        }
    }
    std::env::var("USERPROFILE")
        .map(|h| std::path::Path::new(&h).join("Desktop"))
        .unwrap_or_else(|_| ".".into())
}

fn open_path(target: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", target])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn();
}

fn open_display_settings() {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", "ms-settings:display"])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn();
}

// ---------- main UI ----------

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.last_poll.elapsed() >= POLL_EVERY {
            self.poll();
        }
        self.check_confirms();
        // Switching to another GPU cancels the check.
        self.no_signal.take_if(|c| c.adapter != self.selected);
        let current = self.seen_on(self.selected);
        if let Some(c) = &mut self.no_signal {
            let before = c.step;
            c.update(Instant::now(), &current);
            if c.step != before {
                self.alerts.push(match c.step {
                    Step::Appeared | Step::Swapping(Swap::KnownGood) => Alert::Good,
                    _ => Alert::Bad,
                });
            }
        }
        // Handy when you're behind the PC swapping cables: a chime (good) or an
        // error sound (bad), plus a taskbar flash.
        let alerts = std::mem::take(&mut self.alerts);
        if let Some(worst) = alerts.iter().copied().max_by_key(|a| *a == Alert::Bad) {
            if self.sound {
                use windows::Win32::UI::WindowsAndMessaging::{MB_ICONASTERISK, MB_ICONHAND};
                let kind = if worst == Alert::Bad {
                    MB_ICONHAND
                } else {
                    MB_ICONASTERISK
                };
                unsafe {
                    let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(kind);
                }
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                if worst == Alert::Bad {
                    egui::UserAttentionType::Critical
                } else {
                    egui::UserAttentionType::Informational
                },
            ));
        }
        // Poll faster while a prompt is open so its answer shows up at once.
        ctx.request_repaint_after(if self.pending.is_empty() && self.no_signal.is_none() {
            POLL_EVERY
        } else {
            Duration::from_millis(200)
        });
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        fit_to_window(ui.ctx());
        ui.painter().rect_filled(ui.max_rect(), 0.0, BG);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                Frame::new()
                    .inner_margin(Margin::symmetric(28, 22))
                    .show(ui, |ui| {
                        self.header(ui);
                        if let Some(e) = &self.error {
                            card(Color32::from_rgb(40, 20, 22)).show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "Could not read display configuration: {e}"
                                    ))
                                    .color(RED),
                                );
                            });
                        }
                        let gpu = self
                            .gpus
                            .iter()
                            .find(|g| g.adapter == self.selected)
                            .cloned();
                        match gpu {
                            Some(gpu) => {
                                self.summary(ui, &gpu);
                                self.connected_now(ui, &gpu);
                                self.nothing_shows_up(ui, &gpu);
                                self.verified_list(ui, &gpu);
                                self.details(ui, &gpu);
                            }
                            None => {
                                card(PANEL).show(ui, |ui| {
                                    ui.label(
                                        RichText::new(
                                            "No graphics card with display outputs was found.",
                                        )
                                        .color(MUTED),
                                    );
                                });
                            }
                        }
                    });
            });
    }
}

impl App {
    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
            ui.painter()
                .rect_filled(r, 9.0, ACCENT.gamma_multiply(0.18));
            for i in 0..3 {
                let x = r.left() + 9.0 + i as f32 * 8.0;
                let h = 8.0 + i as f32 * 4.0;
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(x, r.bottom() - 9.0 - h),
                        egui::pos2(x + 5.0, r.bottom() - 9.0),
                    ),
                    1.5,
                    ACCENT,
                );
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new("Port Check").size(22.0).strong());
                ui.label(
                    RichText::new("Graphics card display-output tester")
                        .size(12.5)
                        .color(MUTED),
                );
            });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        Button::new(
                            RichText::new("Save report")
                                .color(Color32::from_rgb(10, 20, 12))
                                .strong(),
                        )
                        .fill(ACCENT),
                    )
                    .on_hover_text("Save an HTML summary of this test to the Desktop")
                    .clicked()
                {
                    if let Some(g) = self
                        .gpus
                        .iter()
                        .find(|g| g.adapter == self.selected)
                        .cloned()
                    {
                        self.save_report(&g);
                    }
                }
                ui.checkbox(&mut self.sound, "Sound")
                    .on_hover_text("Chime when a port works, error sound when it doesn't");
                ui.checkbox(&mut self.confirm_each, "Confirm picture").on_hover_text(
                    "When a new port lights up, ask on that monitor whether the picture shows. \
                     No answer in 20 seconds = no picture (the monitor is probably rejecting the signal).",
                );
                if ui
                    .add(Button::new("Reset test"))
                    .on_hover_text("Clear the verified ports and start over")
                    .clicked()
                {
                    self.verified.clear();
                    self.dead.clear();
                    self.no_signal = None;
                    self.push_log("Test reset".into(), MUTED);
                }
                let visible: Vec<((u32, i32), String)> = self
                    .visible_gpus()
                    .iter()
                    .map(|g| (g.adapter, g.name.clone()))
                    .collect();
                if visible.len() > 1 {
                    let cur = visible
                        .iter()
                        .find(|(a, _)| *a == self.selected)
                        .map(|(_, n)| n.clone())
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt("gpu")
                        .selected_text(cur)
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            for (a, n) in &visible {
                                ui.selectable_value(&mut self.selected, *a, n);
                            }
                        });
                }
                if self.gpus.iter().any(|g| g.vendor != VENDOR_NVIDIA)
                    && self.gpus.iter().any(|g| g.vendor == VENDOR_NVIDIA)
                {
                    if ui
                        .checkbox(&mut self.show_all_gpus, "Show other GPUs")
                        .changed()
                        && !self.show_all_gpus
                    {
                        if let Some(g) = self.gpus.iter().find(|g| g.vendor == VENDOR_NVIDIA) {
                            self.selected = g.adapter;
                        }
                    }
                }
            });
        });
        ui.add_space(8.0);
    }

    /// Ports of one GPU that have a monitor right now.
    fn seen_on(&self, adapter: (u32, i32)) -> BTreeSet<PortKey> {
        self.seen
            .keys()
            .filter(|k| k.adapter == adapter)
            .copied()
            .collect()
    }

    fn dead_for(&self, gpu: &Gpu) -> Vec<&DeadPort> {
        self.dead
            .iter()
            .filter(|d| d.adapter == gpu.adapter)
            .collect()
    }

    fn verified_for(&self, gpu: &Gpu) -> Vec<(&PortKey, &Verified)> {
        let mut v: Vec<_> = self
            .verified
            .iter()
            .filter(|(k, _)| k.adapter == gpu.adapter)
            .collect();
        v.sort_by_key(|(_, v)| v.order);
        v
    }

    fn summary(&mut self, ui: &mut egui::Ui, gpu: &Gpu) {
        let kinds_verified: Vec<ConnectorKind> = self
            .verified_for(gpu)
            .iter()
            .filter(|(_, v)| v.state.counts())
            .map(|(_, v)| v.kind)
            .collect();
        let problems: Vec<String> = self
            .verified_for(gpu)
            .iter()
            .filter(|(_, v)| v.state.bad())
            .map(|(_, v)| {
                format!(
                    "Port {} ({}, {})",
                    letter(v.order),
                    v.kind.label(),
                    v.state.label()
                )
            })
            .collect();
        let dead: Vec<ConnectorKind> = self.dead_for(gpu).iter().map(|d| d.kind).collect();
        let count = |k: ConnectorKind| kinds_verified.iter().filter(|v| **v == k).count() as u32;
        let total_expected: u32 = self.expected.values().sum();
        let done: u32 = self.expected.iter().map(|(k, n)| count(*k).min(*n)).sum();

        card(PANEL).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                progress_ring(ui, done, total_expected);
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.add_space(4.0);
                    ui.label(RichText::new(&gpu.name).size(20.0).strong());
                    let vram = if gpu.vram_mb > 0 { format!("{:.0} GB VRAM  ·  ", gpu.vram_mb as f64 / 1024.0) } else { String::new() };
                    ui.label(RichText::new(format!(
                        "{vram}{}{} outputs reported by the driver",
                        gpu.driver_label().map(|d| format!("Driver {d}  ·  ")).unwrap_or_default(),
                        gpu.ports.len()
                    )).size(12.5).color(MUTED));
                    ui.add_space(8.0);

                    let kinds: Vec<ConnectorKind> = self.expected.keys().copied().collect();
                    for k in kinds {
                        let got = count(k);
                        let n = self.expected[&k];
                        let bad = dead.iter().filter(|d| **d == k).count() as u32;
                        ui.horizontal(|ui| {
                            ui.add_sized([110.0, 22.0], egui::Label::new(RichText::new(k.label()).color(kind_color(k)).strong()));
                            for i in 0..n.max(got + bad) {
                                let color = if i < got { GREEN } else if i < got + bad { RED } else { FAINT };
                                dot(ui, color, i < got + bad);
                            }
                            let status = if got >= n && n > 0 { RichText::new("all working").color(GREEN) } else { RichText::new(format!("{got} of {n} tested")).color(MUTED) };
                            ui.label(status.size(12.5));
                            if bad > 0 {
                                ui.label(RichText::new(format!("{bad} with no signal")).size(12.5).color(RED));
                            }
                            ui.add_space(6.0);
                            let e = self.expected.get_mut(&k).unwrap();
                            if ui.add(Button::new("−").min_size(vec2(26.0, 22.0))).on_hover_text("Fewer ports of this type on the card").clicked() && *e > 0 {
                                *e -= 1;
                            }
                            if ui.add(Button::new("+").min_size(vec2(26.0, 22.0))).on_hover_text("More ports of this type on the card").clicked() && *e < 8 {
                                *e += 1;
                            }
                        });
                    }
                    let extra: u32 = kinds_verified.iter().filter(|v| !self.expected.contains_key(v)).count() as u32;
                    if extra > 0 {
                        ui.label(RichText::new(format!("+ {extra} other output(s) verified")).size(12.5).color(MUTED));
                    }
                    ui.label(
                        RichText::new("Set the counts to match the ports on the back of the card (most RTX 4060 Ti: 3 DP + 1 HDMI).")
                            .size(11.5)
                            .color(FAINT),
                    );
                });
            });

            if !dead.is_empty() {
                ui.add_space(6.0);
                Frame::new().fill(RED.gamma_multiply(0.12)).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let names: Vec<&str> = dead.iter().map(|k| k.label()).collect();
                    ui.label(
                        RichText::new(format!(
                            "No signal from {} port(s): {}. The same cable and monitor worked on another port, so the port itself is the likely cause.",
                            dead.len(),
                            names.join(", ")
                        ))
                        .color(RED)
                        .strong(),
                    );
                });
            }
            if !problems.is_empty() {
                ui.add_space(6.0);
                Frame::new().fill(RED.gamma_multiply(0.12)).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(format!(
                            "Not working: {}. Check the monitor's input source, then try another cable and avoid passive adapters before blaming the card.",
                            problems.join(", ")
                        ))
                        .color(RED)
                        .strong(),
                    );
                });
            } else if dead.is_empty() && done >= total_expected && total_expected > 0 {
                ui.add_space(6.0);
                Frame::new().fill(GREEN.gamma_multiply(0.12)).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("✔  Every expected port delivered a picture. The card's outputs are working.").color(GREEN).strong());
                });
            } else {
                ui.add_space(6.0);
                Frame::new().fill(PANEL_2).corner_radius(10).inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(
                            "How to test: plug a monitor into one port, wait for it to light up here, open the test pattern, \
                             then move the cable to the next port. Repeat until every port is green.",
                        )
                        .size(12.5)
                        .color(MUTED),
                    );
                });
            }
        });
    }

    fn connected_now(&mut self, ui: &mut egui::Ui, gpu: &Gpu) {
        let connected: Vec<&Port> = gpu.ports.iter().filter(|p| p.connected).collect();
        section_title(ui, "Connected now", "updates live every second");
        if connected.is_empty() {
            card(PANEL).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("No monitor detected on this card")
                            .size(15.0)
                            .color(MUTED),
                    );
                    ui.label(
                        RichText::new(
                            "Plug a monitor into any port. It will appear here automatically.",
                        )
                        .size(12.5)
                        .color(FAINT),
                    );
                    ui.add_space(10.0);
                });
            });
            return;
        }
        let mut recheck: Option<Port> = None;
        // As many equal columns as fit, stretched to fill the full width.
        const MIN_CARD: f32 = 380.0;
        let gap = ui.spacing().item_spacing.x;
        let avail = ui.available_width();
        let fit = ((avail + gap) / (MIN_CARD + gap)).floor().max(1.0) as usize;
        let cols = fit.min(connected.len().max(2));
        let card_width = (avail - gap * (cols - 1) as f32) / cols as f32;
        for row in connected.chunks(cols) {
            ui.horizontal_top(|ui| {
                for p in row {
                    if self.port_card(ui, p, card_width) {
                        recheck = Some((*p).clone());
                    }
                }
            });
        }
        if let Some(p) = recheck {
            self.start_confirm(&p);
        }
    }

    fn port_card(&self, ui: &mut egui::Ui, p: &Port, width: f32) -> bool {
        let kc = kind_color(p.kind);
        let v = self.verified.get(&p.key);
        let state = v.map(|v| v.state);
        let flaps = self.flaps.get(&p.key).map(|t| t.len()).unwrap_or(0);
        let warnings = diagnose(p, flaps);
        let mut recheck = false;
        card(PANEL).show(ui, |ui| {
            ui.set_width(width - 38.0); // minus the card's margins and border
            ui.vertical(|ui| {
            ui.horizontal(|ui| {
                pill(ui, p.kind.short(), kc);
                let title = match v {
                    Some(v) => format!("{} · Port {}", p.kind.label(), letter(v.order)),
                    None => p.kind.label().to_string(),
                };
                ui.label(RichText::new(title).size(15.0).strong());
            });
            ui.add_space(2.0);
            ui.label(RichText::new(p.monitor.clone().unwrap_or_default()).size(14.0));
            match &p.active {
                Some(m) if m.width > 0 => {
                    ui.label(RichText::new(format!("{}  ·  {}", mode_text(m), m.gdi_name.trim_start_matches(r"\\.\"))).size(12.5).color(MUTED));
                    let ct = color_text(p);
                    if !ct.is_empty() {
                        ui.label(RichText::new(ct).size(12.5).color(MUTED));
                    }
                    if state == Some(PortState::NoPicture) {
                        ui.label(
                            RichText::new(
                                "Windows sends a signal but no picture was confirmed. Check the monitor's input \
                                 source; the monitor may be rejecting the signal, or the cable/adapter is failing.",
                            )
                            .size(12.5)
                            .color(RED),
                        );
                    }
                    warning_list(ui, &warnings);
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        match state {
                            Some(s) if s != PortState::Unconfirmed => pill(ui, s.label(), s.color()),
                            _ => pill(ui, "Signal OK", GREEN),
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let b = Button::new(RichText::new("Test pattern").color(Color32::from_rgb(10, 20, 12)).strong())
                                .fill(ACCENT)
                                .corner_radius(8);
                            if ui.add(b).on_hover_text("Full-screen colour test on this monitor (Esc to close)").clicked() {
                                pattern::open(pattern::PatternRequest {
                                    x: m.x,
                                    y: m.y,
                                    width: m.width,
                                    height: m.height,
                                    title: format!(
                                        "{}{}  ·  {}",
                                        p.kind.label(),
                                        v.map(|v| format!(" · Port {}", letter(v.order))).unwrap_or_default(),
                                        p.monitor.clone().unwrap_or_default()
                                    ),
                                    subtitle: format!("{}  —  if you can read this, the port works", mode_text(m)),
                                    start_mode: 0,
                                    confirm: None,
                                });
                            }
                            if state != Some(PortState::Waiting)
                                && ui
                                    .button("Check picture")
                                    .on_hover_text("Ask on that monitor whether the picture shows (20 s)")
                                    .clicked()
                            {
                                recheck = true;
                            }
                        });
                    });
                }
                _ => {
                    ui.label(
                        RichText::new("Windows sees the monitor but is not sending a picture to it (disabled or duplicated display).")
                            .size(12.5)
                            .color(MUTED),
                    );
                    warning_list(ui, &warnings);
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        pill(ui, "Detected · no picture", AMBER);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Display settings").on_hover_text("Choose 'Extend these displays' for this monitor").clicked() {
                                open_display_settings();
                            }
                        });
                    });
                }
            }
            });
        });
        recheck
    }

    /// Button + guided check for a port where a plugged-in monitor isn't detected.
    fn nothing_shows_up(&mut self, ui: &mut egui::Ui, gpu: &Gpu) {
        let primary = |text: &str| {
            Button::new(
                RichText::new(text)
                    .color(Color32::from_rgb(10, 20, 12))
                    .strong(),
            )
            .fill(ACCENT)
        };
        let Some(mut check) = self.no_signal.take() else {
            if ui
                .button("Plugged in a monitor and nothing shows up?")
                .on_hover_text(
                    "Find out whether the port or the cable is to blame, and record a dead port",
                )
                .clicked()
            {
                let good = self
                    .verified_for(gpu)
                    .iter()
                    .filter(|(_, v)| v.state.counts())
                    .map(|(k, _)| **k)
                    .collect();
                self.no_signal = Some(NoSignal::new(
                    gpu.adapter,
                    ConnectorKind::DisplayPort,
                    self.seen_on(gpu.adapter),
                    good,
                ));
            }
            return;
        };

        let name = check.kind.label();
        let mut close = false;
        let mut record = false;
        card(PANEL).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let title = |ui: &mut egui::Ui, t: &str, c: Color32| {
                ui.label(RichText::new(t).size(15.0).strong().color(c));
            };
            let body = |ui: &mut egui::Ui, t: &str| {
                ui.label(RichText::new(t).size(12.5).color(MUTED));
            };
            match check.step {
                Step::Choose => {
                    title(ui, "Which type of port shows nothing?", TEXT);
                    ui.horizontal(|ui| {
                        for k in self.expected.keys() {
                            ui.selectable_value(&mut check.kind, *k, k.label());
                        }
                    });
                    body(
                        ui,
                        "Leave the cable in that port, with the monitor turned on and set to the right input. \
                         Only have one monitor? Put it back on a port that works and use the second button.",
                    );
                    ui.horizontal(|ui| {
                        if ui.add(primary("Start check")).clicked() {
                            check.step = Step::Waiting { since: Instant::now() };
                        }
                        if ui.button("I already tried the same cable on another port").clicked() {
                            check.step = Step::Swapping(Swap::Nothing);
                        }
                        close |= ui.button("Cancel").clicked();
                    });
                }
                Step::Waiting { since } => {
                    let left = nosignal::WAIT.saturating_sub(since.elapsed()).as_secs() + 1;
                    title(ui, &format!("Looking for a monitor on the {name} port… {left} s"), AMBER);
                    body(ui, "Push the plug in firmly at both ends and check that the monitor is on.");
                    close |= ui.button("Cancel").clicked();
                }
                Step::Swapping(found) => {
                    match found {
                        Swap::Nothing => {
                            title(ui, "Try the same cable and monitor on a port that works", TEXT);
                            body(
                                ui,
                                "Move that same cable, with the same monitor, to a port that already worked. \
                                 Does the picture show there?",
                            );
                        }
                        Swap::KnownGood => {
                            title(ui, "The monitor appeared on a port that works", GREEN);
                            body(
                                ui,
                                "If it's the same cable and monitor, they're fine and the other port is the likely \
                                 cause. Is it the same cable and monitor?",
                            );
                        }
                        Swap::Untested => {
                            title(ui, "A monitor appeared on a port that hadn't been tested", AMBER);
                            body(
                                ui,
                                "If it's the same port as before, it works after all: cancel this check. If you \
                                 moved the same cable to a different port, the first port is the likely cause.",
                            );
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.add(primary("It works on the other port")).clicked() {
                            record = true;
                            check.step = Step::PortFailed;
                        }
                        if ui.button("It doesn't work there either").clicked() {
                            check.step = Step::CableSuspect;
                        }
                        close |= ui.button("Cancel").clicked();
                    });
                }
                Step::Appeared => {
                    title(ui, "The monitor showed up: the port works", GREEN);
                    body(ui, "It just took a while to answer. Nothing was recorded as failed.");
                    close |= ui.button("Close").clicked();
                }
                Step::PortFailed => {
                    title(ui, &format!("{name} port recorded as not working"), RED);
                    body(
                        ui,
                        "It's in the list below and in the report. Before blaming the card, check the port for dust \
                         or bent pins and try once more with the PC turned off and on again.",
                    );
                    close |= ui.button("Close").clicked();
                }
                Step::CableSuspect => {
                    title(ui, "The cable, adapter or monitor is the likely cause", AMBER);
                    body(
                        ui,
                        "It fails on a port that works, so this says nothing bad about the card. The port was not \
                         recorded as failed. Test it again with another cable and without adapters.",
                    );
                    close |= ui.button("Close").clicked();
                }
            }
        });
        if record {
            self.dead.push(DeadPort {
                adapter: gpu.adapter,
                kind: check.kind,
                at: now_hms(),
            });
            self.push_log(
                format!("{name} port recorded as not working: {DEAD_NOTE}"),
                RED,
            );
        }
        if !close {
            self.no_signal = Some(check);
        }
    }

    fn verified_list(&mut self, ui: &mut egui::Ui, gpu: &Gpu) {
        let rows: Vec<(
            PortKey,
            usize,
            ConnectorKind,
            String,
            String,
            PortState,
            Vec<String>,
        )> = self
            .verified_for(gpu)
            .iter()
            .map(|(k, v)| {
                let extra = if v.color.is_empty() {
                    String::new()
                } else {
                    format!("  ·  {}", v.color)
                };
                (
                    **k,
                    v.order,
                    v.kind,
                    format!("{}  ·  {}{extra}", v.monitor, v.mode),
                    v.at.clone(),
                    v.state,
                    v.warnings.clone(),
                )
            })
            .collect();
        section_title(ui, "Tested ports", "each port checked during this test");
        let mut toggle: Option<PortKey> = None;
        let dead: Vec<(usize, ConnectorKind, String)> = self
            .dead
            .iter()
            .enumerate()
            .filter(|(_, d)| d.adapter == gpu.adapter)
            .map(|(i, d)| (i, d.kind, d.at.clone()))
            .collect();
        let mut remove_dead: Option<usize> = None;
        card(PANEL).show(ui, |ui| {
            ui.set_width(ui.available_width());
            if rows.is_empty() && dead.is_empty() {
                ui.label(RichText::new("Nothing tested yet.").color(FAINT));
                return;
            }
            for (i, (key, order, kind, desc, at, state, warnings)) in rows.iter().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                let problem = &state.bad();
                let tone = state.color();
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 14.0, tone.gamma_multiply(0.16));
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, letter(*order), FontId::proportional(14.0), tone);
                    ui.label(RichText::new(format!("Port {}", letter(*order))).strong());
                    pill(ui, kind.label(), kind_color(*kind));
                    ui.label(RichText::new(desc).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let label = if *problem { "Clear problem" } else { "Mark problem" };
                        if ui
                            .add(Button::new(RichText::new(label).size(12.0)))
                            .on_hover_text("Saw flicker, artifacts or drop-outs on this port? Mark it so the result shows it.")
                            .clicked()
                        {
                            toggle = Some(*key);
                        }
                        ui.label(RichText::new(format!("verified {at}")).size(12.0).color(FAINT));
                        pill(ui, state.label(), state.color());
                        if !*problem && gpu.ports.iter().any(|p| p.key == *key && p.connected) {
                            pill(ui, "connected", GREEN);
                        }
                    });
                });
                if !warnings.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(40.0);
                        ui.vertical(|ui| warning_list(ui, warnings));
                    });
                }
            }
            for (i, (index, kind, at)) in dead.iter().enumerate() {
                if i > 0 || !rows.is_empty() {
                    ui.separator();
                }
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 14.0, RED.gamma_multiply(0.16));
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, "!", FontId::proportional(14.0), RED);
                    ui.label(RichText::new("Dead port").strong());
                    pill(ui, kind.label(), kind_color(*kind));
                    ui.label(RichText::new("Nothing detected").color(MUTED)).on_hover_text(DEAD_NOTE);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(Button::new(RichText::new("Remove").size(12.0)))
                            .on_hover_text("Recorded by mistake, or the port works now")
                            .clicked()
                        {
                            remove_dead = Some(*index);
                        }
                        ui.label(RichText::new(format!("recorded {at}")).size(12.0).color(FAINT));
                        pill(ui, "no signal", RED);
                    });
                });
            }
        });
        if let Some(i) = remove_dead {
            let d = self.dead.remove(i);
            self.push_log(
                format!("{} port removed from the failed ports", d.kind.label()),
                MUTED,
            );
        }
        if let Some(k) = toggle {
            if let Some(v) = self.verified.get_mut(&k) {
                v.state = if v.state.bad() {
                    PortState::Unconfirmed
                } else {
                    PortState::Problem
                };
                let msg = if v.state.bad() {
                    "marked as faulty"
                } else {
                    "problem cleared"
                };
                let (o, kind) = (v.order, v.kind.label());
                self.push_log(
                    format!("Port {} ({kind}) {msg}", letter(o)),
                    if msg == "problem cleared" { MUTED } else { RED },
                );
            }
        }
    }

    /// Writes an HTML report of this test to the Desktop and opens it.
    fn save_report(&mut self, gpu: &Gpu) {
        let esc = |t: &str| {
            t.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let verified = self.verified_for(gpu);
        let dead = self.dead_for(gpu);
        let problems = verified.iter().filter(|(_, v)| v.state.bad()).count() + dead.len();
        let ok_kind = |k: ConnectorKind| {
            verified
                .iter()
                .filter(|(_, v)| v.kind == k && v.state.counts())
                .count() as u32
        };
        let total: u32 = self.expected.values().sum();
        let done: u32 = self.expected.iter().map(|(k, n)| ok_kind(*k).min(*n)).sum();
        let (verdict, vclass) = if problems > 0 {
            (format!("{problems} port(s) not working"), "bad")
        } else if done >= total && total > 0 {
            ("All expected ports work".to_string(), "good")
        } else {
            (
                format!("Incomplete: {done} of {total} ports verified"),
                "warn",
            )
        };

        let mut rows = String::new();
        for (_, v) in &verified {
            rows += &format!(
                "<tr><td><b>Port {}</b></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td class=\"{}\">{}</td><td class=\"muted\">{}</td></tr>\n",
                letter(v.order),
                v.kind.label(),
                esc(&v.monitor),
                esc(&v.mode),
                esc(&v.color),
                v.at,
                match v.state {
                    s if s.bad() => "bad",
                    PortState::Waiting => "warn",
                    _ => "good",
                },
                v.state.label(),
                esc(&v.warnings.join(" "))
            );
        }
        for d in &dead {
            rows += &format!(
                "<tr><td><b>Dead port</b></td><td>{}</td><td>-</td><td>-</td><td>-</td><td>{}</td><td class=\"bad\">no signal</td><td class=\"muted\">{}</td></tr>\n",
                d.kind.label(),
                d.at,
                DEAD_NOTE
            );
        }
        if rows.is_empty() {
            rows = "<tr><td colspan=8 class=muted>No port was verified.</td></tr>".into();
        }
        let expected: Vec<String> = self
            .expected
            .iter()
            .map(|(k, n)| format!("{}: {} of {}", k.label(), ok_kind(*k).min(*n), n))
            .collect();
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let stamp = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute
        );
        let html = format!(
            r#"<!DOCTYPE html><html><head><meta charset="utf-8"><title>Port Check report</title><style>
body{{background:#0c0e12;color:#eaecf1;font:15px "Segoe UI",system-ui,sans-serif;margin:0;padding:40px}}
.wrap{{max-width:900px;margin:auto}} h1{{margin:0 0 4px;font-size:26px}} .muted{{color:#8a92a3}}
.card{{background:#15181f;border:1px solid #262b36;border-radius:14px;padding:20px 24px;margin:18px 0}}
.verdict{{font-size:20px;font-weight:700}} .good{{color:#4ade80}} .warn{{color:#fbbf24}} .bad{{color:#f87171}}
table{{width:100%;border-collapse:collapse}} th,td{{text-align:left;padding:9px 8px;border-bottom:1px solid #262b36}}
th{{color:#8a92a3;font-weight:600;font-size:13px}}</style></head><body><div class="wrap">
<h1>Port Check report</h1><div class="muted">{stamp} · Port Check v{ver}</div>
<div class="card"><div class="verdict {vclass}">{verdict}</div>
<p><b>{gpu}</b><br><span class="muted">Driver {drv} · {vram} · {outs} outputs reported by the driver</span></p>
<p class="muted">{expected}</p></div>
<div class="card"><table><tr><th>Port</th><th>Type</th><th>Monitor</th><th>Mode</th><th>Colour</th><th>Time</th><th>Result</th><th>Notes</th></tr>
{rows}</table></div>
<p class="muted">"Signal sent": Windows drives a signal through the port. "Picture confirmed": the tester saw the picture. "No picture": nobody confirmed a picture within 20 seconds, so the monitor probably rejected the signal or the cable/adapter failed. "Problem": the tester saw a bad picture. "No signal": nothing was detected on that port, but the same cable and monitor worked on another one.</p>
</div></body></html>"#,
            ver = env!("CARGO_PKG_VERSION"),
            gpu = esc(&gpu.name),
            drv = gpu.driver_label().unwrap_or_else(|| "unknown".into()),
            vram = format!("{:.0} GB VRAM", gpu.vram_mb as f64 / 1024.0),
            outs = gpu.ports.len(),
            expected = expected.join(" · "),
        );

        let file = format!(
            "PortCheck-report-{:04}{:02}{:02}-{:02}{:02}{:02}.html",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        );
        let path = desktop_dir().join(file);
        match std::fs::write(&path, html) {
            Ok(()) => {
                self.push_log(format!("Report saved to {}", path.display()), TEXT);
                open_path(&path.to_string_lossy());
            }
            Err(e) => self.push_log(format!("Could not save report: {e}"), RED),
        }
    }

    fn details(&self, ui: &mut egui::Ui, gpu: &Gpu) {
        ui.add_space(4.0);
        egui::CollapsingHeader::new(RichText::new("No picture? Troubleshooting").color(MUTED))
            .default_open(false)
            .show(ui, |ui| {
                card(PANEL).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (title, body) in [
                        (
                            "Nothing shows up here when you plug in",
                            "The port, cable or adapter isn't making contact, or the monitor is off. Push the plug \
                             in firmly, try another cable, and try the same cable on a port that already worked.",
                        ),
                        (
                            "It shows up here, but the monitor says \"No signal\"",
                            "Windows is sending a signal the monitor won't take. Select the right input on the \
                             monitor, lower the refresh rate in Windows, replace the cable, and avoid passive \
                             DisplayPort→HDMI adapters (use an active one for 4K/HDR). HDMI→DisplayPort needs an \
                             active, powered adapter.",
                        ),
                        (
                            "Lower resolution or refresh than the monitor supports",
                            "The cable or adapter can't carry enough bandwidth. Use a certified DisplayPort 1.4 or \
                             HDMI 2.1 (Ultra High Speed) cable without adapters.",
                        ),
                        (
                            "The picture keeps dropping out or flickers",
                            "Loose or damaged cable, or a worn port. Run the motion test pattern and wiggle the \
                             plug gently: if the picture cuts out, try another cable before blaming the port.",
                        ),
                    ] {
                        ui.label(RichText::new(title).strong());
                        ui.label(RichText::new(body).size(12.5).color(MUTED));
                        ui.add_space(4.0);
                    }
                });
            });
        egui::CollapsingHeader::new(RichText::new("Activity").color(MUTED))
            .default_open(true)
            .show(ui, |ui| {
                card(PANEL).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for l in self.log.iter().take(12) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&l.at).monospace().size(12.0).color(FAINT));
                            ui.label(RichText::new(&l.text).size(12.5).color(l.color));
                        });
                    }
                });
            });
        egui::CollapsingHeader::new(RichText::new(format!("All driver outputs ({})", gpu.ports.len())).color(MUTED))
            .default_open(false)
            .show(ui, |ui| {
                card(PANEL).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(
                            "The driver can list more outputs than the card has physical ports (e.g. a DisplayPort that also \
                             supports HDMI/DVI adapters). The type of an empty output is only a guess — that's why ports are \
                             verified by moving the cable.",
                        )
                        .size(12.0)
                        .color(FAINT),
                    );
                    ui.add_space(4.0);
                    let seen_ids: BTreeSet<u32> = self.verified.keys().filter(|k| k.adapter == gpu.adapter).map(|k| k.target).collect();
                    egui::Grid::new("raw").num_columns(4).spacing(vec2(24.0, 6.0)).striped(true).show(ui, |ui| {
                        for h in ["Output id", "Reported type", "State", "Monitor"] {
                            ui.label(RichText::new(h).size(12.0).color(MUTED).strong());
                        }
                        ui.end_row();
                        for p in &gpu.ports {
                            ui.label(RichText::new(format!("{:#06x}", p.key.target)).monospace().size(12.0));
                            ui.label(RichText::new(p.kind.label()).color(kind_color(p.kind)).size(12.5));
                            let (s, c) = match (&p.active, p.connected, seen_ids.contains(&p.key.target)) {
                                (Some(_), _, _) => ("active", GREEN),
                                (None, true, _) => ("detected", AMBER),
                                (None, false, true) => ("empty · verified", FAINT),
                                _ => ("empty", FAINT),
                            };
                            ui.label(RichText::new(s).color(c).size(12.5));
                            ui.label(RichText::new(p.monitor.clone().unwrap_or_else(|| "—".into())).size(12.5).color(MUTED));
                            ui.end_row();
                        }
                    });
                });
            });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Port Check — GPU display output tester")
            .with_inner_size(DESIGN_SIZE)
            .with_min_inner_size(DESIGN_SIZE * MIN_ZOOM)
            .with_icon(egui::IconData {
                rgba: include_bytes!("../assets/icon_64.rgba").to_vec(),
                width: 64,
                height: 64,
            }),
        ..Default::default()
    };
    eframe::run_native(
        "Port Check",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_follows_window_size() {
        assert_eq!(zoom_for(DESIGN_SIZE), 1.0);
        assert_eq!(zoom_for(DESIGN_SIZE * MIN_ZOOM), MIN_ZOOM);
        assert_eq!(zoom_for(vec2(300.0, 200.0)), MIN_ZOOM);
        assert_eq!(zoom_for(vec2(7680.0, 4320.0)), MAX_ZOOM);
        // Maximized on 1080p and 1440p: height is the limit, so nothing is cut off.
        assert_eq!(zoom_for(vec2(1920.0, 1009.0)), 1.25);
        assert_eq!(zoom_for(vec2(2560.0, 1369.0)), 1.75);
    }
}
