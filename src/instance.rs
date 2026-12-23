//! Une seule fenêtre à la fois : un second lancement transmet son adresse au premier.

use crate::{Msg, Proxy, extensions::hex, store};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::io::FromRawHandle,
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND},
        System::{Pipes::*, Threading::*},
        UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow},
    },
    core::HSTRING,
};

/// Option interne : attendre la fin de l'ancien processus après un redémarrage.
pub const AFTER: &str = "--after";
const MAX: u64 = 32 * 1024;

fn name() -> String {
    let id = Sha256::digest(store::dir().to_string_lossy().as_bytes());
    format!(r"\\.\pipe\rustique-{}", &hex(&id)[..16])
}

pub fn wait_for(pid: u32) {
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(process, 15_000);
            let _ = CloseHandle(process);
        }
    }
}

/// `true` si une fenêtre déjà ouverte a pris l'adresse en charge.
pub fn hand_over(url: &str) -> bool {
    let Ok(mut pipe) = File::options().write(true).open(name()) else { return false };
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    pipe.write_all(url.as_bytes()).is_ok()
}

pub fn listen(proxy: Proxy) {
    std::thread::spawn(move || {
        let name = HSTRING::from(name());
        let mut first = FILE_FLAG_FIRST_PIPE_INSTANCE;
        loop {
            let handle = unsafe {
                CreateNamedPipeW(
                    &name,
                    PIPE_ACCESS_INBOUND | first,
                    PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    0,
                    4096,
                    0,
                    None,
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return;
            }
            first = Default::default();
            unsafe {
                // Une erreur signifie surtout que le client est déjà connecté.
                let _ = ConnectNamedPipe(handle, None);
                let mut text = String::new();
                let _ = File::from_raw_handle(handle.0).take(MAX).read_to_string(&mut text);
                if proxy.send_event(Msg::Raise(text)).is_err() {
                    return;
                }
            }
        }
    });
}
