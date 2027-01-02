//! 숙제 파일. 위젯이 떠 있는 동안 명령줄 도구가 파일을 바꿔도 양쪽의 변경을 모두 살린다.

use crate::state::State;
use dobongque_core::store::{Store, StoreError, Version};
use dobongque_core::sync::{SyncRequest, merge};
use dobongque_core::templates::Templates;
use dobongque_core::{AppData, DateTime, SyncCheckpoint, presets};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct File {
    store: Store,
    version: Version,
    /// 마지막으로 읽거나 쓴 내용. 밖에서 파일이 바뀌면 누가 무엇을 바꿨는지 여기에 견준다.
    saved: AppData,
    /// 손상되어 읽지 못한 파일의 내용을 따로 보관한 곳. 사용자에게 알리면 비운다.
    pub broken: Option<PathBuf>,
}

impl File {
    /// 파일이 없으면 빈 목록으로 시작한다. 게임은 템플릿에서 고른다.
    pub fn open(store: Store, now: DateTime) -> Result<(Self, State), StoreError> {
        let (mut data, version, broken) = store.load()?;
        let first = version == Version::MISSING;
        // 프리셋의 숙제가 횟수 숙제로 바뀌었으면 반영한다.
        let upgraded = presets::upgrade_all(&mut data) > 0;
        let mut state = State::new(data, now);
        state.templates = Arc::new(Templates::load(store.path()));
        state.unsaved = first || upgraded;
        Ok((Self { store, version, saved: state.data.clone(), broken }, state))
    }

    pub fn path(&self) -> &Path {
        self.store.path()
    }

