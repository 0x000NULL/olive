//! Debug: run a ROM N frames and hex-dump memory. memdump ROM frames addr_hex len [model]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let model = a.get(5).map(|m| olive_test::parse_model(m).unwrap());
    let mut gb = olive_test::build_gb(std::path::Path::new(&a[1]), model).unwrap();
    for _ in 0..a[2].parse::<u32>().unwrap() {
        gb.run_frame();
    }
    let start = u16::from_str_radix(&a[3], 16).unwrap();
    let len: u16 = a[4].parse().unwrap();
    for row in 0..len.div_ceil(8) {
        let v: Vec<String> = (0..8).map(|i| format!("{:02X}", gb.peek(start + row * 8 + i))).collect();
        println!("{:04X}: {}", start + row * 8, v.join(" "));
    }
}
