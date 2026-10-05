//! Debug: run ROM with SCRIPT_A for N frames, keep its battery save, boot again with it and run
//! SCRIPT_B for M frames, writing PNGs. savecycle ROM A N B M out_prefix [hours_later]
//! The first run's clock starts at host time T0; the second boots at T0 + hours_later.
use olive_test::input_script::InputScript;
const T0: i64 = 1_760_000_000;
fn run(rom: &[u8], save: Option<&[u8]>, script: &str, frames: u32, host: i64) -> olive_core::Gb {
    let mut gb = olive_core::Gb::new(rom, olive_core::Options::default()).unwrap();
    if let Some(s) = save {
        assert!(gb.load_save(s));
    }
    gb.set_host_time(host);
    let sc = InputScript::load(std::path::Path::new(script)).unwrap();
    for f in 0..frames {
        gb.set_buttons(sc.buttons_at(f).unwrap());
        gb.run_frame();
    }
    gb
}
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let rom = olive_test::load_rom(std::path::Path::new(&a[1])).unwrap();
    let later: i64 = a.get(7).map(|h| h.parse::<i64>().unwrap() * 3600).unwrap_or(0);
    let first = run(&rom, None, &a[2], a[3].parse().unwrap(), T0);
    if let Some(r) = &first.bus.cart.rtc {
        println!("rtc after first run: {}d {:02}:{:02}:{:02}", r.days, r.hours, r.mins, r.secs);
    }
    let save = first.save_data().unwrap();
    println!("save {} bytes, nonzero {}", save.len(), save.iter().filter(|&&b| b != 0).count());
    for (tag, s) in [("fresh", None), ("loaded", Some(save.as_slice()))] {
        let gb = run(&rom, s, &a[4], a[5].parse().unwrap(), T0 + later);
        if let Some(r) = &gb.bus.cart.rtc {
            println!("{tag} rtc: {}d {:02}:{:02}:{:02}", r.days, r.hours, r.mins, r.secs);
        }
        olive_test::write_png(std::path::Path::new(&format!("{}-{tag}.png", a[6])), &gb).unwrap();
        println!("{tag} fb_hash={:016x}", olive_test::fb_hash(gb.framebuffer()));
    }
}