    /// 저장한다. 그 사이 밖에서 바뀌었으면 합친 뒤에 저장한다.
    pub fn save(&mut self, state: &mut State) -> Result<(), StoreError> {
        for _ in 0..5 {
            match self.store.save(&mut state.data, Some(self.version)) {
                Ok(version) => {
                    (self.version, state.unsaved) = (version, false);
                    self.saved.clone_from(&state.data);
                    return Ok(());
                }
                Err(StoreError::Changed) => {
                    self.check(state)?;
                    if !state.unsaved && state.data == self.saved {
                        return Ok(());
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Err(StoreError::Busy)
    }

    /// 계정의 숙제를 따로 보관하는 파일. 다른 계정을 쓰는 동안에만 있다.
    fn shelf(&self, account: &str) -> Result<Store, StoreError> {
        // 서버가 정한 글자이므로 파일 이름에 쓸 수 있는 것만 남긴다.
        let safe = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
        let name: String = account.chars().take(64).map(safe).collect();
        Ok(Store::new(self.path().with_extension(format!("account-{name}.json")))?)
    }

    /// 어느 계정에도 연결한 적이 없는 숙제를 보관하는 파일. 저절로 되살리지 않으므로 전에 보관한 것을 덮어쓰지 않는다.
    fn spare(&self) -> Result<Store, StoreError> {
        let mut number = 1;
        loop {
            let store = self.shelf(&format!("local{number}"))?;
            if !store.path().exists() {
                return Ok(store);
            }
            number += 1;
        }
    }

    /// 보관할 자리에 이미 다른 내용이 있으면 새 이름으로 옮긴다. 백업을 되돌렸으면 아직 서버에 보내지 못한 숙제일 수 있다.
    fn keep_shelved(&self, shelf: &Store, data: &AppData) -> Result<(), StoreError> {
        let differs = |(old, _): (AppData, Version)| {
            (&old.games, &old.sync_base, &old.launch_paths, &old.task_launch_paths)
                != (&data.games, &data.sync_base, &data.launch_paths, &data.task_launch_paths)
        };
        if shelf.path().is_file() && shelf.reload().map_or(true, differs) {
            std::fs::rename(shelf.path(), self.spare()?.path())?;
        }
        Ok(())
    }

    /// 지금 계정의 숙제를 따로 보관하고 `account`의 것으로 바꾼다. 전에 보관한 것이 없으면 비운다. 첫 동기화 때 서버의 것이 들어온다.
    /// 실패하면 지금 숙제가 그대로 남는다.
    pub fn switch(&mut self, state: &mut State, account: &str) -> Result<(), StoreError> {
        // 매크로에 넘긴 DQ_DATA가 다른 계정의 파일을 가리키지 않도록 한다.
        if state.macros.is_busy() {
            return Err(StoreError::Busy);
        }
        self.save(state)?;
        let keep = match &state.data.sync_base {
            Some(base) => Some(self.shelf(&base.server_id)?),
            None if state.data.games.is_empty() => None,
            None => Some(self.spare()?),
        };
        if let Some(keep) = keep {
            self.keep_shelved(&keep, &state.data)?;
            keep.save(&mut state.data.clone(), None)?;
        }
        let shelf = self.shelf(account)?;
        let (mut theirs, _, broken) = shelf.load()?;
        self.broken = broken.or(self.broken.take());
        // 첫 동기화 전에 다시 바꿔도 누구의 것인지 알 수 있게 빈 기준점을 둔다.
        theirs.sync_base.get_or_insert_with(|| SyncCheckpoint { server_id: account.into(), games: vec![] });
        let old = state.data.clone();
        state.adopt(theirs.games, theirs.sync_base);
        // 실행 파일은 게임과 숙제를 따라간다. 그 계정을 다시 쓸 때 또 고르지 않아도 된다.
        (state.data.launch_paths, state.data.task_launch_paths) = (theirs.launch_paths, theirs.task_launch_paths);
        // 계정 전환 중 외부에서 이전 계정 파일을 고쳤으면 일반 병합(combine)으로 섞지 않고 전환을 취소한다.
        match self.store.save(&mut state.data, Some(self.version)) {
            Ok(version) => {
                (self.version, state.unsaved) = (version, false);
                self.saved.clone_from(&state.data);
                state.forget_account();
            }
            Err(error) => {
                state.adopt(old.games, old.sync_base);
                (state.data.launch_paths, state.data.task_launch_paths) = (old.launch_paths, old.task_launch_paths);
                return Err(error);
            }
        }
        // 지우지 못해도 다음에 바꿀 때 덮어쓰거나 옮겨 둔다.
        let _ = std::fs::remove_file(shelf.path());
        Ok(())
    }

    /// 밖에서 바뀐 것이 있으면 화면에 들여온다. 위젯이 직접 저장한 것은 무시한다.
    pub fn check(&mut self, state: &mut State) -> Result<(), StoreError> {
        let (theirs, version) = self.store.reload()?;
        if version == self.version {
            return Ok(());
        }
        // 파일이 지워졌으면 지금 화면을 그대로 두고, 다음에 저장할 때 다시 만든다.
        if version == Version::MISSING {
            self.version = version;
            return Ok(());
        }
        // 백업 복원과 저장이 겹쳐도 다른 계정에 이전 계정의 체크나 실행 경로를 섞지 않는다.
        fn account(data: &AppData) -> Option<&str> {
            data.sync_base.as_ref().map(|base| base.server_id.as_str())
        }
        // 같은 로컬 숙제를 명령줄에서 처음 동기화하면 기준점만 새로 생길 수 있다.
        let first_sync = theirs.sync_base.is_some()
            && self.saved.sync_base.is_none()
            && state.data.sync_base.is_none()
            && self.saved.games.iter().any(|old| theirs.games.iter().any(|new| old.id == new.id));
        let switched =
            !first_sync && account(&theirs) != account(&self.saved) && account(&theirs) != account(&state.data);
        let data = if switched {
            if state.unsaved && !state.data.games.is_empty() {
                self.spare()?.save(&mut state.data.clone(), None)?;
            }
            state.forget_account();
            state.unsaved = false;
            theirs.clone()
        } else if state.unsaved {
            combine(&self.saved, &state.data, &theirs)
        } else {
            theirs.clone()
        };
        self.version = version;
        self.saved = theirs;
        // 내용이 같으면 되돌리기 기록을 지우지 않는다.
        if data != state.data {
            state.reload(data);
        }
        Ok(())
    }
}

/// 위젯(`mine`)과 다른 프로그램(`theirs`)이 `saved` 뒤로 바꾼 것을 합친다. 같은 항목을 둘 다 바꿨으면 파일에 먼저 저장된 쪽을 쓴다.
fn combine(saved: &AppData, mine: &AppData, theirs: &AppData) -> AppData {
    fn pick<T: PartialEq + Clone>(saved: &T, mine: &T, theirs: &T) -> T {
        if saved == theirs { mine.clone() } else { theirs.clone() }
    }
    // 실행 파일은 게임과 숙제마다 따로 견준다. 지운 것의 경로는 저장할 때 치운다.
    type Paths = BTreeMap<String, String>;
    let paths = |of: fn(&AppData) -> &Paths| -> Paths {
        let (saved, mine, theirs) = (of(saved), of(mine), of(theirs));
        let path = |id: &String| {
            let path = pick(&saved.get(id), &mine.get(id), &theirs.get(id));
            path.map(|path| (id.clone(), path.clone()))
        };
        mine.keys().chain(theirs.keys()).filter_map(path).collect()
    };
    const HERE: &str = "file";
    let basis = Some(SyncCheckpoint { server_id: HERE.into(), games: saved.games.clone() });
    let request = SyncRequest { basis, games: mine.games.clone(), ..SyncRequest::default() };
    // 합칠 수 없는 내용이면 사용자가 보고 있는 것을 남긴다.
    let games = merge(HERE, theirs.games.clone(), &HashSet::new(), request).unwrap_or_else(|_| mine.games.clone());
    AppData {
        games,
        sync_base: pick(&saved.sync_base, &mine.sync_base, &theirs.sync_base),
        left: pick(&saved.left, &mine.left, &theirs.left),
        top: pick(&saved.top, &mine.top, &theirs.top),
        topmost: pick(&saved.topmost, &mine.topmost, &theirs.topmost),
        hide_done: pick(&saved.hide_done, &mine.hide_done, &theirs.hide_done),
        hide_optional: pick(&saved.hide_optional, &mine.hide_optional, &theirs.hide_optional),
        reminder_minutes: pick(&saved.reminder_minutes, &mine.reminder_minutes, &theirs.reminder_minutes),
        stamina_minutes: pick(&saved.stamina_minutes, &mine.stamina_minutes, &theirs.stamina_minutes),
        compact: pick(&saved.compact, &mine.compact, &theirs.compact),
        show_calendar: pick(&saved.show_calendar, &mine.show_calendar, &theirs.show_calendar),
        show_today: pick(&saved.show_today, &mine.show_today, &theirs.show_today),
        mute_codes: pick(&saved.mute_codes, &mine.mute_codes, &theirs.mute_codes),
        mute_hotkey: pick(&saved.mute_hotkey, &mine.mute_hotkey, &theirs.mute_hotkey),
        opacity: pick(&saved.opacity, &mine.opacity, &theirs.opacity),
        theme: pick(&saved.theme, &mine.theme, &theirs.theme),
        language: pick(&saved.language, &mine.language, &theirs.language),
        launch_paths: paths(|data| &data.launch_paths),
        task_launch_paths: paths(|data| &data.task_launch_paths),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use dobongque_core::ids::new_id;
    use dobongque_core::{Game, Task, Theme};
    use std::fs;

    const NOW: DateTime = DateTime::day(2026, 12, 24);

    /// 시험이 끝나면 지우는 폴더.
    pub struct Folder(PathBuf);

    impl Folder {
        pub fn new() -> (Self, Store) {
            let path = std::env::temp_dir().join(format!("dobongque-widget-{}", new_id()));
            let store = Store::new(path.join("data.json")).unwrap();
            (Self(path), store)
        }
    }

    impl Folder {
        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample() -> AppData {
        let task = |id: &str| Task { id: id.into(), name: id.into(), ..Task::default() };
        let game = Game { id: "g".into(), name: "게임".into(), tasks: vec![task("a"), task("b")], ..Game::default() };
        AppData { games: vec![game], ..AppData::default() }
    }

    #[test]
    fn 처음에는_비어_있다() {
        let (_folder, store) = Folder::new();
        let (mut file, mut state) = File::open(store.clone(), NOW).unwrap();
        assert!(state.unsaved && state.data.games.is_empty());
        file.save(&mut state).unwrap();
        assert!(!state.unsaved && store.reload().unwrap().0 == state.data);
        // 다시 켜면 바꿀 것이 없다.
        assert!(!File::open(store, NOW).unwrap().1.unsaved);
    }

    #[test]
    fn 손상된_파일은_따로_두고_알린다() {
        let (folder, store) = Folder::new();
        store.save(&mut sample(), None).unwrap();
        assert!(File::open(store.clone(), NOW).unwrap().0.broken.is_none());
        fs::write(store.path(), "{\"Games\": [").unwrap();
        let (mut file, mut state) = File::open(store, NOW).unwrap();
        let copy = file.broken.take().unwrap();
        assert!(state.data.games.is_empty() && fs::read_to_string(copy).unwrap() == "{\"Games\": [");
        // 다른 계정의 것으로 보관해 둔 파일도 마찬가지다.
        fs::write(folder.path().join("data.account-you.json"), "{").unwrap();
        file.switch(&mut state, "you").unwrap();
        assert_eq!(fs::read_to_string(file.broken.unwrap()).unwrap(), "{");
    }

    #[test]
    fn 명령줄과_동시에_바꿔도_둘_다_남는다() {
        let (_folder, store) = Folder::new();
        store.save(&mut sample(), None).unwrap();
        let (mut file, mut state) = File::open(store.clone(), NOW).unwrap();
        state.check("a");
        state.data.left = Some(10.0);
        let mut theirs = store.reload().unwrap().0;
        (theirs.games[0].tasks[1].name, theirs.reminder_minutes) = ("고침".into(), 60);
        store.save(&mut theirs, None).unwrap();
        file.save(&mut state).unwrap();
        let saved = store.reload().unwrap().0;
        assert_eq!((saved.games[0].tasks[0].count, saved.games[0].tasks[1].name.as_str()), (1, "고침"));
        assert_eq!((saved.left, saved.reminder_minutes, &saved), (Some(10.0), 60, &state.data));
        // 보고 있던 게임은 그대로고, 합친 내용은 서버에도 보낸다.
        assert!(state.selected == "g" && !state.unsaved && state.version == 2);
    }

    #[test]
    fn 이_PC의_설정도_함께_합친다() {
        let (_folder, store) = Folder::new();
        let game = |id: &str| Game { id: id.into(), name: id.into(), ..Game::default() };
        let mut data = AppData { games: ["a", "b", "c"].map(game).into(), ..AppData::default() };
        data.games[1].tasks = ["t", "u"].map(|id| Task { id: id.into(), name: id.into(), ..Task::default() }).into();
        data.launch_paths = [("a", r"C:\a.exe"), ("b", r"C:\b.exe")].map(|(id, path)| (id.into(), path.into())).into();
        store.save(&mut data, None).unwrap();
        let (mut file, mut state) = File::open(store.clone(), NOW).unwrap();
        state.set_opacity(80);
        state.set_launch_path("a", None);
        state.set_task_launch_path("t", Some(r"C:\t.lnk"));
        let mut theirs = store.reload().unwrap().0;
        theirs.theme = Theme::Light;
        theirs.launch_paths.insert("b".into(), r"D:\b.lnk".into());
        theirs.launch_paths.insert("c".into(), r"C:\c.exe".into());
        theirs.task_launch_paths.insert("u".into(), r"C:\u.lnk".into());
        store.save(&mut theirs, None).unwrap();
        file.save(&mut state).unwrap();
        let saved = store.reload().unwrap().0;
        assert_eq!((saved.opacity, saved.theme), (80, Theme::Light));
        let paths: Vec<_> = saved.launch_paths.iter().map(|(id, path)| (id.as_str(), path.as_str())).collect();
        assert_eq!(paths, [("b", r"D:\b.lnk"), ("c", r"C:\c.exe")]);
        let paths: Vec<_> = saved.task_launch_paths.iter().map(|(id, path)| (id.as_str(), path.as_str())).collect();
        assert_eq!(paths, [("t", r"C:\t.lnk"), ("u", r"C:\u.lnk")], "숙제의 매크로도 하나씩 견준다");
        // 게임을 지우면 그 파일도 잊는다.
        state.remove_game("b");
        assert_eq!(state.data.launch_paths.keys().collect::<Vec<_>>(), ["c"]);
        assert!(state.data.task_launch_paths.is_empty());
    }

    #[test]
    fn 계정마다_숙제를_따로_보관한다() {
        let (folder, store) = Folder::new();
        let base = |id: &str, games: &[Game]| Some(SyncCheckpoint { server_id: id.into(), games: games.to_vec() });
        let mut mine = AppData { left: Some(5.0), hide_done: true, ..sample() };
        mine.sync_base = base("me", &mine.games);
        store.save(&mut mine, None).unwrap();
        let (mut file, mut state) = File::open(store.clone(), NOW).unwrap();
        // 아직 서버에 보내지 못한 체크도 보관한다.
        state.check("a");
        state.set_launch_path("g", Some(r"C:\g.exe"));
        state.set_task_launch_path("a", Some(r"C:\a.lnk"));
        file.switch(&mut state, "../친구").unwrap();
        let empty = |state: &State| state.data.launch_paths.is_empty() && state.data.task_launch_paths.is_empty();
        assert!(empty(&state), "다른 계정의 게임에는 붙지 않는다");
        assert!(state.data.games.is_empty() && state.data.sync_base == base("../친구", &[]) && !state.can_undo());
        assert_eq!((state.data.left, state.data.hide_done), (Some(5.0), true));
        assert_eq!(store.reload().unwrap().0, state.data);
        let files = || {
            let mut names: Vec<_> =
                fs::read_dir(&folder.0).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        };
        assert_eq!(files(), ["data.account-me.json", "data.json"]);

        let theirs = vec![Game { id: "t".into(), name: "친구 게임".into(), ..Game::default() }];
        state.adopt(theirs.clone(), base("../친구", &theirs));
        file.switch(&mut state, "me").unwrap();
        assert_eq!(
            (state.task("a").unwrap().count, state.data.sync_base.as_ref().unwrap()),
            (1, mine.sync_base.as_ref().unwrap())
        );
        assert_eq!((state.launch_path("g"), state.task_launch_path("a")), (Some(r"C:\g.exe"), Some(r"C:\a.lnk")));
        assert_eq!(files(), ["data.account-_____.json", "data.json"]);
        file.switch(&mut state, "../친구").unwrap();
        assert_eq!(state.data.games, theirs);

        // 계정에 연결한 적 없는 숙제는 보관할 때마다 새 파일에 둔다.
        for number in 1..=2 {
            state.adopt(sample().games, None);
            file.switch(&mut state, "me").unwrap();
            let kept = Store::new(folder.0.join(format!("data.account-local{number}.json"))).unwrap();
            assert_eq!(kept.load().unwrap().0.games, sample().games);
            state.adopt(theirs.clone(), base("../친구", &theirs));
            file.save(&mut state).unwrap();
        }

        // 보관하지 못하면 바꾸지 않는다.
        fs::create_dir(folder.0.join("data.account-_____.json")).unwrap();
        assert!(file.switch(&mut state, "me").is_err() && state.data.games == theirs);
        assert_eq!(store.reload().unwrap().0.games, theirs);
    }

    #[test]
    fn 매크로가_끝나기_전에는_계정을_바꾸지_않고_복원된_다른_계정에도_기록하지_않는다() {
        use crate::macros::{End, Report};
        let (_folder, store) = Folder::new();
        let data = |id: &str| {
            let mut data = sample();
            data.sync_base = Some(SyncCheckpoint { server_id: id.into(), games: data.games.clone() });
            for task in ["a", "b"] {
                data.task_launch_paths.insert(task.into(), format!(r"C:\{id}\{task}.exe"));
            }
            data
        };
        store.save(&mut data("first"), None).unwrap();
        let (mut file, mut state) = File::open(store.clone(), NOW).unwrap();
        state.queue_game("g");
        let run = state.next_macro().unwrap();
        state.macro_started("a.log".into());
        assert!(matches!(file.switch(&mut state, "second"), Err(StoreError::Busy)));
        assert_eq!(store.reload().unwrap().0, data("first"));

        store.save(&mut data("second"), None).unwrap();
        file.check(&mut state).unwrap();
        assert!(state.macros.is_busy() && state.macros.log("a").is_none());
        state.macro_ended(run.number, End::Code(0), Report::default());
        assert!(state.next_macro().is_none() && !state.macros.is_busy());
        assert_eq!(state.data, data("second"));
    }

    #[test]
    fn 밖에서_같은_숙제를_처음_동기화해도_체크와_매크로는_이어진다() {
        let (folder, store) = Folder::new();
        let mut data = sample();
        data.task_launch_paths.insert("b".into(), r"C:\b.exe".into());
        store.save(&mut data, None).unwrap();
        let (mut file, mut state) = File::open(store.clone(), NOW).unwrap();
        state.check("a");
        let number = state.start_macro("b").unwrap();
        data.sync_base = Some(SyncCheckpoint { server_id: "first".into(), games: data.games.clone() });
        store.save(&mut data, None).unwrap();
        file.check(&mut state).unwrap();
        state.macro_ended(number, crate::macros::End::Code(0), Default::default());
        file.save(&mut state).unwrap();
        let saved = store.reload().unwrap().0;
        assert_eq!(saved.sync_base, data.sync_base);
        assert!(saved.games[0].tasks.iter().all(|task| task.count == 1));
        assert!(!folder.path().join("data.account-local1.json").exists());
    }

    #[test]
    fn 체크한_직후_다른_계정으로_바뀌면_저장하지_못한_변경은_따로_보관한다() {
        let (folder, store) = Folder::new();
        let mut first = sample();
        first.sync_base = Some(SyncCheckpoint { server_id: "first".into(), games: first.games.clone() });
        store.save(&mut first, None).unwrap();
        let (mut file, mut state) = File::open(store.clone(), NOW).unwrap();
        state.check("a");
        let mut second = sample();
        second.sync_base = Some(SyncCheckpoint { server_id: "second".into(), games: second.games.clone() });
        store.save(&mut second, None).unwrap();
        file.save(&mut state).unwrap();
        assert_eq!(store.reload().unwrap().0, second);
        let kept = Store::new(folder.path().join("data.account-local1.json")).unwrap().reload().unwrap().0;
        assert_eq!(kept.games[0].tasks[0].count, 1);
        assert_eq!(kept.sync_base, first.sync_base);
    }

    #[test]
    fn 밖에서_바뀐_것만_다시_읽는다() {
        let (_folder, store) = Folder::new();
        store.save(&mut sample(), None).unwrap();
        let (mut file, mut state) = File::open(store.clone(), NOW).unwrap();
        state.check("a");
        file.save(&mut state).unwrap();
        file.check(&mut state).unwrap();
        // 같은 내용으로 다시 쓴 것도 바뀐 것이 아니다.
        let text = fs::read_to_string(store.path()).unwrap();
        fs::write(store.path(), text.replace("\r\n", "\n")).unwrap();
        file.check(&mut state).unwrap();
        assert!(state.can_undo() && state.version == 1);

        let mut theirs = store.reload().unwrap().0;
        theirs.games[0].tasks.remove(1);
        store.save(&mut theirs, None).unwrap();
        file.check(&mut state).unwrap();
        assert!(state.task("b").is_none() && !state.can_undo() && state.version == 2 && !state.unsaved);

        // 쓰다 만 파일이면 화면을 그대로 둔다.
        fs::write(store.path(), "{").unwrap();
        assert!(file.check(&mut state).is_err() && state.task("a").is_some());
        state.check("a");
        assert!(file.save(&mut state).is_err() && state.unsaved);
        // 지워졌으면 다음에 저장할 때 다시 만든다.
        fs::remove_file(store.path()).unwrap();
        file.check(&mut state).unwrap();
        assert!(!store.path().exists());
        file.save(&mut state).unwrap();
        assert_eq!(store.reload().unwrap().0, state.data);
    }
}
