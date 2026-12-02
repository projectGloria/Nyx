//! Per-user `PATH` registration (`HKCU\Environment\Path`).
//!
//! **HKCU only.** Modifying the current user's `Path` needs no elevation, affects no other
//! account, and preserves `REG_EXPAND_SZ` placeholders like `%USERPROFILE%` by reading with
//! `RRF_NOEXPAND`. After a write, `WM_SETTINGCHANGE` (`"Environment"`) is broadcast so Explorer
//! and newly opened shells pick up the change without signing out.

use std::path::{Path, PathBuf};
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_WRITE, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ,
    RRF_RT_REG_SZ,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

use crate::win::wide;

const ENV_KEY: &str = "Environment";
const PATH_VALUE: &str = "Path";

/// The directory containing the running `Nyx.exe`.
pub fn executable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.parent().map(Path::to_path_buf)
}

/// Whether `exe` appears to be running directly from a Cargo build directory (`target/debug` or
/// `target/release`), where offering to add the folder to `PATH` would pollute the user's
/// environment with a transient build folder.
pub fn is_cargo_build_exe(exe: &Path) -> bool {
    let Some(profile_dir) = exe.parent() else {
        return false;
    };
    let Some(profile_name) = profile_dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Some(target_dir) = profile_dir.parent() else {
        return false;
    };
    let Some(target_name) = target_dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    target_name.eq_ignore_ascii_case("target")
        && (profile_name.eq_ignore_ascii_case("debug")
            || profile_name.eq_ignore_ascii_case("release"))
}

/// Pure decision for whether Nyx should show the first-launch "Want to add Nyx to PATH?" prompt.
pub fn should_prompt(exe: &Path, dismissed: bool, already_on_path: bool) -> bool {
    !dismissed && !already_on_path && !is_cargo_build_exe(exe)
}

/// Machine-local marker recording that the user has already answered the PATH prompt.
///
/// Stored under `%LOCALAPPDATA%\Nyx` rather than `%APPDATA%\Nyx\config.toml` because `PATH` is
/// machine state, not roaming configuration — the same reason Explorer's context menu is not in
/// `config.toml`.
pub fn prompt_marker_path() -> PathBuf {
    crate::config::paths::data_dir().join("path-prompt-dismissed")
}

pub fn is_prompt_dismissed() -> bool {
    prompt_marker_path().exists()
}

pub fn mark_prompt_dismissed() {
    let path = prompt_marker_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, b"1\n");
}

/// Whether `dir` is currently listed in `HKCU\Environment\Path`.
pub fn is_installed(dir: &Path) -> bool {
    is_installed_at(ENV_KEY, dir)
}

/// Add `dir` to `HKCU\Environment\Path` if not already present, and notify Explorer.
pub fn add(dir: &Path) -> Result<bool, String> {
    let changed = add_at(ENV_KEY, dir)?;
    if changed {
        broadcast_environment_change();
    }
    Ok(changed)
}

/// Remove `dir` from `HKCU\Environment\Path` if present, and notify Explorer.
pub fn remove(dir: &Path) -> Result<bool, String> {
    let changed = remove_at(ENV_KEY, dir)?;
    if changed {
        broadcast_environment_change();
    }
    Ok(changed)
}

fn is_installed_at(subkey: &str, dir: &Path) -> bool {
    read_path(subkey)
        .map(|(value, _)| contains_dir(&value, dir))
        .unwrap_or(false)
}

fn add_at(subkey: &str, dir: &Path) -> Result<bool, String> {
    let (current, reg_type) = match read_path(subkey) {
        Some(pair) => pair,
        None => (String::new(), REG_EXPAND_SZ),
    };
    let Some(updated) = add_dir(&current, dir) else {
        return Ok(false);
    };
    write_path(subkey, &updated, reg_type)?;
    Ok(true)
}

fn remove_at(subkey: &str, dir: &Path) -> Result<bool, String> {
    let Some((current, reg_type)) = read_path(subkey) else {
        return Ok(false);
    };
    let Some(updated) = remove_dir(&current, dir) else {
        return Ok(false);
    };
    write_path(subkey, &updated, reg_type)?;
    Ok(true)
}

