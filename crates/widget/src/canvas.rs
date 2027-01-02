//! 메모리에 그리기. 그래픽 드라이버를 불러오지 않아 가볍고, 창이 없어도 같은 그림이 나온다.
//!
//! 자리와 크기는 모두 실제 화소다. 화면은 `Item` 목록 하나이고, 목록이 달라진 곳만 다시 칠한다.

use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Area {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub const fn is_empty(self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    /// 네 변을 안쪽으로 옮긴다. 음수면 바깥쪽이다.
    pub const fn inset(self, by: i32) -> Self {
        Self::new(self.x + by, self.y + by, self.w - 2 * by, self.h - 2 * by)
    }

    pub const fn contains(self, (x, y): (i32, i32)) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn intersect(self, other: Self) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        Self::new(x, y, (self.right().min(other.right()) - x).max(0), (self.bottom().min(other.bottom()) - y).max(0))
    }

    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self::new(x, y, self.right().max(other.right()) - x, self.bottom().max(other.bottom()) - y)
    }

    /// 이 안의 한가운데에 놓은 상자. 홀수로 남으면 왼쪽 위로 붙인다.
    pub const fn center(self, w: i32, h: i32) -> Self {
        Self::new(self.x + (self.w - w).div_euclid(2), self.y + (self.h - h).div_euclid(2), w, h)
    }
}

/// 0xAARRGGBB. 색에 투명도를 곱해 두지 않은 값이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u32);

impl Color {
    pub const CLEAR: Self = Self(0);

    pub const fn rgb(rgb: u32) -> Self {
        Self(0xFF00_0000 | rgb)
    }

    pub const fn with_alpha(self, alpha: u8) -> Self {
        Self(self.0 & 0xFF_FFFF | (alpha as u32) << 24)
    }

    const fn channel(self, shift: u32) -> u32 {
        self.0 >> shift & 0xFF
    }

    pub fn fade(self, opacity: f32) -> Self {
        self.with_alpha((self.channel(24) as f32 * opacity).round() as u8)
    }

    /// amount가 0이면 그대로, 1이면 `toward`.
    pub fn mix(self, toward: Self, amount: f32) -> Self {
        let blend = |shift| {
            let (a, b) = (self.channel(shift) as f32, toward.channel(shift) as f32);
            ((a + (b - a) * amount).round() as u32) << shift
        };
        Self(blend(24) | blend(16) | blend(8) | blend(0))
    }

    fn premultiplied(self) -> u32 {
        let alpha = self.channel(24);
        scale(self.0 | 0xFF00_0000, alpha)
    }
}

/// 네 채널에 amount/255를 곱한다.
#[inline]
const fn scale(pixel: u32, amount: u32) -> u32 {
    const HALF: u32 = 0x0080_0080;
    const PAIR: u32 = 0x00FF_00FF;
    let low = (pixel & PAIR) * amount + HALF;
    let high = (pixel >> 8 & PAIR) * amount + HALF;
    (low + (low >> 8 & PAIR)) >> 8 & PAIR | (high + (high >> 8 & PAIR)) & !PAIR
}

/// 투명도를 미리 곱한 두 화소를 겹친다.
#[inline]
const fn over(below: u32, above: u32) -> u32 {
    match above >> 24 {
        0 => below,
        255 => above,
        alpha => above + scale(below, 255 - alpha),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    Solid(Color),
    /// 위에서 아래로
    Down(Color, Color),
    /// 왼쪽에서 오른쪽으로
    Across(Color, Color),
}

/// 글자나 기호의 모양. 색은 그릴 때 정한다.
#[derive(Debug, PartialEq, Eq)]
pub struct Mask {
    pub w: i32,
    pub h: i32,
    pub alpha: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// 왼쪽 위부터 시계 방향의 모서리 반지름
    Fill {
        radii: [f32; 4],
        paint: Paint,
    },
    Outline {
        radius: f32,
        width: i32,
        color: Color,
    },
    /// 사각형 둘레로 번지는 검은 그림자. `area`는 그림자를 만드는 사각형이다.
    Shadow {
        radius: f32,
        blur: f32,
        opacity: f32,
    },
    /// `area`와 같은 크기로 줄여 둔 그림
    Image {
        pixels: Rc<Vec<u32>>,
        radius: f32,
        opacity: f32,
    },
    Text {
        mask: Rc<Mask>,
        color: Color,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub area: Area,
    pub clip: Area,
    pub shape: Shape,
}

impl Item {
    /// 실제로 칠하는 범위.
    fn bounds(&self) -> Area {
        let spread = if let Shape::Shadow { blur, .. } = self.shape { blur.ceil() as i32 } else { 0 };
        self.area.inset(-spread).intersect(self.clip)
    }
}

/// 두 화면이 다른 곳을 모두 담는 사각형.
pub fn difference(old: &[Item], new: &[Item]) -> Area {
    let same = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[same..], &new[same..]);
    let tail = old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| a == b).count();
    let changed = old[..old.len() - tail].iter().chain(&new[..new.len() - tail]);
    changed.fold(Area::default(), |all, item| all.union(item.bounds()))
}

