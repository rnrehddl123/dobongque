//! 아이콘 줄의 가로 스크롤. 끌면 손가락으로 밀듯 따라오고, 놓으면 미끄러지다 멈춘다.
//!
//! 놓은 뒤의 미끄러짐, 끝을 지나쳤을 때 돌아오기, 고른 아이콘 보이기는 모두 정한 곳까지 점점 느려지며 가는 같은 움직임이다.

use crate::canvas::Area;

/// 끝을 지나서 끌면 이만큼만 따라온다.
const RUBBER: f32 = 0.35;
/// 미끄러지는 시간 (밀리초). 클수록 멀리, 오래 간다.
const FLING: f32 = 240.0;
/// 고른 아이콘을 보이거나 끝으로 돌아오는 시간 (밀리초)
const SNAP: f32 = 70.0;
/// 놓기 직전 이 시간 동안 움직인 빠르기로 미끄러진다 (밀리초).
const RECENT: u64 = 100;
/// 이만큼 멈췄다가 놓으면 미끄러지지 않는다 (밀리초).
const REST: u64 = 60;

/// 화면에 놓인 아이콘 줄.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tabs {
    pub area: Area,
    /// 모든 아이콘을 늘어놓은 폭
    pub content: i32,
    /// 아이콘 한 칸의 폭
    pub cell: i32,
    /// 고른 아이콘의 왼쪽 끝. 스크롤하지 않았을 때의 `area` 기준이다.
    pub chosen: i32,
}

impl Tabs {
    pub fn max_scroll(&self) -> i32 {
        (self.content - self.area.w).max(0)
    }
}

#[derive(Debug)]
struct Hold {
    x: i32,
    at: f32,
    track: Vec<(u64, i32)>,
}

#[derive(Debug, Default)]
pub struct Strip {
    /// 왼쪽으로 밀려난 거리 (화소). 끄는 동안에는 양 끝을 조금 지나칠 수 있다.
    at: f32,
    end: f32,
    hold: Option<Hold>,
    /// 가고 있는 곳과 걸리는 시간
    glide: Option<(f32, f32)>,
    tick: u64,
    /// 마지막으로 본 고른 자리. 바뀔 때만 그 아이콘을 보이게 한다.
    chosen: Option<usize>,
}

impl Strip {
    pub fn offset(&self) -> i32 {
        self.at.round() as i32
    }

    pub fn is_moving(&self) -> bool {
        self.glide.is_some()
    }

    pub fn can_move(&self) -> bool {
        self.end > 0.0
    }

    /// 시간이 흐른 만큼 옮긴다. `push`는 끝에 대고 있을 때 밀리는 빠르기(화소/밀리초)다. 움직였으면 true.
    pub fn advance(&mut self, tick: u64, push: f32) -> bool {
        let passed = tick.saturating_sub(self.tick) as f32;
        self.tick = tick;
        let before = self.offset();
        if push != 0.0 {
            // 잠들어 있던 시간까지 한꺼번에 밀지 않는다.
            self.at = (self.at + push * passed.min(50.0)).clamp(0.0, self.end);
        } else if let Some((to, time)) = self.glide {
            self.at = to + (self.at - to) * (-passed / time).exp();
            if (self.at - to).abs() < 0.5 {
                (self.at, self.glide) = (to, None);
            }
        }
        before != self.offset()
    }

    fn go(&mut self, to: f32, time: f32, animates: bool) {
        let to = to.clamp(0.0, self.end);
        self.glide = (animates && to != self.at).then_some((to, time));
        if !animates {
            self.at = to;
        }
    }

