//! 여러 기기의 게임을 합치는 규칙. 서버와 위젯이 같은 코드를 쓴다.

use crate::clock::{current_count, is_forward, is_reversed};
use crate::codes::merge_used;
use crate::json;
use crate::model::{AppData, Game, SyncCheckpoint, Task, TaskKind};
use crate::ops::{TaskOptions, validate_games};
use crate::stamina::Stamina;
use crate::time::DateTime;
use crate::{Invalid, invalid};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SyncRequest {
    #[serde(alias = "basis", default)]
    pub basis: Option<SyncCheckpoint>,
    #[serde(alias = "games")]
    pub games: Vec<Game>,
    /// 이 요청의 식별자. 서버가 저장한 요청을 기억해 두었다가 다음 요청의 `prior`와 견준다. 이전 위젯은 보내지 않는다.
    #[serde(alias = "requestId", default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// 답을 받지 못한 직전 요청. 이전 위젯은 보내지 않고 이전 서버는 무시한다.
    #[serde(alias = "prior", default, skip_serializing_if = "Option::is_none")]
    pub prior: Option<PriorSync>,
}

/// 취소했거나 연결이 끊겨, 서버가 저장했는지 모르는 요청.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PriorSync {
    #[serde(alias = "requestId")]
    pub request_id: String,
    /// 그때 보낸 게임
    #[serde(alias = "games")]
    pub games: Vec<Game>,
}