pub struct Canvas<'a> {
    pixels: &'a mut [u32],
    size: Area,
    clip: Area,
    /// 같은 색 글자를 이어 그릴 때 보정표를 다시 만들지 않는다.
    text_tone: Option<(Color, [u32; 256])>,
}

impl<'a> Canvas<'a> {
    /// 투명도를 미리 곱한 32비트 화소를 왼쪽 위부터 한 줄씩 담은 그림.
    pub fn new(pixels: &'a mut [u32], w: i32, h: i32) -> Self {
        assert_eq!(pixels.len(), w as usize * h as usize);
        let size = Area::new(0, 0, w, h);
        Self { pixels, size, clip: size, text_tone: None }
    }

    /// `dirty` 안만 지우고 다시 그린다.
    pub fn draw(&mut self, items: &[Item], dirty: Area, back: Color) {
        let dirty = dirty.intersect(self.size);
        self.clip = dirty;
        for y in dirty.y..dirty.bottom() {
            self.row(y, dirty.x, dirty.right()).fill(back.premultiplied());
        }
        for item in items {
            self.clip = item.clip.intersect(dirty);
            if !item.bounds().intersect(self.clip).is_empty() {
                self.item(item.area, &item.shape);
            }
        }
    }

    fn item(&mut self, area: Area, shape: &Shape) {
        match shape {
            Shape::Fill { radii, paint } => match *paint {
                Paint::Solid(color) => {
                    let color = color.premultiplied();
                    self.rounded(area, *radii, None, |_, _| color);
                }
                Paint::Down(from, to) => {
                    let at = |y: i32| from.mix(to, ((y - area.y) as f32 + 0.5) / area.h as f32).premultiplied();
                    let rows: Vec<u32> = (area.y..area.bottom()).map(at).collect();
                    self.rounded(area, *radii, None, |_, y| rows[(y - area.y) as usize]);
                }
                Paint::Across(from, to) => {
                    let at = |x: i32| from.mix(to, ((x - area.x) as f32 + 0.5) / area.w as f32).premultiplied();
                    let columns: Vec<u32> = (area.x..area.right()).map(at).collect();
                    self.rounded(area, *radii, None, |x, _| columns[(x - area.x) as usize]);
                }
            },
            Shape::Outline { radius, width, color } => {
                let color = color.premultiplied();
                self.rounded(area, [*radius; 4], Some(*width), |_, _| color);
            }
            Shape::Shadow { radius, blur, opacity } => self.shadow(area, *radius, *blur, *opacity),
            Shape::Image { pixels, radius, opacity } => {
                let opacity = (opacity * 255.0).round() as u32;
                self.rounded(area, [*radius; 4], None, |x, y| {
                    scale(pixels[((y - area.y) * area.w + x - area.x) as usize], opacity)
                });
            }
            Shape::Text { mask, color } => self.text(area, mask, *color),
        }
    }

    fn row(&mut self, y: i32, from: i32, to: i32) -> &mut [u32] {
        let start = (y * self.size.w) as usize;
        &mut self.pixels[start + from as usize..start + to as usize]
    }

    /// 한 줄에서 `from..to`를 칠한다. `coverage`는 화소가 도형에 덮인 정도(0~255)다.
    fn span(&mut self, y: i32, from: i32, to: i32, source: impl Fn(i32) -> u32, coverage: impl Fn(i32) -> u32) {
        let (from, to) = (from.max(self.clip.x), to.min(self.clip.right()));
        if from >= to {
            return;
        }
        for (x, pixel) in (from..to).zip(self.row(y, from, to)) {
            *pixel = over(*pixel, scale(source(x), coverage(x)));
        }
    }

