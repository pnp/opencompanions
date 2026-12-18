use crate::Failure;
use companion::auth::{self, Owner};

pub fn selected(arguments: &[String]) -> Result<bool, Failure> {
    let selected = arguments
        .iter()
        .any(|value| matches!(value.as_str(), "--people-verify" | "--verify-owner"));
    let token_stdin = arguments
        .iter()
        .filter(|value| *value == "--token-stdin")
        .count();
    if selected && (token_stdin > 1 || arguments.len() != 1 + token_stdin) {
        return Err(Failure::new("arguments", 0));
    }
    Ok(selected)
}

pub fn check_graph_owner(owner: Owner, body: &[u8]) -> Result<(), Failure> {
    let object = auth::graph_object(body).map_err(|_| Failure::new("graph_owner_response", 0))?;
    if object != owner.object() {
        return Err(Failure::new("graph_owner_mismatch", 0));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_cannot_be_combined_with_dataset_or_detail_modes() {
        assert!(selected(&["--people-verify".into()]).unwrap());
        assert!(selected(&["--verify-owner".into()]).unwrap());
        assert!(selected(&["--people-verify".into(), "--token-stdin".into()]).unwrap());
        assert!(selected(&["--token-stdin".into(), "--verify-owner".into()]).unwrap());
        assert!(
            selected(&[
                "--people-verify".into(),
                "--token-stdin".into(),
                "--token-stdin".into()
            ])
            .is_err()
        );
        assert!(selected(&["--verify-owner".into(), "--calendar-window".into()]).is_err());
        assert!(selected(&["--verify-owner".into(), "--people-verify".into()]).is_err());
        assert!(!selected(&["--snapshot".into()]).unwrap());
        for flag in [
            "--snapshot",
            "--people",
            "--people-scopes",
            "--photo",
            "--help",
        ] {
            assert!(selected(&["--people-verify".into(), flag.into()]).is_err());
        }
    }

    #[test]
    fn graph_owner_must_match_native_owner() {
        let owner = Owner::new(
            "00000000-0000-4000-8000-000000000001",
            "00000000-0000-4000-8000-000000000002",
        )
        .unwrap();
        assert!(
            check_graph_owner(owner, br#"{"id":"00000000-0000-4000-8000-000000000002"}"#).is_ok()
        );
        assert_eq!(
            check_graph_owner(owner, br#"{"id":"00000000-0000-4000-8000-000000000003"}"#)
                .unwrap_err()
                .stage,
            "graph_owner_mismatch"
        );
        assert!(check_graph_owner(owner, b"{}").is_err());
    }
}