impl SyncRequest {
    /// 서버가 답을 잃어버린 직전 요청을 저장했으면(`stored`) 그때 보낸 게임을 기준점으로 삼는다. 그러지 않으면 먼저 저장한
    /// 이 기기의 값을 다른 기기의 편집으로 보게 된다. 저장하지 않았거나 모르는 요청이면 보내온 기준점을 그대로 쓴다.
    /// 서버가 `merge`하기 전에 부른다.
    pub fn settle(mut self, server_id: &str, stored: impl FnOnce(&str) -> bool) -> Self {
        if let Some(prior) = self.prior.take().filter(|prior| stored(&prior.request_id)) {
            self.basis = Some(SyncCheckpoint { server_id: server_id.into(), games: prior.games });
        }
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SyncSnapshot {
    #[serde(alias = "serverId", deserialize_with = "json::text")]
    pub server_id: String,
    #[serde(alias = "revision")]
    pub revision: i64,
    #[serde(alias = "games")]
    pub games: Vec<Game>,
    /// 서버가 시즌 숙제의 기간과 출처를 저장할 수 있다는 표시. 이전 서버의 응답에는 없다.
    #[serde(alias = "periods", default)]
    pub periods: bool,
    /// 서버가 숙제의 노트를 저장할 수 있다는 표시. 이전 서버의 응답에는 없다.
    #[serde(alias = "notes", default)]
    pub notes: bool,
    /// 서버가 숙제의 영상 링크를 저장할 수 있다는 표시. 이전 서버의 응답에는 없다.
    #[serde(alias = "videos", default)]
    pub videos: bool,
    /// 서버가 게임에 올린 아이콘을 저장할 수 있다는 표시. 이전 서버의 응답에는 없다.
    #[serde(alias = "icons", default)]
    pub icons: bool,
    /// 서버가 쉬는 게임과 알리지 않는 게임을 저장할 수 있다는 표시. 이전 서버의 응답에는 없다.
    #[serde(alias = "pauses", default)]
    pub pauses: bool,
    /// 서버가 시작과 다른 종료 시각을 저장할 수 있다는 표시. 이전 서버의 응답에는 없다.
    #[serde(alias = "endTimes", default)]
    pub end_times: bool,
    /// 서버가 숙제마다 정한 초기화 요일과 날짜를 저장할 수 있다는 표시. 이전 서버의 응답에는 없다.
    #[serde(alias = "resetDays", default)]
    pub reset_days: bool,
    /// 서버가 노트와 영상을 직접 고쳤는지 저장할 수 있다는 표시. 이전 서버의 응답에는 없다.
    #[serde(alias = "noteFlags", default)]
    pub note_flags: bool,
    /// 서버가 쉬는 게임을 꺼낼 날을 저장할 수 있다는 표시. 이전 서버의 응답에는 없다.
    #[serde(alias = "pauseUntil", default)]
    pub pause_until: bool,
    /// 서버가 입장 마감을 저장할 수 있다는 표시. 이전 서버의 응답에는 없다.
    #[serde(alias = "cutoffs", default)]
    pub cutoffs: bool,
    /// 서버에 있는 템플릿의 버전. 가진 것과 다르면 다시 받는다. 템플릿을 저장하지 않는 이전 서버의 응답에는 없다.
    #[serde(alias = "templates", default, skip_serializing_if = "Option::is_none")]
    pub templates: Option<String>,
}

pub fn ids(games: &[Game]) -> impl Iterator<Item = &str> {
    games.iter().flat_map(|g| std::iter::once(g.id.as_str()).chain(g.tasks.iter().map(|t| t.id.as_str())))
}

pub fn validate(games: &[Game]) -> Result<(), Invalid> {
    let mut used = HashSet::with_capacity(games.iter().map(|g| 1 + g.tasks.len()).sum());
    if ids(games).any(|id| id.trim().is_empty() || !used.insert(id)) {
        return invalid(tr!("게임 또는 숙제 ID가 없거나 중복됩니다.", "A game or task ID is missing or duplicated."));
    }
    validate_games(games)
}

/// 위젯이 `sent`를 보낸 뒤에 `local`로 고쳤는데 서버가 `remote`를 돌려주면, 그 사이의 편집만 `remote` 위에 얹는다.
/// `sent`는 이미 서버의 답에 들어 있으므로 기준점이 된다. 같은 항목을 다른 기기에서도 바꿨으면 `merge`처럼 서버의 것을 쓴다.
/// 다음에 서버로 보낼 기준점은 돌려준 값이 아니라 `remote`를 받은 스냅샷이다.
pub fn rebase(server_id: &str, sent: Vec<Game>, local: Vec<Game>, remote: Vec<Game>) -> Result<Vec<Game>, Invalid> {
    validate(&remote)?;
    let basis = Some(SyncCheckpoint { server_id: server_id.into(), games: sent });
    // 서버에서 지운 것은 `sent`에만 있으므로 지운 ID를 따로 몰라도 된다.
    merge_with(server_id, remote, &HashSet::new(), SyncRequest { basis, games: local, ..SyncRequest::default() }, false)
}

/// 기기가 보낸 게임을 서버의 게임에 합친다. 서버의 쓰기 잠금 안에서만 호출한다. `prior`는 보지 않으므로 먼저 `settle`한다.
pub fn merge(
    server_id: &str,
    remote: Vec<Game>,
    deleted: &HashSet<String>,
    input: SyncRequest,
) -> Result<Vec<Game>, Invalid> {
    let legacy = input.request_id.is_none();
    merge_with(server_id, remote, deleted, input, legacy)
}

fn merge_with(
    server_id: &str,
    remote: Vec<Game>,
    deleted: &HashSet<String>,
    input: SyncRequest,
    legacy: bool,
) -> Result<Vec<Game>, Invalid> {
    let mut local = input.games;
    validate(&local)?;
    // 새 게임에 넣어 전송한 항목도 삭제된 ID라면 복구하지 않는다.
    for game in &mut local {
        game.tasks.retain(|t| !deleted.contains(&t.id));
    }
    // 다른 서버의 기준점으로 삭제를 추론하지 않는다.
    let mut basis = input.basis.filter(|b| b.server_id == server_id).map(|b| b.games).unwrap_or_default();
    validate(&basis)?;
    follow_renamed(&mut basis, &mut local, &remote, deleted);
    Ok(join(&basis, local, remote, deleted, &|b: Option<&Game>, mut l: Game, r: &mut Game| {
        let times = [r.reset_time.clone(), l.reset_time.clone()];
        if let Some(b) = b {
            pick(&b.name, l.name, &mut r.name);
            pick(&b.preset_id, l.preset_id, &mut r.preset_id);
            pick(&b.reset_time, l.reset_time, &mut r.reset_time);
            pick(&b.weekly_reset_day, l.weekly_reset_day, &mut r.weekly_reset_day);
            pick(&b.monthly_reset_time, l.monthly_reset_time, &mut r.monthly_reset_time);
            pick(&b.biweekly_anchor, l.biweekly_anchor, &mut r.biweekly_anchor);
            pick(&b.collapsed, l.collapsed, &mut r.collapsed);
            pick(&b.paused, l.paused, &mut r.paused);
            pick(&b.paused_until, l.paused_until, &mut r.paused_until);
            // 한쪽에서 꺼냈으면 남은 날짜 때문에 다음에 쉴 때 저절로 깨지 않게 한다.
            r.paused_until = r.paused_until.filter(|_| r.paused);
            pick(&b.muted, l.muted, &mut r.muted);
            pick(&b.icon, l.icon, &mut r.icon);
            if !same_order(&l.tasks, &r.tasks) {
                match_new_events(&b.tasks, &mut l.tasks, &r.tasks);
            }
        }
        merge_used(b.map_or(&[], |b| &b.used_codes), l.used_codes, &mut r.used_codes);
        // 값과 적은 때는 한 번의 조작이다. 둘 다 고쳤으면 나중에 본 값을 쓴다.
        let before = b.map_or(&None, |b| &b.stamina);
        let when = |stamina: &Option<Stamina>| stamina.as_ref().map(|s| s.at);
        if l.stamina != *before && (r.stamina == *before || when(&l.stamina) > when(&r.stamina)) {
            r.stamina = l.stamina;
        }
        r.template_seen = r.template_seen.max(l.template_seen);
        let tasks = std::mem::take(&mut r.tasks);
        let [server, mine] = times;
        let sides = [Side::new(server, &tasks), Side::new(mine, &l.tasks)];
        r.tasks = join(b.map_or(&[], |b| &b.tasks), l.tasks, tasks, deleted, &|task, l, r: &mut Task| {
            merge_task(b.zip(task), l, r, legacy);
        });
        keep_forward(r, &sides);
    }))
}

/// 합치기 전 한쪽의 게임 시각과 시즌 숙제.
struct Side {
    game: Game,
    seasons: HashMap<String, Task>,
}

impl Side {
    fn new(reset_time: String, tasks: &[Task]) -> Self {
        let seasons = tasks.iter().filter(|t| t.kind == TaskKind::Season).map(|t| (t.id.clone(), t.clone())).collect();
        Self { game: Game { reset_time, ..Game::default() }, seasons }
    }
}

/// 한 기기는 게임의 초기화 시각을, 다른 기기는 일정을 고치면 합친 뒤에 일정이 시작하기 전에 끝날 수 있다.
/// 원래 맞던 쪽의 게임 시각을 그 일정의 시작 시각으로 적어 기간을 지킨다. 양쪽에서 이미 뒤집힌 것은 그대로 둔다.
fn keep_forward(game: &mut Game, sides: &[Side]) {
    let time = Game { reset_time: game.reset_time.clone(), ..Game::default() };
    for task in game.tasks.iter_mut().filter(|task| is_reversed(&time, task)) {
        let own = sides.iter().filter_map(|side| Some((&side.game, side.seasons.get(&task.id)?)));
        let right: Vec<_> = own.filter(|(game, own)| !is_reversed(game, own)).collect();
        let start = |game: &Game, own: &Task| own.reset_time_override.clone().or_else(|| Some(game.reset_time.clone()));
        let kept = right.iter().map(|(game, own)| Task { reset_time_override: start(game, own), ..task.clone() });
        // 합친 날짜를 살릴 수 없으면 맞던 쪽의 기간을 통째로 쓴다.
        let whole = right.iter().map(|(game, own)| Task {
            start_date: own.start_date,
            end_date: own.end_date,
            reset_time_override: start(game, own),
            end_time_override: own.end_time_override.clone(),
            ..task.clone()
        });
        let best = kept.chain(whole).find(|choice| is_forward(choice, None));
        if let Some(best) = best {
            *task = best;
        }
    }
}

/// 새로 가져온 일정은 합칠 때 서버의 ID를 얻을 수 있다(`match_new_events`). 그 답을 받기 전에 고친 기기에는 보낼 때의
/// ID로 남아 있으므로, 서버에서 지운 것으로 보지 않게 먼저 서버의 ID로 맞춘다.
fn follow_renamed(basis: &mut [Game], local: &mut [Game], remote: &[Game], deleted: &HashSet<String>) {
    let kept: HashSet<&str> = ids(remote).collect();
    let is_event = |t: &&Task| t.kind == TaskKind::Season && t.source_key.is_some();
    let is_lost = |t: &&Task| is_event(t) && !kept.contains(t.id()) && !deleted.contains(t.id());
    if !basis.iter().flat_map(|g| &g.tasks).any(|t| is_lost(&t)) {
        return;
    }
    let mut known: HashSet<String> = ids(basis).chain(ids(local)).map(str::to_owned).collect();
    for before in basis {
        let Some(theirs) = remote.iter().find(|g| g.id == before.id) else { continue };
        for old in before.tasks.iter_mut().filter(|t| is_lost(&&**t)) {
            let mut same = theirs.tasks.iter().filter(is_event).filter(|t| t.source_key == old.source_key);
            let (Some(new), None) = (same.next(), same.next()) else { continue };
            if !known.insert(new.id.clone()) {
                continue;
            }
            if let Some(mine) = local.iter_mut().flat_map(|g| &mut g.tasks).find(|t| t.id == old.id) {
                mine.id.clone_from(&new.id);
            }
            old.id.clone_from(&new.id);
        }
    }
}

/// 두 기기가 같은 일정을 따로 가져왔으면 서버 ID로 진행 상황을 합친다.
/// 기존 항목과 키가 겹치거나 설정을 따로 바꿨으면 어느 쪽도 지우지 않는다.
fn match_new_events(basis: &[Task], local: &mut [Task], remote: &[Task]) {
    if !local.iter().any(|t| t.source_key.is_some()) || !remote.iter().any(|t| t.source_key.is_some()) {
        return;
    }
    let old_keys: HashSet<_> = basis.iter().filter_map(|t| t.source_key.as_deref()).collect();
    let old_ids: HashSet<_> = basis.iter().map(Task::id).collect();
    let local_ids: HashSet<_> = local.iter().map(Task::id).collect();
    let remote_ids: HashSet<_> = remote.iter().map(Task::id).collect();
    fn unique(tasks: &[Task]) -> HashMap<&str, Option<usize>> {
        let mut keys = HashMap::new();
        for (index, task) in tasks.iter().enumerate() {
            if let Some(key) = task.source_key.as_deref() {
                keys.entry(key).and_modify(|at| *at = None).or_insert(Some(index));
            }
        }
        keys
    }
    let other = unique(remote);
    let mut changes = Vec::new();
    for (key, at) in unique(local) {
        let (Some(i), Some(&Some(j))) = (at, other.get(key)) else { continue };
        let (l, r) = (&local[i], &remote[j]);
        if l.kind == TaskKind::Season
            && !old_keys.contains(key)
            && !old_ids.contains(l.id())
            && !old_ids.contains(r.id())
            && !remote_ids.contains(l.id())
            && !local_ids.contains(r.id())
            && TaskOptions::from(l) == TaskOptions::from(r)
        {
            changes.push((i, j));
        }
    }
    for (i, j) in changes {
        local[i].id.clone_from(&remote[j].id);
    }
}

/// 서로 다른 속성은 독립적으로 합친다. 같은 속성의 동시 편집은 먼저 저장된 값을 유지한다.
fn pick<T: PartialEq>(basis: &T, local: T, remote: &mut T) {
    if basis == remote {
        *remote = local;
    }
}

/// 노트나 영상과, 그것을 직접 고쳤는지를 함께 합친다. 템플릿을 따라 바뀐 것과 부딪치면 직접 고치거나 지운 것을 남긴다.
fn pick_own(
    (basis, was_edited): (&Option<String>, bool),
    (local, is_edited): (Option<String>, bool),
    (remote, edited): (&mut Option<String>, &mut bool),
) {
    let mine =
        if basis == remote { *basis != local } else { is_edited && !*edited && (*basis != local || !was_edited) };
    if mine {
        *remote = local;
    }
    // 직접 고쳤다는 표시는 지우는 일이 없다. 표시를 모르는 이전 위젯이 빼고 보내도 서버의 것을 남긴다.
    *edited |= is_edited;
}

/// 기준점은 이 숙제와 그 숙제가 든 게임이다.
fn merge_task(basis: Option<(&Game, &Task)>, l: Task, r: &mut Task, legacy: bool) {
    let b = basis.map(|(_, b)| b);
    let same =
        |a: &Task, other: &Task| (a.count, a.counted_at, a.done_at) == (other.count, other.counted_at, other.done_at);
    let when = |t: &Task| t.counted_at.or(t.done_at).unwrap_or(DateTime::MIN);
    let earned = |t: &Task| if t.done_at.is_some() { t.target } else { t.count };
    // 목표만 바꾸어 횟수가 다시 기록된 경우 다른 기기의 실제 진행을 우선한다. 이전 버전은 바꾼 때의 시각까지 새로 적으므로,
    // 그 사이 주기가 바뀌었으면 0회로 적혀 있다. 앞선 병합이 완료한 기록을 새 목표까지 채운 것도 진행이 아니다.
    let retarget = |game: &Game, before: &Task, after: &Task| {
        let count = current_count(game, before, when(after));
        let filled = after.done_at.is_some() && after.done_at == before.done_at;
        let same_time = when(after) == when(before);
        before.target != after.target && (filled || ((legacy || same_time) && earned(after) == count.min(after.target)))
    };
    let local_edit = b.is_none_or(|b| !same(b, &l));
    let remote_edit = b.is_none_or(|b| !same(b, r));
    let mut take_local =
        local_edit && (!remote_edit || when(&l) > when(r) || when(&l) == when(r) && earned(&l) > earned(r));
    if let Some((game, b)) = basis {
        // 시작과 종료를 따로 합친 결과가 뒤집히면 먼저 저장된 서버의 기간을 그대로 둔다. 서버에서는 다른 주기라
        // 쓰지 않던 기간이면 시즌으로 바꾼 이 기기의 기간을 쓴다.
        let period = |t: &Task| (t.start_date, t.end_date, t.reset_time_override.clone(), t.end_time_override.clone());
        let before = [period(r), period(&l)];
        if local_edit && remote_edit && retarget(game, b, &l) != retarget(game, b, r) {
            take_local = retarget(game, b, r);
        }
        pick(&b.name, l.name, &mut r.name);
        pick(&b.kind, l.kind, &mut r.kind);
        pick(&b.is_optional, l.is_optional, &mut r.is_optional);
        pick(&b.biweekly_anchor, l.biweekly_anchor, &mut r.biweekly_anchor);
        pick(&b.reset_weekday, l.reset_weekday, &mut r.reset_weekday);
        pick(&b.reset_day, l.reset_day, &mut r.reset_day);
        pick(&b.cutoff_minutes, l.cutoff_minutes, &mut r.cutoff_minutes);
        if r.kind == TaskKind::Season {
            r.cutoff_minutes = None;
        }
        pick(&b.start_date, l.start_date, &mut r.start_date);
        pick(&b.end_date, l.end_date, &mut r.end_date);
        pick(&b.reset_time_override, l.reset_time_override, &mut r.reset_time_override);
        pick(&b.end_time_override, l.end_time_override, &mut r.end_time_override);
        for one in before {
            if !is_forward(r, None) {
                (r.start_date, r.end_date, r.reset_time_override, r.end_time_override) = one;
            }
        }
        pick(&b.source_key, l.source_key, &mut r.source_key);
        pick(&b.source_url, l.source_url, &mut r.source_url);
        let (video, note) = ((&b.video, b.video_edited), (&b.note, b.note_edited));
        pick_own(video, (l.video, l.video_edited), (&mut r.video, &mut r.video_edited));
        pick_own(note, (l.note, l.note_edited), (&mut r.note, &mut r.note_edited));
        pick(&b.target, l.target, &mut r.target);
    } else {
        // 처음 합치는 숙제의 설정은 서버의 것을 쓰지만, 내용이 같으면 직접 적었다는 것은 잊지 않는다.
        r.video_edited |= l.video_edited && l.video == r.video;
        r.note_edited |= l.note_edited && l.note == r.note;
    }

    // 세 필드는 한 번의 조작이다. 서버에 다른 조작이 없다면 과거 상태로 되돌리기도 허용한다.
    if take_local {
        r.count = l.count.clamp(0, r.target);
        r.done_at = l.done_at;
        r.counted_at = l.counted_at;
    }
    if b.is_some_and(|b| b.target != r.target) && r.done_at.is_some() {
        r.count = r.target;
    } else {
        r.count = r.count.min(r.target);
        // 한 기기는 목표를 줄이고 다른 기기는 횟수를 올렸으면 합친 뒤에야 목표를 채운다. 횟수를 올린 때에 끝낸 것으로 적는다.
        if r.count == r.target {
            r.done_at = r.done_at.or(r.counted_at);
        }
    }
}

trait Item {
    fn id(&self) -> &str;
}

impl Item for Game {
    fn id(&self) -> &str {
        &self.id
    }
}

impl Item for Task {
    fn id(&self) -> &str {
        &self.id
    }
}

fn same_order<T: Item>(a: &[T], b: &[T]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.id() == y.id())
}

fn join<T: Item>(
    basis: &[T],
    local: Vec<T>,
    mut remote: Vec<T>,
    deleted: &HashSet<String>,
    merge: &dyn Fn(Option<&T>, T, &mut T),
) -> Vec<T> {
    // 보통은 체크나 설정만 바뀐다. 세 목록의 ID와 순서가 같으면 순서표 없이 제자리에서 합친다.
    if same_order(basis, &local) && same_order(basis, &remote) {
        for ((before, edit), current) in basis.iter().zip(local).zip(&mut remote) {
            merge(Some(before), edit, current);
        }
        return remote;
    }
    let order = |list: &[T]| -> Vec<String> { list.iter().map(|t| t.id().to_owned()).collect() };
    let (local_order, remote_order) = (order(&local), order(&remote));
    let old: HashMap<&str, &T> = basis.iter().map(|t| (t.id(), t)).collect();
    let mut left: HashMap<&str, T> = local_order.iter().map(String::as_str).zip(local).collect();

    // 양쪽에 남은 기존 항목만 비교해 추가/삭제를 순서 변경으로 오인하지 않는다.
    let right: HashSet<&str> = remote_order.iter().map(String::as_str).collect();
    let common: HashSet<&str> = old.keys().copied().filter(|id| left.contains_key(id) && right.contains(id)).collect();
    let moved = |list: &[String]| {
        let kept = list.iter().map(String::as_str).filter(|id| common.contains(id));
        !basis.iter().map(T::id).filter(|id| common.contains(id)).eq(kept)
    };
    let use_local = moved(&local_order) && !moved(&remote_order);

    let mut result: HashMap<&str, T> = HashMap::with_capacity(remote_order.len() + local_order.len());
    for (id, mut item) in remote_order.iter().map(String::as_str).zip(remote) {
        match left.remove(id) {
            Some(edit) => merge(old.get(id).copied(), edit, &mut item),
            None if old.contains_key(id) => continue, // 로컬에서 삭제
            None => {}
        }
        result.insert(id, item);
    }
    // 남은 것은 서버에 없는 항목이다. 전에 함께 있었다면 서버에서 지운 것이다.
    result.extend(left.into_iter().filter(|(id, _)| !old.contains_key(id) && !deleted.contains(*id)));

    let (primary, secondary) = if use_local { (&local_order, &remote_order) } else { (&remote_order, &local_order) };
    // 한쪽에만 있는 항목은 그 목록에서 바로 앞에 있던 항목 뒤에 붙인다.
    let known: HashSet<&str> = primary.iter().map(String::as_str).filter(|id| result.contains_key(id)).collect();
    let mut followers: HashMap<Option<&str>, Vec<&str>> = HashMap::new();
    let mut anchor = None;
    for id in secondary.iter().map(String::as_str).filter(|id| result.contains_key(id)) {
        if known.contains(id) {
            anchor = Some(id);
        } else {
            followers.entry(anchor).or_default().push(id);
        }
    }
    let mut ordered = Vec::with_capacity(result.len());
    let mut place = |id: &str| ordered.extend(result.remove(id));
    followers.remove(&None).unwrap_or_default().into_iter().for_each(&mut place);
    for id in primary.iter().map(String::as_str).filter(|id| known.contains(id)) {
        place(id);
        followers.remove(&Some(id)).unwrap_or_default().into_iter().for_each(&mut place);
    }
    ordered
}

/// 서버의 응답을 이 기기의 데이터로 바꾼 결과.
#[derive(Clone, Debug)]
pub struct SyncResult {
    pub data: AppData,
    pub revision: i64,
    /// 기준점만 바뀐 경우도 포함한다.
    pub changed: bool,
    /// `SyncSnapshot::templates`
    pub templates: Option<String>,
}

impl SyncResult {
    pub fn new(local: &AppData, snapshot: SyncSnapshot) -> Result<Self, Invalid> {
        if snapshot.server_id.trim().is_empty() || snapshot.revision < 0 {
            return invalid(tr!("서버 응답의 형식이 잘못되었습니다.", "The server's response is malformed."));
        }
        validate(&snapshot.games)?;
        let mut data = AppData {
            games: snapshot.games.clone(),
            sync_base: Some(SyncCheckpoint { server_id: snapshot.server_id, games: snapshot.games }),
            left: local.left,
            top: local.top,
            topmost: local.topmost,
            hide_done: local.hide_done,
            hide_optional: local.hide_optional,
            reminder_minutes: local.reminder_minutes,
            stamina_minutes: local.stamina_minutes,
            compact: local.compact,
            show_calendar: local.show_calendar,
            show_today: local.show_today,
            mute_codes: local.mute_codes,
            mute_hotkey: local.mute_hotkey,
            opacity: local.opacity,
            theme: local.theme,
            language: local.language,
            // 이 PC의 것이다. 서버의 답에서는 받지 않는다.
            launch_paths: local.launch_paths.clone(),
            task_launch_paths: local.task_launch_paths.clone(),
        };
        // 이전 서버는 모르는 항목을 버리고 돌려주므로 로컬 값을 살린다.
        // 기준점에는 넣지 않아서, 서버를 업데이트하면 다음 동기화 때 로컬의 값이 올라간다.
        if !snapshot.periods {
            keep(local, &mut data, |task, mine| {
                (task.start_date, task.end_date) = (mine.start_date, mine.end_date);
                (task.source_key, task.source_url) = (mine.source_key.clone(), mine.source_url.clone());
            });
        }
        if !snapshot.notes {
            keep(local, &mut data, |task, mine| task.note = mine.note.clone());
        }
        if !snapshot.videos {
            keep(local, &mut data, |task, mine| task.video = mine.video.clone());
        }
        if !snapshot.end_times {
            keep(local, &mut data, |task, mine| task.end_time_override = mine.end_time_override.clone());
        }
        if !snapshot.reset_days {
            keep(local, &mut data, |task, mine| {
                (task.reset_weekday, task.reset_day) = (mine.reset_weekday, mine.reset_day);
            });
        }
        if !snapshot.note_flags {
            keep(local, &mut data, |task, mine| {
                (task.note_edited, task.video_edited) = (mine.note_edited, mine.video_edited);
            });
        }
        if !snapshot.cutoffs {
            keep(local, &mut data, |task, mine| {
                task.cutoff_minutes = mine.cutoff_minutes.filter(|_| task.kind != TaskKind::Season);
            });
        }
        for game in &mut data.games {
            let Some(mine) = local.games.iter().find(|mine| mine.id == game.id) else { continue };
            if !snapshot.icons {
                game.icon.clone_from(&mine.icon);
            }
            if !snapshot.pauses {
                (game.paused, game.muted) = (mine.paused, mine.muted);
            }
            if !snapshot.pause_until {
                // 다른 기기에서 꺼낸 게임에는 날짜를 남기지 않는다.
                game.paused_until = mine.paused_until.filter(|_| game.paused);
            }
        }
        Ok(Self { changed: *local != data, revision: snapshot.revision, templates: snapshot.templates, data })
    }
}

/// 합친 숙제마다 같은 ID의 로컬 숙제에서 값을 옮긴다.
fn keep(local: &AppData, merged: &mut AppData, copy: impl Fn(&mut Task, &Task)) {
    let known: HashMap<&str, &Task> = local.games.iter().flat_map(|g| &g.tasks).map(|t| (t.id.as_str(), t)).collect();
    for task in merged.games.iter_mut().flat_map(|g| &mut g.tasks) {
        if let Some(mine) = known.get(task.id.as_str()) {
            copy(task, mine);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::set_count;
    use crate::time::HOUR;

    const NOW: DateTime = DateTime::day(2026, 12, 21).plus(12 * HOUR);

    fn task(id: &str) -> Task {
        Task { id: id.into(), name: id.into(), target: 3, ..Task::default() }
    }

    fn game(tasks: &[&str]) -> Game {
        Game {
            id: "g".into(),
            name: "게임".into(),
            tasks: tasks.iter().map(|id| task(id)).collect(),
            ..Game::default()
        }
    }

    fn run(basis: Option<&Game>, local: &Game, remote: &Game, deleted: &[&str]) -> Game {
        let input = SyncRequest {
            basis: basis.map(|g| SyncCheckpoint { server_id: "s".into(), games: vec![g.clone()] }),
            games: vec![local.clone()],
            ..SyncRequest::default()
        };
        let deleted = deleted.iter().map(|id| id.to_string()).collect();
        merge("s", vec![remote.clone()], &deleted, input).unwrap().remove(0)
    }

    /// 모든 항목을 아는 서버의 답.
    fn answer(games: &[Game]) -> SyncSnapshot {
        SyncSnapshot {
            server_id: "s".into(),
            revision: 1,
            games: games.to_vec(),
            periods: true,
            notes: true,
            videos: true,
            icons: true,
            pauses: true,
            end_times: true,
            reset_days: true,
            note_flags: true,
            pause_until: true,
            cutoffs: true,
            templates: None,
        }
    }

    fn order(game: &Game) -> String {
        game.tasks.iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn 서로_다른_속성은_모두_살린다() {
        let basis = game(&["a"]);
        let (mut local, mut remote) = (basis.clone(), basis.clone());
        local.name = "로컬".into();
        local.reset_time = "06:00".into();
        remote.reset_time = "07:00".into();
        remote.collapsed = true;
        local.tasks[0].name = "로컬 숙제".into();
        remote.tasks[0].is_optional = true;
        let merged = run(Some(&basis), &local, &remote, &[]);
        assert_eq!((merged.name.as_str(), merged.reset_time.as_str(), merged.collapsed), ("로컬", "07:00", true));
        assert!(merged.tasks[0].name == "로컬 숙제" && merged.tasks[0].is_optional);
    }

    #[test]
    fn 횟수는_나중_조작을_따른다() {
        let basis = game(&["a"]);
        let at = |count, hours: i64| {
            let mut g = basis.clone();
            set_count(&mut g.tasks[0], count, NOW.plus(hours * HOUR));
            g
        };
        let count = |local: &Game, remote: &Game| run(Some(&basis), local, remote, &[]).tasks[0].count;
        assert_eq!(count(&at(1, 2), &at(3, 1)), 1);
        assert_eq!(count(&at(3, 1), &at(1, 2)), 1);
        assert_eq!(count(&at(2, 1), &at(1, 1)), 2, "동률이면 더 큰 진행");
        assert_eq!(count(&basis, &at(1, 1)), 1, "로컬 조작 없음");
        // 서버에 다른 조작이 없으면 과거로 되돌리는 것도 받는다.
        let undone = run(Some(&at(3, 1)), &basis, &at(3, 1), &[]);
        assert_eq!((undone.tasks[0].count, undone.tasks[0].done_at), (0, None));
    }

    #[test]
    fn 목표만_바꾼_기기보다_실제_진행을_우선한다() {
        let mut basis = game(&["a"]);
        set_count(&mut basis.tasks[0], 1, NOW);
        let mut local = basis.clone();
        local.tasks[0].target = 5;
        set_count(&mut local.tasks[0], 1, NOW.plus(2 * HOUR));
        let mut remote = basis.clone();
        set_count(&mut remote.tasks[0], 3, NOW.plus(HOUR));
        let merged = run(Some(&basis), &local, &remote, &[]);
        assert_eq!((merged.tasks[0].target, merged.tasks[0].count), (5, 5), "완료한 숙제는 새 목표까지 채운다");
    }

    /// `dq.exe`나 화면에서 숙제 설정을 고친 것과 같다.
    fn edited(game: &Game, now: DateTime, change: impl FnOnce(&mut TaskOptions)) -> Game {
        let mut data = AppData { games: vec![game.clone()], ..AppData::default() };
        let mut ops = crate::Homework::open(&mut data).unwrap();
        let mut options = TaskOptions::from(ops.task("a").unwrap());
        change(&mut options);
        ops.update_task("a", options, now).unwrap();
        data.games.remove(0)
    }

    /// 목표를 바꾸면 그때 센 횟수를 지금 시각으로 다시 적던 2.9.0.
    fn retargeted_by_old(game: &Game, target: i32, now: DateTime) -> Game {
        let mut game = game.clone();
        let count = current_count(&game, &game.tasks[0], now);
        game.tasks[0].target = target;
        set_count(&mut game.tasks[0], count, now);
        game
    }

    fn checked(game: &Game, count: i32, at: DateTime) -> Game {
        let mut game = game.clone();
        set_count(&mut game.tasks[0], count, at);
        game
    }

    #[test]
    fn 오프라인에서_목표만_바꿔도_오늘_한_횟수가_남는다() {
        // 어제 2/3까지 하고 맞췄다. 오늘 휴대폰에서 1회 하고, 아직 맞추지 않은 PC에서 그 뒤에 목표만 바꾼다.
        let basis = checked(&game(&["a"]), 2, NOW.plus_days(-1));
        let (phone, later) = (checked(&basis, 1, NOW), NOW.plus(HOUR));
        for pc in [edited(&basis, later, |o| o.target = 4), retargeted_by_old(&basis, 4, later)] {
            for (local, remote) in [(&pc, &phone), (&phone, &pc)] {
                let merged = run(Some(&basis), local, remote, &[]);
                let task = &merged.tasks[0];
                assert_eq!((current_count(&merged, task, later), task.target), (1, 4));
                assert_eq!((task.counted_at, task.done_at), (Some(NOW), None), "실제로 한 때가 남는다");
            }
        }
        // 이번 주기에 한 것은 어느 목표로 바꿔도 다른 기기에서 그 뒤에 한 것에 밀린다.
        for count in 0..=3 {
            let basis = checked(&game(&["a"]), count, NOW);
            for target in [1, 2, 4, 5] {
                let pc = [edited(&basis, later, |o| o.target = target), retargeted_by_old(&basis, target, later)];
                for (phone_count, pc) in (0..=3).flat_map(|n| pc.iter().map(move |pc| (n, pc))) {
                    let at = NOW.plus(HOUR / 2);
                    let phone = checked(&basis, phone_count, at);
                    let merged = [run(Some(&basis), pc, &phone, &[]), run(Some(&basis), &phone, pc, &[])];
                    // 전부터 있던 규칙: 옛 목표를 모두 채웠으면 새 목표도 채운 것이다.
                    let expected = if phone_count == 3 { target } else { phone_count.min(target) };
                    for merged in merged {
                        let task = &merged.tasks[0];
                        let what = format!("{count}/3 → 목표 {target}, 휴대폰 {phone_count}/3");
                        assert_eq!((task.count, task.target, task.counted_at), (expected, target, Some(at)), "{what}");
                        assert_eq!(task.done_at, (expected == target).then_some(at), "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn 요일과_목표를_함께_바꿔도_지난_횟수가_살아나지_않는다() {
        // 화요일에 2회 했다. 목요일에 초기화 요일을 수요일로 바꾸면 이번 주기에는 아직 하지 않았다.
        let (tuesday, thursday) = (NOW.plus_days(1), NOW.plus_days(3));
        let mut basis = game(&["a"]);
        basis.tasks[0].kind = TaskKind::Weekly;
        let basis = checked(&basis, 2, tuesday);
        let moved = edited(&basis, thursday, |o| (o.reset_weekday, o.target) = (Some(crate::Weekday::Wednesday), 4));
        let merged = run(Some(&basis), &moved, &basis, &[]);
        assert_eq!(merged, moved);
        assert_eq!((current_count(&merged, &merged.tasks[0], thursday), merged.tasks[0].target), (0, 4));
        // 그 사이 다른 기기에서 실제로 한 것은 센다.
        let more = checked(&basis, 3, thursday.plus(-HOUR));
        let merged = run(Some(&basis), &moved, &more, &[]);
        assert_eq!(current_count(&merged, &merged.tasks[0], thursday), 4, "옛 목표를 모두 채웠다");
    }

    #[test]
    fn 줄인_목표를_채운_횟수는_완료다() {
        let mut basis = game(&["a"]);
        basis.tasks[0].target = 5;
        set_count(&mut basis.tasks[0], 2, NOW);
        let mut fewer = basis.clone();
        fewer.tasks[0].target = 3;
        let mut more = basis.clone();
        set_count(&mut more.tasks[0], 3, NOW.plus(HOUR));
        for (local, remote) in [(&fewer, &more), (&more, &fewer)] {
            let merged = run(Some(&basis), local, remote, &[]).tasks.remove(0);
            assert_eq!((merged.target, merged.count), (3, 3));
            assert_eq!(merged.done_at, Some(NOW.plus(HOUR)), "실제로 횟수를 올린 때에 끝냈다");
        }
    }

    #[test]
    fn 삭제와_추가를_구분한다() {
        let basis = game(&["a", "b", "c"]);
        assert_eq!(order(&run(Some(&basis), &game(&["a", "c"]), &basis, &[])), "ac", "로컬 삭제");
        assert_eq!(order(&run(Some(&basis), &basis, &game(&["a", "c"]), &["b"])), "ac", "서버 삭제");
        assert_eq!(order(&run(None, &basis, &game(&["a", "c"]), &["b"])), "ac", "오래된 사본도 되살리지 않는다");
        assert_eq!(order(&run(Some(&basis), &game(&["a", "x", "b", "c"]), &game(&["a", "b", "y", "c"]), &[])), "axbyc");
        let other = SyncRequest {
            basis: Some(SyncCheckpoint { server_id: "다른 서버".into(), games: vec![basis.clone()] }),
            ..SyncRequest::default()
        };
        assert_eq!(merge("s", vec![basis.clone()], &HashSet::new(), other).unwrap(), [basis]);
    }

    #[test]
    fn 서로_다른_기기에서_새로_가져온_같은_일정은_한_번만_남긴다() {
        let basis = game(&["a"]);
        let event =
            |id| Task {
                name: "겨울".into(), kind: TaskKind::Season, source_key: Some("ak-winter".into()), ..task(id)
            };
        let (mut local, mut remote) = (basis.clone(), basis.clone());
        local.tasks.push(event("l"));
        remote.tasks.push(event("r"));
        set_count(&mut local.tasks[1], 2, NOW);
        set_count(&mut remote.tasks[1], 1, NOW.plus(-HOUR));
        let merged = run(Some(&basis), &local, &remote, &[]);
        assert_eq!(order(&merged), "ar");
        assert_eq!(merged.tasks[1].count, 2);
        assert_eq!(run(Some(&basis), &local, &merged, &[]), merged);
        // 기존 기준점이 없거나 노트가 다르거나 키가 중복된 항목은 합치지 않는다.
        assert_eq!(run(None, &local, &remote, &[]).tasks.len(), 3);
        local.tasks[1].note = Some("개인 메모".into());
        assert_eq!(run(Some(&basis), &local, &remote, &[]).tasks.len(), 3);
        local.tasks.push(event("x"));
        assert_eq!(run(Some(&basis), &local, &remote, &[]).tasks.len(), 4);
    }

    #[test]
    fn 한쪽만_옮긴_순서를_따른다() {
        let basis = game(&["a", "b", "c"]);
        let moved = game(&["c", "a", "b"]);
        let other = game(&["b", "a", "c"]);
        assert_eq!(order(&run(Some(&basis), &moved, &basis, &[])), "cab");
        assert_eq!(order(&run(Some(&basis), &basis, &moved, &[])), "cab");
        assert_eq!(order(&run(Some(&basis), &moved, &other, &[])), "bac", "둘 다 옮기면 서버를 따른다");
        assert_eq!(order(&run(Some(&basis), &game(&["x", "a", "b", "c"]), &moved, &[])), "xcab");
        assert_eq!(order(&run(Some(&basis), &game(&["a", "b", "x", "z", "c"]), &moved, &[])), "cabxz");
    }

    #[test]
    fn 행동력은_나중에_본_값을_쓴다() {
        let with = |count, hours: i64| Game {
            stamina: Some(Stamina { count, max: 240, seconds: 360, at: NOW.plus(hours * HOUR) }),
            ..game(&["a"])
        };
        let count = |basis: &Game, local: &Game, remote: &Game| {
            run(Some(basis), local, remote, &[]).stamina.map(|stamina| stamina.count)
        };
        let (none, old) = (game(&["a"]), with(10, 0));
        assert_eq!(count(&none, &old, &none), Some(10));
        assert_eq!(count(&none, &with(20, 2), &with(30, 1)), Some(20));
        assert_eq!(count(&none, &with(20, 1), &with(30, 2)), Some(30));
        assert_eq!(count(&old, &old, &with(30, 1)), Some(30), "로컬 조작 없음");
        assert_eq!(count(&old, &none, &old), None, "로컬에서 지움");
        assert_eq!(count(&old, &old, &none), None, "서버에서 지움");
    }

    #[test]
    fn 뒤집힌_기간은_서버의_것을_유지한다() {
        let day = |d| Some(DateTime::day(2026, 12, d));
        let mut basis = game(&["a"]);
        basis.tasks[0].kind = TaskKind::Season;
        (basis.tasks[0].start_date, basis.tasks[0].end_date) = (day(10), day(20));
        let (mut local, mut remote) = (basis.clone(), basis.clone());
        local.tasks[0].start_date = day(18);
        remote.tasks[0].end_date = day(15);
        let merged = run(Some(&basis), &local, &remote, &[]);
        assert_eq!((merged.tasks[0].start_date, merged.tasks[0].end_date), (day(10), day(15)));
    }

    #[test]
    fn 주기를_바꾼_숙제에_남은_기간도_합친다() {
        let day = Some(DateTime::day(2027, 1, 2));
        let own = |time: &str| Some(time.to_owned());
        let mut season = game(&["a"]);
        let task = &mut season.tasks[0];
        (task.kind, task.start_date, task.end_date) = (TaskKind::Season, day, day);
        (task.reset_time_override, task.end_time_override) = (own("16:00"), own("18:00"));
        // 위젯이 일일 19:00으로 바꾸고 쓰지 않는 기간을 남긴 것
        let mut daily = season.clone();
        (daily.tasks[0].kind, daily.tasks[0].reset_time_override) = (TaskKind::Daily, own("19:00"));
        assert_eq!(run(Some(&season), &daily, &season, &[]), daily);
        assert_eq!(run(None, &daily, &game(&[]), &[]), daily);
        assert_eq!(run(Some(&daily), &daily, &daily, &[]), daily);
        // 한 기기는 시즌으로 되돌리고 다른 기기는 일일 시각만 고쳤으면 되돌린 쪽의 기간을 쓴다.
        let mut late = daily.clone();
        late.tasks[0].reset_time_override = own("20:00");
        assert_eq!(run(Some(&daily), &season, &late, &[]), season);
        assert_eq!(run(Some(&daily), &late, &season, &[]), season);
    }

    #[test]
    fn 게임의_시각과_합쳐_뒤집힌_일정은_원래_시각에_열린다() {
        let day = |d| Some(DateTime::day(2026, 12, d));
        let own = |time: &str| Some(time.to_owned());
        let with = |reset: &str, end: &str| {
            let mut game = Game { reset_time: reset.into(), ..game(&["a", "b"]) };
            game.tasks[1].kind = TaskKind::Season;
            (game.tasks[1].start_date, game.tasks[1].end_date) = (day(26), day(26));
            game.tasks[1].end_time_override = own(end);
            game
        };
        let period = |game: &Game| {
            assert!(!is_reversed(game, &game.tasks[1]));
            let task = &game.tasks[1];
            (game.reset_time.clone(), task.reset_time_override.clone(), task.end_time_override.clone())
        };
        let (basis, late, early) = (with("05:00", "12:00"), with("09:00", "12:00"), with("05:00", "08:00"));
        let expected = ("09:00".to_owned(), own("05:00"), own("08:00"));
        for (local, remote) in [(&late, &early), (&early, &late)] {
            let merged = run(Some(&basis), local, remote, &[]);
            assert_eq!(period(&merged), expected);
            assert_eq!(run(Some(&merged), &merged, &merged, &[]), merged);
        }
        // 다른 기기가 새로 넣은 일정도 넣을 때의 시각에 시작한다.
        let mut none = basis.clone();
        none.tasks.truncate(1);
        let mut moved = late.clone();
        moved.tasks.truncate(1);
        assert_eq!(period(&run(Some(&none), &early, &moved, &[])), expected);
        assert_eq!(period(&run(Some(&none), &moved, &early, &[])), expected);
        // 날짜까지 섞여 어느 시각으로도 맞지 않으면 서버의 기간을 쓴다.
        let long = |from, to| {
            let mut game = with("05:00", "04:00");
            (game.tasks[1].start_date, game.tasks[1].end_date) = (day(from), day(to));
            game
        };
        let merged = run(Some(&long(24, 26)), &long(25, 26), &long(24, 25), &[]);
        assert_eq!((merged.tasks[1].start_date, merged.tasks[1].end_date), (day(24), day(25)));
        // 옛 파일에서 양쪽 모두 뒤집힌 것은 그대로 두고 동기화를 막지 않는다.
        let broken = with("09:00", "08:00");
        assert_eq!(run(Some(&broken), &broken, &broken, &[]), broken);
    }

    #[test]
    fn 노트를_합치고_이전_서버에서도_잃지_않는다() {
        let with = |note: Option<&str>| {
            let mut game = game(&["a"]);
            game.tasks[0].note = note.map(Into::into);
            game
        };
        let note =
            |basis: &Game, local: &Game, remote: &Game| run(Some(basis), local, remote, &[]).tasks.remove(0).note;
        let (none, old) = (with(None), with(Some("공략")));
        assert_eq!(note(&none, &old, &none).as_deref(), Some("공략"));
        assert_eq!(note(&old, &old, &with(Some("새 공략"))).as_deref(), Some("새 공략"));
        assert_eq!(note(&old, &none, &old), None, "로컬에서 지움");

        let local = AppData { games: vec![old.clone()], ..AppData::default() };
        let answer = |notes| SyncSnapshot { notes, ..answer(&[with(None)]) };
        let kept = SyncResult::new(&local, answer(false)).unwrap().data;
        assert_eq!((kept.games.clone(), kept.sync_base.unwrap().games), (vec![old], vec![none]));
        assert!(SyncResult::new(&local, answer(true)).unwrap().data.games[0].tasks[0].note.is_none());
        // 이전 서버의 응답에는 표시가 없다.
        let old: SyncSnapshot = serde_json::from_str(r#"{"serverId":"s","revision":1,"games":[]}"#).unwrap();
        assert!(
            !old.notes && !old.periods && !old.videos && !old.icons && !old.pauses && !old.end_times && !old.reset_days
        );
    }

    #[test]
    fn 영상_링크는_노트와_따로_합친다() {
        let with = |video: Option<&str>, note: Option<&str>| {
            let mut game = game(&["a"]);
            (game.tasks[0].video, game.tasks[0].note) = (video.map(Into::into), note.map(Into::into));
            game
        };
        // 한 기기는 영상을, 다른 기기는 노트를 고쳤으면 둘 다 살린다.
        let merged = run(Some(&with(None, None)), &with(Some("https://youtu.be/v"), None), &with(None, Some("n")), &[]);
        assert_eq!(merged, with(Some("https://youtu.be/v"), Some("n")));

        let local = AppData { games: vec![with(Some("https://youtu.be/v"), None)], ..AppData::default() };
        let answer = |videos| SyncSnapshot { videos, ..answer(&[with(None, None)]) };
        let kept = SyncResult::new(&local, answer(false)).unwrap().data;
        assert_eq!((kept.games, kept.sync_base.unwrap().games), (local.games.clone(), vec![with(None, None)]));
        assert!(SyncResult::new(&local, answer(true)).unwrap().data.games[0].tasks[0].video.is_none());
    }

    #[test]
    fn 아이콘을_모르는_기기와_서버에서도_남는다() {
        let picture = |w| Some(crate::icon::write(crate::icon::tests::png(w, 128)).unwrap());
        let with = |icon: &Option<String>| Game { icon: icon.clone(), ..game(&["a"]) };
        let (none, a, b) = (with(&None), with(&picture(1)), with(&picture(2)));
        assert_eq!(run(Some(&none), &a, &none, &[]), a);
        assert_eq!(run(Some(&a), &b, &a, &[]), b);
        assert_eq!(run(Some(&a), &none, &a, &[]), none, "로컬에서 지움");
        // 이전 위젯은 받은 아이콘을 버리므로 기준점에도 없다. 지운 것으로 보지 않는다.
        assert_eq!(run(Some(&none), &none, &a, &[]), a);

        let local = AppData { games: vec![a.clone()], ..AppData::default() };
        let answer = |icons| SyncSnapshot { icons, ..answer(std::slice::from_ref(&none)) };
        let kept = SyncResult::new(&local, answer(false)).unwrap().data;
        assert_eq!((kept.games, kept.sync_base.unwrap().games), (vec![a], vec![none.clone()]));
        assert_eq!(SyncResult::new(&local, answer(true)).unwrap().data.games, std::slice::from_ref(&none));
    }

    #[test]
    fn 종료_시각과_쉬는_게임을_합치고_이전_서버에서도_잃지_않는다() {
        let day = |d| Some(DateTime::day(2026, 12, d));
        let mut basis = game(&["a"]);
        basis.tasks[0].kind = TaskKind::Season;
        (basis.tasks[0].start_date, basis.tasks[0].end_date) = (day(24), day(26));
        let edit = |change: fn(&mut Task)| {
            let mut game = basis.clone();
            change(&mut game.tasks[0]);
            game
        };
        let late = edit(|t| t.end_time_override = Some("23:59".into()));
        assert_eq!(run(Some(&basis), &late, &basis, &[]), late);
        assert_eq!(run(Some(&basis), &basis, &late, &[]), late);
        // 한 기기는 하루짜리로 줄이고 다른 기기는 끝나는 시각을 지웠으면 서버의 기간을 둔다.
        let one = edit(|t| (t.end_date, t.end_time_override) = (t.start_date, Some("23:59".into())));
        assert_eq!(run(Some(&late), &basis, &one, &[]), one);
        let resting = Game { paused: true, ..basis.clone() };
        let both = run(Some(&basis), &resting, &Game { muted: true, ..basis.clone() }, &[]);
        assert!(both.paused && both.muted);

        let local = AppData { games: vec![Game { paused: true, muted: true, ..late.clone() }], ..AppData::default() };
        let answer =
            |known| SyncSnapshot { pauses: known, end_times: known, reset_days: known, ..answer(&[basis.clone()]) };
        let kept = SyncResult::new(&local, answer(false)).unwrap().data;
        assert_eq!((kept.games, kept.sync_base.unwrap().games), (local.games.clone(), vec![basis.clone()]));
        assert_eq!(SyncResult::new(&local, answer(true)).unwrap().data.games, std::slice::from_ref(&basis));
    }

    /// 서버가 `sent`를 저장하고 답하는 사이 위젯에서 `local`로 고쳤을 때, 받아들인 뒤의 화면과 다시 보낸 뒤의 서버.
    fn answered_late(basis: &Game, sent: &Game, local: &Game, server: &Game) -> Game {
        let remote = run(Some(basis), sent, server, &[]);
        let mine = AppData { games: vec![sent.clone()], ..AppData::default() };
        let result = SyncResult::new(&mine, answer(std::slice::from_ref(&remote))).unwrap();
        let base = result.data.sync_base.unwrap();
        let shown =
            rebase(&base.server_id, vec![sent.clone()], vec![local.clone()], result.data.games).unwrap().remove(0);
        // 서버의 답을 기준점으로 다시 보내면 서버도 화면과 같아지고, 더 바뀌지 않는다.
        assert_eq!(run(Some(&base.games[0]), &shown, &remote, &[]), shown);
        assert_eq!(run(Some(&shown), &shown, &shown, &[]), shown);
        shown
    }

    #[test]
    fn 보낸_뒤에_고친_것을_서버의_답_위에_얹는다() {
        let basis = game(&["a", "b"]);
        let other = Game { name: "휴대폰에서 바꾼 이름".into(), ..edited(&basis, NOW, |o| o.target = 5) };
        let note = |text: &str| edited(&basis, NOW, |o| o.note = Some(text.into()));
        let count = |game: &Game| (game.tasks[0].count, game.tasks[0].done_at);
        for server in [&basis, &other] {
            // 완료가 전송된 직후 Ctrl+Z는 체크하기 전의 세 값으로 되돌린다.
            let shown = answered_late(&basis, &checked(&basis, 3, NOW), &basis, server);
            assert_eq!((count(&shown), shown.tasks[0].counted_at), ((0, None), None));
            let shown = answered_late(&basis, &checked(&basis, 3, NOW), &checked(&basis, 1, NOW.plus(1)), server);
            assert_eq!(count(&shown), (1, None));
            let shown = answered_late(&basis, &note("B"), &note("C"), server);
            assert_eq!(shown.tasks[0].note.as_deref(), Some("C"));
            let shown = answered_late(&basis, &note("B"), &basis, server);
            assert_eq!(shown.tasks[0].note, None);
            // 추가하자마자 지웠거나, 보낸 뒤에 또 추가했다.
            let added = game(&["a", "b", "x"]);
            assert_eq!(order(&answered_late(&basis, &added, &basis, server)), "ab");
            assert_eq!(order(&answered_late(&basis, &basis, &added, server)), "abx");
            assert_eq!(order(&answered_late(&basis, &added, &game(&["x", "b", "a"]), server)), "xba");
            // 보낸 뒤에 고친 것이 없으면 서버의 답 그대로다.
            let sent = note("B");
            assert_eq!(answered_late(&basis, &sent, &sent, server), run(Some(&basis), &sent, server, &[]));
            for shown in [answered_late(&basis, &checked(&basis, 3, NOW), &basis, server), shown] {
                assert_eq!((&shown.name, shown.tasks[0].target), (&server.name, server.tasks[0].target));
            }
        }

        // 다른 기기가 같은 노트를 바꿨거나 그 숙제를 지웠으면 전처럼 먼저 저장된 서버의 것을 쓴다.
        let shown = answered_late(&basis, &basis, &note("C"), &note("다른 기기"));
        assert_eq!(shown.tasks[0].note.as_deref(), Some("다른 기기"));
        assert_eq!(order(&answered_late(&basis, &basis, &note("C"), &game(&["b"]))), "b");
        // 다른 기기가 나중에 한 진행은 되돌리기보다 새것이다.
        let shown = answered_late(&basis, &checked(&basis, 1, NOW), &basis, &checked(&basis, 2, NOW.plus(HOUR)));
        assert_eq!(shown.tasks[0].count, 2);
        // 게임째로 지우거나 더해도 같다.
        let (one, two) = (basis.clone(), Game { id: "h".into(), ..game(&[]) });
        let after = |sent: &[&Game], local: &[&Game], remote: &[&Game]| {
            let list = |games: &[&Game]| games.iter().map(|g| (*g).clone()).collect::<Vec<_>>();
            let games = rebase("s", list(sent), list(local), list(remote)).unwrap();
            games.into_iter().map(|g| g.id).collect::<String>()
        };
        assert_eq!(after(&[&one, &two], &[&one], &[&one, &two]), "g");
        assert_eq!(after(&[&one], &[&one, &two], &[&one]), "gh");
        assert_eq!(after(&[&one, &two], &[&one, &two], &[&one]), "g");
        assert!(rebase("s", vec![], vec![], vec![game(&["a", "a"])]).is_err());
    }

    #[test]
    fn 답을_잃어버린_요청은_서버가_저장했는지에_따라_기준점을_정한다() {
        let basis = game(&["a"]);
        let sent = edited(&checked(&basis, 3, NOW), NOW, |o| o.note = Some("B".into()));
        let now = edited(&basis, NOW, |o| o.note = Some("C".into()));
        let next = || SyncRequest {
            basis: Some(SyncCheckpoint { server_id: "s".into(), games: vec![basis.clone()] }),
            games: vec![now.clone()],
            request_id: Some("2".into()),
            prior: Some(PriorSync { request_id: "1".into(), games: vec![sent.clone()] }),
        };
        let merged = |stored: bool, server: &Game| {
            let request = next().settle("s", |id| id == "1" && stored);
            assert!(request.prior.is_none() && request.request_id.as_deref() == Some("2"));
            let task = merge("s", vec![server.clone()], &HashSet::new(), request).unwrap().remove(0).tasks.remove(0);
            (task.note, task.count)
        };
        assert_eq!(merged(true, &sent), (Some("C".into()), 0), "저장한 뒤에 답만 잃었다");
        assert_eq!(merged(false, &basis), (Some("C".into()), 0), "서버에 닿지 않았다");
        // 저장한 줄 모르면 먼저 보낸 것을 다른 기기의 편집으로 본다.
        assert_eq!(merged(false, &sent), (Some("B".into()), 3));
        // 기준점이 없던 첫 연결에서도 쓸 수 있다.
        let first = SyncRequest { basis: None, ..next() }.settle("s", |_| true);
        assert_eq!(first.basis.unwrap(), SyncCheckpoint { server_id: "s".into(), games: vec![sent.clone()] });
        assert!(SyncRequest::default().settle("s", |_| true).basis.is_none());
    }

    #[test]
    fn 요청의_새_항목은_이전_버전과_어울린다() {
        /// 2.9.0의 요청. 모르는 항목은 무시한다.
        #[derive(Serialize, Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Old {
            #[serde(alias = "basis", default)]
            basis: Option<SyncCheckpoint>,
            #[serde(alias = "games")]
            games: Vec<Game>,
        }
        let games = vec![game(&["a"])];
        let prior = PriorSync { request_id: "1".into(), games: games.clone() };
        let plain = SyncRequest { games: games.clone(), ..SyncRequest::default() };
        let full = SyncRequest { request_id: Some("2".into()), prior: Some(prior.clone()), ..plain.clone() };
        let old = json::to_wire(&Old { basis: None, games: games.clone() });
        assert_eq!(json::to_wire(&plain), old, "쓰지 않으면 이전과 같은 모양이다");
        let read: SyncRequest = serde_json::from_str(&old).unwrap();
        assert!(read.request_id.is_none() && read.prior.is_none());
        for text in [json::to_wire(&full), json::to_file_text(&full)] {
            let read: SyncRequest = serde_json::from_str(&text).unwrap();
            assert_eq!((read.request_id.as_deref(), read.prior), (Some("2"), Some(prior.clone())));
            assert_eq!(serde_json::from_str::<Old>(&text).unwrap().games, games);
        }
        assert!(json::to_wire(&full).contains(r#""requestId":"2","prior":{"requestId":"1","games":["#));
    }

    #[test]
    fn 보내는_사이에_서버의_id를_얻은_일정도_이어서_고친다() {
        let basis = game(&["a"]);
        let with = |id: &str, count| {
            let mut game = basis.clone();
            let (kind, source_key) = (TaskKind::Season, Some("ak-winter".into()));
            game.tasks.push(Task { name: "겨울".into(), kind, source_key, ..task(id) });
            if count > 0 {
                set_count(&mut game.tasks[1], count, NOW);
            }
            game
        };
        // 두 기기가 같은 일정을 가져와 서버의 r로 합쳐졌는데, 답을 받기 전에 l을 체크하거나 지웠다.
        let shown = answered_late(&basis, &with("l", 0), &with("l", 2), &with("r", 0));
        assert_eq!((order(&shown).as_str(), shown.tasks[1].count), ("ar", 2));
        assert_eq!(order(&answered_late(&basis, &with("l", 0), &basis, &with("r", 0))), "a");
        // 답을 잃어버렸으면 다음 요청에서 잇는다.
        let prior = Some(PriorSync { request_id: "1".into(), games: vec![with("l", 0)] });
        let request = SyncRequest { games: vec![with("l", 2)], prior, ..SyncRequest::default() };
        let merged = merge("s", vec![with("r", 0)], &HashSet::new(), request.settle("s", |_| true)).unwrap();
        assert_eq!((order(&merged[0]).as_str(), merged[0].tasks[1].count), ("ar", 2));
        // 다른 기기가 지우고 다시 넣은 일정은 지운 것을 따르고, 내가 지웠다고 새것까지 지우지 않는다.
        assert_eq!(run(Some(&with("l", 0)), &with("l", 2), &with("r", 0), &["l"]), with("r", 0));
        assert_eq!(run(Some(&with("l", 0)), &basis, &with("r", 0), &["l"]), with("r", 0));
    }

    #[test]
    fn 직접_적은_노트와_영상은_템플릿의_것에_덮이지_않는다() {
        type Side<'a> = (Option<&'a str>, bool);
        const NONE: Side = (None, false);
        let with = |(text, is_edited): Side, video: bool| {
            let mut game = game(&["a"]);
            let task = &mut game.tasks[0];
            if video {
                (task.video, task.video_edited) = (text.map(|text| format!("https://a.b/{text}")), is_edited);
            } else {
                (task.note, task.note_edited) = (text.map(Into::into), is_edited);
            }
            game
        };
        for (basis, local, remote, expected, what) in [
            (NONE, (Some("내 것"), true), (Some("템플릿"), false), (Some("내 것"), true), "오프라인에서 적음"),
            ((Some("옛"), false), (None, true), (Some("템플릿"), false), (None, true), "오프라인에서 지움"),
            (NONE, (None, true), (Some("템플릿"), false), (None, true), "적었다가 지움"),
            ((Some("옛"), false), (Some("옛"), true), (Some("템플릿"), false), (Some("옛"), true), "고쳤다가 되돌림"),
            ((Some("옛"), false), (None, true), (Some("옛"), false), (None, true), "나만 지움"),
            (NONE, (Some("가"), true), (Some("나"), true), (Some("나"), true), "둘 다 직접 적음"),
            (NONE, (Some("같음"), true), (Some("같음"), false), (Some("같음"), true), "내용이 같음"),
            (NONE, (Some("가"), false), (Some("나"), false), (Some("나"), false), "표시를 모르는 둘"),
            (NONE, NONE, (Some("템플릿"), false), (Some("템플릿"), false), "나는 고치지 않음"),
            // 2.9.0은 받은 표시를 버리므로 기준점과 보낸 것에 모두 없다.
            ((Some("내 것"), false), (Some("내 것"), false), (Some("내 것"), true), (Some("내 것"), true), "그대로"),
            ((Some("내 것"), false), (Some("새것"), false), (Some("내 것"), true), (Some("새것"), true), "이어 고침"),
        ] {
            for video in [false, true] {
                let merged = run(Some(&with(basis, video)), &with(local, video), &with(remote, video), &[]);
                assert_eq!(merged, with(expected, video), "{what}");
                assert_eq!(run(Some(&merged), &merged, &merged, &[]), merged, "{what}");
            }
        }
        // 어느 기기에서 고쳤든 한쪽만 고친 것은 그대로 옮긴다.
        let (old, own) = (with((Some("옛"), false), false), with((None, true), false));
        assert_eq!((run(Some(&old), &own, &old, &[]), run(Some(&old), &old, &own, &[])), (own.clone(), own.clone()));

        // 표시를 저장하지 못하는 서버와 맞춰도 남고, 기준점에는 없으므로 서버를 업데이트하면 올라간다.
        let local = AppData { games: vec![own.clone()], ..AppData::default() };
        let bare = with(NONE, false);
        let kept = SyncResult::new(&local, SyncSnapshot { note_flags: false, ..answer(std::slice::from_ref(&bare)) })
            .unwrap()
            .data;
        assert_eq!((&kept.games, &kept.sync_base.unwrap().games), (&vec![own.clone()], &vec![bare.clone()]));
        assert_eq!(run(Some(&bare), &own, &bare, &[]), own);
        assert_eq!(SyncResult::new(&local, answer(std::slice::from_ref(&bare))).unwrap().data.games, [bare]);
    }

    #[test]
    fn 꺼낼_날과_입장_마감을_합치고_이전_서버에서도_잃지_않는다() {
        let basis = game(&["a"]);
        let day = |d| Some(DateTime::day(2027, 1, d));
        let rest = |until| Game { paused: true, paused_until: until, ..basis.clone() };
        let merged = |basis: &Game, local: &Game, remote: &Game| {
            let both = [run(Some(basis), local, remote, &[]), run(Some(basis), remote, local, &[])];
            both.map(|game| (game.paused, game.paused_until))
        };
        assert_eq!(merged(&basis, &rest(day(7)), &basis), [(true, day(7)); 2]);
        assert_eq!(merged(&rest(day(7)), &rest(day(9)), &rest(day(7))), [(true, day(9)); 2]);
        assert_eq!(merged(&rest(day(7)), &rest(None), &rest(day(7))), [(true, None); 2], "직접 꺼낼 때까지로 바꿈");
        // 한쪽에서 꺼내면 다른 쪽에서 고친 날짜도 남기지 않는다. 날짜를 모르는 이전 위젯이 꺼낸 것도 같다.
        assert_eq!(merged(&rest(day(7)), &basis, &rest(day(9))), [(false, None); 2]);
        assert_eq!(run(Some(&rest(None)), &basis, &rest(day(7)), &[]), basis);
        assert_eq!(run(Some(&rest(None)), &rest(None), &rest(day(7)), &[]), rest(day(7)), "이전 위젯은 고치지 않았다");

        let close = |minutes| {
            let mut game = basis.clone();
            game.tasks[0].cutoff_minutes = minutes;
            game
        };
        assert_eq!(run(Some(&basis), &close(Some(20)), &basis, &[]), close(Some(20)));
        assert_eq!(run(Some(&close(Some(20))), &close(None), &close(Some(20)), &[]), basis);
        assert_eq!(run(Some(&basis), &close(Some(20)), &close(Some(30)), &[]), close(Some(30)));
        assert_eq!(run(Some(&basis), &basis, &close(Some(30)), &[]), close(Some(30)));

        let both = Game { paused: true, paused_until: day(7), ..close(Some(20)) };
        let local = AppData { games: vec![both.clone()], ..AppData::default() };
        let old = |games: &[Game]| SyncSnapshot { pause_until: false, cutoffs: false, ..answer(games) };
        let kept = SyncResult::new(&local, old(&[rest(None)])).unwrap().data;
        assert_eq!((kept.games, kept.sync_base.unwrap().games), (vec![both], vec![rest(None)]));
        assert_eq!(SyncResult::new(&local, answer(&[rest(None)])).unwrap().data.games, [rest(None)]);
        // 그 서버에서 다른 기기가 꺼냈으면 날짜도 함께 지운다.
        assert_eq!(SyncResult::new(&local, old(std::slice::from_ref(&basis))).unwrap().data.games, [close(Some(20))]);

        // 이전 서버의 응답에는 표시가 없다.
        let old: SyncSnapshot = serde_json::from_str(r#"{"serverId":"s","revision":1,"games":[]}"#).unwrap();
        assert!(!old.note_flags && !old.pause_until && !old.cutoffs);
        let text = json::to_wire(&answer(&[]));
        assert!(text.contains(r#""noteFlags":true,"pauseUntil":true,"cutoffs":true"#), "{text}");
        let read: SyncSnapshot = serde_json::from_str(&text).unwrap();
        assert!(read.note_flags && read.pause_until && read.cutoffs);
    }

    #[test]
    fn 잘못된_입력은_거부한다() {
        let send = |games| merge("s", vec![], &HashSet::new(), SyncRequest { games, ..SyncRequest::default() });
        assert!(send(vec![game(&["a", "a"])]).is_err());
        assert!(send(vec![game(&["g"])]).is_err());
        assert!(send(vec![Game { id: " ".into(), ..game(&[]) }]).is_err());
        assert!(send(vec![Game { name: String::new(), ..game(&[]) }]).is_err());
        assert!(serde_json::from_str::<SyncRequest>(r#"{"games":null}"#).is_err());
        assert!(serde_json::from_str::<SyncRequest>(r#"{"games":[{"tasks":[null]}]}"#).is_err());
        assert!(serde_json::from_str::<SyncRequest>(r#"{"basis":null,"games":[]}"#).unwrap().basis.is_none());
    }

    #[test]
    fn 이전_서버와_동기화해도_기간을_잃지_않는다() {
        let mut dated = game(&["a"]);
        dated.tasks[0].end_date = Some(NOW.date());
        let local = AppData { games: vec![dated.clone()], left: Some(3.0), show_today: true, ..AppData::default() };
        let answer = |periods| SyncSnapshot { periods, revision: 4, ..answer(&[game(&["a"])]) };
        let old = SyncResult::new(&local, answer(false)).unwrap();
        assert_eq!(old.data.games, [dated]);
        assert_eq!(old.data.sync_base.as_ref().unwrap().games, [game(&["a"])], "기준점에는 넣지 않는다");
        assert!(old.changed && old.data.left == Some(3.0) && old.data.show_today);
        assert!(!SyncResult::new(&old.data, answer(false)).unwrap().changed);
        assert!(SyncResult::new(&local, answer(true)).unwrap().data.games[0].tasks[0].end_date.is_none());
        assert!(SyncResult::new(&local, SyncSnapshot { server_id: String::new(), ..answer(true) }).is_err());
    }
}
