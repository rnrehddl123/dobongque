//! 여러 기기의 게임을 합치는 규칙. 서버와 위젯이 같은 코드를 쓴다.

use crate::clock::{is_forward, is_reversed};
use crate::codes::merge_used;
use crate::json;
use crate::model::{AppData, Game, SyncCheckpoint, Task, TaskKind};
use crate::ops::{TaskOptions, validate_games};
use crate::stamina::Stamina;
use crate::time::DateTime;
use crate::{Invalid, invalid};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SyncRequest {
    #[serde(alias = "basis", default)]
    pub basis: Option<SyncCheckpoint>,
    #[serde(alias = "games")]
    pub games: Vec<Game>,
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

/// 기기가 보낸 게임을 서버의 게임에 합친다. 서버의 쓰기 잠금 안에서만 호출한다.
pub fn merge(
    server_id: &str,
    remote: Vec<Game>,
    deleted: &HashSet<String>,
    input: SyncRequest,
) -> Result<Vec<Game>, Invalid> {
    let mut local = input.games;
    validate(&local)?;
    // 새 게임에 넣어 전송한 항목도 삭제된 ID라면 복구하지 않는다.
    for game in &mut local {
        game.tasks.retain(|t| !deleted.contains(&t.id));
    }
    // 다른 서버의 기준점으로 삭제를 추론하지 않는다.
    let basis = input.basis.filter(|b| b.server_id == server_id).map(|b| b.games).unwrap_or_default();
    validate(&basis)?;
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
        r.tasks = join(b.map_or(&[], |b| &b.tasks), l.tasks, tasks, deleted, &merge_task);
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

fn merge_task(b: Option<&Task>, l: Task, r: &mut Task) {
    let same =
        |a: &Task, other: &Task| (a.count, a.counted_at, a.done_at) == (other.count, other.counted_at, other.done_at);
    let when = |t: &Task| t.counted_at.or(t.done_at).unwrap_or(DateTime::MIN);
    let earned = |t: &Task| if t.done_at.is_some() { t.target } else { t.count };
    // 목표만 바꾸어 횟수가 다시 기록된 경우 다른 기기의 실제 진행을 우선한다.
    let retarget = |before: &Task, after: &Task| {
        before.target != after.target && earned(after) == earned(before).min(after.target)
    };
    let local_edit = b.is_none_or(|b| !same(b, &l));
    let remote_edit = b.is_none_or(|b| !same(b, r));
    let mut take_local =
        local_edit && (!remote_edit || when(&l) > when(r) || when(&l) == when(r) && earned(&l) > earned(r));
    if let Some(b) = b {
        // 시작과 종료를 따로 합친 결과가 뒤집히면 먼저 저장된 서버의 기간을 그대로 둔다. 서버에서는 다른 주기라
        // 쓰지 않던 기간이면 시즌으로 바꾼 이 기기의 기간을 쓴다.
        let period = |t: &Task| (t.start_date, t.end_date, t.reset_time_override.clone(), t.end_time_override.clone());
        let before = [period(r), period(&l)];
        if local_edit && remote_edit && retarget(b, &l) != retarget(b, r) {
            take_local = retarget(b, r);
        }
        pick(&b.name, l.name, &mut r.name);
        pick(&b.kind, l.kind, &mut r.kind);
        pick(&b.is_optional, l.is_optional, &mut r.is_optional);
        pick(&b.biweekly_anchor, l.biweekly_anchor, &mut r.biweekly_anchor);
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
        pick(&b.video, l.video, &mut r.video);
        pick(&b.note, l.note, &mut r.note);
        pick(&b.target, l.target, &mut r.target);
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
        for game in &mut data.games {
            let Some(mine) = local.games.iter().find(|mine| mine.id == game.id) else { continue };
            if !snapshot.icons {
                game.icon.clone_from(&mine.icon);
            }
            if !snapshot.pauses {
                (game.paused, game.muted) = (mine.paused, mine.muted);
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
        };
        let deleted = deleted.iter().map(|id| id.to_string()).collect();
        merge("s", vec![remote.clone()], &deleted, input).unwrap().remove(0)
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
            games: vec![],
        };
        assert_eq!(merge("s", vec![basis.clone()], &HashSet::new(), other).unwrap(), [basis]);
    }

    #[test]
    fn 서로_다른_기기에서_새로_가져온_같은_일정은_한_번만_남긴다() {
        let basis = game(&["a"]);
        let event =
            |id| Task {
                name: "겨울".into(), kind: TaskKind::Season, source_key: Some("ev-winter".into()), ..task(id)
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
        let answer = |notes| SyncSnapshot {
            server_id: "s".into(),
            revision: 1,
            games: vec![with(None)],
            periods: true,
            notes,
            videos: true,
            icons: true,
            pauses: true,
            end_times: true,
            templates: None,
        };
        let kept = SyncResult::new(&local, answer(false)).unwrap().data;
        assert_eq!((kept.games.clone(), kept.sync_base.unwrap().games), (vec![old], vec![none]));
        assert!(SyncResult::new(&local, answer(true)).unwrap().data.games[0].tasks[0].note.is_none());
        // 이전 서버의 응답에는 표시가 없다.
        let old: SyncSnapshot = serde_json::from_str(r#"{"serverId":"s","revision":1,"games":[]}"#).unwrap();
        assert!(!old.notes && !old.periods && !old.videos && !old.icons && !old.pauses && !old.end_times);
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
        let answer = |videos| SyncSnapshot {
            server_id: "s".into(),
            revision: 1,
            games: vec![with(None, None)],
            periods: true,
            notes: true,
            videos,
            icons: true,
            pauses: true,
            end_times: true,
            templates: None,
        };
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
        let answer = |icons| SyncSnapshot {
            server_id: "s".into(),
            revision: 1,
            games: vec![none.clone()],
            periods: true,
            notes: true,
            videos: true,
            icons,
            pauses: true,
            end_times: true,
            templates: None,
        };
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
        let answer = |known| SyncSnapshot {
            server_id: "s".into(),
            revision: 1,
            games: vec![basis.clone()],
            periods: true,
            notes: true,
            videos: true,
            icons: true,
            pauses: known,
            end_times: known,
            templates: None,
        };
        let kept = SyncResult::new(&local, answer(false)).unwrap().data;
        assert_eq!((kept.games, kept.sync_base.unwrap().games), (local.games.clone(), vec![basis.clone()]));
        assert_eq!(SyncResult::new(&local, answer(true)).unwrap().data.games, std::slice::from_ref(&basis));
    }

    #[test]
    fn 잘못된_입력은_거부한다() {
        let send = |games| merge("s", vec![], &HashSet::new(), SyncRequest { basis: None, games });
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
        let answer = |periods| SyncSnapshot {
            server_id: "s".into(),
            revision: 4,
            games: vec![game(&["a"])],
            periods,
            notes: true,
            videos: true,
            icons: true,
            pauses: true,
            end_times: true,
            templates: None,
        };
        let old = SyncResult::new(&local, answer(false)).unwrap();
        assert_eq!(old.data.games, [dated]);
        assert_eq!(old.data.sync_base.as_ref().unwrap().games, [game(&["a"])], "기준점에는 넣지 않는다");
        assert!(old.changed && old.data.left == Some(3.0) && old.data.show_today);
        assert!(!SyncResult::new(&old.data, answer(false)).unwrap().changed);
        assert!(SyncResult::new(&local, answer(true)).unwrap().data.games[0].tasks[0].end_date.is_none());
        assert!(SyncResult::new(&local, SyncSnapshot { server_id: String::new(), ..answer(true) }).is_err());
    }
}
