//! Debug: from the first time PC reaches ADDR, log mcycle, pc, opcode, PCM12/PCM34 per step for N steps.
//! apulog ROM addr_hex steps
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut gb = olive_test::build_gb(std::path::Path::new(&a[1]), None).unwrap();
    let addr = u16::from_str_radix(&a[2], 16).unwrap();
    let n: u32 = a[3].parse().unwrap();
    while gb.cpu.pc != addr {
        gb.step();
    }
    for _ in 0..n {
        println!("mc={} pc={:04X} op={:02X} pcm12={:02X} pcm34={:02X} a={:02X} ch2={:?}", gb.bus.mcycles, gb.cpu.pc, gb.peek(gb.cpu.pc), gb.bus.apu.pcm12(), gb.bus.apu.pcm34(), gb.cpu.a, gb.bus.apu.ch2);
        gb.step();
    }
}