    /// 모서리가 둥근 사각형. `line`이 있으면 그 굵기의 테두리만 칠한다.
    fn rounded(&mut self, area: Area, radii: [f32; 4], line: Option<i32>, source: impl Fn(i32, i32) -> u32) {
        let corner = radii.iter().fold(line.unwrap_or(0) as f32, |a, b| a.max(*b)).ceil() as i32;
        // 알약처럼 작은 도형에서도 네 모서리가 겹치지 않게 나눈다.
        let (left, top) = (corner.min(area.w / 2), corner.min(area.h / 2));
        let (right, bottom) = (corner.min(area.w - left), corner.min(area.h - top));
        let inner = line.map(|width| area.inset(width));
        for y in area.y.max(self.clip.y)..area.bottom().min(self.clip.bottom()) {
            let at = |x| source(x, y);
            let (upper, lower) = (y - area.y < top, area.bottom() - y <= bottom);
            if !upper && !lower {
                match line {
                    None => self.span(y, area.x, area.right(), at, |_| 255),
                    Some(width) => {
                        self.span(y, area.x, area.x + width, at, |_| 255);
                        self.span(y, area.right() - width, area.right(), at, |_| 255);
                    }
                }
                continue;
            }
            let covered = |x: i32, radius: f32| {
                let mut amount = coverage(area, radius, x, y);
                if let (Some(inner), Some(width)) = (inner, line) {
                    amount -= coverage(inner, (radius - width as f32).max(0.0), x, y);
                }
                (amount * 255.0).round() as u32
            };
            let (first, second) = if upper { (radii[0], radii[1]) } else { (radii[3], radii[2]) };
            self.span(y, area.x, area.x + left, at, |x| covered(x, first));
            self.span(y, area.right() - right, area.right(), at, |x| covered(x, second));
            if inner.is_none_or(|inner| y < inner.y || y >= inner.bottom()) {
                self.span(y, area.x + left, area.right() - right, at, |_| 255);
            }
        }
    }

    fn shadow(&mut self, area: Area, radius: f32, blur: f32, opacity: f32) {
        // 가장자리에서 떨어진 거리에 따라 정규분포로 옅어진다. 번진 모서리는 원래보다 둥글다.
        let sigma = blur / 3.0;
        let radius = radius.hypot(sigma);
        let steps: Vec<u32> = (0..=(blur * 8.0) as usize)
            .map(|i| {
                let distance = i as f32 / 4.0 - blur;
                let edge = 1.0 / (1.0 + (1.7 * distance / sigma).exp());
                (edge * opacity * 255.0).round() as u32
            })
            .collect();
        let full = (opacity * 255.0).round() as u32;
        let reach = area.inset(-blur.ceil() as i32);
        for y in reach.y.max(self.clip.y)..reach.bottom().min(self.clip.bottom()) {
            let black = |x| {
                let distance = distance(area, radius, x, y);
                let step = ((distance + blur) * 4.0).max(0.0) as usize;
                if distance <= -blur { full } else { steps.get(step).copied().unwrap_or(0) }
            };
            self.span(y, reach.x, reach.right(), |_| 0xFF00_0000, black);
        }
    }

    fn text(&mut self, area: Area, mask: &Mask, color: Color) {
        let (from, to) = (area.x.max(self.clip.x), area.right().min(self.clip.right()));
        if from >= to {
            return;
        }
        let opaque = color.with_alpha(0xFF).premultiplied();
        let strength = match &mut self.text_tone {
            Some((cached, table)) if *cached == color => &*table,
            slot => &slot.insert((color, contrast(color))).1,
        };
        let (w, pixels) = (self.size.w, &mut *self.pixels);
        for y in area.y.max(self.clip.y)..area.bottom().min(self.clip.bottom()) {
            let start = ((y - area.y) * mask.w) as usize;
            let line = &mask.alpha[start + (from - area.x) as usize..start + (to - area.x) as usize];
            let row = (y * w) as usize;
            for (pixel, &alpha) in pixels[row + from as usize..row + to as usize].iter_mut().zip(line) {
                *pixel = over(*pixel, scale(opaque, strength[alpha as usize]));
            }
        }
    }
}

