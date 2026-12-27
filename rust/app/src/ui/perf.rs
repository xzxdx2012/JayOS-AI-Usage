use std::path::Path;
use std::time::Instant;

const FRAMES: u32 = 20;

pub fn frames(dir: Option<&Path>, name: &str, mut frame: impl FnMut()) {
    let Some(dir) = dir else { return };
    frame();
    let t = Instant::now();
    for _ in 0..FRAMES {
        frame();
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / FRAMES as f64;
    let _ = std::fs::write(dir.join(format!("{name}.txt")), format!("{ms:.2}"));
}
