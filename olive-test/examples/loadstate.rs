//! Debug: load a save state file into a fresh machine for ROM and report the result.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut gb = olive_test::build_gb(std::path::Path::new(&a[1]), None).unwrap();
    let data = std::fs::read(&a[2]).unwrap();
    println!("{:?}", gb.load_state(&data));
    println!("now: {} lcdc={:02X} bgp={:02X} nr50={:02X} ram0={:02X?}", olive_test::cpu_state_line(&gb), gb.bus.ppu.lcdc, gb.bus.ppu.bgp, gb.peek(0xFF24), &gb.bus.wram[..8]);
}
