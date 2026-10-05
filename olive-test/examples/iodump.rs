//! Debug: post-boot FF00-FF7F (peek) for a ROM and model.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rom = olive_test::load_rom(std::path::Path::new(&a[1])).unwrap();
    let model = a.get(2).map(|m| olive_test::parse_model(m).unwrap());
    let gb = olive_core::Gb::new(&rom, olive_core::Options { model }).unwrap();
    for row in 0..16u16 {
        let base = 0xFF00 + row * 8;
        let v: Vec<String> = (0..8).map(|i| format!("{:02X}", gb.peek(base + i))).collect();
        println!("{base:04X}: {}", v.join(" "));
    }
}
