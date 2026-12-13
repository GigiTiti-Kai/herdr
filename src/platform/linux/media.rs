use base64::Engine;
use std::{
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
};

// Only fixed code crosses the command boundary; the filename travels as base64 on stdin.
const POWERSHELL_FALLBACK: &str = "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe";
const OPEN_MEDIA: &str = r#"$ErrorActionPreference='Stop'
try {
    $p=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String([Console]::In.ReadToEnd()))
    $f=Get-Item -LiteralPath $p -Force
    if ($f -isnot [IO.FileInfo]) { throw 'not a regular file' }
    if ($p -match '^[A-Za-z]:\\') {
        if ([IO.DriveInfo]::new([IO.Path]::GetPathRoot($p)).DriveType -ne [IO.DriveType]::Fixed) { throw 'not a local fixed drive' }
        for ($a=$f; $null -ne $a; $a=$(if ($a -is [IO.FileInfo]) { $a.Directory } else { $a.Parent })) {
            if ($a.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'reparse point' }
        }
    }
    $s=New-Object Diagnostics.ProcessStartInfo
    $s.FileName=$p
    $s.UseShellExecute=$true
    [Diagnostics.Process]::Start($s) | Out-Null
} catch { exit 1 }"#;

pub(crate) fn local_media_supported() -> bool {
    super::running_inside_wsl()
}

pub(crate) fn open_local_media(target: &str) -> io::Result<Option<Child>> {
    if !local_media_supported() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "local media opening requires WSL",
        ));
    }
    open_with_commands(target, |program| Command::new(program)).map(Some)
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "not a local regular image or video file",
    )
}

fn checked_path(target: &str) -> io::Result<PathBuf> {
    let path = crate::local_media::path(target)
        .ok_or_else(invalid)?
        .canonicalize()?;
    crate::local_media::path(path.to_str().ok_or_else(invalid)?).ok_or_else(invalid)?;
    let metadata = path.metadata()?;
    if !metadata.is_file() {
        return Err(invalid());
    }
    Ok(path)
}

