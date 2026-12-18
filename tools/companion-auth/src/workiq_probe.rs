use std::io::{Read, Write};

fn question(reader: impl Read) -> std::io::Result<String> {
    let mut text = String::new();
    reader.take(4099).read_to_string(&mut text)?;
    let text = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(&text);
    if text.trim().is_empty() || text.len() > 4096 || text.contains('\0') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Expected a nonempty UTF-8 input of at most 4096 bytes",
        ));
    }
    Ok(text.to_owned())
}

fn main() -> std::process::ExitCode {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let manager = arguments.len() == 1 && arguments[0] == "--ask-manager";
    let query = arguments.len() == 1 && arguments[0] == "--query";
    let validate = arguments.len() == 1 && arguments[0] == "--validate-file-url";
    if !arguments.is_empty() && !manager && !query && !validate {
        eprintln!(
            "Usage: workiq_probe [--ask-manager | --query | --validate-file-url]\n\
             --query reads one authorized question from stdin; --validate-file-url never authenticates."
        );
        return std::process::ExitCode::FAILURE;
    }
    let input = if query || validate {
        match question(std::io::stdin().lock()) {
            Ok(text) => Some(text),
            Err(error) => {
                eprintln!("{error}");
                return std::process::ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    if validate {
        let Some(url) = input
            .as_deref()
            .and_then(|text| companion::url::AllowedUrl::new(text).ok())
            .filter(companion::url::AllowedUrl::is_sharepoint)
        else {
            eprintln!("Not an allowed SharePoint file URL");
            return std::process::ExitCode::from(2);
        };
        return if std::io::stdout()
            .lock()
            .write_all(url.as_str().as_bytes())
            .is_ok()
        {
            std::process::ExitCode::SUCCESS
        } else {
            std::process::ExitCode::FAILURE
        };
    }
    #[cfg(windows)]
    let result = if manager || query {
        let answer = if let Some(question) = input {
            companion_auth::windows::query_workiq(&question)
        } else {
            companion_auth::windows::ask_workiq_manager()
        };
        match answer {
            Ok(body) => {
                return if std::io::stdout().lock().write_all(body.as_bytes()).is_ok() {
                    std::process::ExitCode::SUCCESS
                } else {
                    std::process::ExitCode::FAILURE
                };
            }

            Err(error) => Err(error),
        }
    } else {
        companion_auth::windows::check_workiq()
    };
    #[cfg(windows)]
    match result {
        Ok(()) => {
            println!(
                "Work IQ native authentication succeeded; identity verified. No question sent."
            );
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprint!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("Work IQ native authentication requires Windows WAM.");
        std::process::ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn question_is_bounded_and_preserves_the_request() {
        assert_eq!(
            super::question("Question?\r\n".as_bytes()).unwrap(),
            "Question?"
        );
        assert!(super::question(" ".as_bytes()).is_err());
        assert!(super::question("a\0b".as_bytes()).is_err());
        assert!(super::question(&[0xff][..]).is_err());
        assert!(super::question("\u{e9}".repeat(2049).as_bytes()).is_err());
        assert_eq!(
            super::question("a".repeat(4096).as_bytes()).unwrap().len(),
            4096
        );
        assert!(super::question(format!("{}\nextra", "a".repeat(4096)).as_bytes()).is_err());
        assert!(super::question(format!("{}\n\nextra", "a".repeat(4096)).as_bytes()).is_err());
        assert_eq!(
            super::question(format!("{}\r\n", "a".repeat(4096)).as_bytes())
                .unwrap()
                .len(),
            4096
        );
    }
}
