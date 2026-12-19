#![windows_subsystem = "windows"]

mod bracket;
mod guide;
mod nosignal;

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::{PI, TAU};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Button, Color32, CornerRadius, FontId, Frame, Layout, Margin, RichText,
    Sense, Shape, Stroke, Vec2, vec2,
};
use gpu_port_check::display::{
    self, ActiveMode, ColorInfo, ConnectorKind, Gpu, Port, PortKey, VENDOR_NVIDIA,
};
use gpu_port_check::lang::{set_spanish, spanish, system_is_spanish, tr};
use gpu_port_check::pattern::{self, ConfirmResult};
use gpu_port_check::{profile, trf};

use bracket::{Bracket, Occupant};
use eframe::egui::containers::menu::{MenuButton, MenuConfig};
use guide::{Next, Plugged, PortState, Tally};

use nosignal::{NoSignal, Step, Swap};

// ---------- palette ----------
const BG: Color32 = Color32::from_rgb(12, 14, 18);
const PANEL: Color32 = Color32::from_rgb(21, 24, 31);
const PANEL_2: Color32 = Color32::from_rgb(28, 32, 41);
const BORDER: Color32 = Color32::from_rgb(38, 43, 54);
const TEXT: Color32 = Color32::from_rgb(234, 236, 241);
const MUTED: Color32 = Color32::from_rgb(166, 174, 190);
const FAINT: Color32 = Color32::from_rgb(136, 144, 160);
const GREEN: Color32 = Color32::from_rgb(74, 222, 128);
const AMBER: Color32 = Color32::from_rgb(251, 191, 36);
const RED: Color32 = Color32::from_rgb(248, 113, 113);
const ACCENT: Color32 = Color32::from_rgb(118, 214, 120);

/// Smallest text size used in the app.
const SMALL: f32 = 13.0;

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
fn color_text(c: Option<ColorInfo>) -> String {
    let Some(c) = c else {
        return String::new();
    };
    let bits = c.bits_per_channel;
    if c.hdr_enabled {
        trf!(
            "{bits}-bit colour  ·  HDR on",
            "Color de {bits} bits  ·  HDR activo"
        )
    } else {
        trf!("{bits}-bit colour", "Color de {bits} bits")
    }
}

fn now_hms() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

fn letter(i: usize) -> String {
    char::from(b'A' + (i % 26) as u8).to_string()
}

fn state_label(s: PortState) -> &'static str {
    match s {
        PortState::Unconfirmed => tr("not confirmed yet", "sin confirmar"),
        PortState::Waiting => tr("waiting for answer", "esperando respuesta"),
        PortState::Confirmed => tr("picture confirmed", "imagen confirmada"),
        PortState::NoPicture => tr("no picture", "sin imagen"),
        PortState::Problem => tr("problem", "con problema"),
    }
}

fn state_color(s: PortState) -> Color32 {
    match s {
        PortState::Confirmed => GREEN,
        PortState::Unconfirmed | PortState::Waiting => AMBER,
        PortState::NoPicture | PortState::Problem => RED,
    }
}

/// Signs of a cable / adapter / monitor problem that Windows can see.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Warning {
    Edid,
    Adapter(ConnectorKind),
    /// Signal and native resolution, when the signal is lower.
    Resolution((u32, u32), (u32, u32)),
    /// Current and native refresh rate, when the current one is lower.
    Refresh(u32, u32),
    /// Times the connection changed in the last minute.
    Unstable(usize),
}

impl Warning {
    fn text(&self) -> String {
        let cause = tr(
            "A cable or adapter without enough bandwidth often causes this (or it was lowered in Windows settings).",
            "Suele pasar cuando el cable o adaptador no tiene suficiente ancho de banda (o se bajó en los ajustes de Windows).",
        );
        match *self {
            Self::Edid => tr(
                "The monitor's identity (EDID) couldn't be read. Usually a damaged cable, a cheap passive adapter or a loose plug.",
                "No se pudo leer la identidad del monitor (EDID). Suele ser un cable dañado, un adaptador pasivo barato o un conector flojo.",
            )
            .into(),
            Self::Adapter(k) => {
                let k = k.label();
                trf!(
                    "Connected as {k}. If you're using a passive adapter, it can limit the resolution or give no signal at all.",
                    "Conectado como {k}. Si usas un adaptador pasivo, puede limitar la resolución o no dar señal."
                )
            }
            Self::Resolution((w, h), (nw, nh)) => trf!(
                "The signal is {w}×{h}, below the monitor's native {nw}×{nh}. {cause}",
                "La señal es {w}×{h}, menor que la nativa del monitor, {nw}×{nh}. {cause}"
            ),
            Self::Refresh(hz, native) => trf!(
                "{hz} Hz is below the monitor's {native} Hz. {cause}",
                "{hz} Hz es menos que los {native} Hz del monitor. {cause}"
            ),
            Self::Unstable(n) => trf!(
                "The connection changed {n} times in the last minute. Reseat or replace the cable or adapter.",
                "La conexión cambió {n} veces en el último minuto. Reconecta o cambia el cable o adaptador."
            ),
        }
    }
}

fn diagnose(p: &Port, flaps: usize) -> Vec<Warning> {
    let mut out = Vec::new();
    if p.connected && !p.edid_ok {
        out.push(Warning::Edid);
    }
    if matches!(p.kind, ConnectorKind::Dvi | ConnectorKind::Vga) {
        out.push(Warning::Adapter(p.kind));
    }
    if let (Some(m), Some(n)) = (&p.active, &p.native) {
        if (m.signal_width as u64) * (m.signal_height as u64) < (n.width as u64) * (n.height as u64)
        {
            out.push(Warning::Resolution(
                (m.signal_width, m.signal_height),
                (n.width, n.height),
            ));
        }
        if n.refresh_hz > 0.0 && m.refresh_hz + 1.5 < n.refresh_hz {
            out.push(Warning::Refresh(
                m.refresh_hz.round() as u32,
                n.refresh_hz.round() as u32,
            ));
        }
    }
    if flaps >= 3 {
        out.push(Warning::Unstable(flaps));
    }
    out
}

/// Adds a warning, replacing an older one of the same kind.
fn merge_warning(list: &mut Vec<Warning>, w: Warning) {
    let same = |o: &Warning| std::mem::discriminant(o) == std::mem::discriminant(&w);
    match list.iter_mut().find(|o| same(o)) {
        Some(o) => *o = w,
        None => list.push(w),
    }
}

struct Verified {
    order: usize,
    kind: ConnectorKind,
    monitor: String,
    mode: String,
    color: Option<ColorInfo>,
    state: PortState,
    /// Cable/adapter warnings seen on this port during the test.
    warnings: Vec<Warning>,
    at: String,
}

impl Verified {
    /// e.g. "Port A (DisplayPort)"
    fn name(&self) -> String {
        let (l, k) = (letter(self.order), self.kind.label());
        trf!("Port {l} ({k})", "Puerto {l} ({k})")
    }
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
    id: u32,
    adapter: (u32, i32),
    kind: ConnectorKind,
    at: String,
}

/// A button pressed on a port.
#[derive(Clone, Copy)]
enum PortAction {
    Check,
    ToggleProblem,
}

fn dead_note() -> &'static str {
    tr(
        "Nothing detected; the same cable and monitor worked on another port.",
        "No se detectó nada; el mismo cable y monitor funcionaron en otro puerto.",
    )
}