fn open_with_commands(target: &str, mut command: impl FnMut(&str) -> Command) -> io::Result<Child> {
    let path = checked_path(target)?;
    let converted = command("wslpath")
        .arg("-w")
        .arg(&path)
        .stdin(Stdio::null())
        .output()?;
    if !converted.status.success() {
        return Err(io::Error::other(
            "wslpath failed to convert local media path",
        ));
    }
    let windows_path = std::str::from_utf8(&converted.stdout)
        .map_err(|_| invalid())?
        .trim_end_matches(['\r', '\n']);
    let drive_path = windows_path.as_bytes().get(1..3) == Some(b":\\")
        && windows_path.as_bytes()[0].is_ascii_alphabetic();
    if !(drive_path
        || windows_path.starts_with("\\\\wsl.localhost\\")
        || windows_path.starts_with("\\\\wsl$\\"))
        || windows_path.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    // Recheck after conversion, before handing the canonical filename to Windows.
    if checked_path(target)? != path
        || (!drive_path && path.metadata()?.permissions().mode() & 0o111 != 0)
    {
        return Err(invalid());
    }
    let mut spawn = |program| {
        command(program)
            .args(["-NoProfile", "-NonInteractive", "-Command", OPEN_MEDIA])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    let mut child = match spawn("powershell.exe") {
        Err(error) if error.kind() == io::ErrorKind::NotFound => spawn(POWERSHELL_FALLBACK)?,
        result => result?,
    };
    let result = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("missing media launcher stdin"))?
        .write_all(
            base64::engine::general_purpose::STANDARD
                .encode(windows_path.as_bytes())
                .as_bytes(),
        );
    if let Err(error) = result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn test_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "herdr-media-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn local_media_checks_regular_file_and_resolved_extension() {
        let dir = test_dir();
        let image = dir.join("画像 space.png");
        std::fs::write(&image, b"fixture").unwrap();
        assert_eq!(
            checked_path(image.to_str().unwrap()).unwrap(),
            image.canonicalize().unwrap()
        );
        let alias = dir.join("alias.mp4");
        symlink(&image, &alias).unwrap();
        assert_eq!(
            checked_path(alias.to_str().unwrap()).unwrap(),
            image.canonicalize().unwrap()
        );
        let executable = dir.join("program.exe");
        std::fs::write(&executable, b"fixture").unwrap();
        let disguised = dir.join("disguised.png");
        symlink(&executable, &disguised).unwrap();
        assert!(checked_path(disguised.to_str().unwrap()).is_err());
        std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(open_with_commands(alias.to_str().unwrap(), |program| {
            assert_eq!(program, "wslpath");
            let mut command = Command::new("python3");
            command.args(["-c", "print(r'\\\\wsl.localhost\\Ubuntu\\home\\image.png')"]);
            command
        })
        .is_err());
        assert!(checked_path(dir.join("missing.png").to_str().unwrap()).is_err());
        let directory = dir.join("directory.png");
        std::fs::create_dir(&directory).unwrap();
        assert!(checked_path(directory.to_str().unwrap()).is_err());
    }

    #[test]
    fn local_media_launcher_falls_back_only_on_not_found_and_accepts_drvfs_modes() {
        let dir = test_dir();
        let image = dir.join("image.jpg");
        std::fs::write(&image, b"fixture").unwrap();
        std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o555)).unwrap();
        let mut programs = Vec::new();
        let mut child = open_with_commands(image.to_str().unwrap(), |program| {
            programs.push(program.to_owned());
            if program == "powershell.exe" { return Command::new(dir.join("missing")); }
            let mut command = Command::new("python3");
            if program == "wslpath" {
                command.args(["-c", "print(r'C:\\media\\image.jpg')"]);
            } else {
                assert_eq!(program, POWERSHELL_FALLBACK);
                command.args(["-c", "import sys,base64; assert base64.b64decode(sys.stdin.read()).decode()==r'C:\\media\\image.jpg'"]);
            }
            command
        }).unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(programs, ["wslpath", "powershell.exe", POWERSHELL_FALLBACK]);
        let error = open_with_commands(image.to_str().unwrap(), |program| {
            if program == "wslpath" {
                let mut command = Command::new("python3");
                command.args(["-c", "print(r'C:\\media\\image.jpg')"]);
                command
            } else {
                assert_eq!(
                    program, "powershell.exe",
                    "permission failures must not fall back"
                );
                Command::new(&dir)
            }
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn local_media_launcher_keeps_filename_out_of_shell_code() {
        let dir = test_dir();
        let image = dir.join("画像 '$(); & space.png");
        std::fs::write(&image, b"fixture").unwrap();
        let captured = dir.join("stdin");
        let windows_path = "\\\\wsl.localhost\\Ubuntu\\home\\画像 '$(); & space.png";
        let mut programs = Vec::new();
        let mut child = open_with_commands(image.to_str().unwrap(), |program| {
            programs.push(program.to_owned());
            let mut command = Command::new("python3");
            if program == "wslpath" {
                command.args(["-c", "import os; print(os.environ['CONVERTED'])"])
                    .env("CONVERTED", windows_path);
            } else {
                command.args(["-c", "import os,sys; assert sys.argv[1:]==['-NoProfile','-NonInteractive','-Command',os.environ['SCRIPT']]; open(os.environ['CAPTURE'],'w').write(sys.stdin.read())"])
                    .env("SCRIPT", OPEN_MEDIA).env("CAPTURE", &captured);
            }
            command
        }).unwrap();
        assert!(child.wait().unwrap().success());
        assert_eq!(programs, ["wslpath", "powershell.exe"]);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(std::fs::read(captured).unwrap())
            .unwrap();
        assert_eq!(String::from_utf8(bytes).unwrap(), windows_path);
        for output in [
            "\\\\evil\\share\\a.png",
            "https://host/a.png",
            "\\\\?\\C:\\a.png",
        ] {
            assert!(open_with_commands(image.to_str().unwrap(), |program| {
                assert_eq!(
                    program, "wslpath",
                    "unsafe conversion must never reach launcher"
                );
                let mut command = Command::new("python3");
                command
                    .args(["-c", "import os; print(os.environ['CONVERTED'])"])
                    .env("CONVERTED", output);
                command
            })
            .is_err());
        }
    }
}