/// Normalize a single `PATH` entry for case-insensitive Windows directory comparison.
fn normalize_entry(entry: &str) -> String {
    let trimmed = entry.trim().trim_matches('"').trim();
    let trimmed = trimmed.trim_end_matches(['\\', '/']);
    trimmed.replace('/', "\\").to_lowercase()
}

pub fn contains_dir(path_env: &str, dir: &Path) -> bool {
    let needle = normalize_entry(&dir.to_string_lossy());
    if needle.is_empty() {
        return false;
    }
    path_env
        .split(';')
        .any(|entry| normalize_entry(entry) == needle)
}

pub fn add_dir(path_env: &str, dir: &Path) -> Option<String> {
    if contains_dir(path_env, dir) {
        return None;
    }
    let dir_str = dir.to_string_lossy();
    let dir_trimmed = dir_str.trim().trim_end_matches(['\\', '/']);
    if dir_trimmed.is_empty() {
        return None;
    }
    let existing = path_env.trim_end_matches(';');
    if existing.is_empty() {
        Some(dir_trimmed.to_string())
    } else {
        Some(format!("{existing};{dir_trimmed}"))
    }
}

pub fn remove_dir(path_env: &str, dir: &Path) -> Option<String> {
    if !contains_dir(path_env, dir) {
        return None;
    }
    let needle = normalize_entry(&dir.to_string_lossy());
    let kept: Vec<&str> = path_env
        .split(';')
        .filter(|entry| !entry.trim().is_empty() && normalize_entry(entry) != needle)
        .collect();
    Some(kept.join(";"))
}

fn read_path(subkey: &str) -> Option<(String, u32)> {
    let wide_subkey = wide(subkey);
    let wide_value = wide(PATH_VALUE);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut reg_type: u32 = 0;
    let mut size: u32 = 0;

    // SAFETY: a null buffer asks `RegGetValueW` for the required byte count and value type.
    // `RRF_NOEXPAND` prevents Windows from expanding `%USERPROFILE%` and similar placeholders.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide_subkey.as_ptr(),
            wide_value.as_ptr(),
            flags,
            &mut reg_type,
            ptr::null_mut(),
            &mut size,
        )
    };
    if status == ERROR_FILE_NOT_FOUND || status != ERROR_SUCCESS || size == 0 {
        return None;
    }

    let mut buffer = vec![0u16; size as usize / 2 + 1];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: `buffer` is `size` bytes long.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide_subkey.as_ptr(),
            wide_value.as_ptr(),
            flags,
            &mut reg_type,
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let preserved_type = if reg_type == REG_SZ {
        REG_SZ
    } else {
        REG_EXPAND_SZ
    };
    Some((String::from_utf16_lossy(&buffer[..len]), preserved_type))
}

fn write_path(subkey: &str, value: &str, reg_type: u32) -> Result<(), String> {
    let wide_subkey = wide(subkey);
    let wide_name = wide(PATH_VALUE);
    let wide_value = wide(value);
    let bytes = (wide_value.len() * 2) as u32;

    let mut key: HKEY = ptr::null_mut();
    // SAFETY: creates or opens the HKCU subkey with write access.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            wide_subkey.as_ptr(),
            0,
            ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            ptr::null(),
            &mut key,
            ptr::null_mut(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("could not open HKCU\\{subkey} (error {status})"));
    }

    // SAFETY: `wide_value` is NUL-terminated UTF-16 and `bytes` is its exact byte length.
    let write_status = unsafe {
        RegSetValueExW(
            key,
            wide_name.as_ptr(),
            0,
            reg_type,
            wide_value.as_ptr().cast(),
            bytes,
        )
    };
    // SAFETY: `key` was opened by `RegCreateKeyExW` above.
    unsafe { RegCloseKey(key) };

    if write_status != ERROR_SUCCESS {
        return Err(format!(
            "could not write HKCU\\{subkey}\\{PATH_VALUE} (error {write_status})"
        ));
    }
    Ok(())
}

