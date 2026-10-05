//! Debug: a SameSuite ROM's CorrectResults (from its .sym) next to what it stored at $C000.
//! ssdiff ROM [bytes]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rom_path = std::path::Path::new(&a[1]);
    let n: u16 = a.get(2).map(|s| s.parse().unwrap()).unwrap_or(64);
    let sym = std::fs::read_to_string(rom_path.with_extension("sym")).unwrap();
    let addr = sym
        .lines()
        .find(|l| l.ends_with(" CorrectResults"))
        .map(|l| u16::from_str_radix(&l[3..7], 16).unwrap())
        .expect("CorrectResults in .sym");
    let mut gb = olive_test::build_gb(rom_path, None).unwrap();
    for _ in 0..200 {
        gb.run_frame();
    }
    for row in 0..n / 8 {
        let want: Vec<String> = (0..8).map(|i| format!("{:02X}", gb.peek(addr + row * 8 + i))).collect();
        let got: Vec<String> = (0..8).map(|i| format!("{:02X}", gb.peek(0xC000 + row * 8 + i))).collect();
        let mark = if want == got { " " } else { "*" };
        println!("{mark} want {}   got {}", want.join(" "), got.join(" "));
    }
}
