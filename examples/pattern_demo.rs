// Opens the test pattern on the last active monitor for 40 seconds (dev check).
// Optional argument: pattern number to start on (0 = colour bars, 7 = motion).
fn main() {
    let gpus = gpu_port_check::display::enumerate().unwrap();
    let m = gpus
        .iter()
        .flat_map(|g| g.ports.iter())
        .filter_map(|p| p.active.clone())
        .last()
        .unwrap();
    gpu_port_check::pattern::open(gpu_port_check::pattern::PatternRequest {
        x: m.x,
        y: m.y,
        width: m.width,
        height: m.height,
        title: "HDMI · Port B  ·  C24F390".into(),
        start_mode: std::env::args()
            .nth(1)
            .and_then(|a| a.parse().ok())
            .unwrap_or(0),
        subtitle: format!(
            "{} × {}  ·  {:.0} Hz  —  if you can read this, the port works",
            m.width, m.height, m.refresh_hz
        ),
    });
    std::thread::sleep(std::time::Duration::from_secs(40));
}
