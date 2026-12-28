//! Track a small grayscale patch around the last selected target on CPU.
use crate::capture::RawFrame;
const W: i32 = 96;
const H: i32 = 54;
type Grid = [i16; (W * H) as usize];
fn grid(f: &RawFrame) -> Grid {
    std::array::from_fn(|i| {
        let x = (i % W as usize) * f.width as usize / W as usize;
        let y = (i / W as usize) * f.height as usize / H as usize;
        let j = 4 * (y * f.width as usize + x);
        (f.rgba[j] as i16 + 2 * f.rgba[j + 1] as i16 + f.rgba[j + 2] as i16) / 4
    })
}
pub struct Tracker {
    anchor: Grid,
    x: i32,
    y: i32,
    ox: i32,
    oy: i32,
}
impl Tracker {
    pub fn new(f: &RawFrame, xy: [f32; 2]) -> Self {
        let x = (xy[0] * W as f32) as i32;
        let y = (xy[1] * H as f32) as i32;
        Self {
            anchor: grid(f),
            x,
            y,
            ox: x,
            oy: y,
        }
    }
    pub fn locate(&mut self, f: &RawFrame) -> Option<[f32; 2]> {
        let current = grid(f);
        if !(3..W - 3).contains(&self.ox) || !(3..H - 3).contains(&self.oy) {
            return None;
        }
        let mut best = (i32::MAX, 0, 0);
        let mut second = i32::MAX;
        for y in (self.y - 6).max(3)..=(self.y + 6).min(H - 4) {
            for x in (self.x - 7).max(3)..=(self.x + 7).min(W - 4) {
                let mut score = 0;
                for j in -3..=3 {
                    for i in -3..=3 {
                        let a = self.anchor[((self.oy + j) * W + self.ox + i) as usize];
                        let b = current[((y + j) * W + x + i) as usize];
                        score += (a - b).abs() as i32;
                    }
                }
                if score < best.0 {
                    second = best.0;
                    best = (score, x, y)
                } else {
                    second = second.min(score)
                }
            }
        }
        if best.0 > 49 * 36 || second - best.0 < 60 {
            return None;
        }
        self.x = best.1;
        self.y = best.2;
        Some([self.x as f32 / W as f32, self.y as f32 / H as f32])
    }
}
#[test]
fn rejects_flat_area() {
    let f = RawFrame {
        width: 96,
        height: 54,
        rgba: vec![0; 96 * 54 * 4],
        captured_at: std::time::Instant::now(),
    };
    assert!(Tracker::new(&f, [0.5, 0.5]).locate(&f).is_none());
}
