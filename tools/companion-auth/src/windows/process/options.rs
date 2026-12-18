use super::{Arguments, invalid};
use alloc::{string::String, vec::Vec};
use windows::core::{Error, Result};
use windows_sys::Win32::{System::Environment::GetCommandLineW, UI::Shell::CommandLineToArgvW};

pub(in super::super) struct Options {
    pub app: crate::App,
    pub check: bool,
    pub interactive: bool,
    pub notification: Option<crate::notification::NotifyAsk>,
    pub files_workiq: bool,
}

pub(in super::super) fn options() -> Result<Options> {
    let mut count = 0;
    // SAFETY: OS-owned terminated command line and a writable argument count.
    let raw = unsafe { CommandLineToArgvW(GetCommandLineW(), &raw mut count) };
    if raw.is_null() {
        return Err(Error::from_thread());
    }
    let _arguments = Arguments(raw);
    if !(3..=4).contains(&count) {
        return Err(invalid());
    }
    let mut args = Vec::new();
    for index in 1..count {
        // SAFETY: The argument table has count initialized terminated strings.
        let value = unsafe { *raw.add(usize::try_from(index).map_err(|_| invalid())?) };
        let mut length = 0;
        // SAFETY: OS-created arguments are terminated; cap accepted argument length.
        while length < 64 && unsafe { *value.add(length) } != 0 {
            length += 1;
        }
        if length == 64 {
            return Err(invalid());
        }
        // SAFETY: The preceding loop established this readable argument range.
        args.push(
            String::from_utf16(unsafe { core::slice::from_raw_parts(value, length) })
                .map_err(|_| invalid())?,
        );
    }
    parse(&args)
}

fn parse(args: &[String]) -> Result<Options> {
    if !(2..=3).contains(&args.len()) {
        return Err(invalid());
    }
    if args[0] == "--notify-ask" {
        if args.len() != 2 {
            return Err(invalid());
        }
        return Ok(Options {
            app: crate::App::Calendar,
            check: true,
            interactive: false,
            notification: Some(
                crate::notification::NotifyAsk::parse(&args[1]).ok_or_else(invalid)?,
            ),
            files_workiq: false,
        });
    }
    if args[0] == "--files-workiq-token" {
        if args.len() != 2 || args[1] != "files" {
            return Err(invalid());
        }
        return Ok(Options {
            app: crate::App::Files,
            check: true,
            interactive: false,
            notification: None,
            files_workiq: true,
        });
    }
    let check = match args[0].as_str() {
        "--check" => true,
        "--desktop" => false,
        _ => return Err(invalid()),
    };
    let app = crate::App::parse(&args[1]).ok_or_else(invalid)?;
    let interactive = if args.len() == 3 {
        if args[2] != "--interactive" {
            return Err(invalid());
        }
        true
    } else {
        false
    };
    Ok(Options {
        app,
        check,
        interactive,
        notification: None,
        files_workiq: false,
    })
}

#[cfg(test)]
mod tests {
    use super::parse;
    use alloc::{string::String, vec, vec::Vec};

    fn args(input: &[&str]) -> Vec<String> {
        input.iter().map(|value| (*value).into()).collect()
    }

    #[test]
    fn secondary_mode_is_files_only_and_never_interactive() {
        let options = parse(&args(&["--files-workiq-token", "files"])).unwrap();
        assert!(options.files_workiq && options.check);
        assert!(!options.interactive && options.notification.is_none());
        assert_eq!(options.app, crate::App::Files);
        for input in [
            vec!["--files-workiq-token", "calendar"],
            vec!["--files-workiq-token", "files", "--interactive"],
            vec!["--files-workiq-token"],
        ] {
            assert!(parse(&args(&input)).is_err());
        }
        assert!(!parse(&args(&["--desktop", "files"])).unwrap().files_workiq);
        assert!(
            parse(&args(&["--check", "files", "--interactive"]))
                .unwrap()
                .interactive
        );
    }
}
