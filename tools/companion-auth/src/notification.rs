#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NotifyAsk {
    Success,
    Failure,
    Clear,
    Test,
}

impl NotifyAsk {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "success" => Some(Self::Success),
            "failure" => Some(Self::Failure),
            "clear" => Some(Self::Clear),
            "test" => Some(Self::Test),
            _ => None,
        }
    }
}

#[cfg(any(feature = "workiq-probe", test))]
pub(crate) mod registration {
    use alloc::string::String;

    pub(crate) const OWNER: &str = "OpenCompanion Ask notifications v1";
    pub(crate) const URI: &str = "opencompanion-ask:show";

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum ShortcutAction {
        Keep,
        Create,
        Relocate,
    }

    pub(crate) fn shortcut_action(previous: Option<&str>, target: &str) -> ShortcutAction {
        match previous {
            None => ShortcutAction::Create,
            Some(previous) if previous.eq_ignore_ascii_case(target) => ShortcutAction::Keep,
            Some(_) => ShortcutAction::Relocate,
        }
    }

    pub(crate) fn publish_registration<T, E>(
        create_staging: impl FnOnce() -> Result<T, E>,
        initialize: impl FnOnce(&T) -> Result<(), E>,
        publish: impl FnOnce(&T) -> Result<(), E>,
    ) -> Result<T, E> {
        let staging = create_staging()?;
        initialize(&staging)?;
        publish(&staging)?;
        Ok(staging)
    }