    /// 새로 만든 화면에 맞춘다. 고른 자리가 바뀌었으면 그 아이콘과 옆 아이콘의 일부까지 보이게 한다.
    /// 바로 옮겨서 화면을 다시 만들어야 하면 true.
    pub fn fit(&mut self, tabs: &Tabs, chosen: usize, sorting: bool, animates: bool) -> bool {
        let before = self.offset();
        let first = self.chosen.is_none();
        let changed = self.chosen.replace(chosen) != Some(chosen);
        self.end = tabs.max_scroll() as f32;
        if self.hold.is_some() || sorting {
            return false;
        }
        let goal = self.glide.map_or(self.at, |(to, _)| to);
        if changed {
            let (left, peek) = (tabs.chosen as f32, tabs.cell as f32 * 0.6);
            let right = left + tabs.cell as f32 - tabs.area.w as f32;
            self.go(goal.max(right + peek).min(left - peek), SNAP, animates && !first);
        } else if let Some((to, _)) = &mut self.glide {
            *to = to.clamp(0.0, self.end);
        } else {
            self.at = self.at.clamp(0.0, self.end);
        }
        before != self.offset()
    }

    /// 누르는 순간 미끄러지던 줄이 멈춘다.
    pub fn stop(&mut self) {
        self.glide = None;
    }

    /// 끌기 시작한다.
    pub fn hold(&mut self, x: i32) {
        self.glide = None;
        let over = self.at - self.at.clamp(0.0, self.end);
        self.hold = Some(Hold { x, at: self.at - over + over / RUBBER, track: vec![(self.tick, x)] });
    }

    /// 끄는 대로 따라간다. 움직였으면 true.
    pub fn pull(&mut self, x: i32) -> bool {
        let Some(hold) = &mut self.hold else { return false };
        let tick = self.tick;
        hold.track.retain(|(at, _)| at + RECENT >= tick);
        hold.track.push((tick, x));
        let (raw, before) = (hold.at - (x - hold.x) as f32, self.at.round());
        let inside = raw.clamp(0.0, self.end);
        self.at = inside + (raw - inside) * RUBBER;
        before != self.at.round()
    }

    /// 놓는다. 움직이던 빠르기대로 미끄러지고, 끝을 지나쳤으면 돌아온다.
    /// 손으로 민 움직임의 일부이므로 Windows에서 애니메이션을 꺼도 그대로 한다.
    pub fn release(&mut self) {
        let speed = self.hold.take().map_or(0.0, |hold| {
            let recent = || hold.track.iter().filter(|(at, _)| at + RECENT >= self.tick);
            match (recent().next(), recent().next_back()) {
                (Some(&(from, a)), Some(&(to, b))) if to >= from + 8 && to + REST >= self.tick => {
                    (a - b) as f32 / (to - from) as f32
                }
                _ => 0.0,
            }
        });
        let outside = self.at != self.at.clamp(0.0, self.end);
        if speed != 0.0 && !outside {
            self.go(self.at + speed * FLING, FLING, true);
        } else if outside {
            self.go(self.at, SNAP, true);
        }
    }

    pub fn wheel(&mut self, by: f32, animates: bool) {
        let goal = self.glide.map_or(self.at, |(to, _)| to);
        self.go(goal + by, SNAP, animates);
    }

