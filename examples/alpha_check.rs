fn main() {
    let img = image::open("/tmp/reactor_quiet.png").unwrap().to_rgba8();
    let (w, h) = img.dimensions();
    println!("size {}x{}", w, h);
    let mut opaque = 0u32;
    let mut partial = 0u32;
    let mut clear = 0u32;
    for p in img.pixels() {
        match p[3] {
            255 => opaque += 1,
            0 => clear += 1,
            _ => partial += 1,
        }
    }
    println!("opaque={opaque} partial={partial} clear={clear}");
    for (x, y) in [
        (160u32, 130u32),
        (160, 110),
        (160, 90),
        (160, 160),
        (120, 120),
        (200, 120),
        (160, 60),
        (160, 200),
    ] {
        println!("({x},{y}) = {:?}", img.get_pixel(x, y));
    }
}
