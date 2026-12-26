//! 위젯, 메뉴, 설명이 놓이는 자리. 모두 화면 전체를 기준으로 한 화소다.

use crate::canvas::Area;

/// 끌던 위젯이 작업 영역 끝에 가까우면 붙인다. 좌우와 위아래를 따로 본다.
pub fn snap(window: Area, work: Area, reach: i32) -> (i32, i32) {
    let near = |start: i32, size: i32, from: i32, to: i32| {
        if (start - from).abs() <= reach {
            from
        } else if (start + size - to).abs() <= reach {
            to - size
        } else {
            start
        }
    };
    (near(window.x, window.w, work.x, work.right()), near(window.y, window.h, work.y, work.bottom()))
}

/// 켤 때의 자리. 저장한 자리에 제목 줄을 잡을 만큼 보이지 않으면 (모니터 구성이 바뀐 경우 등) 오른쪽 위로 옮긴다.
pub fn start(saved: Option<(i32, i32)>, w: i32, work: Area, scale: f32) -> (i32, i32) {
    let px = |dip: f32| (dip * scale) as i32;
    let default = (work.right() - w - px(8.0), work.y + px(8.0));
    saved.filter(|at| is_reachable(*at, w, work, scale)).unwrap_or(default)
}

/// 제목 줄이 작업 영역에 충분히 보이는지.
pub fn is_reachable((x, y): (i32, i32), w: i32, work: Area, scale: f32) -> bool {
    let px = |dip: f32| (dip * scale) as i32;
    let shown = (x + w).min(work.right()) - x.max(work.x);
    shown >= px(80.0) && y >= work.y - px(20.0) && y <= work.bottom() - px(80.0)
}

/// 내용이 늘어 아래로 넘치면 넘친 만큼만 올린다. 다시 줄면 놓아둔 자리로 돌아온다.
pub fn fit(top: i32, h: i32, work: Area) -> i32 {
    top.min((work.bottom() - h).max(work.y.min(top)))
}

/// 메뉴나 설명을 `anchor` 바로 아래에 놓는다. 자리가 없으면 위로, 오른쪽이 모자라면 왼쪽으로 옮긴다.
/// `margin`은 그림자 때문에 보이는 것보다 큰 만큼이다.
pub fn below(anchor: Area, (w, h): (i32, i32), margin: i32, work: Area) -> (i32, i32) {
    let x = (anchor.x - margin).min(work.right() + margin - w).max(work.x - margin);
    let down = anchor.bottom() - margin;
    let up = anchor.y + margin - h;
    let y = if down + h - margin <= work.bottom() || up + margin < work.y { down } else { up };
    (x, y.min(work.bottom() + margin - h).max(work.y - margin))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Area = Area::new(0, 0, 2560, 1392);

    #[test]
    fn 가장자리에_가까우면_붙는다() {
        let at = |x, y| snap(Area::new(x, y, 594, 900), WORK, 15);
        assert_eq!(at(9, -14), (0, 0));
        assert_eq!(at(16, 200), (16, 200));
        assert_eq!(at(2560 - 594 + 15, 1392 - 900 - 7), (2560 - 594, 1392 - 900));
        // 그림자 여백만큼 더 밀면 화면 끝에 딱 맞출 수 있다.
        assert_eq!(at(-18, 200), (-18, 200));
        // 왼쪽에 다른 모니터가 있어도 끄는 쪽 모니터의 끝에 붙는다.
        assert_eq!(snap(Area::new(-1910, 5, 594, 900), Area::new(-1920, 0, 1920, 1040), 15), (-1920, 0));
    }

    #[test]
    fn 보이지_않는_자리는_오른쪽_위로_되돌린다() {
        let default = (2560 - 594 - 12, 12);
        let at = |saved| start(saved, 594, WORK, 1.5);
        assert_eq!((at(None), at(Some((300, 500)))), (default, (300, 500)));
        assert_eq!(at(Some((-400, 0))), (-400, 0));
        for lost in [(-500, 0), (2500, 0), (0, -31), (0, 1300), (9000, 9000)] {
            assert_eq!(at(Some(lost)), default, "{lost:?}");
        }
    }

    #[test]
    fn 아래로_넘치면_올렸다가_되돌린다() {
        assert_eq!((fit(500, 600, WORK), fit(500, 1000, WORK)), (500, 392));
        // 화면보다 길면 위를 맞춘다. 위로 조금 나가게 놓아둔 것은 그대로 둔다.
        assert_eq!((fit(500, 1500, WORK), fit(-10, 1392, WORK)), (0, -10));
    }

    #[test]
    fn 메뉴는_화면_안에_열린다() {
        let button = Area::new(1000, 300, 40, 40);
        assert_eq!(below(button, (300, 400), 15, WORK), (985, 325));
        assert_eq!(below(Area::new(2550, 10, 0, 0), (300, 400), 15, WORK), (2560 + 15 - 300, -5));
        // 트레이처럼 아래쪽 끝이면 위로 연다.
        assert_eq!(below(Area::new(2300, 1380, 0, 0), (300, 400), 15, WORK), (2275, 1380 + 15 - 400));
        // 위아래 모두 모자라면 화면 안으로 옮긴다.
        assert_eq!(below(Area::new(0, 700, 0, 0), (300, 1300), 15, WORK), (-15, 1392 + 15 - 1300));
    }
}
