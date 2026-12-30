//! The drivers that sensors are read through, which other programs put on the machine:
//! PawnIO, the signed kernel driver for CPU, RAM and motherboard sensors, and the driver
//! of the graphics card.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_ANY, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::{HSTRING, PCWSTR, h, w};

pub const DOWNLOAD_PAGE: &str = "https://pawnio.eu";

/// What the registry says about PawnIO.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PawnIo {
    Missing,
    /// Too old for the sensor library, whose own app asks for a newer one as well.
    Outdated,
    Installed,
}

impl PawnIo {
    pub fn find() -> Self {
        Self::judge(is_installed(), pawnio_version().as_deref())
    }

    fn judge(installed: bool, version: Option<&str>) -> Self {
        let major = version.and_then(|version| version.split('.').next()?.parse::<u32>().ok());
        match major {
            _ if !installed => Self::Missing,
            Some(..2) => Self::Outdated,
            _ => Self::Installed,
        }
    }
}

fn is_installed() -> bool {
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Services\PawnIO"),
            w!("ImagePath"),
            RRF_RT_ANY,
            None,
            None,
            None,
        )
    };
    status == ERROR_SUCCESS
}

pub fn pawnio_version() -> Option<String> {
    read_text(h!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO"), w!("DisplayVersion"))
}

/// Notices a new graphics driver. The helper goes on asking the old one, which leaves the
/// card's readings frozen or missing until a fresh helper starts.
pub struct GraphicsDriver {
    /// The versions that the last helper to start should be using.
    used: Vec<String>,
    /// The versions at the last look, and when they appeared.
    found: Vec<String>,
    since: Instant,
}

impl GraphicsDriver {
    /// An update takes the old driver away first, so wait until things have settled.
    const SETTLE: Duration = Duration::from_secs(30);

    pub fn new() -> Self {
        let found = graphics_versions();
        Self { used: found.clone(), found, since: Instant::now() }
    }

    /// True once after every change.
    pub fn was_replaced(&mut self) -> bool {
        self.look(graphics_versions(), Instant::now())
    }

    fn look(&mut self, found: Vec<String>, now: Instant) -> bool {
        if found != self.found {
            (self.found, self.since) = (found, now);
        }
        let replaced = self.found != self.used && now - self.since >= Self::SETTLE;
        if replaced {
            self.used.clone_from(&self.found);
        }
        replaced
    }
}

/// The driver version of each graphics card. Virtual and remote displays are left out,
/// because they come and go without making a difference to the cards.
fn graphics_versions() -> Vec<String> {
    let class = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    (0..16)
        .map(|number| HSTRING::from(format!(r"{class}\{number:04}")))
        .filter(|adapter| {
            read_text(adapter, w!("MatchingDeviceId")).is_none_or(|id| id.to_ascii_lowercase().starts_with("pci"))
        })
        .filter_map(|adapter| read_text(&adapter, w!("DriverVersion")))
        .collect()
}

fn read_text(key: &HSTRING, value: PCWSTR) -> Option<String> {
    let mut text = [0u16; 128];
    let mut size = size_of_val(&text) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..(size as usize / 2).saturating_sub(1)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pawnio_from_before_2_0_is_too_old() {
        assert_eq!(PawnIo::judge(false, None), PawnIo::Missing);
        assert_eq!(PawnIo::judge(false, Some("2.2.0")), PawnIo::Missing, "removed, with its entry left behind");
        assert_eq!(PawnIo::judge(true, Some("1.3.2")), PawnIo::Outdated);
        for version in [Some("2.0.0"), Some("2.2.0.0"), Some("10.1"), Some("unknown"), None] {
            assert_eq!(PawnIo::judge(true, version), PawnIo::Installed, "{version:?}");
        }
    }

    #[test]
    fn a_new_graphics_driver_is_noticed_once_it_has_settled() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let versions = |text: &str| vec![text.to_owned()];
        let mut driver = GraphicsDriver { used: versions("1"), found: versions("1"), since: start };

        assert!(!driver.look(versions("1"), after(100)));
        assert!(!driver.look(vec![], after(105)), "the old one goes first");
        assert!(!driver.look(versions("2"), after(125)));
        assert!(!driver.look(versions("2"), after(150)), "still being set up");
        assert!(driver.look(versions("2"), after(155)));
        assert!(!driver.look(versions("2"), after(160)), "said once");
    }
}
