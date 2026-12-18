// Dev check: opens the test pattern on the last active monitor.
//   pattern_demo [N]        start on pattern N (0 = colour bars, 7 = motion), close after 40 s
//   pattern_demo confirm S  show the "Can you see this?" prompt with an S-second timeout
//                           and print the answer
use gpu_port_check::pattern::{self, PatternRequest};
use std::time::Duration;

fn main() {
    let gpus = gpu_port_check::display::enumerate().unwrap();
    let m = gpus
        .iter()
        .flat_map(|g| g.ports.iter())
        .filter_map(|p| p.active.clone())
        .last()
        .unwrap();
    let args: Vec<String> = std::env::args().collect();
    let confirm = args.get(1).is_some_and(|a| a == "confirm");
    let (tx, rx) = std::sync::mpsc::channel();
    pattern::open(PatternRequest {
        x: m.x,
        y: m.y,
        width: m.width,
        height: m.height,
        title: "HDMI · Port B  ·  C24F390".into(),
        subtitle: format!(
            "{} × {}  ·  {:.0} Hz  —  if you can read this, the port works",
            m.width, m.height, m.refresh_hz
        ),
        start_mode: if confirm {
            0
        } else {
            args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0)
        },
        confirm: confirm.then(|| {
            (
                tx,
                Duration::from_secs(args.get(2).and_then(|a| a.parse().ok()).unwrap_or(20)),
            )
        }),
    });
    if confirm {
        println!("answer: {:?}", rx.recv());
    } else {
        std::thread::sleep(Duration::from_secs(40));
    }
}