/// 화소가 모서리가 둥근 사각형에 덮인 정도 (0~1).
fn coverage(area: Area, radius: f32, x: i32, y: i32) -> f32 {
    (0.5 - distance(area, radius, x, y)).clamp(0.0, 1.0)
}

/// 화소 중심에서 모서리가 둥근 사각형 가장자리까지의 거리. 안쪽은 음수다.
fn distance(area: Area, radius: f32, x: i32, y: i32) -> f32 {
    let (half_w, half_h) = (area.w as f32 / 2.0, area.h as f32 / 2.0);
    let radius = radius.min(half_w).min(half_h).max(0.0);
    let dx = (x as f32 + 0.5 - area.x as f32 - half_w).abs() - half_w + radius;
    let dy = (y as f32 + 0.5 - area.y as f32 - half_h).abs() - half_h + radius;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius
}

/// 글자를 그대로 겹치면 어두운 바탕의 밝은 글자는 가늘어 보인다. 글자색의 밝기와 투명도에 맞춰 덮인 정도를 보정한다.
/// DirectWrite가 감마 1.8에서 쓰는 근사식이다.
fn contrast(color: Color) -> [u32; 256] {
    let light =
        (0.30 * color.channel(16) as f32 + 0.59 * color.channel(8) as f32 + 0.11 * color.channel(0) as f32) / 255.0;
    let opacity = color.channel(24);
    std::array::from_fn(|alpha| {
        let a = alpha as f32 / 255.0;
        let bent = a + a * (1.0 - a) * ((0.1481 * light - 0.8946) * a + 1.4761 * light - 0.3247);
        (bent * 255.0).round() as u32 * opacity / 255
    })
}

