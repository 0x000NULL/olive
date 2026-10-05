//! Debug: report when IF bits rise and when PC reaches given addresses.
//! irqprobe ROM max_mcycles addr1,addr2,...
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut gb = olive_test::build_gb(std::path::Path::new(&a[1]), None).unwrap();
    let max: u64 = a[2].parse().unwrap();
    let addrs: Vec<u16> = a[3].split(',').map(|s| u16::from_str_radix(s, 16).unwrap()).collect();
    let mut last_if = gb.bus.iflag;
    let mut last_pc = 0xFFFF;
    while gb.bus.mcycles < max {
        gb.step();
        let f = gb.bus.iflag;
        if f & !last_if & 0x1F != 0 {
            println!("mc={} IF rise {:02X} ly={} dot={}", gb.bus.mcycles, f & !last_if, gb.bus.ppu.line, gb.bus.ppu.dot);
        }
        last_if = f;
        if gb.cpu.pc != last_pc && addrs.contains(&gb.cpu.pc) {
            println!("mc={} pc={:04X} {:?}", gb.bus.mcycles, gb.cpu.pc, gb.cpu.state);
        }
        last_pc = gb.cpu.pc;
    }
}