fn broadcast_environment_change() {
    let env = wide("Environment");
    let mut result: usize = 0;
    // SAFETY: `env` is a NUL-terminated UTF-16 string that outlives the synchronous call, and
    // `SMTO_ABORTIFHUNG` with a short timeout prevents a hung top-level window from stalling Nyx.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            env.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            500,
            &mut result,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::RegDeleteTreeW;

    #[test]
    fn contains_dir_is_case_and_slash_insensitive() {
        let env = r"C:\Tools;C:\Users\you\AppData\Local\Programs\Nyx\;D:\Bin";
        assert!(contains_dir(
            env,
            Path::new(r"C:\Users\you\AppData\Local\Programs\Nyx")
        ));
        assert!(contains_dir(
            env,
            Path::new(r"c:\users\you\appdata\local\programs\nyx")
        ));
        assert!(contains_dir(
            env,
            Path::new("C:/Users/you/AppData/Local/Programs/Nyx/")
        ));
        assert!(!contains_dir(env, Path::new(r"C:\Users\you\Other")));
    }

    #[test]
    fn add_dir_appends_cleanly_and_deduplicates() {
        let dir = Path::new(r"C:\Users\you\AppData\Local\Programs\Nyx");
        assert_eq!(
            add_dir("", dir).as_deref(),
            Some(r"C:\Users\you\AppData\Local\Programs\Nyx")
        );
        assert_eq!(
            add_dir(r"%USERPROFILE%\.cargo\bin;", dir).as_deref(),
            Some(r"%USERPROFILE%\.cargo\bin;C:\Users\you\AppData\Local\Programs\Nyx")
        );
        assert_eq!(
            add_dir(r"C:\Tools;C:\Users\you\AppData\Local\Programs\Nyx", dir),
            None
        );
    }

    #[test]
    fn remove_dir_removes_only_matching_entries() {
        let dir = Path::new(r"C:\Users\you\AppData\Local\Programs\Nyx");
        assert_eq!(
            remove_dir(
                r"%USERPROFILE%\.cargo\bin;C:\Users\you\AppData\Local\Programs\Nyx\;D:\Bin",
                dir
            )
            .as_deref(),
            Some(r"%USERPROFILE%\.cargo\bin;D:\Bin")
        );
        assert_eq!(remove_dir(r"C:\Tools;D:\Bin", dir), None);
    }

    #[test]
    fn cargo_build_executables_do_not_trigger_the_first_launch_prompt() {
        assert!(is_cargo_build_exe(Path::new(
            r"C:\Users\you\Nyx\target\debug\Nyx.exe"
        )));
        assert!(is_cargo_build_exe(Path::new(
            r"C:\Users\you\Nyx\target\release\Nyx.exe"
        )));
        assert!(!is_cargo_build_exe(Path::new(
            r"C:\Users\you\AppData\Local\Programs\Nyx\Nyx.exe"
        )));

        let installed = Path::new(r"C:\Users\you\AppData\Local\Programs\Nyx\Nyx.exe");
        assert!(should_prompt(installed, false, false));
        assert!(!should_prompt(installed, true, false));
        assert!(!should_prompt(installed, false, true));
        assert!(!should_prompt(
            Path::new(r"C:\Users\you\Nyx\target\debug\Nyx.exe"),
            false,
            false
        ));
    }

    #[test]
    fn registry_round_trip_preserves_expand_sz_and_placeholders() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let subkey = format!(r"Software\NyxTests\UserPath-{}-{unique}", std::process::id());
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let wide_key = wide(&self.0);
                // SAFETY: deletes our disposable test subkey under HKCU.
                unsafe {
                    RegDeleteTreeW(HKEY_CURRENT_USER, wide_key.as_ptr());
                }
            }
        }
        let _cleanup = Cleanup(subkey.clone());

        let dir = Path::new(r"C:\Users\you\AppData\Local\Programs\Nyx");
        write_path(&subkey, r"%USERPROFILE%\.cargo\bin", REG_EXPAND_SZ)
            .expect("HKCU test subkey is writable");
        assert!(!is_installed_at(&subkey, dir));

        assert_eq!(add_at(&subkey, dir), Ok(true));
        assert!(is_installed_at(&subkey, dir));
        // Second add is a no-op.
        assert_eq!(add_at(&subkey, dir), Ok(false));

        let (stored, reg_type) = read_path(&subkey).expect("written Path value is readable");
        assert_eq!(reg_type, REG_EXPAND_SZ);
        assert!(
            stored.contains("%USERPROFILE%"),
            "RRF_NOEXPAND must preserve environment placeholders, got: {stored}"
        );

        assert_eq!(remove_at(&subkey, dir), Ok(true));
        assert!(!is_installed_at(&subkey, dir));
        assert_eq!(remove_at(&subkey, dir), Ok(false));
    }
}