struct App {
    gpus: Vec<Gpu>,
    error: Option<String>,
    last_poll: Instant,
    selected: (u32, i32),
    show_all_gpus: bool,
    verified: BTreeMap<PortKey, Verified>,
    /// Ports each card should have: its model's usual layout, corrected by the user.
    layouts: BTreeMap<(u32, i32), BTreeMap<ConnectorKind, u32>>,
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
    /// The "start over?" dialog is open.
    ask_reset: bool,
    /// Drawing of the back of each card.
    brackets: BTreeMap<(u32, i32), Bracket>,
    /// The port counts and order are being edited.
    adjusting: bool,
    /// Show the activity log and the raw driver outputs.
    advanced: bool,
    next_dead_id: u32,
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
            layouts: BTreeMap::new(),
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
            ask_reset: false,
            brackets: BTreeMap::new(),
            adjusting: false,
            advanced: false,
            next_dead_id: 0,
        };
        app.poll();
        app.sync_brackets();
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

    /// Gives every tested port a place in its card's drawing.
    fn sync_brackets(&mut self) {
        for g in &self.gpus {
            let Some(layout) = self.layouts.get(&g.adapter) else {
                continue;
            };
            let mut live: Vec<(&PortKey, &Verified)> = self
                .verified
                .iter()
                .filter(|(k, _)| k.adapter == g.adapter)
                .collect();
            live.sort_by_key(|(_, v)| v.order);
            let mut tested: Vec<(Occupant, ConnectorKind)> = live
                .into_iter()
                .map(|(k, v)| (Occupant::Live(*k), v.kind))
                .collect();
            tested.extend(
                self.dead
                    .iter()
                    .filter(|d| d.adapter == g.adapter)
                    .map(|d| (Occupant::Dead(d.id), d.kind)),
            );
            self.brackets
                .entry(g.adapter)
                .or_default()
                .sync(layout, &tested);
        }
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
        for g in &self.gpus {
            self.layouts
                .entry(g.adapter)
                .or_insert_with(|| profile::layout_for(g.vendor, &g.name).ports);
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
                    trf!(
                        "Monitor connected on {}: {}",
                        "Monitor conectado en {}: {}",
                        p.kind.label(),
                        name
                    ),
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
                            color: p.color,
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
                            trf!(
                                "Port {} ({}): signal sent, asking on that monitor whether the picture shows",
                                "Puerto {} ({}): señal enviada, preguntando en ese monitor si se ve la imagen",
                                letter(order),
                                p.kind.label()
                            ),
                            AMBER,
                        ));
                        to_confirm.push(p.clone());
                    } else {
                        events.push((
                            trf!(
                                "Port {} ({}): signal sent · {}",
                                "Puerto {} ({}): señal enviada · {}",
                                letter(order),
                                p.kind.label(),
                                mode_text(m)
                            ),
                            AMBER,
                        ));
                        if !self.first_poll {
                            self.alerts.push(Alert::Good);
                        }
                    }
                }
                Some(v) => {
                    for w in &warnings {
                        merge_warning(&mut v.warnings, *w);
                    }
                    // Re-plugged without a confirmed picture: ask again.
                    if newly
                        && matches!(v.state, PortState::NoPicture | PortState::Unconfirmed)
                        && self.confirm_each
                    {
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
                        .unwrap_or(tr("a port", "un puerto"));
                    events.push((
                        trf!(
                            "Monitor disconnected from {kind} ({name})",
                            "Monitor desconectado de {kind} ({name})"
                        ),
                        MUTED,
                    ));
                    self.flaps.entry(*k).or_default().push(Instant::now());
                }
            }
        }
        for (t, c) in events {
            self.push_log(t, c);
        }
        if self.first_poll {
            self.push_log(
                tr("Watching all outputs", "Vigilando todas las salidas").into(),
                MUTED,
            );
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
            title: trf!(
                "{} · Port {}  ·  {}",
                "{} · Puerto {}  ·  {}",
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
            let port = v.name();
            let (state, msg, color, alert) = match r {
                Some(ConfirmResult::Yes) => (
                    PortState::Confirmed,
                    trf!("{port}: picture confirmed", "{port}: imagen confirmada"),
                    GREEN,
                    Some(Alert::Good),
                ),
                Some(ConfirmResult::Problem) => (
                    PortState::Problem,
                    trf!(
                        "{port}: picture shows but looks wrong",
                        "{port}: se ve imagen, pero mal"
                    ),
                    RED,
                    Some(Alert::Bad),
                ),
                Some(ConfirmResult::Timeout) if connected => (
                    PortState::NoPicture,
                    trf!(
                        "{port}: no answer, the monitor is probably not showing the signal",
                        "{port}: sin respuesta, el monitor probablemente no muestra la señal"
                    ),
                    RED,
                    Some(Alert::Bad),
                ),
                // Unplugged before answering, or the prompt was closed.
                _ => (
                    PortState::Unconfirmed,
                    trf!(
                        "{port}: picture not confirmed",
                        "{port}: imagen sin confirmar"
                    ),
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
            ui.label(RichText::new(text).size(SMALL).color(color).strong());
        });
}

/// Outline of a connector, roughly as it looks on the card.
fn socket(p: &egui::Painter, kind: ConnectorKind, c: egui::Pos2, color: Color32, used: bool) {
    let fill = if used {
        color.gamma_multiply(0.22)
    } else {
        Color32::from_rgb(18, 20, 27)
    };
    let stroke = Stroke::new(2.0, color);
    let poly = |pts: &[(f32, f32)]| {
        let pts = pts.iter().map(|(x, y)| c + vec2(*x, *y)).collect();
        p.add(Shape::convex_polygon(pts, fill, stroke));
    };
    match kind {
        // One corner cut off.
        ConnectorKind::DisplayPort => poly(&[
            (-26.0, -11.0),
            (26.0, -11.0),
            (26.0, 11.0),
            (-17.0, 11.0),
            (-26.0, 2.0),
        ]),
        ConnectorKind::Hdmi => poly(&[
            (-24.0, -10.0),
            (24.0, -10.0),
            (24.0, 3.0),
            (16.0, 11.0),
            (-16.0, 11.0),
            (-24.0, 3.0),
        ]),
        ConnectorKind::Vga => poly(&[(-25.0, -12.0), (25.0, -12.0), (20.0, 12.0), (-20.0, 12.0)]),
        ConnectorKind::UsbC => {
            let r = egui::Rect::from_center_size(c, vec2(40.0, 18.0));
            p.rect(r, 9.0, fill, stroke, egui::StrokeKind::Middle);
        }
        _ => {
            let r = egui::Rect::from_center_size(c, vec2(68.0, 24.0));
            p.rect(r, 4.0, fill, stroke, egui::StrokeKind::Middle);
        }
    }
}

fn section_title(ui: &mut egui::Ui, title: &str, hint: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(15.0).strong());
        if !hint.is_empty() {
            ui.label(RichText::new(hint).size(SMALL).color(MUTED));
        }
    });
}

/// Green = picture confirmed, amber = signal sent but not confirmed yet.
fn progress_ring(ui: &mut egui::Ui, confirmed: u32, unconfirmed: u32, total: u32) {
    let size = 128.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let r = size / 2.0 - 9.0;
    p.circle_stroke(c, r, Stroke::new(10.0, PANEL_2));
    let arc = |from: u32, to: u32, color: Color32| {
        if to <= from || total == 0 {
            return;
        }
        let n = 96;
        let frac = |v: u32| v as f32 / total as f32;
        let pts: Vec<_> = (0..=n)
            .map(|i| {
                let f = frac(from) + (frac(to) - frac(from)) * i as f32 / n as f32;
                let a = -PI / 2.0 + TAU * f;
                c + vec2(a.cos(), a.sin()) * r
            })
            .collect();
        p.add(Shape::line(pts, Stroke::new(10.0, color)));
    };
    arc(0, confirmed, GREEN);
    arc(confirmed, confirmed + unconfirmed, AMBER);
    p.text(
        c - vec2(0.0, 7.0),
        Align2::CENTER_CENTER,
        format!("{confirmed}/{total}"),
        FontId::proportional(30.0),
        TEXT,
    );
    p.text(
        c + vec2(0.0, 20.0),
        Align2::CENTER_CENTER,
        tr("confirmed", "confirmados"),
        FontId::proportional(SMALL),
        MUTED,
    );
}

/// The highlighted button: only one on screen at a time.
fn primary(text: &str) -> Button<'static> {
    Button::new(
        RichText::new(text)
            .color(Color32::from_rgb(10, 20, 12))
            .strong(),
    )
    .fill(ACCENT)
}

fn banner(ui: &mut egui::Ui, color: Color32, text: &str) {
    ui.add_space(6.0);
    Frame::new()
        .fill(color.gamma_multiply(0.12))
        .corner_radius(10)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(color).strong());
        });
}

