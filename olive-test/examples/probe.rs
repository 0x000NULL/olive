//! Debug probe: run a ROM until PC hits an address, print the CPU state.
//! cargo run --release -p olive-test --example probe -- ROM ADDR_HEX [model] [max_frames]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let model = a.get(3).map(|m| olive_test::parse_model(m).unwrap());
    let mut gb = olive_test::build_gb(std::path::Path::new(&a[1]), model).unwrap();
    let addr = u16::from_str_radix(&a[2], 16).unwrap();
    let max: u64 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(600);
    let mut hits = 0;
    while gb.frame_count() < max {
        gb.step();
        if gb.cpu.pc == addr {
            println!("hit {:04X}: {} mcycles={}", addr, olive_test::cpu_state_line(&gb), gb.bus.mcycles);
            hits += 1;
            if hits >= 3 {
                return;
            }
        }
    }
    println!("no hit; {}", olive_test::cpu_state_line(&gb));
}
