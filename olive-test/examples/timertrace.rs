//! Debug: per-instruction pc, TIMA, counter, TAC, IF, BC, for M-cycles [from, to).
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut gb = olive_test::build_gb(std::path::Path::new(&a[1]), None).unwrap();
    let from: u64 = a[2].parse().unwrap();
    let to: u64 = a[3].parse().unwrap();
    while gb.bus.mcycles < to {
        if gb.bus.mcycles >= from {
            let t = &gb.bus.timer;
            println!("mc={} pc={:04X} op={:02X} tima={:02X} ctr={:04X} tac={:X} if={:02X} bc={:04X}", gb.bus.mcycles, gb.cpu.pc, gb.peek(gb.cpu.pc), t.tima, t.counter, t.tac, gb.bus.iflag, gb.cpu.bc());
        }
        gb.step();
    }
}
