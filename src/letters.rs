//! Which letters Windows gives the drives, such as C:. They can change at any time.

use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eframe::egui;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{GetLogicalDrives, QueryDosDeviceW};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{IOCTL_STORAGE_GET_DEVICE_NUMBER, STORAGE_DEVICE_NUMBER};
use windows::core::HSTRING;

use crate::logfile;
use crate::model::Monitor;

/// A letter, and the number of the drive it is on. The sensor library asks Windows for
/// the same number, and has it in the drive's ID.
pub type Letter = (char, u32);

const INTERVAL: Duration = Duration::from_secs(5);

/// Keeps the monitor's letters up to date. On a thread of its own, so that nothing waits if
/// a drive is in the way after all.
pub fn follow(monitor: Arc<Mutex<Monitor>>, ctx: egui::Context) {
    std::thread::spawn(move || {
        let mut known = Vec::new();
        loop {
            let found = find();
            if found != known {
                let list: Vec<_> = found.iter().map(|(letter, drive)| format!("{letter}: on {drive}")).collect();
                logfile::write(format!("Drive letters: {}", list.join(", ")));
                monitor.lock().unwrap().set_letters(found.clone());
                ctx.request_repaint();
                known = found;
            }
            std::thread::sleep(INTERVAL);
        }
    });
}

/// In the order of the alphabet.
fn find() -> Vec<Letter> {
    let used = unsafe { GetLogicalDrives() };
    let letters = ('A'..='Z').enumerate().filter(|(bit, _)| used >> bit & 1 == 1);
    letters.filter_map(|(_, letter)| Some((letter, drive_of(letter)?))).collect()
}

fn drive_of(letter: char) -> Option<u32> {
    // Network drives could take long to answer, and disc drives have numbers of their own.
    let mut target = [0u16; 512];
    let length = unsafe { QueryDosDeviceW(&HSTRING::from(format!("{letter}:")), Some(&mut target)) };
    if !String::from_utf16_lossy(&target[..length as usize]).starts_with(r"\Device\HarddiskVolume") {
        return None;
    }

    // Opened without access to what is on it, which takes no rights and leaves the drive
    // alone: Windows knows the answer, so a hard disk that sleeps goes on sleeping.
    let volume = OpenOptions::new().access_mode(0).open(format!(r"\\.\{letter}:")).ok()?;
    let mut number = STORAGE_DEVICE_NUMBER::default();
    unsafe {
        DeviceIoControl(
            HANDLE(volume.as_raw_handle()),
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            None,
            0,
            Some((&raw mut number).cast()),
            size_of::<STORAGE_DEVICE_NUMBER>() as u32,
            Some(&mut 0),
            None,
        )
        .ok()?;
    }
    Some(number.DeviceNumber)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drive_with_windows_on_it_has_its_letter() {
        let system = std::env::var("SystemDrive").unwrap();
        assert!(find().iter().any(|(letter, _)| format!("{letter}:") == system), "{:?}", find());
    }
}
