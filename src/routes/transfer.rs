//! Public, versioned interchange for routing policy. The only possible
//! input to the writer is a Rules object, never the profile or preference store.
use super::*;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

const FORMAT: &str = "panel-rules";
const LIMIT: usize = 512 * 1024;
const INVALID: &str = "Не удалось прочитать правила Panel";
const WRITE: &str = "Не удалось сохранить файл правил";
const LARGE: &str = "Файл правил превышает 512 КБ";
const HOME: &str = "%USERPROFILE%\\";

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}
fn safe_path(s: &str) -> bool {
    local_exe(s)
        && s.len() <= 32768
        && !s[2..].contains([':', '/', '*', '?', '"', '<', '>', '|'])
        && !s.split('\\').any(|p| matches!(p, "." | ".."))
}

// Use the recipient's profile directory for apps installed under the home
// folder. Do not expand any other environment variables or access an EXE.
fn key(s: &str, export: bool) -> R<String> {
    if cfg!(feature = "arch-desktop") && local_exe(s) {
        if s.starts_with("/home/") || s.split('/').any(|p| p == ".." || p == ".") {
            return Err("Удалите личные пути Linux из передаваемых правил");
        }
        return Ok(s.to_owned());
    }
    if export && local_exe(s) {
        if !safe_path(s) {
            return Err(INVALID);
        }
        if let Some(home) = home() {
            let prefix = format!("{}\\", home.display());
            if s.get(..prefix.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(&prefix))
            {
                return Ok(format!("{HOME}{}", &s[prefix.len()..]));
            }
        }
        let mut parts = s.split('\\');
        parts.next();
        if parts
            .next()
            .is_some_and(|p| p.eq_ignore_ascii_case("Users"))
        {
            return Err("Путь к EXE содержит имя другого пользователя");
        }
    }
    if !export && s.starts_with(HOME) {
        let suffix = &s[HOME.len()..];
        if suffix.is_empty() || suffix.starts_with(['\\', '/']) || suffix.contains(':') {
            return Err(INVALID);
        }
        let full = home()
            .ok_or(INVALID)?
            .join(suffix)
            .to_string_lossy()
            .to_string();
        return safe_path(&full).then_some(full).ok_or(INVALID);
    }
    if local_exe(s) && !safe_path(s) {
        return Err(INVALID);
    }
    Ok(s.to_owned())
}
fn translate(v: &mut Value, export: bool) -> R<()> {
    for name in ["custom", "selected"] {
        let values = v[name].as_array_mut().ok_or(INVALID)?;
        let extra = if name == "selected" { CATALOG.len() } else { 0 };
        if values.len() > 256 + extra {
            return Err(INVALID);
        }
        for value in values.iter_mut() {
            *value = Value::String(key(value.as_str().ok_or(INVALID)?, export)?);
        }
        if name == "selected" {
            values.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        }
    }
    Ok(())
}
fn encode(rules: &Rules) -> R<Vec<u8>> {
    let mut routes = rules.json();
    translate(&mut routes, true)?;
    let mut bytes =
        serde_json::to_vec_pretty(&json!({"format":FORMAT,"version":1,"routes":routes}))
            .map_err(|_| WRITE)?;
    bytes.push(b'\n');
    if bytes.len() > LIMIT {
        return Err(LARGE);
    }
    if decode(&bytes)? != *rules {
        return Err(INVALID);
    }
    Ok(bytes)
}
fn decode(bytes: &[u8]) -> R<Rules> {
    if bytes.len() > LIMIT {
        return Err(LARGE);
    }
    let mut file: Value =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
            .map_err(|_| INVALID)?;
    if file["format"] != FORMAT || file.as_object().is_none_or(|o| o.len() != 3) {
        return Err(INVALID);
    }
    if file["version"] != 1 {
        return Err("Версия файла не поддерживается");
    }
    let mut routes = file["routes"].take();
    translate(&mut routes, false)?;
    let rules = Rules::from_json(&routes);
    // Reject unknown IDs, duplicate rules, missing fields, invalid modes and
    // extra settings rather than silently dropping a VPN exception.
    if cfg!(feature = "arch-desktop") && rules.zap.enabled {
        return Err("Перед экспортом в Windows отключите «Запрет»");
    }
    if rules.json() != routes {
        return Err(INVALID);
    }
    Ok(rules)
}
pub fn read(path: &Path) -> R<Rules> {
    let file = File::open(path).map_err(|_| INVALID)?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(INVALID);
    }
    let mut bytes = Vec::new();
    file.take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    decode(&bytes)
}
pub fn write(path: &Path, rules: &Rules) -> R<()> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("panel"))
    {
        return Err("Выберите расширение .panel");
    }
    let bytes = encode(rules)?;
    let mut token = [0; 16];
    getrandom::getrandom(&mut token).map_err(|_| WRITE)?;
    let temp = path.with_file_name(format!(".panel-{:x}.tmp", u128::from_le_bytes(token)));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)
        .map_err(|_| WRITE)?;
    let saved = file.write_all(&bytes).and_then(|_| file.sync_all()).is_ok();
    drop(file);
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    if saved
        && unsafe {
            MoveFileExW(
                wide(&temp).as_ptr(),
                wide(path).as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } != 0
    {
        return Ok(());
    }
    let _ = std::fs::remove_file(temp);
    Err(WRITE)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_roundtrip_preserves_every_rule_and_no_other_preferences() {
        let mut rules = Rules::default();
        for index in 0..PRESETS.len() {
            rules.preset(index);
            rules.zap.enabled = index % 2 == 0;
            rules.zap.selected = [true, false, false, true];
            rules.add("site.example").unwrap();
            let bytes = encode(&rules).unwrap();
            assert_eq!(decode(&bytes).unwrap(), rules);
            let f: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(f["routes"], rules.json());
            assert_eq!(f.as_object().unwrap().len(), 3);
        }
        let p = crate::profiles::dir().join("Мои правила.panel");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        write(&p, &rules).unwrap();
        assert_eq!(read(&p).unwrap(), rules);
        write(&p, &Rules::default()).unwrap();
        assert_eq!(read(&p).unwrap(), Rules::default());
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn reject_other_files_and_lossy_or_unsafe_rules() {
        let base = encode(&Rules::default()).unwrap();
        for (ptr, value) in [
            ("/format", json!("some-file")),
            ("/version", json!(99)),
            ("/routes/only", json!(true)),
            ("/routes/selected", json!(["unknown"])),
            ("/routes/custom", json!(["https://example.com/secret"])),
            ("/routes/zapret/discord", json!(1)),
        ] {
            let mut f: Value = serde_json::from_slice(&base).unwrap();
            *f.pointer_mut(ptr).unwrap() = value;
            assert!(decode(&serde_json::to_vec(&f).unwrap()).is_err());
        }
        let mut f: Value = serde_json::from_slice(&base).unwrap();
        f["routes"]["profiles"] = json!([]);
        assert!(decode(&serde_json::to_vec(&f).unwrap()).is_err());
        assert!(decode(&vec![0; LIMIT + 1]).is_err());
        assert!(decode(b"{}").is_err());
        assert!(key(r"%USERPROFILE%\..\app.exe", false).is_err());
        assert!(key(r"%USERPROFILE%\D:\app.exe", false).is_err());
    }
    #[test]
    fn user_directory_is_portable() {
        let path = home()
            .unwrap()
            .join(r"Apps\test.exe")
            .to_string_lossy()
            .to_string();
        let mut r = Rules::default();
        r.custom.push(path.clone());
        r.selected.insert(path.clone());
        let bytes = encode(&r).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("%USERPROFILE%"));
        assert!(!text.contains(&home().unwrap().to_string_lossy().replace('\\', "\\\\")));
        assert_eq!(decode(&bytes).unwrap(), r);
    }
}
