// Prints every GPU output the driver reports (dev/diagnostic helper).
fn main() {
    for g in gpu_port_check::display::enumerate().unwrap() {
        println!(
            "{} vendor={:04x} vram={}MB driver={:?} ({:?})",
            g.name,
            g.vendor,
            g.vram_mb,
            g.driver_version,
            g.driver_label()
        );
        for p in g.ports {
            println!(
                "  {:?} #{} target={} connected={} monitor={:?}",
                p.kind, p.number, p.key.target, p.connected, p.monitor
            );
            if p.connected {
                println!(
                    "     active={:?}\n     color={:?} edid_ok={} native={:?}",
                    p.active, p.color, p.edid_ok, p.native
                );
            }
        }
    }
}
