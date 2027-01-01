//! HTTP API 설명서. 로그인한 뒤 `GET /api`를 부르면 그대로 돌려준다.
//!
//! 에이전트는 이것만 읽고도 쓸 수 있어야 한다. 주소를 더하거나 고치면 `api.rs`, 이 목록, docs/API.md의 표를 함께 고친다.
//! 아래 시험이 세 곳을 견주므로 하나라도 빠지면 실패한다.

use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Guide {
    login: &'static str,
    reply: &'static str,
    errors: &'static str,
    values: &'static str,
    waiting: &'static str,
    if_match: &'static str,
    /// 게임, 숙제, 템플릿 본문에 쓰는 항목
    game_fields: &'static str,
    task_fields: &'static str,
    template_fields: &'static str,
    template_task_fields: &'static str,
    template_event_fields: &'static str,
    templates: &'static str,
    codes: &'static str,
    stamina: &'static str,
    notifications: &'static str,
    calendar: &'static str,
    endpoints: &'static [Endpoint],
}

#[derive(Serialize)]
pub struct Endpoint {
    method: &'static str,
    path: &'static str,
    /// 보낼 본문의 보기. 없으면 본문 없이 부른다.
    #[serde(skip_serializing_if = "str::is_empty")]
    body: &'static str,
    about: &'static str,
    /// 관리자 계정만 쓸 수 있다. 아니면 403.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    admin: bool,
}

const fn on(method: &'static str, path: &'static str, body: &'static str, about: &'static str) -> Endpoint {
    Endpoint { method, path, body, about, admin: false }
}

const fn admin(method: &'static str, path: &'static str, body: &'static str, about: &'static str) -> Endpoint {
    Endpoint { method, path, body, about, admin: true }
}