fn warning_list(ui: &mut egui::Ui, warnings: &[Warning]) {
    for w in warnings {
        Frame::new()
            .fill(AMBER.gamma_multiply(0.10))
            .corner_radius(8)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.label(RichText::new(w.text()).size(SMALL).color(AMBER));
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
        self.sync_brackets();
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
        self.sync_brackets();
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
                                    RichText::new(trf!(
                                        "Could not read the display configuration: {e}",
                                        "No se pudo leer la configuración de pantallas: {e}"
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
                                self.ports(ui, &gpu);
                                self.details(ui, &gpu);
                            }
                            None => {
                                card(PANEL).show(ui, |ui| {
                                    ui.label(
                                        RichText::new(tr(
                                            "No graphics card with display outputs was found.",
                                            "No se encontró ninguna tarjeta con salidas de video.",
                                        ))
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
                    RichText::new(tr(
                        "Graphics card port tester",
                        "Prueba los puertos de tu tarjeta",
                    ))
                    .size(SMALL)
                    .color(MUTED),
                );
            });

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button(tr("Save report", "Guardar reporte"))
                    .on_hover_text(tr(
                        "Save an HTML summary of this test to the Desktop",
                        "Guarda un resumen HTML de esta prueba en el Escritorio",
                    ))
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
                if ui.button(tr("Reset", "Reiniciar")).clicked() {
                    self.ask_reset = true;
                }
                MenuButton::new(tr("Options", "Opciones"))
                    .config(
                        MenuConfig::new()
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
                    )
                    .ui(ui, |ui| self.options(ui));
                let other = if spanish() { "English" } else { "Español" };
                if ui
                    .button(other)
                    .on_hover_text(tr("Cambiar a español", "Switch to English"))
                    .clicked()
                {
                    set_spanish(!spanish());
                    ui.ctx().request_repaint();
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
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for (a, n) in &visible {
                                ui.selectable_value(&mut self.selected, *a, n);
                            }
                        });
                }
            });
        });
        ui.add_space(8.0);
        self.reset_dialog(ui.ctx());
    }

    fn options(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.sound, tr("Sound", "Sonido"))
            .on_hover_text(tr(
                "Chime when a port works, error sound when it doesn't",
                "Un aviso cuando un puerto funciona y un sonido de error cuando no",
            ));
        ui.checkbox(
            &mut self.confirm_each,
            tr("Ask on each new port", "Preguntar en cada puerto nuevo"),
        )
        .on_hover_text(tr(
            "When a new port lights up, ask on that monitor whether the picture shows. \
             No answer in 20 seconds = no picture.",
            "Al detectar un puerto nuevo, pregunta en ese monitor si se ve la imagen. \
             Sin respuesta en 20 segundos = no hay imagen.",
        ));
        ui.checkbox(
            &mut self.advanced,
            tr("Advanced details", "Detalles avanzados"),
        )
        .on_hover_text(tr(
            "Show the activity log and every output the driver reports",
            "Muestra el registro de actividad y todas las salidas que indica el driver",
        ));
        if self.gpus.iter().any(|g| g.vendor != VENDOR_NVIDIA)
            && self.gpus.iter().any(|g| g.vendor == VENDOR_NVIDIA)
            && ui
                .checkbox(
                    &mut self.show_all_gpus,
                    tr("Show other graphics cards", "Mostrar otras tarjetas"),
                )
                .changed()
            && !self.show_all_gpus
        {
            if let Some(g) = self.gpus.iter().find(|g| g.vendor == VENDOR_NVIDIA) {
                self.selected = g.adapter;
            }
        }
    }

    fn reset_dialog(&mut self, ctx: &egui::Context) {
        if !self.ask_reset {
            return;
        }
        let n = self.verified.len() + self.dead.len();
        let response = egui::Modal::new(egui::Id::unique("reset"))
            .frame(card(PANEL))
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(
                    RichText::new(tr("Start the test over?", "¿Empezar la prueba de nuevo?"))
                        .size(17.0)
                        .strong(),
                );
                ui.label(
                    RichText::new(trf!(
                        "The results of {n} tested port(s) will be cleared. This can't be undone. Saved reports stay.",
                        "Se borrarán los resultados de {n} puerto(s). No se puede deshacer. Los reportes guardados no se borran."
                    ))
                    .color(MUTED),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui
                        .button(
                            RichText::new(tr("Clear and start over", "Borrar y empezar"))
                                .color(RED)
                                .strong(),
                        )
                        .clicked()
                    {
                        self.reset();
                    }
                    if ui.button(tr("Cancel", "Cancelar")).clicked() {
                        self.ask_reset = false;
                    }
                });
            });
        if response.should_close() {
            self.ask_reset = false;
        }
    }

    fn reset(&mut self) {
        self.ask_reset = false;
        self.verified.clear();
        self.dead.clear();
        self.pending.clear();
        self.flaps.clear();
        self.no_signal = None;
        // Monitors already plugged in are picked up again as "not confirmed yet",
        // without opening a prompt on all of them at once.
        self.first_poll = true;
        self.push_log(tr("Test reset", "Prueba reiniciada").into(), MUTED);
        self.poll();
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

    /// How many ports of each type this card should have.
    fn layout(&self, gpu: &Gpu) -> BTreeMap<ConnectorKind, u32> {
        self.layouts.get(&gpu.adapter).cloned().unwrap_or_default()
    }

    fn tally_for(&self, gpu: &Gpu) -> Vec<Tally> {
        let Some(b) = self.brackets.get(&gpu.adapter) else {
            return Vec::new();
        };
        let slots: Vec<_> = b
            .slots
            .iter()
            .map(|s| {
                let state = s.occupant.and_then(|o| match o {
                    Occupant::Live(k) => self.verified.get(&k).map(|v| v.state),
                    Occupant::Dead(_) => Some(PortState::NoPicture),
                });
                (s.kind, state)
            })
            .collect();
        guide::tally(&slots)
    }

    fn bad_count(&self, gpu: &Gpu) -> u32 {
        let bad = self
            .verified_for(gpu)
            .iter()
            .filter(|(_, v)| v.state.bad())
            .count();
        (bad + self.dead_for(gpu).len()) as u32
    }

    /// Monitors plugged into another graphics card, usually the motherboard's ports:
    /// (monitor, card).
    fn on_other_cards(&self, gpu: &Gpu) -> Vec<(String, String)> {
        self.gpus
            .iter()
            .filter(|g| g.adapter != gpu.adapter && g.vendor != 0)
            .flat_map(|g| g.ports.iter().map(move |p| (g, p)))
            .filter(|(_, p)| {
                p.connected && !matches!(p.kind, ConnectorKind::Internal | ConnectorKind::Other)
            })
            .map(|(g, p)| (p.monitor.clone().unwrap_or_default(), g.name.clone()))
            .collect()
    }

    fn summary(&mut self, ui: &mut egui::Ui, gpu: &Gpu) {
        let tallies = self.tally_for(gpu);
        let total: u32 = tallies.iter().map(|t| t.expected).sum();
        let confirmed: u32 = tallies.iter().map(|t| t.confirmed).sum();
        let unconfirmed: u32 = tallies.iter().map(|t| t.unconfirmed).sum();
        let extra = self.unplaced(gpu);
        let next = self.next_for(gpu, &tallies);
        self.point_at_next(gpu, next);

        card(PANEL).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                progress_ring(ui, confirmed, unconfirmed, total);
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.label(RichText::new(&gpu.name).size(20.0).strong());
                            let mut facts = Vec::new();
                            if gpu.vram_mb > 0 {
                                facts.push(format!("{:.0} GB VRAM", gpu.vram_mb as f64 / 1024.0));
                            }
                            if let Some(d) = gpu.driver_label() {
                                facts.push(format!("Driver {d}"));
                            }
                            ui.label(RichText::new(facts.join("  ·  ")).size(SMALL).color(MUTED));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let text = if self.adjusting {
                                tr("Done", "Listo")
                            } else {
                                tr("Adjust ports", "Ajustar puertos")
                            };
                            if ui
                                .button(text)
                                .on_hover_text(tr(
                                    "Change how many ports the card has and their order",
                                    "Cambia cuántos puertos tiene la tarjeta y su orden",
                                ))
                                .clicked()
                            {
                                self.adjusting = !self.adjusting;
                            }
                        });
                    });
                    self.bracket_view(ui, gpu);
                    if self.adjusting {
                        self.adjust_ports(ui, gpu);
                    }
                    if extra > 0 {
                        ui.label(
                            RichText::new(trf!(
                                "+ {extra} tested port(s) that don't match the drawing. Using an adapter? Click the port first, then plug in.",
                                "+ {extra} puerto(s) probados que no encajan en el dibujo. ¿Usas un adaptador? Haz clic en el puerto antes de conectar."
                            ))
                            .size(SMALL)
                            .color(MUTED),
                        );
                    }
                });
            });

            self.result_banner(ui, gpu);
            // The guided check has its own steps: show one thing to do at a time.
            if self.no_signal.is_none() {
                self.next_step_panel(ui, gpu, next);
            }
        });
    }

    /// Tested ports that have no socket in the drawing.
    fn unplaced(&self, gpu: &Gpu) -> usize {
        let Some(b) = self.brackets.get(&gpu.adapter) else {
            return 0;
        };
        self.verified_for(gpu)
            .iter()
            .filter(|(k, _)| b.position(Occupant::Live(**k)).is_none())
            .count()
    }

    fn next_for(&self, gpu: &Gpu, tallies: &[Tally]) -> Next {
        let plugged: Vec<Plugged> = gpu
            .ports
            .iter()
            .filter(|p| p.connected)
            .map(|p| Plugged {
                key: p.key,
                active: p.active.as_ref().is_some_and(|m| m.width > 0),
                state: self.verified.get(&p.key).map(|v| v.state),
            })
            .collect();
        let other = !self.on_other_cards(gpu).is_empty();
        let next = guide::next_step(&plugged, tallies, self.bad_count(gpu), other);
        // The user clicked another socket: go on with that one.
        let target = self
            .brackets
            .get(&gpu.adapter)
            .and_then(|b| b.target.map(|i| b.slots[i].kind));
        match (next, target) {
            (Next::Plug { .. }, Some(kind)) => Next::Plug {
                kind,
                left: tallies
                    .iter()
                    .find(|t| t.kind == kind)
                    .map_or(1, Tally::left),
            },
            _ => next,
        }
    }

    /// Highlights in the drawing the socket the next step talks about.
    fn point_at_next(&mut self, gpu: &Gpu, next: Next) {
        let Some(b) = self.brackets.get_mut(&gpu.adapter) else {
            return;
        };
        b.suggested = match next {
            Next::Plug { kind, .. } => b.target.or_else(|| {
                b.suggest(kind, |o| match o {
                    Occupant::Live(k) => {
                        !self.seen.contains_key(&k)
                            && self
                                .verified
                                .get(&k)
                                .is_some_and(|v| v.state == PortState::Unconfirmed)
                    }
                    Occupant::Dead(_) => false,
                })
            }),
            _ => None,
        };
    }

    /// Letter and result of what was tested on a socket.
    fn occupant_info(&self, o: Occupant) -> (String, &'static str, Color32) {
        match o {
            Occupant::Live(k) => self.verified.get(&k).map_or_else(
                || (String::new(), "", FAINT),
                |v| {
                    let short = match v.state {
                        PortState::Unconfirmed => tr("to confirm", "por confirmar"),
                        PortState::Waiting => tr("waiting", "esperando"),
                        PortState::Confirmed => tr("confirmed", "confirmado"),
                        PortState::NoPicture => tr("no picture", "sin imagen"),
                        PortState::Problem => tr("problem", "con problema"),
                    };
                    (letter(v.order), short, state_color(v.state))
                },
            ),
            Occupant::Dead(_) => ("!".into(), tr("dead", "muerto"), RED),
        }
    }

    /// Drawing of the back of the card. Click a socket to say "I'm using this one", or
    /// click a tested one and then its real place.
    fn bracket_view(&mut self, ui: &mut egui::Ui, gpu: &Gpu) {
        let Some(b) = self.brackets.get(&gpu.adapter) else {
            return;
        };
        let n = b.slots.len();
        if n == 0 {
            return;
        }
        let cell = (ui.available_width() / n as f32).min(112.0);
        let (rect, _) = ui.allocate_exact_size(vec2(cell * n as f32, 98.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, 10.0, Color32::from_rgb(34, 39, 50));
        ui.painter().rect_stroke(
            rect,
            10.0,
            Stroke::new(1.0, Color32::from_rgb(60, 67, 82)),
            egui::StrokeKind::Inside,
        );

        let mut clicked = None;
        for (i, slot) in b.slots.iter().enumerate() {
            let area = egui::Rect::from_min_size(
                rect.min + vec2(cell * i as f32, 0.0),
                vec2(cell, rect.height()),
            )
            .shrink(4.0);
            let (text, state, color) = match slot.occupant {
                Some(o) => self.occupant_info(o),
                None => (String::new(), tr("not tested", "sin probar"), FAINT),
            };
            let (num, kind) = (i + 1, slot.kind.label());
            let response = ui.interact(area, egui::Id::unique(("slot", i)), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    true,
                    trf!(
                        "Port {num}, {kind}, {state}",
                        "Puerto {num}, {kind}, {state}"
                    ),
                )
            });
            let next = b.target.or(b.suggested) == Some(i);
            let p = ui.painter();
            let outline = if b.moving == Some(i) {
                Some(TEXT)
            } else if next {
                Some(ACCENT)
            } else if response.hovered() || response.has_focus() {
                Some(FAINT)
            } else {
                None
            };
            if let Some(c) = outline {
                p.rect_filled(area, 8.0, c.gamma_multiply(0.10));
                p.rect_stroke(area, 8.0, Stroke::new(1.5, c), egui::StrokeKind::Inside);
            }
            let center = egui::pos2(area.center().x, area.top() + 24.0);
            socket(p, slot.kind, center, color, slot.occupant.is_some());
            p.text(
                center,
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(15.0),
                color,
            );
            let line = |dy: f32, t: String, c: Color32| {
                p.text(
                    egui::pos2(area.center().x, area.top() + dy),
                    Align2::CENTER_CENTER,
                    t,
                    FontId::proportional(SMALL),
                    c,
                );
            };
            line(
                55.0,
                format!("{num} · {}", slot.kind.short()),
                kind_color(slot.kind),
            );
            let caption = if next {
                tr("use this one", "usa este")
            } else {
                state
            };
            line(74.0, caption.to_string(), if next { ACCENT } else { color });
            if response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                clicked = Some(i);
            }
        }

        // One line of help for what can be done now.
        let name = |i: usize| match b.slots[i].occupant {
            Some(Occupant::Live(k)) => self.verified.get(&k).map(|v| letter(v.order)),
            _ => None,
        };
        let guess = b.slots.iter().position(|s| s.occupant.is_some() && !s.sure);
        let (help, color) = if let Some(i) = b.moving {
            (
                match name(i) {
                    Some(l) => trf!(
                        "Where is Port {l} on the card? Click its real place, or the same one if it's right.",
                        "¿Dónde está el Puerto {l} en la tarjeta? Haz clic en su lugar real, o en el mismo si está bien."
                    ),
                    None => tr(
                        "Where is the dead port on the card? Click its real place, or the same one if it's right.",
                        "¿Dónde está el puerto muerto en la tarjeta? Haz clic en su lugar real, o en el mismo si está bien.",
                    )
                    .to_string(),
                },
                TEXT,
            )
        } else if let Some(l) = guess.and_then(name) {
            (
                trf!(
                    "Windows can't tell where Port {l} is, so its place is a guess. Click it to correct it.",
                    "Windows no sabe dónde está el Puerto {l}, así que su lugar es una suposición. Haz clic en él para corregirlo."
                ),
                MUTED,
            )
        } else {
            (
                tr(
                    "Using another port? Click it before you plug in.",
                    "¿Vas a usar otro puerto? Haz clic en él antes de conectar.",
                )
                .to_string(),
                FAINT,
            )
        };
        ui.label(RichText::new(help).size(SMALL).color(color));

        if let (Some(i), Some(b)) = (clicked, self.brackets.get_mut(&gpu.adapter)) {
            b.click(i);
            ui.ctx().request_repaint();
        }
    }

    /// Port counts and their order on the card.
    fn adjust_ports(&mut self, ui: &mut egui::Ui, gpu: &Gpu) {
        let known = profile::layout_for(gpu.vendor, &gpu.name).known;
        let (Some(layout), Some(b)) = (
            self.layouts.get_mut(&gpu.adapter),
            self.brackets.get_mut(&gpu.adapter),
        ) else {
            return;
        };
        Frame::new()
            .fill(PANEL_2)
            .corner_radius(10)
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(if known {
                        tr(
                            "These are the usual ports for this model. Brands differ: match them to your card.",
                            "Estos son los puertos habituales de este modelo. Varían por marca: ajústalos a tu tarjeta.",
                        )
                    } else {
                        tr(
                            "Unknown model: set the ports to match the back of your card.",
                            "Modelo desconocido: ajusta los puertos a los que ves en tu tarjeta.",
                        )
                    })
                    .size(SMALL)
                    .color(MUTED),
                );
                ui.horizontal_wrapped(|ui| {
                    let small = |t: &str| Button::new(t.to_owned()).min_size(vec2(26.0, 22.0));
                    let kinds: Vec<(ConnectorKind, u32)> =
                        layout.iter().map(|(k, n)| (*k, *n)).collect();
                    for (kind, n) in kinds {
                        ui.label(RichText::new(kind.label()).color(kind_color(kind)));
                        if ui
                            .add(small("−"))
                            .on_hover_text(tr(
                                "The card has fewer ports of this type",
                                "La tarjeta tiene menos puertos de este tipo",
                            ))
                            .clicked()
                        {
                            if n > 1 {
                                layout.insert(kind, n - 1);
                            } else {
                                layout.remove(&kind);
                            }
                        }
                        ui.label(RichText::new(n.to_string()).strong());
                        if ui
                            .add(small("+"))
                            .on_hover_text(tr(
                                "The card has more ports of this type",
                                "La tarjeta tiene más puertos de este tipo",
                            ))
                            .clicked()
                            && n < 4
                        {
                            layout.insert(kind, n + 1);
                        }
                        ui.add_space(12.0);
                    }
                    let missing: Vec<ConnectorKind> = [
                        ConnectorKind::DisplayPort,
                        ConnectorKind::Hdmi,
                        ConnectorKind::Dvi,
                        ConnectorKind::UsbC,
                        ConnectorKind::Vga,
                    ]
                    .into_iter()
                    .filter(|k| !layout.contains_key(k))
                    .collect();
                    if !missing.is_empty() {
                        ui.menu_button(tr("Add type", "Añadir tipo"), |ui| {
                            for k in missing {
                                if ui.button(k.label()).clicked() {
                                    layout.insert(k, 1);
                                }
                            }
                        });
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr("Order on the card:", "Orden en la tarjeta:"))
                            .size(SMALL)
                            .color(MUTED),
                    );
                    if ui
                        .button(tr("Flip", "Invertir"))
                        .on_hover_text(tr(
                            "The card is mounted the other way round",
                            "La tarjeta está montada al revés",
                        ))
                        .clicked()
                    {
                        b.flip();
                    }
                    let selected = b.selected().is_some();
                    let hint = tr(
                        "Click a port in the drawing first",
                        "Primero haz clic en un puerto del dibujo",
                    );
                    for (text, right) in [
                        (tr("Move left", "Mover a la izquierda"), false),
                        (tr("Move right", "Mover a la derecha"), true),
                    ] {
                        if ui
                            .add_enabled(selected, Button::new(text))
                            .on_disabled_hover_text(hint)
                            .clicked()
                        {
                            b.shift(right);
                        }
                    }
                });
            });
    }

    /// Failed ports, and monitors that aren't on this card.
    fn result_banner(&self, ui: &mut egui::Ui, gpu: &Gpu) {
        let dead: Vec<&str> = self.dead_for(gpu).iter().map(|d| d.kind.label()).collect();
        if !dead.is_empty() {
            let (n, names) = (dead.len(), dead.join(", "));
            banner(
                ui,
                RED,
                &trf!(
                    "No signal from {n} port(s): {names}. The same cable and monitor worked on another port, so the port itself is the likely cause.",
                    "Sin señal en {n} puerto(s): {names}. El mismo cable y monitor funcionaron en otro puerto, así que la causa probable es el puerto."
                ),
            );
        }
        // A port that's still plugged in without a picture is the next step already.
        let retry = |k: &PortKey, v: &Verified| {
            v.state == PortState::NoPicture && self.seen.contains_key(k)
        };
        let problems: Vec<String> = self
            .verified_for(gpu)
            .iter()
            .filter(|(k, v)| v.state.bad() && !retry(k, v))
            .map(|(_, v)| {
                let (l, k, s) = (letter(v.order), v.kind.label(), state_label(v.state));
                trf!("Port {l} ({k}, {s})", "Puerto {l} ({k}, {s})")
            })
            .collect();
        if !problems.is_empty() {
            let names = problems.join(", ");
            banner(
                ui,
                RED,
                &trf!(
                    "Not working: {names}. Try another cable, without adapters, before blaming the card.",
                    "Con fallo: {names}. Prueba otro cable, sin adaptadores, antes de culpar a la tarjeta."
                ),
            );
        }
        // With no monitor on this card it's the next step instead.
        if gpu.ports.iter().any(|p| p.connected) {
            for (monitor, other) in self.on_other_cards(gpu) {
                banner(
                    ui,
                    AMBER,
                    &trf!(
                        "{monitor} is plugged into {other}, not into this card. It doesn't count for this test.",
                        "{monitor} está conectado a {other}, no a esta tarjeta. No cuenta para esta prueba."
                    ),
                );
            }
        }
    }

    /// The one thing to do now, with the only highlighted button on the screen.
    fn next_step_panel(&mut self, ui: &mut egui::Ui, gpu: &Gpu, next: Next) {
        let others = self.on_other_cards(gpu);
        let port = |k: PortKey| gpu.ports.iter().find(|p| p.key == k);
        let monitor = |k: PortKey| port(k).and_then(|p| p.monitor.clone()).unwrap_or_default();
        let name = |k: PortKey| self.verified.get(&k).map(|v| v.name()).unwrap_or_default();

        let (color, title, body, button) = match next {
            Next::Answer(k) => (
                AMBER,
                trf!("Look at {}", "Mira el monitor {}", monitor(k)),
                tr(
                    "It's asking whether you can see the picture. Click on it or press Enter.",
                    "Te pregunta si ves la imagen. Haz clic en él o presiona Enter.",
                )
                .to_string(),
                None,
            ),
            Next::Confirm(k) => (
                ACCENT,
                trf!("Confirm the picture on {}", "Confirma la imagen: {}", name(k)),
                trf!(
                    "Windows sends a signal to {}, but nobody has confirmed that the picture shows.",
                    "Windows envía señal al monitor {}, pero nadie ha confirmado que se vea la imagen.",
                    monitor(k)
                ),
                Some(tr("Check picture", "Comprobar imagen")),
            ),
            Next::Retry(k) => (
                RED,
                trf!("{} gave no picture", "{} no dio imagen", name(k)),
                tr(
                    "Check the monitor's input, change the cable and try again. Or move the monitor to the next port to continue.",
                    "Revisa la entrada del monitor, cambia el cable y vuelve a probar. O pasa el monitor al siguiente puerto para continuar.",
                )
                .to_string(),
                Some(tr("Try again", "Probar otra vez")),
            ),
            Next::TurnOn(k) => (
                AMBER,
                trf!("Turn on {} in Windows", "Activa el monitor {} en Windows", monitor(k)),
                tr(
                    "Windows sees it but isn't sending it a picture. Choose \"Extend these displays\".",
                    "Windows lo ve, pero no le envía imagen. Elige «Extender estas pantallas».",
                )
                .to_string(),
                Some(tr("Display settings", "Ajustes de pantalla")),
            ),
            Next::WrongCard => {
                let (m, g) = others.first().cloned().unwrap_or_default();
                (
                    AMBER,
                    trf!(
                        "{m} isn't plugged into this card",
                        "El monitor {m} no está conectado a esta tarjeta"
                    ),
                    trf!(
                        "It's on {g}, usually the motherboard's ports. Move the cable to the graphics card's ports, lower on the back of the PC.",
                        "Está en {g}, normalmente los puertos de la placa madre. Pasa el cable a los de la tarjeta de video, más abajo en la parte trasera de la PC."
                    ),
                    None,
                )
            }
            Next::Plug { kind, left } => {
                let k = kind.label();
                let slot = self
                    .brackets
                    .get(&gpu.adapter)
                    .and_then(|b| b.suggested)
                    .map(|i| i + 1);
                let title = match slot {
                    Some(n) => trf!(
                        "Plug a monitor into port {n} ({k})",
                        "Conecta un monitor al puerto {n} ({k})"
                    ),
                    None => trf!(
                        "Plug a monitor into a {k} port",
                        "Conecta un monitor a un puerto {k}"
                    ),
                };
                let body = if left == 1 {
                    trf!(
                        "It's highlighted in the drawing. 1 {k} port left; the app notices the monitor by itself.",
                        "Está marcado en el dibujo. Queda 1 puerto {k}; la app detecta el monitor sola."
                    )
                } else {
                    trf!(
                        "It's highlighted in the drawing. {left} {k} ports left; the app notices the monitor by itself.",
                        "Está marcado en el dibujo. Quedan {left} puertos {k}; la app detecta el monitor sola."
                    )
                };
                (ACCENT, title, body, None)
            }
            Next::Done { bad: 0 } => (
                GREEN,
                tr("All the ports work", "Todos los puertos funcionan").to_string(),
                tr(
                    "Every port gave a picture that you confirmed.",
                    "Cada puerto dio una imagen que confirmaste.",
                )
                .to_string(),
                Some(tr("Save report", "Guardar reporte")),
            ),
            Next::Done { bad } => (
                RED,
                trf!(
                    "Test finished: {bad} port(s) not working",
                    "Prueba terminada: {bad} puerto(s) con fallo"
                ),
                tr(
                    "You've tested every port. The report lists what failed.",
                    "Ya probaste todos los puertos. El reporte indica cuáles fallaron.",
                )
                .to_string(),
                Some(tr("Save report", "Guardar reporte")),
            ),
            Next::SetPorts => (
                ACCENT,
                tr("Add the card's ports", "Añade los puertos de la tarjeta").to_string(),
                tr(
                    "Click \"Adjust ports\" above to add the ports you see on the back of the card.",
                    "Haz clic en «Ajustar puertos», arriba, para añadir los puertos que ves en la tarjeta.",
                )
                .to_string(),
                None,
            ),
        };

        let mut clicked = false;
        ui.add_space(6.0);
        Frame::new()
            .fill(color.gamma_multiply(0.10))
            .stroke(Stroke::new(1.0, color.gamma_multiply(0.45)))
            .corner_radius(10)
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let button_space = if button.is_some() { 190.0 } else { 0.0 };
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width() - button_space);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        if !matches!(next, Next::Done { .. }) {
                            ui.label(
                                RichText::new(tr("NEXT STEP", "SIGUIENTE PASO"))
                                    .size(SMALL)
                                    .color(color),
                            );
                        }
                        ui.label(RichText::new(title).size(17.0).strong());
                        ui.label(RichText::new(body).size(SMALL).color(MUTED));
                    });
                    if let Some(text) = button {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            clicked = ui.add(primary(text)).clicked();
                        });
                    }
                });
            });
        if clicked {
            match next {
                Next::Confirm(k) | Next::Retry(k) => {
                    if let Some(p) = port(k) {
                        self.start_confirm(p);
                    }
                }
                Next::TurnOn(_) => open_display_settings(),
                Next::Done { .. } => self.save_report(gpu),
                _ => {}
            }
        }
    }

    /// Every port once: the ones with a monitor as cards, the rest as a short list.
    fn ports(&mut self, ui: &mut egui::Ui, gpu: &Gpu) {
        let connected: Vec<&Port> = gpu.ports.iter().filter(|p| p.connected).collect();
        section_title(
            ui,
            tr("Connected now", "Conectados ahora"),
            tr("updates every second", "se actualiza cada segundo"),
        );
        let mut action: Option<(PortKey, PortAction)> = None;
        if connected.is_empty() {
            card(PANEL).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(tr(
                            "No monitor detected on this card",
                            "No se detecta ningún monitor en esta tarjeta",
                        ))
                        .size(15.0)
                        .color(MUTED),
                    );
                    ui.label(
                        RichText::new(tr(
                            "Plug a monitor into any port. It will appear here by itself.",
                            "Conecta un monitor a cualquier puerto. Aparecerá aquí solo.",
                        ))
                        .size(SMALL)
                        .color(FAINT),
                    );
                    ui.add_space(10.0);
                });
            });
        }
        // As many equal columns as fit, stretched to fill the full width.
        const MIN_CARD: f32 = 420.0;
        let gap = ui.spacing().item_spacing.x;
        let avail = ui.available_width();
        let fit = ((avail + gap) / (MIN_CARD + gap)).floor().max(1.0) as usize;
        let cols = fit.min(connected.len().max(2));
        let card_width = (avail - gap * (cols - 1) as f32) / cols as f32;
        for row in connected.chunks(cols) {
            ui.horizontal_top(|ui| {
                for p in row {
                    if let Some(a) = self.port_card(ui, gpu, p, card_width) {
                        action = Some((p.key, a));
                    }
                }
            });
        }
        self.nothing_shows_up(ui, gpu);
        if let Some(a) = self.earlier(ui, gpu) {
            action = Some(a);
        }

        match action {
            Some((k, PortAction::Check)) => {
                if let Some(p) = gpu.ports.iter().find(|p| p.key == k) {
                    self.start_confirm(p);
                }
            }
            Some((k, PortAction::ToggleProblem)) => self.toggle_problem(k),
            None => {}
        }
    }

    fn toggle_problem(&mut self, k: PortKey) {
        let Some(v) = self.verified.get_mut(&k) else {
            return;
        };
        v.state = if v.state.bad() {
            PortState::Unconfirmed
        } else {
            PortState::Problem
        };
        let name = v.name();
        let (text, color) = if v.state.bad() {
            (
                trf!("{name} marked as faulty", "{name} marcado con fallo"),
                RED,
            )
        } else {
            (
                trf!("{name}: problem cleared", "{name}: fallo quitado"),
                MUTED,
            )
        };
        self.push_log(text, color);
    }

    /// e.g. "position 2"; a "?" means the user hasn't confirmed it.
    fn position_text(&self, gpu: &Gpu, o: Occupant) -> Option<String> {
        let (n, sure) = self.brackets.get(&gpu.adapter)?.position(o)?;
        let q = if sure { "" } else { "?" };
        Some(trf!("position {n}{q}", "posición {n}{q}"))
    }

    fn problem_button(ui: &mut egui::Ui, state: PortState) -> bool {
        let label = if state.bad() {
            tr("Clear problem", "Quitar fallo")
        } else {
            tr("Mark problem", "Marcar fallo")
        };
        ui.button(label)
            .on_hover_text(tr(
                "Saw flicker, artifacts or drop-outs on this port? Mark it so the result shows it.",
                "¿Viste parpadeos, manchas o cortes en este puerto? Márcalo para que salga en el resultado.",
            ))
            .clicked()
    }

    fn port_card(&self, ui: &mut egui::Ui, gpu: &Gpu, p: &Port, width: f32) -> Option<PortAction> {
        let v = self.verified.get(&p.key);
        let state = v.map(|v| v.state);
        // Warnings seen earlier in the test stay, with their latest values.
        let flaps = self.flaps.get(&p.key).map(|t| t.len()).unwrap_or(0);
        let mut warnings = v.map(|v| v.warnings.clone()).unwrap_or_default();
        for w in diagnose(p, flaps) {
            merge_warning(&mut warnings, w);
        }
        let active = p.active.as_ref().filter(|m| m.width > 0);
        let mut action = None;
        card(PANEL).show(ui, |ui| {
            ui.set_width(width - 38.0); // minus the card's margins and border
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    pill(ui, p.kind.short(), kind_color(p.kind));
                    let title = v.map_or_else(
                        || p.kind.label().to_string(),
                        |v| trf!("Port {}", "Puerto {}", letter(v.order)),
                    );
                    ui.label(RichText::new(title).size(15.0).strong());
                    if let Some(t) = self.position_text(gpu, Occupant::Live(p.key)) {
                        ui.label(RichText::new(t).size(SMALL).color(MUTED));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if active.is_some() {
                            let s = state.unwrap_or(PortState::Unconfirmed);
                            pill(ui, state_label(s), state_color(s));
                        } else {
                            pill(ui, tr("Detected, turned off", "Detectado, apagado"), AMBER);
                        }
                    });
                });
                ui.label(RichText::new(p.monitor.clone().unwrap_or_default()).size(14.0));
                if let Some(m) = active {
                    let mut facts = mode_text(m);
                    let ct = color_text(p.color);
                    if !ct.is_empty() {
                        facts += &format!("  ·  {ct}");
                    }
                    ui.label(RichText::new(facts).size(SMALL).color(MUTED));
                    if state == Some(PortState::NoPicture) {
                        ui.label(
                            RichText::new(tr(
                                "Windows sends a signal but no picture was confirmed. Check the monitor's input \
                                 source; the monitor may be rejecting the signal, or the cable/adapter is failing.",
                                "Windows envía señal, pero nadie confirmó la imagen. Revisa la entrada del monitor; \
                                 puede estar rechazando la señal, o falla el cable o adaptador.",
                            ))
                            .size(SMALL)
                            .color(RED),
                        );
                    }
                } else {
                    ui.label(
                        RichText::new(tr(
                            "Windows sees the monitor but is not sending a picture to it (disabled or duplicated display).",
                            "Windows ve el monitor, pero no le envía imagen (pantalla desactivada o duplicada).",
                        ))
                        .size(SMALL)
                        .color(MUTED),
                    );
                }
                warning_list(ui, &warnings);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let Some(m) = active else {
                        if ui
                            .button(tr("Display settings", "Ajustes de pantalla"))
                            .on_hover_text(tr(
                                "Choose \"Extend these displays\" for this monitor",
                                "Elige «Extender estas pantallas» para este monitor",
                            ))
                            .clicked()
                        {
                            open_display_settings();
                        }
                        return;
                    };
                    if state != Some(PortState::Waiting)
                        && ui
                            .button(tr("Check picture", "Comprobar imagen"))
                            .on_hover_text(tr(
                                "Ask on that monitor whether the picture shows (20 s)",
                                "Pregunta en ese monitor si se ve la imagen (20 s)",
                            ))
                            .clicked()
                    {
                        action = Some(PortAction::Check);
                    }
                    if ui
                        .button(tr("Test pattern", "Patrón de prueba"))
                        .on_hover_text(tr(
                            "Full-screen colour test on this monitor (Esc to close)",
                            "Prueba de color a pantalla completa en este monitor (Esc para cerrar)",
                        ))
                        .clicked()
                    {
                        pattern::open(pattern::PatternRequest {
                            x: m.x,
                            y: m.y,
                            width: m.width,
                            height: m.height,
                            title: format!(
                                "{}  ·  {}",
                                v.map_or_else(|| p.kind.label().to_string(), Verified::name),
                                p.monitor.clone().unwrap_or_default()
                            ),
                            subtitle: trf!(
                                "{}  —  if you can read this, the port works",
                                "{}  —  si puedes leer esto, el puerto funciona",
                                mode_text(m)
                            ),
                            start_mode: 0,
                            confirm: None,
                        });
                    }
                    if let Some(s) = state
                        && s != PortState::Waiting
                        && Self::problem_button(ui, s)
                    {
                        action = Some(PortAction::ToggleProblem);
                    }
                });
            });
        });
        action
    }

    /// Ports tested earlier that have no monitor now, and dead ports.
    fn earlier(&mut self, ui: &mut egui::Ui, gpu: &Gpu) -> Option<(PortKey, PortAction)> {
        let gone: Vec<(&PortKey, &Verified)> = self
            .verified_for(gpu)
            .into_iter()
            .filter(|(k, _)| !gpu.ports.iter().any(|p| p.key == **k && p.connected))
            .collect();
        let dead = self.dead_for(gpu);
        if gone.is_empty() && dead.is_empty() {
            return None;
        }
        section_title(
            ui,
            tr("Tested earlier", "Probados antes"),
            tr("no monitor on them now", "ahora no tienen monitor"),
        );
        let badge = |ui: &mut egui::Ui, text: &str, tone: Color32| {
            let (r, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
            ui.painter()
                .circle_filled(r.center(), 14.0, tone.gamma_multiply(0.16));
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(14.0),
                tone,
            );
        };
        let mut action = None;
        let mut remove = None;
        card(PANEL).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut first = true;
            let mut line = |ui: &mut egui::Ui| {
                if !std::mem::take(&mut first) {
                    ui.separator();
                }
            };
            for (k, v) in &gone {
                line(ui);
                ui.horizontal(|ui| {
                    badge(ui, &letter(v.order), state_color(v.state));
                    ui.label(RichText::new(trf!("Port {}", "Puerto {}", letter(v.order))).strong());
                    pill(ui, v.kind.short(), kind_color(v.kind));
                    let mut facts = vec![v.monitor.clone(), v.mode.clone()];
                    facts.extend(self.position_text(gpu, Occupant::Live(**k)));
                    ui.label(RichText::new(facts.join("  ·  ")).size(SMALL).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if Self::problem_button(ui, v.state) {
                            action = Some((**k, PortAction::ToggleProblem));
                        }
                        ui.label(RichText::new(&v.at).size(SMALL).color(FAINT));
                        pill(ui, state_label(v.state), state_color(v.state));
                    });
                });
                if !v.warnings.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(40.0);
                        ui.vertical(|ui| warning_list(ui, &v.warnings));
                    });
                }
            }
            for d in &dead {
                line(ui);
                ui.horizontal(|ui| {
                    badge(ui, "!", RED);
                    ui.label(RichText::new(tr("Dead port", "Puerto muerto")).strong());
                    pill(ui, d.kind.short(), kind_color(d.kind));
                    let mut facts = vec![tr("Nothing detected", "No se detectó nada").to_string()];
                    facts.extend(self.position_text(gpu, Occupant::Dead(d.id)));
                    ui.label(RichText::new(facts.join("  ·  ")).size(SMALL).color(MUTED))
                        .on_hover_text(dead_note());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .button(tr("Remove", "Quitar"))
                            .on_hover_text(tr(
                                "Recorded by mistake, or the port works now",
                                "Anotado por error, o el puerto ya funciona",
                            ))
                            .clicked()
                        {
                            remove = Some(d.id);
                        }
                        ui.label(RichText::new(&d.at).size(SMALL).color(FAINT));
                        pill(ui, tr("no signal", "sin señal"), RED);
                    });
                });
            }
        });
        if let Some(id) = remove
            && let Some(i) = self.dead.iter().position(|d| d.id == id)
        {
            let d = self.dead.remove(i);
            self.push_log(
                trf!(
                    "{} port removed from the failed ports",
                    "Puerto {} quitado de los fallos",
                    d.kind.label()
                ),
                MUTED,
            );
        }
        action
    }

    /// Button + guided check for a port where a plugged-in monitor isn't detected.
    fn nothing_shows_up(&mut self, ui: &mut egui::Ui, gpu: &Gpu) {
        let kinds: Vec<ConnectorKind> = self.layout(gpu).into_keys().collect();
        let Some(mut check) = self.no_signal.take() else {
            if ui
                .button(tr(
                    "Plugged in a monitor and nothing shows up?",
                    "¿Conectaste un monitor y no aparece nada?",
                ))
                .on_hover_text(tr(
                    "Find out whether the port or the cable is to blame, and record a dead port",
                    "Averigua si falla el puerto o el cable, y anota un puerto muerto",
                ))
                .clicked()
            {
                let good = self
                    .verified_for(gpu)
                    .iter()
                    .filter(|(_, v)| v.state.has_signal())
                    .map(|(k, _)| **k)
                    .collect();
                self.no_signal = Some(NoSignal::new(
                    gpu.adapter,
                    kinds.first().copied().unwrap_or(ConnectorKind::DisplayPort),
                    self.seen_on(gpu.adapter),
                    good,
                ));
            }
            return;
        };

        // The socket clicked in the drawing decides the type.
        let target = self
            .brackets
            .get(&gpu.adapter)
            .and_then(|b| b.target.map(|i| b.slots[i].kind));
        if let (Step::Choose, Some(k)) = (check.step, target) {
            check.kind = k;
        }
        let chosen = check.kind;
        let name = check.kind.label();
        let mut close = false;
        let mut record = false;
        card(PANEL).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let title = |ui: &mut egui::Ui, t: &str, c: Color32| {
                ui.label(RichText::new(t).size(15.0).strong().color(c));
            };
            let body = |ui: &mut egui::Ui, t: &str| {
                ui.label(RichText::new(t).size(SMALL).color(MUTED));
            };
            match check.step {
                Step::Choose => {
                    title(ui, tr(
"Which port shows nothing?",
"¿En qué puerto no aparece nada?"), TEXT);
                    ui.horizontal(|ui| {
                        for k in &kinds {
                            ui.selectable_value(&mut check.kind, *k, k.label());
                        }
                    });
                    body(
                        ui,
                        tr(
"Click it in the drawing above, or just pick its type. Leave the cable in that port, with the monitor turned on and set to the right input. \
                         Only have one monitor? Put it back on a port that works and use the second button.",
"Haz clic en él en el dibujo de arriba, o elige solo el tipo. Deja el cable en ese puerto, con el monitor encendido y en la entrada correcta. ¿Solo tienes un monitor? Devuélvelo a un puerto que funcione y usa el segundo botón."),
                    );
                    ui.horizontal(|ui| {
                        if ui.add(primary(tr(
"Start check",
"Empezar"))).clicked() {
                            check.step = Step::Waiting { since: Instant::now() };
                        }
                        if ui.button(tr(
"I already tried the same cable on another port",
"Ya probé el mismo cable en otro puerto")).clicked() {
                            check.step = Step::Swapping(Swap::Nothing);
                        }
                        close |= ui.button(tr("Cancel", "Cancelar")).clicked();
                    });
                }
                Step::Waiting { since } => {
                    let left = nosignal::WAIT.saturating_sub(since.elapsed()).as_secs() + 1;
                    title(ui, &trf!("Looking for a monitor on the {name} port… {left} s", "Buscando un monitor en el puerto {name}… {left} s"), AMBER);
                    body(ui, tr(
"Push the plug in firmly at both ends and check that the monitor is on.",
"Empuja bien el conector en los dos extremos y revisa que el monitor esté encendido."));
                    close |= ui.button(tr("Cancel", "Cancelar")).clicked();
                }
                Step::Swapping(found) => {
                    match found {
                        Swap::Nothing => {
                            title(ui, tr(
"Try the same cable and monitor on a port that works",
"Prueba el mismo cable y monitor en un puerto que funcione"), TEXT);
                            body(
                                ui,
                                tr(
"Move that same cable, with the same monitor, to a port that already worked. \
                                 Does the picture show there?",
"Pasa ese mismo cable, con el mismo monitor, a un puerto que ya funcionó. ¿Se ve la imagen ahí?"),
                            );
                        }
                        Swap::KnownGood => {
                            title(ui, tr(
"The monitor appeared on a port that works",
"El monitor apareció en un puerto que funciona"), GREEN);
                            body(
                                ui,
                                tr(
"If it's the same cable and monitor, they're fine and the other port is the likely \
                                 cause. Is it the same cable and monitor?",
"Si son el mismo cable y monitor, están bien y la causa probable es el otro puerto. ¿Son los mismos?"),
                            );
                        }
                        Swap::Untested => {
                            title(ui, tr(
"A monitor appeared on a port that hadn't been tested",
"Apareció un monitor en un puerto sin probar"), AMBER);
                            body(
                                ui,
                                tr(
"If it's the same port as before, it works after all: cancel this check. If you \
                                 moved the same cable to a different port, the first port is the likely cause.",
"Si es el mismo puerto de antes, sí funciona: cancela esta prueba. Si pasaste el mismo cable a otro puerto, la causa probable es el primero."),
                            );
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.add(primary(tr(
"It works on the other port",
"En el otro puerto funciona"))).clicked() {
                            record = true;
                            check.step = Step::PortFailed;
                        }
                        if ui.button(tr(
"It doesn't work there either",
"Ahí tampoco funciona")).clicked() {
                            check.step = Step::CableSuspect;
                        }
                        close |= ui.button(tr("Cancel", "Cancelar")).clicked();
                    });
                }
                Step::Appeared => {
                    title(ui, tr(
"The monitor showed up: the port works",
"El monitor apareció: el puerto responde"), GREEN);
                    body(ui, tr(
"It just took a while to answer. Nothing was recorded as failed.",
"Solo tardó en responder. No se anotó ningún fallo."));
                    close |= ui.button(tr("Close", "Cerrar")).clicked();
                }
                Step::PortFailed => {
                    title(ui, &trf!("{name} port recorded as not working", "Puerto {name} anotado con fallo"), RED);
                    body(
                        ui,
                        tr(
"It's in the list below and in the report. Before blaming the card, check the port for dust \
                         or bent pins and try once more with the PC turned off and on again.",
"Está en la lista de abajo y en el reporte. Antes de culpar a la tarjeta, revisa si el puerto tiene polvo o pines doblados y prueba otra vez tras apagar y encender la PC."),
                    );
                    close |= ui.button(tr("Close", "Cerrar")).clicked();
                }
                Step::CableSuspect => {
                    title(ui, tr(
"The cable, adapter or monitor is the likely cause",
"La causa probable es el cable, el adaptador o el monitor"), AMBER);
                    body(
                        ui,
                        tr(
"It fails on a port that works, so this says nothing bad about the card. The port was not \
                         recorded as failed. Test it again with another cable and without adapters.",
"Falla en un puerto que funciona, así que esto no dice nada malo de la tarjeta. No se anotó fallo en el puerto. Vuelve a probarlo con otro cable y sin adaptadores."),
                    );
                    close |= ui.button(tr("Close", "Cerrar")).clicked();
                }
            }
        });
        if check.kind != chosen
            && let Some(b) = self.brackets.get_mut(&gpu.adapter)
        {
            b.target = None;
        }
        if record {
            self.next_dead_id += 1;
            // Only the socket the user clicked is known for sure.
            if let Some(b) = self.brackets.get_mut(&gpu.adapter) {
                b.suggested = None;
            }
            self.dead.push(DeadPort {
                id: self.next_dead_id,
                adapter: gpu.adapter,
                kind: check.kind,
                at: now_hms(),
            });
            self.push_log(
                trf!(
                    "{name} port recorded as not working: {}",
                    "Puerto {name} anotado con fallo: {}",
                    dead_note()
                ),
                RED,
            );
        }
        if !close {
            self.no_signal = Some(check);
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
        let tallies = self.tally_for(gpu);
        let problems = self.bad_count(gpu);
        let total: u32 = tallies.iter().map(|t| t.expected).sum();
        let done: u32 = tallies.iter().map(|t| t.confirmed.min(t.expected)).sum();
        let (verdict, vclass) = if problems > 0 {
            (
                trf!(
                    "{problems} port(s) not working",
                    "{problems} puerto(s) con fallo"
                ),
                "bad",
            )
        } else if done >= total && total > 0 {
            (
                tr("All the ports work", "Todos los puertos funcionan").to_string(),
                "good",
            )
        } else {
            (
                trf!(
                    "Incomplete: picture confirmed on {done} of {total} ports",
                    "Incompleto: imagen confirmada en {done} de {total} puertos"
                ),
                "warn",
            )
        };

        let bracket = self.brackets.get(&gpu.adapter);
        let place = |o: Occupant| match bracket.and_then(|b| b.position(o)) {
            Some((n, true)) => n.to_string(),
            Some((n, false)) => format!("{n} (?)"),
            None => "-".to_string(),
        };
        // The same drawing as in the app, left to right.
        let sockets: String = bracket
            .map(|b| b.slots.as_slice())
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let (who, text, class) = match s.occupant {
                    Some(o) => {
                        let (who, text, color) = self.occupant_info(o);
                        let class = match color {
                            GREEN => "good",
                            RED => "bad",
                            _ => "warn",
                        };
                        (who, text, class)
                    }
                    None => ("&nbsp;".into(), tr("not tested", "sin probar"), "muted"),
                };
                format!(
                    "<div class=\"socket {class}\"><b>{who}</b><span>{} · {}</span><span>{text}</span></div>",
                    i + 1,
                    s.kind.short()
                )
            })
            .collect();

        let mut rows = String::new();
        for (k, v) in &verified {
            rows += &format!(
                "<tr><td><b>{}</b></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td class=\"{}\">{}</td><td class=\"muted\">{}</td></tr>\n",
                trf!("Port {}", "Puerto {}", letter(v.order)),
                place(Occupant::Live(**k)),
                v.kind.label(),
                esc(&v.monitor),
                esc(&v.mode),
                esc(&color_text(v.color)),
                v.at,
                match v.state {
                    s if s.bad() => "bad",
                    PortState::Confirmed => "good",
                    _ => "warn",
                },
                state_label(v.state),
                esc(&v
                    .warnings
                    .iter()
                    .map(Warning::text)
                    .collect::<Vec<_>>()
                    .join(" "))
            );
        }
        for d in &dead {
            rows += &format!(
                "<tr><td><b>{}</b></td><td>{}</td><td>{}</td><td>-</td><td>-</td><td>-</td><td>{}</td><td class=\"bad\">{}</td><td class=\"muted\">{}</td></tr>\n",
                tr("Dead port", "Puerto muerto"),
                place(Occupant::Dead(d.id)),
                d.kind.label(),
                d.at,
                tr("no signal", "sin señal"),
                dead_note()
            );
        }
        if rows.is_empty() {
            rows = format!(
                "<tr><td colspan=9 class=muted>{}</td></tr>",
                tr("No port was tested.", "No se probó ningún puerto.")
            );
        }
        let expected: Vec<String> = tallies
            .iter()
            .map(|t| {
                let (k, c, n) = (t.kind.label(), t.confirmed.min(t.expected), t.expected);
                trf!("{k}: {c} of {n} confirmed", "{k}: {c} de {n} confirmados")
            })
            .collect();
        let heads: String = [
            tr("Port", "Puerto"),
            tr("Position", "Posición"),
            tr("Type", "Tipo"),
            "Monitor",
            tr("Mode", "Modo"),
            "Color",
            tr("Time", "Hora"),
            tr("Result", "Resultado"),
            tr("Notes", "Notas"),
        ]
        .iter()
        .map(|h| format!("<th>{h}</th>"))
        .collect();
        let title = tr("Port Check report", "Reporte de Port Check");
        let legend = tr(
            "\"Picture confirmed\": the tester saw the picture. \"Not confirmed yet\": Windows sends a signal through the port, but nobody confirmed the picture. \"No picture\": nobody confirmed it within 20 seconds, so the monitor probably rejected the signal or the cable/adapter failed. \"Problem\": the tester saw a bad picture. \"No signal\": nothing was detected on that port, but the same cable and monitor worked on another one. \"Position\": place on the card as drawn above, from left to right; (?) means the tester didn't confirm it.",
            "«Imagen confirmada»: la persona vio la imagen. «Sin confirmar»: Windows envía señal por el puerto, pero nadie confirmó la imagen. «Sin imagen»: nadie la confirmó en 20 segundos, así que el monitor probablemente rechazó la señal o falló el cable o adaptador. «Con problema»: la imagen se veía mal. «Sin señal»: no se detectó nada en ese puerto, pero el mismo cable y monitor funcionaron en otro. «Posición»: lugar en la tarjeta según el dibujo, de izquierda a derecha; (?) significa que la persona no lo confirmó.",
        );
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let stamp = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute
        );
        let html = format!(
            r#"<!DOCTYPE html><html lang="{lang}"><head><meta charset="utf-8"><title>{title}</title><style>
body{{background:#0c0e12;color:#eaecf1;font:15px "Segoe UI",system-ui,sans-serif;margin:0;padding:40px}}
.wrap{{max-width:1000px;margin:auto}}
.sockets{{display:flex;flex-wrap:wrap;gap:8px}} .socket{{border:2px solid;border-radius:8px;padding:8px 14px;text-align:center;font-size:13px}}
.socket b,.socket span{{display:block}} .socket b{{font-size:17px}} h1{{margin:0 0 4px;font-size:26px}} .muted{{color:#8a92a3}}
.card{{background:#15181f;border:1px solid #262b36;border-radius:14px;padding:20px 24px;margin:18px 0}}
.verdict{{font-size:20px;font-weight:700}} .good{{color:#4ade80}} .warn{{color:#fbbf24}} .bad{{color:#f87171}}
table{{width:100%;border-collapse:collapse}} th,td{{text-align:left;padding:9px 8px;border-bottom:1px solid #262b36}}
th{{color:#8a92a3;font-weight:600;font-size:13px}}</style></head><body><div class="wrap">
<h1>{title}</h1><div class="muted">{stamp} · Port Check v{ver}</div>
<div class="card"><div class="verdict {vclass}">{verdict}</div>
<p><b>{gpu}</b><br><span class="muted">Driver {drv} · {vram}</span></p>
<p class="muted">{expected}</p><div class="sockets">{sockets}</div></div>
<div class="card"><table><tr>{heads}</tr>
{rows}</table></div>
<p class="muted">{legend}</p>
</div></body></html>"#,
            lang = tr("en", "es"),
            ver = env!("CARGO_PKG_VERSION"),
            gpu = esc(&gpu.name),
            drv = gpu
                .driver_label()
                .unwrap_or_else(|| tr("unknown", "desconocido").into()),
            vram = format!("{:.0} GB VRAM", gpu.vram_mb as f64 / 1024.0),
            expected = expected.join(" · "),
        );

        let file = format!(
            "PortCheck-report-{:04}{:02}{:02}-{:02}{:02}{:02}.html",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        );
        let path = desktop_dir().join(file);
        match std::fs::write(&path, html) {
            Ok(()) => {
                self.push_log(
                    trf!(
                        "Report saved to {}",
                        "Reporte guardado en {}",
                        path.display()
                    ),
                    TEXT,
                );
                open_path(&path.to_string_lossy());
            }
            Err(e) => self.push_log(
                trf!(
                    "Could not save the report: {e}",
                    "No se pudo guardar el reporte: {e}"
                ),
                RED,
            ),
        }
    }

    fn details(&self, ui: &mut egui::Ui, gpu: &Gpu) {
        ui.add_space(4.0);
        egui::CollapsingHeader::new(RichText::new(tr(
"No picture? Troubleshooting",
"¿Sin imagen? Soluciones")).color(MUTED))
            .default_open(false)
            .show(ui, |ui| {
                card(PANEL).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (title, body) in [
                        (
                            tr("Nothing shows up here when you plug in", "No aparece nada al conectar"),
                            tr(
                                "The port, cable or adapter isn't making contact, or the monitor is off. Push the plug \
                                 in firmly, try another cable, and try the same cable on a port that already worked.",
                                "El puerto, cable o adaptador no hace contacto, o el monitor está apagado. Empuja bien el \
                                 conector, prueba otro cable, y prueba el mismo cable en un puerto que ya funcionó.",
                            ),
                        ),
                        (
                            tr("The cable might be in the motherboard", "El cable puede estar en la placa madre"),
                            tr(
                                "The motherboard has its own HDMI/DisplayPort, usually higher up. The graphics card's \
                                 ports are lower, in their own slot. If the processor has no graphics, the \
                                 motherboard's ports give no picture at all.",
                                "La placa madre tiene su propio HDMI/DisplayPort, normalmente más arriba. Los de la \
                                 tarjeta están más abajo, en su propia ranura. Si el procesador no tiene gráficos, \
                                 los puertos de la placa madre no dan imagen.",
                            ),
                        ),
                        (
                            tr(
                                "It shows up here, but the monitor says \"No signal\"",
                                "Aparece aquí, pero el monitor dice «Sin señal»",
                            ),
                            tr(
                                "Windows is sending a signal the monitor won't take. Select the right input on the \
                                 monitor, lower the refresh rate in Windows, replace the cable, and avoid passive \
                                 DisplayPort→HDMI adapters (use an active one for 4K/HDR). HDMI→DisplayPort needs an \
                                 active, powered adapter.",
                                "Windows envía una señal que el monitor no acepta. Elige la entrada correcta en el monitor, \
                                 baja los Hz en Windows, cambia el cable y evita adaptadores pasivos DisplayPort→HDMI (usa \
                                 uno activo para 4K/HDR). HDMI→DisplayPort necesita un adaptador activo con alimentación.",
                            ),
                        ),
                        (
                            tr(
                                "Lower resolution or refresh than the monitor supports",
                                "Menos resolución o Hz de lo que admite el monitor",
                            ),
                            tr(
                                "The cable or adapter can't carry enough bandwidth. Use a certified cable without adapters: \
                                 DisplayPort 1.4 or HDMI Ultra High Speed. On GTX 10/16 and RTX 20 cards, HDMI is 2.0 \
                                 (4K at 60 Hz): use DisplayPort for more.",
                                "El cable o adaptador no tiene suficiente ancho de banda. Usa un cable certificado sin \
                                 adaptadores: DisplayPort 1.4 o HDMI Ultra High Speed. En las GTX 10/16 y RTX 20 el HDMI \
                                 es 2.0 (4K a 60 Hz): usa DisplayPort para más.",
                            ),
                        ),
                        (
                            tr("The picture keeps dropping out or flickers", "La imagen se corta o parpadea"),
                            tr(
                                "Loose or damaged cable, or a worn port. Run the motion test pattern and wiggle the \
                                 plug gently: if the picture cuts out, try another cable before blaming the port.",
                                "Cable flojo o dañado, o puerto gastado. Abre el patrón de movimiento y mueve el conector \
                                 con cuidado: si la imagen se corta, prueba otro cable antes de culpar al puerto.",
                            ),
                        ),
                    ] {
                        ui.label(RichText::new(title).strong());
                        ui.label(RichText::new(body).size(SMALL).color(MUTED));
                        ui.add_space(4.0);
                    }
                });
            });
        if !self.advanced {
            return;
        }
        egui::CollapsingHeader::new(RichText::new(tr("Activity", "Actividad")).color(MUTED))
            .default_open(true)
            .show(ui, |ui| {
                card(PANEL).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for l in self.log.iter().take(12) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&l.at).monospace().size(SMALL).color(FAINT));
                            ui.label(RichText::new(&l.text).size(SMALL).color(l.color));
                        });
                    }
                });
            });
        egui::CollapsingHeader::new(RichText::new(trf!("All driver outputs ({})", "Todas las salidas del driver ({})", gpu.ports.len())).color(MUTED))
            .default_open(false)
            .show(ui, |ui| {
                card(PANEL).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new(
                            tr(
"The driver can list more outputs than the card has physical ports (e.g. a DisplayPort that also \
                             supports HDMI/DVI adapters). The type of an empty output is only a guess — that's why ports are \
                             verified by moving the cable.",
"El driver puede listar más salidas que puertos físicos (p. ej. un DisplayPort que también admite adaptadores HDMI/DVI). El tipo de una salida vacía es solo una suposición, por eso los puertos se prueban moviendo el cable."),
                        )
                        .size(SMALL)
                        .color(FAINT),
                    );
                    ui.add_space(4.0);
                    let seen_ids: BTreeSet<u32> = self.verified.keys().filter(|k| k.adapter == gpu.adapter).map(|k| k.target).collect();
                    egui::Grid::new("raw").num_columns(4).spacing(vec2(24.0, 6.0)).striped(true).show(ui, |ui| {
                        for h in [
                            tr("Output id", "Id de salida"),
                            tr("Reported type", "Tipo indicado"),
                            tr("State", "Estado"),
                            "Monitor",
                        ] {
                            ui.label(RichText::new(h).size(SMALL).color(MUTED).strong());
                        }
                        ui.end_row();
                        for p in &gpu.ports {
                            ui.label(RichText::new(format!("{:#06x}", p.key.target)).monospace().size(SMALL));
                            ui.label(RichText::new(p.kind.label()).color(kind_color(p.kind)).size(SMALL));
                            let (s, c) = match (&p.active, p.connected, seen_ids.contains(&p.key.target)) {
                                (Some(_), _, _) => (tr("active", "activa"), GREEN),
                                (None, true, _) => (tr("detected", "detectada"), AMBER),
                                (None, false, true) => (tr("empty · tested", "vacía · probada"), FAINT),
                                _ => (tr("empty", "vacía"), FAINT),
                            };
                            ui.label(RichText::new(s).color(c).size(SMALL));
                            ui.label(RichText::new(p.monitor.clone().unwrap_or_else(|| "—".into())).size(SMALL).color(MUTED));
                            ui.end_row();
                        }
                    });
                });
            });
    }
}

/// Windows' language, unless `--lang en` or `--lang es` says otherwise.
fn pick_language() {
    let args: Vec<String> = std::env::args().collect();
    let forced = args
        .iter()
        .position(|a| a == "--lang")
        .and_then(|i| args.get(i + 1));
    set_spanish(match forced.map(String::as_str) {
        Some("es") => true,
        Some("en") => false,
        _ => system_is_spanish(),
    });
}

fn main() -> eframe::Result {
    pick_language();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Port Check")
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
