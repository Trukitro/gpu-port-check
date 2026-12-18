fn main() {
    for g in gpu_port_check::display::enumerate().unwrap() {
        println!("{} vendor={:04x} vram={}MB", g.name, g.vendor, g.vram_mb);
        for p in g.ports {
            println!(
                "  {:?} #{} target={} connected={} monitor={:?} active={:?}",
                p.kind, p.number, p.key.target, p.connected, p.monitor, p.active
            );
        }
    }
}