/// 정사각형 그림을 `size`로 줄인다. 겹치는 넓이만큼 섞어 작은 크기에서도 거칠어지지 않는다.
pub fn shrink(source: &[u32], from: usize, size: usize) -> Vec<u32> {
    let weights: Vec<Vec<(usize, f32)>> = (0..size)
        .map(|i| {
            let ratio = from as f32 / size as f32;
            let (start, end) = (i as f32 * ratio, (i + 1) as f32 * ratio);
            let cover = |k: usize| (end.min(k as f32 + 1.0) - start.max(k as f32)) / ratio;
            (start as usize..(end.ceil() as usize).min(from)).map(|k| (k, cover(k))).collect()
        })
        .collect();
    let mut result = Vec::with_capacity(size * size);
    for rows in &weights {
        for columns in &weights {
            let mut sum = [0.0f32; 4];
            for (y, wy) in rows {
                for (x, wx) in columns {
                    for (channel, total) in source[y * from + x].to_le_bytes().iter().zip(&mut sum) {
                        *total += *channel as f32 * wy * wx;
                    }
                }
            }
            result.push(u32::from_le_bytes(sum.map(|v| v.round() as u8)));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color::rgb(0xFF0000);

    fn paint(w: i32, h: i32, items: &[Item]) -> Vec<u32> {
        let mut pixels = vec![0; (w * h) as usize];
        Canvas::new(&mut pixels, w, h).draw(items, Area::new(0, 0, w, h), Color::CLEAR);
        pixels
    }

    fn item(area: Area, shape: Shape) -> Item {
        Item { area, clip: Area::new(0, 0, 999, 999), shape }
    }

    fn fill(area: Area, radius: f32, color: Color) -> Item {
        item(area, Shape::Fill { radii: [radius; 4], paint: Paint::Solid(color) })
    }

    #[test]
    fn 색을_정확히_겹친다() {
        for amount in 0..=255 {
            for value in 0..=255u32 {
                let expected = (value * amount + 127) / 255;
                assert_eq!(scale(value * 0x0101_0101, amount), expected * 0x0101_0101);
            }
        }
        assert_eq!(Color(0x80FF_FFFF).premultiplied(), 0x8080_8080);
        assert_eq!(over(0xFF00_0000, 0x8080_8080), 0xFF80_8080);
        assert_eq!(RED.mix(Color::rgb(0x0000FF), 0.5), Color::rgb(0x800080));
        assert_eq!(RED.fade(0.5), Color(0x80FF_0000));
    }

    #[test]
    fn 둥근_도형은_대칭이고_모서리가_겹치지_않는다() {
        for (w, h, radius) in [(9, 9, 4.5), (10, 7, 3.5), (24, 24, 8.0), (5, 5, 9.0)] {
            let half = Color(0x8000_00FF);
            for shape in [
                Shape::Fill { radii: [radius; 4], paint: Paint::Solid(half) },
                Shape::Outline { radius, width: 2, color: half },
            ] {
                let pixels = paint(w, h, &[item(Area::new(0, 0, w, h), shape)]);
                let at = |x: i32, y: i32| pixels[(y * w + x) as usize];
                for y in 0..h {
                    for x in 0..w {
                        assert_eq!(at(x, y), at(w - 1 - x, y), "{w}x{h} {x},{y}");
                        assert_eq!(at(x, y), at(x, h - 1 - y), "{w}x{h} {x},{y}");
                        // 두 번 칠해 진해진 곳이 없다.
                        assert!(at(x, y) >> 24 <= 0x80);
                    }
                }
                assert!(at(0, 0) >> 24 < 0x60);
                assert_eq!(at(w / 2, 0) >> 24, 0x80);
            }
        }
        let ring =
            paint(20, 20, &[item(Area::new(0, 0, 20, 20), Shape::Outline { radius: 6.0, width: 2, color: RED })]);
        assert_eq!((ring[10 * 20 + 1], ring[10 * 20 + 2], ring[10 * 20 + 10]), (0xFFFF_0000, 0, 0));
    }

    #[test]
    fn 달라진_곳만_다시_그려도_결과가_같다() {
        let back = fill(Area::new(0, 0, 40, 30), 8.0, Color(0xE020_2230));
        let shadow = item(Area::new(6, 6, 28, 18), Shape::Shadow { radius: 5.0, blur: 6.0, opacity: 0.5 });
        let mask = Rc::new(Mask { w: 3, h: 2, alpha: vec![0, 128, 255, 255, 128, 0] });
        let text = |x| item(Area::new(x, 9, 3, 2), Shape::Text { mask: mask.clone(), color: Color(0xCCF0_F1F6) });
        let old = [back.clone(), shadow.clone(), text(10), fill(Area::new(20, 20, 5, 5), 2.0, RED)];
        let new = [back.clone(), shadow.clone(), text(12), text(30), fill(Area::new(20, 20, 5, 5), 2.0, RED)];
        let dirty = difference(&old, &new);
        assert_eq!(dirty, Area::new(10, 9, 23, 2));
        let mut pixels = paint(40, 30, &old);
        Canvas::new(&mut pixels, 40, 30).draw(&new, dirty, Color::CLEAR);
        assert_eq!(pixels, paint(40, 30, &new));
        assert!(difference(&new, &new).is_empty());
        assert_eq!(difference(&[], &[back]), Area::new(0, 0, 40, 30));
    }

    #[test]
    fn 그림자는_바깥으로_갈수록_옅다() {
        let shadow = Shape::Shadow { radius: 8.0, blur: 9.0, opacity: 0.5 };
        let pixels = paint(60, 60, &[item(Area::new(12, 12, 36, 36), shadow)]);
        let row: Vec<u32> = pixels[30 * 60..31 * 60].iter().map(|p| p >> 24).collect();
        assert!(row[..30].is_sorted() && row[30..].is_sorted_by(|a, b| a >= b));
        assert_eq!((row[0], row[30]), (0, 128));
        // 가장자리에서는 절반이다.
        assert!((63..=65).contains(&((row[11] + row[12]) / 2)));
    }

    #[test]
    fn 그림을_줄여도_밝기가_같다() {
        let source: Vec<u32> = (0..128 * 128).map(|i| if i % 2 == 0 { 0xFF00_0000 } else { 0xFFFF_FFFF }).collect();
        for size in [30, 45, 60, 128] {
            let small = shrink(&source, 128, size);
            assert_eq!(small.len(), size * size);
            let mean = small.iter().map(|p| p & 0xFF).sum::<u32>() / small.len() as u32;
            assert!((125..=130).contains(&mean) && small.iter().all(|p| p >> 24 == 0xFF), "{size}: {mean}");
        }
    }
}
