//! What the self-test measured, and whether that is good enough.

pub struct Report {
    pub startup_ms: u64,
    /// Memory with the guide open and nothing played yet.
    pub guide_mb: u64,
    /// Frames drawn in 5 seconds of doing nothing.
    pub idle_frames: u32,
    pub video_mb: u64,
    pub zap10_mb: u64,
    pub zap50_mb: u64,
    pub scroll_p95_ms: f32,
    pub scroll_worst_ms: f32,
    /// New video pictures shown during the 10 seconds of scrolling; the test streams have 50 a second.
    pub scroll_pictures: u32,
    pub dropped: i64,
    pub hwdec: String,
    /// The most connections open at once over the channel changes.
    pub max_open: u32,
    /// Connections made while switching between preview, overlay and full screen.
    pub mode_connections: u32,
}

impl Report {
    pub fn failures(&self) -> Vec<String> {
        [
            (self.startup_ms > 1000, format!("window took {} ms, limit 1000", self.startup_ms)),
            (self.guide_mb > 150, format!("{} MB with only the guide open, limit 150", self.guide_mb)),
            (self.idle_frames > 2, format!("{} frames drawn while idle, limit 2", self.idle_frames)),
            (self.zap50_mb > self.zap10_mb + 20, format!("memory grew from {} to {} MB over 40 channel changes, limit 20", self.zap10_mb, self.zap50_mb)),
            (self.scroll_p95_ms > 20.0, format!("scrolling over video: {:.1} ms a frame, limit 20", self.scroll_p95_ms)),
            (self.scroll_worst_ms > 250.0, format!("scrolling over video stopped for {:.0} ms, limit 250", self.scroll_worst_ms)),
            (self.scroll_pictures < 450, format!("{} of 500 pictures shown while scrolling, expected 450", self.scroll_pictures)),
            (self.max_open > 1, format!("{} connections open at once, limit 1", self.max_open)),
            (self.mode_connections != 1, format!("{} connections while changing view, expected 1", self.mode_connections)),
            (self.hwdec.is_empty() || self.hwdec == "no", "video isn't decoded by the graphics card".into()),
        ]
        .into_iter()
        .filter_map(|(failed, why)| failed.then_some(why))
        .collect()
    }

    pub fn print(&self) {
        println!("system            {} {}", std::env::consts::OS, std::env::consts::ARCH);
        println!("window on screen  {} ms", self.startup_ms);
        println!("memory, guide     {} MB", self.guide_mb);
        println!("idle frames       {}", self.idle_frames);
        println!("memory, video     {} MB", self.video_mb);
        println!("decoder           {}", self.hwdec);
        println!("scroll frame time {:.1} ms (95%), {:.1} ms worst", self.scroll_p95_ms, self.scroll_worst_ms);
        println!("video, scrolling  {} of 500 pictures", self.scroll_pictures);
        println!("dropped pictures  {}", self.dropped);
        println!("memory, 10 zaps   {} MB", self.zap10_mb);
        println!("memory, 50 zaps   {} MB", self.zap50_mb);
        println!("most connections  {}", self.max_open);
        println!("view changes      {} connection(s)", self.mode_connections);
    }
}

/// The value 95% of `ms` are at or under.
pub fn p95(ms: &[f32]) -> f32 {
    let mut sorted = ms.to_vec();
    sorted.sort_by(f32::total_cmp);
    sorted.get((sorted.len() * 95).div_ceil(100).saturating_sub(1)).copied().unwrap_or(f32::INFINITY)
}

/// Two looks at the same RGBA pixels: neither is all one colour, and they differ.
pub fn moving(a: &[u8], b: &[u8]) -> bool {
    let varied = |l: &[u8]| l.chunks_exact(4).any(|p| p[..3] != l[..3]);
    varied(a) && varied(b) && a != b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> Report {
        Report {
            startup_ms: 1000,
            guide_mb: 150,
            idle_frames: 2,
            video_mb: 900,
            zap10_mb: 400,
            zap50_mb: 420,
            scroll_p95_ms: 20.0,
            scroll_worst_ms: 90.0,
            scroll_pictures: 450,
            dropped: 7,
            hwdec: "nvdec".into(),
            max_open: 1,
            mode_connections: 1,
        }
    }

    #[test]
    fn a_good_run_has_no_failures() {
        assert!(good().failures().is_empty());
    }

    #[test]
    fn each_limit_is_checked() {
        let one = |f: fn(&mut Report)| {
            let mut r = good();
            f(&mut r);
            r.failures().len()
        };
        assert_eq!(one(|r| r.startup_ms = 1001), 1);
        assert_eq!(one(|r| r.guide_mb = 151), 1);
        assert_eq!(one(|r| r.idle_frames = 3), 1);
        assert_eq!(one(|r| r.zap50_mb = r.zap10_mb + 21), 1);
        assert_eq!(one(|r| r.scroll_p95_ms = 20.1), 1);
        assert_eq!(one(|r| r.scroll_worst_ms = 251.0), 1);
        assert_eq!(one(|r| r.scroll_pictures = 449), 1);
        assert_eq!(one(|r| r.max_open = 2), 1);
        assert_eq!(one(|r| r.mode_connections = 2), 1);
        assert_eq!(one(|r| r.hwdec = "no".into()), 1);
    }

    #[test]
    fn p95_of_hundred() {
        let v: Vec<f32> = (1..=100).map(|n| n as f32).collect();
        assert_eq!(p95(&v), 95.0);
        assert_eq!(p95(&[]), f32::INFINITY);
    }

    #[test]
    fn black_or_frozen_is_not_moving() {
        let (black, one, two) = ([0u8, 0, 0, 255].repeat(3), [0, 0, 0, 255, 9, 0, 0, 255], [0, 0, 0, 255, 0, 9, 0, 255]);
        assert!(moving(&one, &two));
        assert!(!moving(&one, &one));
        assert!(!moving(&black, &one));
        assert!(!moving(&[], &one));
    }
}
