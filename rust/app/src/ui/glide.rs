use std::time::Instant;

const EASE: f32 = 0.055;

#[derive(Default)]
pub struct Glide {
    at: f32,
    to: f32,
    last: Option<Instant>,
}

impl Glide {
    pub fn wheel(&mut self, delta: i32, max: f32) {
        self.to = (self.to - delta as f32 * 0.75).clamp(0.0, max);
        self.last.get_or_insert_with(Instant::now);
    }

    pub fn limit(&mut self, max: f32) {
        self.to = self.to.min(max);
        self.at = self.at.min(max);
    }

    pub fn moving(&self) -> bool {
        self.last.is_some()
    }

    pub fn step(&mut self) -> f32 {
        if let Some(last) = self.last {
            let now = Instant::now();
            self.advance((now - last).as_secs_f32());
            self.last = self.last.and(Some(now));
        }
        self.at
    }

    fn advance(&mut self, secs: f32) {
        self.at += (self.to - self.at) * (1.0 - (-secs / EASE).exp());
        if (self.to - self.at).abs() < 0.3 {
            self.at = self.to;
            self.last = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glides_there_and_stops() {
        let mut g = Glide::default();
        g.wheel(-120, 500.0);
        assert!(g.moving());
        g.advance(0.016);
        assert!(g.at > 5.0 && g.at < 60.0, "{}", g.at);
        for _ in 0..40 {
            g.advance(0.016);
        }
        assert!(!g.moving() && g.at == 90.0);
        g.wheel(-12000, 500.0);
        g.advance(5.0);
        assert_eq!(g.at, 500.0, "no further than the end");
        g.limit(100.0);
        assert_eq!(g.step(), 100.0);
    }
}
