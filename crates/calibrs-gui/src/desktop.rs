//! Registers calibrs with the Linux desktop, so GNOME (and other Wayland
//! compositors, which ignore the icon a window sets) show its logo: they look the
//! icon up in the `.desktop` file named after the window's application id.
//!
//! The entry and the icons are written to `$XDG_DATA_HOME` (`~/.local/share`)
//! at startup, like the macOS Dock icon in `dock.rs`, because the release is a
//! plain binary with nothing installing them.

/// Application id of the window, and base name of the `.desktop` file and icons.
pub const APP_ID: &str = "io.github.madeindjs.calibrs";

#[cfg(target_os = "linux")]
pub fn register() {
    if let Err(e) = linux::register() {
        tracing::warn!("cannot register the desktop entry: {e}");
    }
}

#[cfg(not(target_os = "linux"))]
pub fn register() {}

#[cfg(any(target_os = "linux", test))]
mod linux {
    use super::APP_ID;
    use std::io;
    use std::path::{Path, PathBuf};

    const PNG: &[u8] = include_bytes!("../../../assets/logo.png");
    const SVG: &[u8] = include_bytes!("../../../assets/logo.svg");

    #[cfg(target_os = "linux")]
    pub fn register() -> io::Result<()> {
        let Some(data) = data_dir() else {
            return Ok(());
        };
        // Installed by a package (or a Flatpak): leave it alone.
        let system = std::env::var_os("XDG_DATA_DIRS")
            .map(|d| std::env::split_paths(&d).collect::<Vec<_>>())
            .unwrap_or_else(|| vec!["/usr/local/share".into(), "/usr/share".into()]);
        let file = format!("applications/{APP_ID}.desktop");
        if std::env::var_os("FLATPAK_ID").is_some()
            || system.iter().any(|d| d.join(&file).is_file())
        {
            return Ok(());
        }
        install(&data, &std::env::current_exe()?)
    }

    #[cfg(target_os = "linux")]
    fn data_dir() -> Option<PathBuf> {
        match std::env::var_os("XDG_DATA_HOME") {
            Some(d) if !d.is_empty() => Some(d.into()),
            _ => Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")),
        }
    }

    /// Write the icons and the desktop entry under `data`. The entry keeps the
    /// binary it was written for until that binary is gone, so `cargo run` in a
    /// checkout does not take over an installed copy.
    pub fn install(data: &Path, exe: &Path) -> io::Result<()> {
        write_if_changed(
            &data.join(format!("icons/hicolor/256x256/apps/{APP_ID}.png")),
            PNG,
        )?;
        write_if_changed(
            &data.join(format!("icons/hicolor/scalable/apps/{APP_ID}.svg")),
            SVG,
        )?;
        let path = data.join(format!("applications/{APP_ID}.desktop"));
        let current = std::fs::read_to_string(&path).ok();
        let target = current
            .as_deref()
            .and_then(try_exec)
            .filter(|t| t.is_file())
            .unwrap_or_else(|| exe.to_owned());
        write_if_changed(&path, entry(&target).as_bytes())
    }

    fn write_if_changed(path: &Path, content: &[u8]) -> io::Result<()> {
        if std::fs::read(path).is_ok_and(|c| c == content) {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, content)?;
        std::fs::rename(&tmp, path)
    }

    fn entry(exe: &Path) -> String {
        let exe = exe.to_string_lossy();
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=calibrs\n\
             GenericName=Ebook Library\n\
             Comment=Manage your ebook, comic and manga libraries\n\
             Exec={}\n\
             TryExec={}\n\
             Icon={APP_ID}\n\
             StartupWMClass={APP_ID}\n\
             Terminal=false\n\
             Categories=Office;Viewer;\n\
             Keywords=ebook;epub;comic;manga;cbz;cbr;pdf;kobo;\n",
            escape_string(&exec_arg(&exe)),
            escape_string(&exe),
        )
    }

    /// Quote a path for the `Exec` key when it holds reserved characters.
    fn exec_arg(arg: &str) -> String {
        const RESERVED: &str = " \t\n\"'\\><~|&;$*?#()`%";
        if !arg.chars().any(|c| RESERVED.contains(c)) {
            return arg.to_owned();
        }
        let mut out = String::from("\"");
        for c in arg.chars() {
            match c {
                '"' | '`' | '$' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                '%' => out.push_str("%%"),
                _ => out.push(c),
            }
        }
        out.push('"');
        out
    }

    /// Escape a value of type string in a desktop entry.
    fn escape_string(s: &str) -> String {
        s.replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\t', "\\t")
            .replace('\r', "\\r")
    }

    /// The binary an existing entry was written for.
    fn try_exec(entry: &str) -> Option<PathBuf> {
        let value = entry.lines().find_map(|l| l.strip_prefix("TryExec="))?;
        let mut out = String::new();
        let mut chars = value.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('s') => out.push(' '),
                Some(o) => out.push(o),
                None => {}
            }
        }
        Some(out.into())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn quotes_reserved_characters_in_exec() {
            assert_eq!(exec_arg("/opt/calibrs/calibrs"), "/opt/calibrs/calibrs");
            assert_eq!(exec_arg("/home/a b/$x/100%"), "\"/home/a b/\\$x/100%%\"");
            let line = entry(Path::new("/home/a b/c\\d"));
            assert!(line.contains("Exec=\"/home/a b/c\\\\\\\\d\"\n"), "{line}");
            assert_eq!(try_exec(&line), Some(PathBuf::from("/home/a b/c\\d")));
        }

        #[test]
        fn installs_icons_and_keeps_an_existing_binary() {
            let dir = tempfile::tempdir().unwrap();
            let data = dir.path().join("share");
            let first = dir.path().join("first");
            std::fs::write(&first, "").unwrap();
            install(&data, &first).unwrap();

            let desktop = data.join(format!("applications/{APP_ID}.desktop"));
            let read = || std::fs::read_to_string(&desktop).unwrap();
            assert_eq!(try_exec(&read()), Some(first.clone()));
            assert!(read().contains(&format!("Icon={APP_ID}\n")));
            let png = data.join(format!("icons/hicolor/256x256/apps/{APP_ID}.png"));
            assert_eq!(std::fs::read(png).unwrap(), PNG);

            // Another binary does not take over while the first one exists...
            let second = dir.path().join("second");
            install(&data, &second).unwrap();
            assert_eq!(try_exec(&read()), Some(first.clone()));
            // ...but replaces it once it is gone.
            std::fs::remove_file(&first).unwrap();
            install(&data, &second).unwrap();
            assert_eq!(try_exec(&read()), Some(second));
        }
    }
}