pub const GUIDE: Guide = Guide {
    login: "POST /api/login?token=true로 받은 토큰을 Authorization: Bearer 머리글로 보냅니다. 위젯이 로그인된 PC에서는 \
            dq.exe api가 대신 붙입니다. 비밀번호와 토큰을 URL, 로그, 대화에 남기지 않습니다. 쿠키로 변경할 때는 같은 출처의 \
            Origin 또는 Sec-Fetch-Site: same-origin이 필요합니다. X-DobongQue-Account에 State의 accountId를 보내면 \
            그 사이 다른 계정으로 바뀐 요청은 401로 거부합니다.",
    reply: "응답은 camelCase JSON입니다. 숙제를 고치는 요청은 고친 뒤의 State(GET /api/state와 같음)를, 템플릿을 고치는 요청은 \
            고친 템플릿을 돌려줍니다. State에는 게임별 resetTime, weeklyResetDay, monthlyResetTime과 게임 및 숙제의 \
            biweeklyAnchor도 들어 있습니다. 숙제의 reversed가 true면 시작하기 전에 끝나서 달력에 올리지 않는 일정이므로 기간을 고칩니다. 204에는 본문이 없습니다.",
    errors: "실패하면 {\"error\":\"한국어 설명\"}과 400(값이 잘못됨), 401(로그인 필요), 403(권한 없음), 404(없는 주소), \
             412(버전이 다름), 429(잠시 뒤 다시), 502(알림을 받는 곳이 거절함)입니다. 실패한 요청은 아무것도 바꾸지 않습니다.",
    values: "본문은 Content-Type: application/json입니다. 시각은 한국 시각 HH:mm, 날짜는 yyyy-MM-dd, 순서는 0부터, null은 지정 \
             해제입니다. 적지 않은 항목은 그대로 두며 모르는 항목은 거부합니다. ID는 GET /api/state와 GET /api/presets에 있습니다.",
    waiting: "?wait=State의revision을 붙이면 바뀔 때까지 최대 25초 기다리고, 그대로면 204입니다. &templates=State의templates를 \
              함께 주면 템플릿이 바뀔 때도 답합니다.",
    if_match: "고치는 요청에 If-Match: \"버전\"을 붙이면 그 버전일 때만 고칩니다. 숙제는 State의 revision, 템플릿은 State의 \
               templates입니다. 붙이지 않아도 됩니다.",
    game_fields: "name(추가할 때 필수), resetTime, weeklyResetDay(Monday~Sunday), monthlyResetTime|null, \
                  biweeklyAnchor|null, collapsed, paused(잠시 쉬기. 오늘의 집계와 모든 알림에서 빠짐), \
                  pausedUntil|null(쉬는 게임이 저절로 돌아오는 날. 내일 이후 날짜만 받음), muted(목록에는 두고 \
                  알리지 않음), presetId|null, icon|null(Base64로 적은 24KB, 512×512픽셀 이하의 \
                  PNG나 JPEG. 정사각형 128픽셀을 권함)",
    task_fields: "name(추가할 때 필수), kind(Daily|Weekly|Monthly|Biweekly|Season), optional, target(1 이상), \
                  resetTimeOverride|null, biweeklyAnchor|null, resetWeekday|null(주간 숙제만 다른 요일에 초기화. Monday~Sunday), \
                  resetDay|null(월간 숙제만 1일이 아닌 날에 초기화. 1~31, 그 날짜가 없는 달은 말일), \
                  cutoffMinutes|null(초기화보다 먼저 입장이 막히는 숙제의 몇 분 전인지. 1~720, 시즌은 쓰지 않음), \
                  startDate|null, endDate|null, endTimeOverride|null(시즌 숙제가 \
                  끝나는 시각. 없으면 시작하는 시각과 같음. 종료가 시작보다 늦어야 하며 비운 시작 시각은 게임의 resetTime으로 봄), sourceKey|null, sourceUrl|null, \
                  video|null(공략 영상 등의 http(s) 주소 하나), note|null(1000자까지, 여러 줄과 웹 주소를 섞어 적을 수 있음)",
    template_fields: "name(추가할 때 필수), resetTime, weeklyResetDay, monthlyResetTime|null, biweeklyAnchor|null, note|null",
    template_task_fields: "name(추가할 때 필수), kind, optional, target(1~999), resetTimeOverride|null, biweeklyAnchor|null, \
                           resetWeekday|null, resetDay|null, cutoffMinutes|null, sourceUrl|null, video|null, note|null(taskFields와 같음)",
    template_event_fields: "name(추가할 때 필수), startDate|null, endDate(추가할 때 필수), resetTimeOverride|null(시작하고 끝나는 시각), \
                            endTimeOverride|null(끝나는 시각만 따로), \
                            optional, target(1~999), sourceUrl|null, video|null, note|null. 추가할 때는 sourceKey도 받습니다",
    templates: "템플릿은 모든 계정이 함께 쓰는 게임 목록이고 presets가 그것입니다. 관리자가 고치면 켜져 있는 위젯과 웹에 바로 \
                보입니다. 이미 가져간 게임은 바뀌지 않으며, 새로 더한 숙제만 그 게임의 newTasks로 알립니다. 이름은 \
                지우고 다시 만들지 말고 PATCH로 바꿔야 이미 가져간 사람에게 새 숙제로 알리지 않습니다. 기간이 있는 이벤트는 \
                템플릿의 events에 따로 있고 sourceKey로 구분합니다. 더하면 newTasks로 알리고, 이름, 기간, 주소, 영상, 노트를 \
                고치면 이미 가져간 숙제에도 옮기되 그 사람이 직접 바꾼 값은 그대로 둡니다. 기간이 없는 숙제는 영상과 노트만 그렇게 옮깁니다. 끝난 이벤트는 저절로 빠집니다.",
    codes: "리딤코드는 State의 games[].codes에 있습니다. 관리자가 POST /api/presets/{presetId}/codes로 적고, 서버의 sources.json에 \
            적어 둔 목록이 있으면 서버가 한 시간마다 모읍니다. 모은 코드에는 가져온 사이트의 이름(source)이 있고, 적은 코드는 null입니다. \
            verified가 false면 확인되지 않은 코드라 안 될 수 있습니다. 코드를 넣는 것은 사람이 게임이나 url의 페이지에서 하고, \
            여기에는 썼다는 것만 적습니다. 공식 공지에서 본 것이 아니면 verified를 false로 보냅니다.",
    stamina: "행동력은 게임에서 본 값을 적으면 회복 속도로 지금 값(count)과 가득 차는 때(fullAt)를 계산합니다. 쓴 만큼 줄여 적으면 \
              차던 1은 이어서 셉니다. seconds는 1이 차는 초입니다. staminaKind에 그 게임에서 부르는 이름과 알려진 max, seconds, 한 번에 쓰는 양(spends)이 있습니다.",
    notifications: "계정마다 한 곳으로 알림을 보냅니다. target은 {\"kind\":\"discord\",\"url\":\"웹훅 주소\"}, \
                    {\"kind\":\"telegram\",\"token\":\"봇 토큰\",\"chat\":\"대화 ID\"}, {\"kind\":\"ntfy\",\"url\":\"https://ntfy.sh/주제\"} 가운데 \
                    하나이고 https와 인터넷 주소만 받습니다. 저장한 주소와 토큰은 돌려주지 않고 가린 hint만 보여 줍니다. \
                    resetMinutes는 중요 숙제가 초기화되기 몇 분 전(0이면 끔), stamina는 행동력, staminaMinutes는 가득 차기 몇 분 전에 \
                    미리(0이면 가득 찼을 때만), codes는 새 리딤코드입니다. 초기화는 게임과 초기화 시각마다 한 번 알립니다. enabled가 false면 이 서버는 알림을 보내지 않습니다.",
    calendar: "달력 앱에 넣는 읽기 전용 주소입니다. 그 주소를 아는 사람은 누구나 일정을 볼 수 있으므로 비밀번호처럼 다룹니다. \
               &gameId=…로 한 게임만, &undone=true로 안 끝낸 것만 받습니다. 쉬는 게임은 gameId로 고를 때만 나옵니다. 시작하기 전에 끝나는 일정은 빠집니다.",
    endpoints: &[
        on("GET", "/api", "", "이 설명서"),
        // 로그인
        on("POST", "/api/login", r#"{"id":"…","password":"…"}"#, "쿠키 로그인. ?token=true면 {token,expires}"),
        on(
            "POST",
            "/api/signup",
            r#"{"id":"…","password":"…"}"#,
            "계정을 만들고 바로 로그인한다. 답은 login과 같다. 이미 있는 아이디면 409, 가입을 받지 않으면 403",
        ),
        on("POST", "/api/logout", "", "지금 로그인을 끊는다. 204"),
        on("POST", "/api/password", r#"{"current":"…","password":"…"}"#, "비밀번호를 바꾸고 다른 기기를 끊는다. 204"),
        // 조회
        on("GET", "/api/state", "", "게임과 숙제의 현재 상태. ?wait와 &templates로 기다린다"),
        on("GET", "/api/presets", "", "템플릿 배열"),
        on("GET", "/api/presets/{presetId}", "", "템플릿 하나"),
        // 기록
        on(
            "POST",
            "/api/tasks/{taskId}/count",
            r#"{"count":2,"requestId":"…"}"#,
            "횟수를 정한다. 0은 해제, 목표보다 크면 목표까지. requestId(선택)가 같으면 한 번만 반영한다",
        ),
        on("POST", "/api/games/{gameId}/complete", "", "중요 숙제만 모두 완료"),
        on("POST", "/api/games/{gameId}/clear", "", "부가와 부분 진행까지 모두 해제"),
        on("POST", "/api/games/{gameId}/mark", r#"{"done":true,"importantOnly":false}"#, "모두 완료하거나 해제"),
        // 게임
        on("POST", "/api/games", r#"{"name":"별빛 여행","resetTime":"05:00"}"#, "게임 추가. gameFields"),
        on("PATCH", "/api/games/{gameId}", r#"{"weeklyResetDay":"Friday"}"#, "적은 항목만 고친다. gameFields"),
        on("DELETE", "/api/games/{gameId}", "", "게임과 그 숙제를 지운다. 되돌릴 수 없다"),
        on("POST", "/api/games/{gameId}/move", r#"{"index":0}"#, "게임 순서"),
        on("POST", "/api/games/{gameId}/dismiss", "", "템플릿의 새 숙제 알림(newTasks)을 치운다"),
        on(
            "POST",
            "/api/games/{gameId}/codes",
            r#"{"code":"GIFT2026","used":true}"#,
            "리딤코드를 썼다고 적는다. false면 되돌린다",
        ),
        on(
            "POST",
            "/api/games/{gameId}/stamina",
            r#"{"count":120,"max":240,"seconds":360}"#,
            "지금 행동력을 적는다. 적지 않은 값은 지금 것이나 알려진 것을 쓴다",
        ),
        on("DELETE", "/api/games/{gameId}/stamina", "", "행동력을 지운다"),
        on(
            "GET",
            "/api/games/{gameId}/icon",
            "",
            "올린 아이콘 그림. JSON이 아니다. State의 games[].icon이 null이면 없다. 올리고 지우는 것은 PATCH의 icon으로 한다",
        ),
        // 숙제
        on(
            "POST",
            "/api/games/{gameId}/tasks",
            r#"{"name":"주간 보스","kind":"Weekly","target":3}"#,
            "추가. taskFields",
        ),
        on("PATCH", "/api/tasks/{taskId}", r#"{"target":4}"#, "적은 항목만 고친다. taskFields"),
        on("DELETE", "/api/tasks/{taskId}", "", "지운다. State에 붙는 removed로 되살릴 수 있다"),
        on("POST", "/api/tasks/{taskId}/move", r#"{"index":0}"#, "중요 또는 부가 목록 안의 순서"),
        on("POST", "/api/tasks/restore", r#"{"removed":[…]}"#, "지울 때 받은 removed를 그대로 보내면 새 ID로 되살린다"),
        // 일정
        on(
            "POST",
            "/api/events",
            r#"{"events":[{"preset":"galaxy","key":"ev-winter","name":"겨울","start":"2026-12-17","end":"2027-01-07"}]}"#,
            "키로 일정을 넣거나 고친다. startTime, endTime, url, video, note, optional, target도 받는다. State에 처리 결과 import를 붙인다",
        ),
        admin(
            "POST",
            "/api/events/templates",
            r#"{"events":[{"preset":"galaxy","key":"ev-winter","name":"겨울","start":"2026-12-17","end":"2027-01-07"}]}"#,
            "같은 본문을 템플릿의 이벤트로 넣거나 고친다. 모든 계정에 알린다. 답은 {created,updated,unchanged,items,skipped}. 이미 끝난 것과 없는 템플릿은 skipped",
        ),
        on(
            "POST",
            "/api/tasks",
            r#"{"tasks":[{"preset":"harbor","name":"주간 보스","kind":"Weekly","target":3,"weekday":"Friday","note":"…"}]}"#,
            "이름으로 숙제를 넣거나 고친다. 새 숙제에는 kind가 필요하고 적지 않은 항목은 그대로 둔다. game(게임 ID)이나 preset과 \
             optional, time, weekday, day, cutoff, anchor, url, video를 쓸 수 있다. 하나라도 잘못되면 아무것도 넣지 않는다. State에 처리 결과 import를 붙인다",
        ),
        admin(
            "POST",
            "/api/tasks/templates",
            r#"{"tasks":[{"preset":"harbor","name":"주간 보스","kind":"Weekly","target":3,"weekday":"Friday","note":"…"}]}"#,
            "같은 본문을 템플릿의 숙제로 넣거나 고친다. 게임은 preset으로만 정한다. 답은 {created,updated,unchanged,items,skipped}",
        ),
        on("DELETE", "/api/events/ended", "", "끝난 일정을 모두 지운다. ?gameId=…로 한 게임만"),
        // 템플릿에서 내 목록으로
        on(
            "POST",
            "/api/presets/{presetId}",
            r#"{"tasks":["숙제 이름"]}"#,
            "템플릿을 내 게임으로 가져온다. 본문이 없으면 모두, 있으면 고른 숙제만. 이미 있는 게임에는 빠진 숙제만 더한다",
        ),
        on("POST", "/api/upgrade", "", "예전 1회짜리 숙제를 횟수 숙제로 옮긴다. ?gameId=…로 한 게임만"),
        // 템플릿 고치기
        admin(
            "POST",
            "/api/presets",
            r#"{"name":"별빛 여행","resetTime":"05:00","tasks":[{"name":"주간 보스","kind":"Weekly","target":3}]}"#,
            "템플릿을 새로 만든다. templateFields와 tasks(1개 이상). gameId를 보내면 내 게임을 올리고 그 게임과 잇는다. \
             eventKeys에 고른 이벤트의 키를 배열로 적는다. 빈 배열이면 이벤트를 빼고, 생략하면 키와 종료일이 있는 이벤트의 \
             노트와 링크도 공유한다. gameRevision에 미리 본 State의 revision을 적으면 그 사이 바뀐 게임은 412로 거부한다",
        ),
        admin("PATCH", "/api/presets/{presetId}", r#"{"note":"안내"}"#, "적은 항목만 고친다. templateFields"),
        admin("DELETE", "/api/presets/{presetId}", "", "템플릿을 지운다. 이미 가져간 게임은 남는다. 204"),
        admin("POST", "/api/presets/{presetId}/move", r#"{"index":0}"#, "템플릿 순서"),
        admin(
            "POST",
            "/api/presets/{presetId}/tasks",
            r#"{"name":"새 던전","kind":"Weekly"}"#,
            "숙제를 더한다. 이미 가져간 계정에는 새 숙제로 알린다. templateTaskFields",
        ),
        admin(
            "PATCH",
            "/api/presets/{presetId}/tasks/{taskId}",
            r#"{"target":4}"#,
            "적은 항목만 고친다. taskId는 템플릿의 tasks[].id다. templateTaskFields",
        ),
        admin("DELETE", "/api/presets/{presetId}/tasks/{taskId}", "", "템플릿에서만 뺀다. 마지막 하나는 뺄 수 없다"),
        admin("POST", "/api/presets/{presetId}/tasks/{taskId}/move", r#"{"index":0}"#, "중요 또는 부가 목록 안의 순서"),
        admin(
            "POST",
            "/api/presets/{presetId}/events",
            r#"{"sourceKey":"ev-winter","name":"겨울 이벤트","startDate":"2026-12-17","endDate":"2027-01-07"}"#,
            "이벤트 하나를 더한다. 같은 sourceKey가 있으면 고치고, 적지 않으면 새로 만든다. templateEventFields",
        ),
        admin(
            "PATCH",
            "/api/presets/{presetId}/events/{key}",
            r#"{"endDate":"2027-01-14"}"#,
            "적은 항목만 고친다. key는 events[].sourceKey를 URL에 맞게 인코딩한 것. templateEventFields",
        ),
        admin("DELETE", "/api/presets/{presetId}/events/{key}", "", "템플릿에서만 뺀다. 이미 가져간 숙제는 남는다"),
        admin(
            "POST",
            "/api/presets/{presetId}/codes",
            r#"{"code":"GIFT2026","rewards":"젬 ×100","expires":"2026-12-31","url":null,"verified":false}"#,
            "리딤코드를 적는다. 모든 계정에 알린다. expires는 쓸 수 있는 마지막 날, url은 코드를 넣는 웹 페이지, verified는 되는 것을 확인했는지(기본 true)",
        ),
        admin(
            "DELETE",
            "/api/presets/{presetId}/codes/{code}",
            "",
            "관리자가 적은 리딤코드를 지운다. 모은 코드는 지울 수 없다",
        ),
        admin(
            "GET",
            "/api/codes/status",
            "",
            "리딤코드를 모으는 곳마다 마지막으로 읽은 결과 {sources:[{preset,site,count,checkedAt,succeededAt,error}]}. \
             실패하면 error에 까닭이 있고 전에 모은 코드를 그대로 쓴다. 모으지 않으면 빈 배열",
        ),
        // 밖으로 보내는 알림
        on(
            "GET",
            "/api/notifications",
            "",
            "알림 설정 {enabled,target:{kind,hint}|null,resetMinutes,stamina,staminaMinutes,codes,lastSentAt,lastError}",
        ),
        on(
            "PATCH",
            "/api/notifications",
            r#"{"target":{"kind":"ntfy","url":"https://ntfy.sh/주제"},"resetMinutes":60,"staminaMinutes":60}"#,
            "적은 항목만 고치고 고친 설정을 돌려준다. 받는 곳을 정한 뒤의 일부터 알린다",
        ),
        on("DELETE", "/api/notifications", "", "받는 곳을 지우고 알림을 끈다. 204"),
        on(
            "POST",
            "/api/notifications/test",
            "",
            "지금 한 번 보내 본다. 204. 받는 곳이 거부하거나 답하지 않으면 502, 10초 안에 다시 부르면 429",
        ),
        // 달력 구독
        on("GET", "/api/calendar", "", "달력 주소를 만든 때 {issuedAt}. 만들지 않았으면 null"),
        on(
            "POST",
            "/api/calendar",
            "",
            "달력 주소 {url}을 새로 만든다. 전의 주소는 못 쓰게 되고, 이 답에서만 볼 수 있다",
        ),
        on("DELETE", "/api/calendar", "", "달력 주소를 끊는다. 204"),
        on("GET", "/api/calendar.ics", "", "로그인 없이 ?token=…으로 읽는 iCalendar 일정. JSON이 아니다"),
        // PC 위젯
        on("GET", "/api/widget", "", "내려받을 수 있는 PC 위젯의 {version,size,sha256}. 올려 둔 것이 없으면 404"),
        on(
            "GET",
            "/api/widget/download",
            "",
            "그 위젯의 실행 파일. 파일 끝에 지금 접속한 주소를 붙여 준다. JSON이 아니다",
        ),
        // 위젯 전용
        on("GET", "/api/sync", "", "위젯 동기화용 원본. 에이전트는 /api/state를 쓴다"),
        on("POST", "/api/sync", r#"{"basis":…,"games":[…]}"#, "위젯 전용. 에이전트가 부르면 숙제가 지워질 수 있다"),
    ],
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// 변수 자리의 이름은 달라도 된다.
    fn plain(path: &str) -> String {
        path.split('/').map(|part| if part.starts_with('{') { "{}" } else { part }).collect::<Vec<_>>().join("/")
    }

    #[test]
    fn 설명서와_실제_주소가_같다() {
        let guide: Vec<_> = GUIDE.endpoints.iter().map(|e| format!("{} {}", e.method, plain(e.path))).collect();
        let listed: BTreeSet<_> = guide.iter().cloned().collect();
        assert_eq!(listed.len(), guide.len(), "겹친 주소");
        // `api.rs`의 갈래 `(&Method::POST, ["tasks", id, "count"])`에서 주소를 뽑는다.
        let mut routes: BTreeSet<_> = include_str!("api.rs")
            .lines()
            .filter_map(|line| line.trim().strip_prefix("(&Method::")?.split_once(", ["))
            .filter_map(|(method, rest)| Some((method, rest.split_once(']')?.0)))
            .map(|(method, parts)| {
                let parts = parts.split(", ").filter(|part| !part.is_empty());
                let parts = parts.map(|part| part.strip_prefix('"').map_or("{}", |part| part.trim_end_matches('"')));
                [&format!("{method} /api"), &parts.collect::<Vec<_>>().join("/")[..]].join("/")
            })
            .map(|route| route.trim_end_matches('/').to_owned())
            .collect();
        routes.extend(["POST /api/login", "POST /api/signup", "GET /api/calendar.ics"].map(String::from));
        assert_eq!(listed, routes);
    }

    #[test]
    fn 저장소의_안내에도_모두_적혀_있다() {
        let table = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/API.md");
        let table = std::fs::read_to_string(table).unwrap();
        let codes: BTreeSet<_> =
            table.split('`').map(|code| code.split(['?', '[']).next().unwrap()).map(plain).collect();
        for endpoint in GUIDE.endpoints {
            let name = format!("{} {}", endpoint.method, plain(endpoint.path));
            assert!(codes.contains(&name), "docs/API.md에 `{name}`이 없다");
        }
    }
}