    pub(crate) fn valid_target(path: &str) -> bool {
        let bytes = path.as_bytes();
        bytes.len() < 32_000
            && bytes.len() > 11
            && bytes[0].is_ascii_alphabetic()
            && bytes[1..3] == *b":\\"
            && !path[3..].contains(':')
            && !path
                .chars()
                .any(|c| c < ' ' || matches!(c, '"' | '%' | '/' | '*' | '?' | '<' | '>' | '|'))
            && path
                .rsplit('\\')
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("ask.exe"))
            && !path.split('\\').any(|part| matches!(part, "." | ".."))
    }

    pub(crate) fn command(path: &str) -> Option<String> {
        if !valid_target(path) {
            return None;
        }
        let mut value = String::from("\"");
        value.push_str(path);
        value.push_str("\" \"");
        value.push_str(URI);
        value.push('"');
        Some(value)
    }

    pub(crate) fn owned_command(owner: &str, value: &str) -> bool {
        owner == OWNER
            && value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .and_then(|value| value.strip_suffix(URI))
                .and_then(|value| value.strip_suffix("\" \""))
                .is_some_and(valid_target)
    }

    pub(crate) fn xml(command: super::NotifyAsk) -> Option<&'static str> {
        match command {
            super::NotifyAsk::Success => Some(
                "<toast activationType=\"protocol\" launch=\"opencompanion-ask:show\"><visual><binding template=\"ToastGeneric\"><text>Ask</text><text>Your answer is ready. Open Ask to view it.</text></binding></visual></toast>",
            ),
            super::NotifyAsk::Failure => Some(
                "<toast activationType=\"protocol\" launch=\"opencompanion-ask:show\"><visual><binding template=\"ToastGeneric\"><text>Ask</text><text>Ask could not show an answer. Open Ask for details.</text></binding></visual></toast>",
            ),
            super::NotifyAsk::Test => Some(
                "<toast activationType=\"protocol\" launch=\"opencompanion-ask:show\"><visual><binding template=\"ToastGeneric\"><text>Ask</text><text>Local notification test. No Work IQ question was sent.</text></binding></visual></toast>",
            ),
            super::NotifyAsk::Clear => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NotifyAsk, registration::*};
    use core::cell::{Cell, RefCell};

    #[test]
    fn validated_shortcut_is_idempotent_but_owned_relocation_is_rebuilt() {
        let old = "C:\\Old Build\\ask.exe";
        assert_eq!(shortcut_action(None, old), ShortcutAction::Create);
        assert_eq!(shortcut_action(Some(old), old), ShortcutAction::Keep);
        assert_eq!(
            shortcut_action(Some(old), "c:\\old build\\ASK.EXE"),
            ShortcutAction::Keep
        );
        assert_eq!(
            shortcut_action(Some(old), "D:\\New Build\\ask.exe"),
            ShortcutAction::Relocate
        );
    }

    #[test]
    fn interrupted_registration_never_claims_an_unowned_canonical_key() {
        for interrupted_before_owner in [true, false] {
            let canonical = Cell::new(None);
            let abandoned = RefCell::new(alloc::vec::Vec::new());
            let interrupted = publish_registration(
                || {
                    abandoned.borrow_mut().push(None);
                    Ok::<_, ()>(0)
                },
                |index| {
                    if !interrupted_before_owner {
                        abandoned.borrow_mut()[*index] = Some(OWNER);
                    }
                    Err(())
                },
                |_| {
                    canonical.set(Some(OWNER));
                    Ok(())
                },
            );
            assert!(interrupted.is_err());
            assert_eq!(canonical.get(), None);
            let retry = publish_registration(
                || {
                    abandoned.borrow_mut().push(None);
                    Ok::<_, ()>(1)
                },
                |index| {
                    abandoned.borrow_mut()[*index] = Some(OWNER);
                    Ok(())
                },
                |index| {
                    if canonical.get().is_some() {
                        return Err(());
                    }
                    canonical.set(abandoned.borrow()[*index]);
                    Ok(())
                },
            );
            assert_eq!(retry, Ok(1));
            assert_eq!(canonical.get(), Some(OWNER));
            assert_eq!(
                abandoned.borrow()[0],
                (!interrupted_before_owner).then_some(OWNER)
            );
        }
    }

    #[test]
    fn publication_collision_keeps_foreign_registration() {
        let canonical = Cell::new("ForeignOwner");
        let result = publish_registration(
            || Ok::<_, ()>(OWNER),
            |_| Ok(()),
            |_| {
                if !canonical.get().is_empty() {
                    return Err(());
                }
                canonical.set(OWNER);
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(canonical.get(), "ForeignOwner");
    }

    #[test]
    fn notification_commands_are_exact() {
        assert_eq!(NotifyAsk::parse("success"), Some(NotifyAsk::Success));
        assert_eq!(NotifyAsk::parse("failure"), Some(NotifyAsk::Failure));
        assert_eq!(NotifyAsk::parse("clear"), Some(NotifyAsk::Clear));
        assert_eq!(NotifyAsk::parse("test"), Some(NotifyAsk::Test));
        for invalid in ["", "Success", "success clear", "--interactive", "show"] {
            assert_eq!(NotifyAsk::parse(invalid), None);
        }
    }

    #[test]
    fn registration_quotes_paths_and_accepts_owned_relocation() {
        let old = command("C:\\Old Build\\ask.exe").unwrap();
        let new = command("D:\\New & Build\\ask.exe").unwrap();
        assert!(owned_command(OWNER, &old));
        assert!(owned_command(OWNER, &new));
        assert_eq!(
            new,
            "\"D:\\New & Build\\ask.exe\" \"opencompanion-ask:show\""
        );
        assert!(!owned_command("ForeignOwner", &old));
        assert!(!owned_command(OWNER, "\"C:\\Old Build\\ask.exe\" \"%1\""));
        assert!(!owned_command(
            OWNER,
            "\"C:\\Old Build\\ask.exe\" \"opencompanion-ask:show\" extra"
        ));
    }

    #[test]
    fn registration_refuses_ambiguous_or_injected_targets() {
        for path in [
            "ask.exe",
            "\\\\server\\share\\ask.exe",
            "C:/build/ask.exe",
            "C:\\%USERNAME%\\ask.exe",
            "C:\\build\\other.exe",
            "C:\\build:stream\\ask.exe",
            "C:\\build\\..\\ask.exe",
            "C:\\build\0\\ask.exe",
            "C:\\build\"\n\\ask.exe",
            "C:\\build\\ask.exe\" --other",
        ] {
            assert!(command(path).is_none(), "{path:?}");
        }
    }

    #[test]
    fn static_xml_has_only_fixed_protocol_activation_and_generic_text() {
        for command in [NotifyAsk::Success, NotifyAsk::Failure, NotifyAsk::Test] {
            let value = xml(command).unwrap();
            assert!(value.starts_with("<toast activationType=\"protocol\""));
            assert!(value.contains("launch=\"opencompanion-ask:show\""));
            assert!(!value.contains("%1"));
            assert!(!value.contains('&'));
            assert!(value.ends_with("</toast>"));
        }
        assert!(
            xml(NotifyAsk::Test)
                .unwrap()
                .contains("Local notification test. No Work IQ question was sent.")
        );
        assert_eq!(xml(NotifyAsk::Clear), None);
    }
}