    /// 순서를 바꾸느라 끝에 대고 있을 때 그쪽으로 더 갈 수 있는지.
    pub fn has_more(&self, way: f32) -> bool {
        if way < 0.0 { self.at > 0.0 } else { way > 0.0 && self.at < self.end }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(chosen: i32) -> Tabs {
        Tabs { area: Area::new(13, 60, 370, 42), content: 740, cell: 36, chosen: 10 + chosen * 36 }
    }

    fn strip() -> Strip {
        let mut strip = Strip::default();
        assert!(!strip.fit(&tabs(0), 0, false, true) && strip.can_move());
        strip
    }

    /// 멈출 때까지 16밀리초씩 보낸다. 지나온 자리를 돌려준다.
    fn settle(strip: &mut Strip) -> Vec<i32> {
        let mut path = vec![strip.offset()];
        while strip.is_moving() {
            strip.advance(strip.tick + 16, 0.0);
            path.push(strip.offset());
            assert!(path.len() < 300);
        }
        path
    }

    #[test]
    fn 끈_만큼_따라오고_놓으면_미끄러진다() {
        let mut strip = strip();
        strip.hold(300);
        for i in 1..=5 {
            strip.advance(i * 16, 0.0);
            assert!(strip.pull(300 - i as i32 * 16));
            assert_eq!(strip.offset(), i as i32 * 16);
        }
        strip.release();
        let path = settle(&mut strip);
        // 1밀리초에 1화소로 끌었으므로 240화소쯤 더 간다. 점점 느려지고 되돌아가지 않는다.
        assert!((315..=325).contains(path.last().unwrap()), "{path:?}");
        assert!(path.is_sorted() && path[1] - path[0] > 10 && path[path.len() - 1] - path[path.len() - 2] <= 1);
    }

    #[test]
    fn 멈췄다가_놓으면_그_자리에_남는다() {
        let mut strip = strip();
        strip.hold(300);
        strip.advance(16, 0.0);
        strip.pull(200);
        strip.advance(200, 0.0);
        strip.release();
        assert!(!strip.is_moving() && strip.offset() == 100);
        // 애니메이션을 끈 컴퓨터에서도 민 것은 미끄러지고, 휠은 바로 옮긴다.
        strip.hold(300);
        strip.advance(220, 0.0);
        strip.pull(260);
        strip.release();
        assert!(strip.is_moving() && *settle(&mut strip).last().unwrap() > 200);
        strip.wheel(-9999.0, false);
        assert!(!strip.is_moving() && strip.offset() == 0);
    }

    #[test]
    fn 끝을_지나면_덜_따라오고_돌아온다() {
        let mut strip = strip();
        strip.hold(100);
        strip.pull(200);
        assert_eq!(strip.offset(), -35);
        strip.release();
        // 돌아오는 도중에 다시 잡아도 튀지 않는다.
        strip.advance(16, 0.0);
        let at = strip.offset();
        assert!(-35 < at && at < 0);
        strip.hold(50);
        strip.pull(50);
        assert_eq!(strip.offset(), at);
        strip.release();
        assert_eq!(settle(&mut strip).last(), Some(&0));
        strip.wheel(9999.0, true);
        assert_eq!(settle(&mut strip).last(), Some(&370));
        strip.wheel(-72.0, true);
        strip.wheel(-72.0, true);
        assert_eq!(settle(&mut strip).last(), Some(&226));
    }

    #[test]
    fn 고른_아이콘이_바뀔_때만_보이게_옮긴다() {
        let mut strip = strip();
        assert!(!strip.fit(&tabs(5), 5, false, true) && !strip.is_moving());
        strip.fit(&tabs(12), 12, false, true);
        // 옆 아이콘도 조금 보인다.
        let at = *settle(&mut strip).last().unwrap();
        assert_eq!(at, 10 + 13 * 36 - 370 + 22);
        // 사용자가 옆으로 밀어 둔 줄은 다시 그려도 그대로다.
        strip.wheel(-9999.0, true);
        settle(&mut strip);
        assert!(!strip.fit(&tabs(12), 12, false, true) && !strip.is_moving() && strip.offset() == 0);
        // 순서를 바꾸는 동안에는 따라가지 않는다.
        strip.fit(&tabs(19), 19, true, true);
        assert!(!strip.is_moving());
        assert!(strip.fit(&tabs(18), 18, false, false) && strip.offset() == 10 + 19 * 36 - 370 + 22);
        // 게임이 줄어 다 들어가면 처음으로 돌아온다.
        let few = Tabs { content: 200, ..tabs(1) };
        assert!(strip.fit(&few, 18, false, true) && strip.offset() == 0 && !strip.can_move());
        // 처음 켤 때는 움직임 없이 바로 보인다.
        let mut fresh = Strip::default();
        assert!(fresh.fit(&tabs(19), 19, false, true) && fresh.offset() == 370 && !fresh.is_moving());
    }

    #[test]
    fn 끝에_대고_있으면_밀린다() {
        let mut strip = strip();
        assert!(!strip.has_more(-1.0) && strip.has_more(1.0) && !strip.has_more(0.0));
        strip.advance(16, 0.5);
        assert_eq!(strip.offset(), 8);
        strip.advance(10_000, 0.5);
        assert_eq!(strip.offset(), 33);
        for i in 0..50 {
            strip.advance(10_000 + i * 50, 0.5);
        }
        assert!(strip.offset() == 370 && !strip.has_more(1.0));
    }
}
