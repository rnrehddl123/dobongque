//! 한 줄로 적은 새 숙제에서 이름과 목표 횟수를 나눈다: "주간 보스 3회" → "주간 보스", 3회.

/// 화면에서 고를 수 있는 가장 큰 목표 횟수.
pub const MAX_TARGET: i32 = 999;

/// 끝에 횟수가 없으면 이름은 그대로, 목표는 1이다.
///
/// 이름의 일부인 숫자("제3회", "렌탈 1회")를 횟수로 오인하지 않도록 띄어 쓴 2 이상의 숫자만 본다.
/// 웹 화면의 splitTarget(app.js)과 같은 규칙이다.
pub fn split_target(text: &str) -> (&str, i32) {
    let name = text.trim();
    counted(name).filter(|(_, target)| *target >= 2).unwrap_or((name, 1))
}

fn counted(text: &str) -> Option<(&str, i32)> {
    // "3회"와 "3 회"는 숫자가 앞, "x3"과 "×3"은 기호가 앞이다.
    let (front, digits) = if let Some(rest) = text.strip_suffix('회') {
        let rest = rest.trim_end();
        let front = rest.trim_end_matches(|c: char| c.is_ascii_digit());
        (front, &rest[front.len()..])
    } else {
        let front = text.trim_end_matches(|c: char| c.is_ascii_digit());
        (front.strip_suffix(['x', 'X', '×'])?, &text[front.len()..])
    };
    let name = front.trim_end();
    if name.is_empty() || name.len() == front.len() || digits.is_empty() || digits.len() > 3 {
        return None;
    }
    Some((name, digits.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 띄어_쓴_횟수만_목표로_읽는다() {
        for (text, name, target) in [
            ("주간 보스 3회", "주간 보스", 3),
            ("  주간 보스  12 회 ", "주간 보스", 12),
            ("주간 보스 x3", "주간 보스", 3),
            ("주간 보스 X10", "주간 보스", 10),
            ("주간 보스 ×2", "주간 보스", 2),
            ("방문 999회", "방문", 999),
            // 횟수가 아니거나 이름의 일부인 숫자는 건드리지 않는다.
            ("주간 보스", "주간 보스", 1),
            ("무료 렌탈 1회", "무료 렌탈 1회", 1),
            ("이벤트 0회", "이벤트 0회", 1),
            ("이벤트 제3회", "이벤트 제3회", 1),
            ("무료 10회 소환", "무료 10회 소환", 1),
            ("미션 (퀘스트 3회)", "미션 (퀘스트 3회)", 1),
            ("일일 활약도 100", "일일 활약도 100", 1),
            ("방문 1000회", "방문 1000회", 1),
            ("Max3", "Max3", 1),
            ("주간 x 3", "주간 x 3", 1),
            ("보스 회", "보스 회", 1),
            ("3회", "3회", 1),
            ("x3", "x3", 1),
            ("", "", 1),
        ] {
            assert_eq!(split_target(text), (name, target), "{text}");
        }
    }
}
