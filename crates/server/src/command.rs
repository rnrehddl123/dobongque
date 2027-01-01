//! 서버 관리자가 쓰는 계정 명령. 서버가 켜져 있어도 된다. 결과는 stdout, 오류는 stderr에 JSON 한 개로 쓴다.

use crate::accounts::{Account, Accounts, ID_RULE, Secret, clean_id};
use crate::state::Korean;
use crate::vault::random;
use crate::{Broken, home, open_vault};
use dobongque_core::ids::new_id;
use dobongque_core::json::{to_ascii_wire, to_wire};
use serde_json::{Value, json};
use std::io::IsTerminal;
use std::process::ExitCode;

pub const USAGE: &str =
    "user add 아이디 [--old-data] | user list | user reset 아이디 | user admin 아이디 [--off] | user remove 아이디";

pub fn run(args: &[&str]) -> ExitCode {
    // 화면에서는 한글을 그대로 보여 주고, 파이프에서는 dq.exe처럼 코드 페이지와 상관없이 읽히게 이스케이프한다.
    let text = |value: &Value, terminal: bool| if terminal { to_wire(value) } else { to_ascii_wire(value) };
    match execute(args) {
        Ok(result) => {
            println!("{}", text(&result, std::io::stdout().is_terminal()));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}", text(&json!({ "error": e.0 }), std::io::stderr().is_terminal()));
            ExitCode::FAILURE
        }
    }
}

/// 헷갈리는 글자(i, l, o, 0, 1)를 뺀 16자. 약 79비트다.
fn new_password() -> String {
    const LETTERS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let mut password = String::new();
    while password.len() < 19 {
        if password.len() % 5 == 4 {
            password.push('-');
        }
        let mut byte = [0];
        random(&mut byte);
        // 나머지를 쓰면 앞쪽 글자가 더 자주 나오므로 넘치는 값은 버린다.
        let limit = 256 / LETTERS.len() * LETTERS.len();
        if (byte[0] as usize) < limit {
            password.push(LETTERS[byte[0] as usize % LETTERS.len()] as char);
        }
    }
    password
}

fn execute(args: &[&str]) -> Result<Value, Broken> {
    let (command, id, option) = match *args {
        ["list"] => ("list", "", false),
        [command @ ("add" | "reset" | "remove" | "admin"), id] => (command, id, false),
        ["add", id, "--old-data"] | ["admin", id, "--off"] => (args[0], id, true),
        _ => return Err(Broken(format!("사용법: {USAGE}"))),
    };
    let vault = open_vault()?;
    let accounts = Accounts::open(vault.clone())?;
    if command == "list" {
        let user = |a: &Account| json!({ "id": a.id, "created": Korean(a.created), "admin": a.admin });
        let users: Vec<Value> = accounts.all()?.iter().map(user).collect();
        return Ok(json!({ "users": users }));
    }
    let id = clean_id(id).ok_or_else(|| Broken(ID_RULE.into()))?;
    if command == "remove" {
        accounts.remove(&id)?;
        return Ok(json!({ "id": id, "removed": true }));
    }
    if command == "admin" {
        accounts.set_admin(&id, !option)?;
        return Ok(json!({ "id": id, "admin": !option }));
    }
    let old_data = option;
    let password = new_password();
    let secret = Secret::new(&password);
    if command == "reset" {
        accounts.set_secret(&id, secret, None, new_id())?;
    } else {
        accounts.add(
            &id,
            secret,
            |account| {
                if old_data { home::take_old_data(&vault, &account.data_file()) } else { Ok(()) }
            },
        )?;
    }
    if old_data && let Err(e) = home::delete_old_data(&vault) {
        // 계정은 이미 만들어졌다. 비밀번호를 알려 주지 않으면 다시 정해야 한다.
        return Ok(json!({ "id": id, "password": password, "warning": e.0 }));
    }
    Ok(json!({ "id": id, "password": password }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 만든_비밀번호는_네_글자씩_네_묶음이다() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..200 {
            let password = new_password();
            let groups: Vec<&str> = password.split('-').collect();
            assert!(groups.len() == 4 && groups.iter().all(|g| g.len() == 4), "{password}");
            assert!(!password.contains(['i', 'l', 'o', '0', '1']));
            assert!(crate::accounts::is_valid_password(&password) && seen.insert(password));
        }
    }
}
