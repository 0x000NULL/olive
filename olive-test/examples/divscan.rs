//! Debug: run a Mooneye ROM with each initial system counter in [from, to) step 4.
//! divscan ROM model from_hex to_hex
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rom = olive_test::load_rom(std::path::Path::new(&a[1])).unwrap();
    let model = Some(olive_test::parse_model(&a[2]).unwrap());
    let from = u32::from_str_radix(&a[3], 16).unwrap();
    let to = u32::from_str_radix(&a[4], 16).unwrap();
    for c in (from..to).step_by(4) {
        let mut gb = olive_core::Gb::new(&rom, olive_core::Options { model }).unwrap();
        gb.bus.timer.counter = c as u16;
        let out = olive_test::checks::run_and_check(&mut gb, 120, &Default::default(), olive_test::golden::Check::Mooneye, None, None).unwrap();
        if out.passed() {
            println!("pass at {c:04X}");
        }
    }
}
