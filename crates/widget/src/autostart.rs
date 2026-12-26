//! 윈도우를 켤 때 함께 실행하기. 이전 버전과 같은 레지스트리 값에 실행 파일 경로를 적는다.

use crate::window::wide;
use std::io;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::*;
use windows_sys::core::PCWSTR;
use windows_sys::w;

const KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("HomeworkWidget");

pub fn is_on() -> bool {
    let found = unsafe { RegGetValueW(HKEY_CURRENT_USER, KEY, NAME, RRF_RT_ANY, null_mut(), null_mut(), null_mut()) };
    found == ERROR_SUCCESS
}

pub fn set(on: bool) -> io::Result<()> {
    let result = if on {
        let command = wide(&format!("\"{}\"", std::env::current_exe()?.display()));
        let bytes = size_of_val(&command[..]) as u32;
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, KEY, NAME, REG_SZ, command.as_ptr().cast(), bytes) }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME) }
    };
    match result {
        ERROR_SUCCESS => Ok(()),
        ERROR_FILE_NOT_FOUND if !on => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}
