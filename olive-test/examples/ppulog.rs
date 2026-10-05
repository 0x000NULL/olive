//! Debug: per-step mcycle, pc, opcode, LY, line, dot, mode, IF, IE, for M-cycles [from, to).
//! ppulog ROM from to [model]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let model = a.get(4).map(|m| olive_test::parse_model(m).unwrap());
    let mut gb = olive_test::build_gb(std::path::Path::new(&a[1]), model).unwrap();
    let from: u64 = a[2].parse().unwrap();
    let to: u64 = a[3].parse().unwrap();
    while gb.bus.mcycles < to {
        if gb.bus.mcycles >= from {
            let p = &gb.bus.ppu;
            println!(
                "mc={} pc={:04X} op={:02X} ly={} line={} dot={} mode={} if={:02X} a={:02X} {:?}",
                gb.bus.mcycles,
                gb.cpu.pc,
                gb.peek(gb.cpu.pc),
                p.ly,
                p.line,
                p.dot,
                p.mode,
                gb.bus.iflag,
                gb.cpu.a,
                gb.cpu.state
            );
        }
        gb.step();
    }
}
