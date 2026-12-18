//! Shared, memory-only Graph presence reads after account confirmation.

#[cfg(feature = "people")]
use super::app;
use super::net::Session;
use alloc::string::String;
use alloc::vec::Vec;
use companion::graph::{self, Cause};
use companion::presence::{self, Presence};

pub(super) enum Error {
    Cause(Cause),
    Paused,
}

#[cfg(feature = "calendar")]
pub(super) fn native_identity() -> Option<(String, String)> {
    #[cfg(feature = "broker-auth")]
    {
        super::token::broker_identity()
    }
    #[cfg(not(feature = "broker-auth"))]
    {
        None
    }
}

#[cfg(feature = "calendar")]
pub(super) fn verify_native_identity(
    object: &str,
    identity: Option<(String, String)>,
) -> Result<(String, String), Error> {
    let Some((verified_object, tenant)) = identity else {
        return Err(Error::Cause(Cause::Token));
    };
    if !verified_object.eq_ignore_ascii_case(object) || companion::auth::guid(&tenant).is_err() {
        return Err(Error::Cause(Cause::Token));
    }
    Ok((verified_object, tenant))
}

#[cfg(feature = "calendar")]
fn complete_teams_presence(
    asked: Vec<(String, String)>,
    result: Result<Vec<(String, Presence)>, ()>,
) -> Result<Vec<(String, Presence)>, ()> {
    let found = result?;
    asked
        .into_iter()
        .map(|(address, id)| {
            found
                .iter()
                .find(|(known, _)| known.eq_ignore_ascii_case(&id))
                .map(|(_, state)| (address, *state))
                .ok_or(())
        })
        .collect()
}

#[cfg(feature = "calendar")]
fn verified_session<'a>(
    directory: Option<&'a [u16]>,
    object: &str,
    scopes: &[&str],
) -> Result<(Session<'a>, (String, String)), Error> {
    let identity = verify_native_identity(object, native_identity())?;
    let session = Session::open(directory, scopes).map_err(Error::Cause)?;
    if verify_native_identity(object, native_identity())? != identity {
        return Err(Error::Cause(Cause::Token));
    }
    Ok((session, identity))
}

pub(super) fn diagnose(cause: Cause) {
    let message = match graph::failure(cause) {
        graph::Failure::NoAccess => c"OpenCompanion: optional presence access denied.",
        graph::Failure::SignedOut => c"OpenCompanion: optional presence account unconfirmed.",
        _ => c"OpenCompanion: optional presence unavailable.",
    };
    super::net::store_diagnostic(message);
}

fn fetch(
    request: &impl Fn(&str, Option<&[u8]>) -> Result<Vec<u8>, Cause>,
    keep: &impl Fn() -> bool,
    path: &str,
    body: Option<&[u8]>,
) -> Result<Vec<u8>, Error> {
    if !keep() {
        return Err(Error::Paused);
    }
    let response = request(path, body).map_err(Error::Cause)?;
    if !keep() {
        return Err(Error::Paused);
    }
    Ok(response)
}

fn confirm(
    request: &impl Fn(&str, Option<&[u8]>) -> Result<Vec<u8>, Cause>,
    object: &str,
    keep: &impl Fn() -> bool,
) -> Result<(), Error> {
    let response = fetch(request, keep, graph::ME_PATH, None)?;
    let verified =
        companion::auth::graph_object(&response).map_err(|_| Error::Cause(Cause::Malformed))?;
    if !verified.eq_ignore_ascii_case(object) {
        return Err(Error::Cause(Cause::Token));
    }
    Ok(())
}

#[cfg(feature = "calendar")]
pub(super) fn calendar(
    directory: Option<&[u16]>,
    object: &str,
    addresses: &[String],
    graph_only: bool,
    keep: impl Fn() -> bool,
    deliver: impl FnOnce(Result<Vec<(String, Presence)>, ()>) + Send + 'static,
) -> Result<Option<Vec<(String, Presence)>>, Error> {
    if addresses.is_empty() || addresses.len() > 7 || companion::auth::guid(object).is_err() {
        return Err(Error::Cause(Cause::Malformed));
    }
    if !keep() {
        return Err(Error::Paused);
    }
    let (session, _) = verified_session(
        directory,
        object,
        &["User.Read", "User.ReadBasic.All", "Presence.Read.All"],
    )?;
    let request = |path: &str, body: Option<&[u8]>| session.fetch(path, None, body);
    confirm(&request, object, &keep)?;
    let mut resolved = Vec::new();
    let mut ids = Vec::new();
    for address in addresses {
        let path = companion::persona::contact_identity_query(address)
            .map_err(|_| Error::Cause(Cause::Malformed))?;
        let response = fetch(&request, &keep, &path, None)?;
        if let Some(contact) = companion::persona::parse_contact_match(&response, address)
            .map_err(|_| Error::Cause(Cause::Malformed))?
        {
            let id = contact.person.id;
            if !ids
                .iter()
                .any(|known: &String| known.eq_ignore_ascii_case(&id))
            {
                ids.push(id.clone());
            }
            resolved.push((address.clone(), id));
        }
    }
    if ids.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let contacts: Vec<(String, String)> = resolved
        .iter()
        .map(|(address, id)| (id.clone(), address.clone()))
        .collect();
    let teams_provider = if graph_only {
        None
    } else if let Ok(provider) = super::teams_presence::provider() {
        provider
    } else {
        super::net::store_diagnostic(c"OpenCompanion: Teams process check unavailable.");
        None
    };
    if let Some(clsid) = teams_provider {
        let profile = fetch(&request, &keep, graph::ACCOUNT_PATH, None).and_then(|body| {
            graph::parse_account_profile(&body).map_err(|_| Error::Cause(Cause::Malformed))
        });
        match profile {
            Ok(profile) => {
                if !profile.object.eq_ignore_ascii_case(object) {
                    return Err(Error::Cause(Cause::Token));
                }
                let asked = resolved.clone();
                if super::teams_presence::presences(
                    clsid,
                    (String::from(object), profile.principal, profile.mail),
                    contacts,
                    move |found| {
                        deliver(complete_teams_presence(asked, found));
                    },
                ) {
                    return Ok(None);
                }
            }
            Err(Error::Cause(Cause::Token)) => return Err(Error::Cause(Cause::Token)),
            Err(Error::Cause(_)) => {
                super::net::store_diagnostic(c"OpenCompanion: Teams account unavailable.");
            }
            Err(Error::Paused) => return Err(Error::Paused),
        }
    }
    let found = people_get_confirmed(&request, &ids, &keep, &|| {})?;
    Ok(Some(
        resolved
            .into_iter()
            .filter_map(|(address, id)| {
                found
                    .iter()
                    .find(|(known, _)| known.eq_ignore_ascii_case(&id))
                    .map(|(_, state)| (address, *state))
            })
            .collect(),
    ))
}

#[cfg(feature = "calendar")]
pub(super) fn calendar_photos(
    directory: &[u16],
    object: &str,
    candidates: &[String],
    keep: impl Fn() -> bool,
) -> Result<Vec<(String, companion::photos::Photo)>, Error> {
    if candidates.is_empty() || candidates.len() > 7 || companion::auth::guid(object).is_err() {
        return Err(Error::Cause(Cause::Malformed));
    }
    if !keep() {
        return Err(Error::Paused);
    }
    let (session, (_, tenant)) = verified_session(
        Some(directory),
        object,
        &["User.Read", "User.ReadBasic.All", "ProfilePhoto.Read.All"],
    )?;
    let request = |path: &str, body: Option<&[u8]>| session.fetch(path, None, body);
    confirm(&request, object, &keep)?;
    let mut resolved = Vec::new();
    for address in candidates {
        if !companion::files::kql_address(address) {
            return Err(Error::Cause(Cause::Malformed));
        }
        let path = companion::persona::contact_identity_query(address)
            .map_err(|_| Error::Cause(Cause::Malformed))?;
        let response = fetch(&request, &keep, &path, None)?;
        if let Some(id) = verified_photo_id(&response, address)? {
            resolved.push((address.clone(), id));
        }
    }
    if resolved.is_empty() {
        return Ok(Vec::new());
    }
    let now = super::time::utc_now()
        .map_err(|_| Error::Cause(Cause::Local))?
        .seconds();
    let ttl = super::app::people_cache_ttl().map_err(|()| Error::Cause(Cause::Local))?;
    let mut photos = super::cache::read_owned(directory, object, companion::cache::File::Photos)
        .map_err(|_| Error::Cause(Cause::Local))?
        .map(|bytes| companion::photos::decode(&bytes).ok_or(Error::Cause(Cause::Malformed)))
        .transpose()?
        .unwrap_or_default();
    let mut ids = Vec::new();
    for (_, id) in &resolved {
        if !ids
            .iter()
            .any(|known: &String| known.eq_ignore_ascii_case(id))
        {
            ids.push(id.clone());
        }
    }
    let mut updates = Vec::new();
    for id in &ids {
        if !keep() {
            return Err(Error::Paused);
        }
        if !companion::photos::object_id(id) {
            return Err(Error::Cause(Cause::Malformed));
        }
        if companion::photos::fresh(&photos, id, now, ttl).is_some() {
            continue;
        }
        let path = companion::photos::photo_path(id).ok_or(Error::Cause(Cause::Malformed))?;
        let bytes = match session.fetch(&path, None, None) {
            Ok(bytes) => Some(bytes),
            Err(Cause::Http(404)) => None,
            Err(cause) => return Err(Error::Cause(cause)),
        };
        companion::photos::record(&mut updates, id, bytes, now);
    }
    if !keep() {
        return Err(Error::Paused);
    }
    if !updates.is_empty() {
        photos = super::cache::merge_photos(directory, object, &updates, now, ttl, || {
            keep()
                && native_identity().is_some_and(|(current, current_tenant)| {
                    current.eq_ignore_ascii_case(object)
                        && current_tenant.eq_ignore_ascii_case(&tenant)
                })
        })
        .map_err(|_| Error::Cause(Cause::Local))?
        .ok_or(Error::Paused)?;
    }
    if !super::cache::photo_keys::merge(directory, object, &tenant, &resolved, now, ttl, || {
        keep()
            && native_identity().is_some_and(|(current, current_tenant)| {
                current.eq_ignore_ascii_case(object) && current_tenant.eq_ignore_ascii_case(&tenant)
            })
    })
    .map_err(|_| Error::Cause(Cause::Local))?
    {
        return Err(Error::Paused);
    }
    Ok(resolved
        .iter()
        .filter_map(|(address, id)| {
            photos
                .iter()
                .find(|photo| photo.id.eq_ignore_ascii_case(id))
                .map(|photo| (address.clone(), photo.clone()))
        })
        .collect())
}

#[cfg(feature = "calendar")]
fn verified_photo_id(response: &[u8], address: &str) -> Result<Option<String>, Error> {
    let Some(contact) = companion::persona::parse_contact_match(response, address)
        .map_err(|_| Error::Cause(Cause::Malformed))?
    else {
        return Ok(None);
    };
    let id = contact.person.id;
    if !companion::photos::object_id(&id) {
        return Err(Error::Cause(Cause::Malformed));
    }
    Ok(Some(id))
}

#[cfg(feature = "people")]
pub(super) fn people(
    session: &Session<'_>,
    asked: &super::people_net::Enrich,
    window: usize,
    tag: usize,
    gate: &super::worker::AccountGate,
) -> Option<Result<Vec<(String, Presence)>, Error>> {
    let keep = || app::visible(window as _) && gate.is_current(tag);
    let permit = match gate.presence(tag) {
        Ok(Some(permit)) => permit,
        Ok(None) => return None,
        Err(()) => return Some(Err(Error::Paused)),
    };
    let result = people_get(
        &|path, body| session.fetch(path, None, body),
        &asked.object,
        &asked.presence_ids,
        &keep,
        &|| permit.fail(),
    );
    drop(permit);
    Some(if keep() { result } else { Err(Error::Paused) })
}

#[cfg(feature = "people")]
fn people_get(
    request: &impl Fn(&str, Option<&[u8]>) -> Result<Vec<u8>, Cause>,
    object: &str,
    targets: &[String],
    keep: &impl Fn() -> bool,
    fail: &impl Fn(),
) -> Result<Vec<(String, Presence)>, Error> {
    confirm(request, object, keep)?;
    people_get_confirmed(request, targets, keep, fail)
}

#[cfg(any(feature = "people", feature = "calendar"))]
fn people_get_confirmed(
    request: &impl Fn(&str, Option<&[u8]>) -> Result<Vec<u8>, Cause>,
    targets: &[String],
    keep: &impl Fn() -> bool,
    fail: &impl Fn(),
) -> Result<Vec<(String, Presence)>, Error> {
    let mut ids: Vec<String> = Vec::new();
    for id in targets {
        if ids.len() == presence::MAX_IDS {
            break;
        }
        if !ids.iter().any(|known| known.eq_ignore_ascii_case(id)) {
            ids.push(id.clone());
        }
    }
    let mut found = Vec::new();
    for id in ids {
        companion::auth::guid(&id).map_err(|_| Error::Cause(Cause::Malformed))?;
        let mut path = String::from("/v1.0/users/");
        path.push_str(&id);
        path.push_str("/presence");
        let response = fetch(request, keep, &path, None).inspect_err(|error| {
            if matches!(error, Error::Cause(_)) {
                fail();
            }
        })?;
        let state = presence::parse_graph_one(&response, &id).map_err(|_| {
            fail();
            Error::Cause(Cause::Malformed)
        })?;
        if let Some(state) = state {
            found.push((id, state));
        }
    }
    Ok(found)
}

#[cfg(all(test, feature = "people"))]
mod tests {
    use super::*;
    use core::cell::Cell;

    #[test]
    fn people_graph_get_requires_a_current_confirmed_account() {
        let me = alloc::format!("00000000-0000-4000-8000-{:012}", 1);
        let contact = alloc::format!("00000000-0000-4000-8000-{:012}", 2);
        let (me, contact) = (me.as_str(), contact.as_str());
        let targets = [String::from(me), String::from(contact), String::from(me)];
        for (owner, pause, deny, expected_calls) in [
            (me, false, false, 3),
            (contact, false, false, 1),
            (me, true, false, 1),
            (me, false, true, 2),
        ] {
            let calls = Cell::new(0);
            let request = |path: &str, body: Option<&[u8]>| {
                calls.set(calls.get() + 1);
                if calls.get() == 1 {
                    assert_eq!(path, graph::ME_PATH);
                    assert!(body.is_none());
                    return Ok(alloc::format!(r#"{{"id":"{owner}"}}"#).into_bytes());
                }

                let id = if calls.get() == 2 { me } else { contact };
                assert_eq!(path, alloc::format!("/v1.0/users/{id}/presence"));
                assert!(body.is_none());
                if deny {
                    return Err(Cause::Http(403));
                }
                Ok(alloc::format!(
                    r#"{{"id":"{id}","availability":"Busy","activity":"InAMeeting"}}"#
                )
                .into_bytes())
            };
            let result = people_get(
                &request,
                me,
                &targets,
                &|| !pause || calls.get() == 0,
                &|| {},
            );
            assert_eq!(calls.get(), expected_calls);
            match (owner == me, pause, deny, result) {
                (true, false, false, Ok(found)) => {
                    assert_eq!(
                        found,
                        [
                            (String::from(me), Presence::Busy),
                            (String::from(contact), Presence::Busy)
                        ]
                    );
                }
                (false, false, false, Err(Error::Cause(Cause::Token)))
                | (true, true, false, Err(Error::Paused))
                | (true, false, true, Err(Error::Cause(Cause::Http(403)))) => {}
                _ => panic!("unexpected presence result"),
            }
        }
    }

    #[test]
    fn failed_graph_presence_stops_for_account_until_it_changes() {
        let me = alloc::format!("00000000-0000-4000-8000-{:012}", 1);
        let targets = [me.clone()];
        let gate = super::super::worker::AccountGate::new(1);
        let calls = Cell::new(0);
        let request = |path: &str, _: Option<&[u8]>| {
            if path == graph::ME_PATH {
                Ok(alloc::format!(r#"{{"id":"{me}"}}"#).into_bytes())
            } else {
                calls.set(calls.get() + 1);
                Err(Cause::Http(401))
            }
        };
        let permit = gate.presence(1).ok().flatten().unwrap();
        assert!(matches!(
            people_get(&request, &me, &targets, &|| true, &|| permit.fail()),
            Err(Error::Cause(Cause::Http(401)))
        ));
        drop(permit);
        assert!(matches!(gate.presence(1), Ok(None)));
        assert_eq!(calls.get(), 1);
        gate.advance(2);
        assert!(matches!(gate.presence(2), Ok(Some(_))));
        assert!(gate.presence(1).is_err());
    }

    #[test]
    fn old_account_failure_does_not_disable_new_account() {
        let gate = super::super::worker::AccountGate::new(1);
        let old = gate.presence(1).ok().flatten().unwrap();
        assert!(gate.presence(1).is_err());
        gate.advance(2);
        let current = gate.presence(2).ok().flatten().unwrap();
        old.fail();
        current.fail();
        drop(old);
        drop(current);
        assert!(matches!(gate.presence(2), Ok(None)));
    }

    #[test]
    fn reconfirmation_preserves_a_failed_or_in_flight_presence_request() {
        let gate = super::super::worker::AccountGate::new(1);
        let old = gate.presence(1).ok().flatten().unwrap();
        gate.invalidate(2);
        assert!(gate.presence(2).is_err());
        old.fail();
        drop(old);
        assert!(matches!(gate.presence(2), Ok(None)));
        gate.invalidate(3);
        assert!(matches!(gate.presence(3), Ok(None)));
        gate.advance(4);
        assert!(matches!(gate.presence(4), Ok(Some(_))));
    }
}

#[cfg(all(test, feature = "calendar"))]
mod calendar_tests {
    use super::*;

    fn guid(index: u8) -> String {
        alloc::format!("00000000-0000-4000-8000-{index:012}")
    }

    #[test]
    fn participant_requests_require_matching_native_owner_and_valid_tenant() {
        let object = guid(1);
        let tenant = guid(2);
        assert!(verify_native_identity(&object, None).is_err());
        assert!(verify_native_identity(&object, Some((guid(3), tenant.clone()))).is_err());
        assert!(
            verify_native_identity(
                &object,
                Some((object.clone(), String::from("not-a-tenant")))
            )
            .is_err()
        );
        assert!(matches!(
            verify_native_identity(&object, Some((object.clone(), tenant.clone()))),
            Ok((verified, verified_tenant)) if verified == object && verified_tenant == tenant
        ));
    }

    #[test]
    fn incomplete_teams_presence_requests_graph_fallback() {
        let asked = vec![
            (String::from("first@example.test"), guid(1)),
            (String::from("second@example.test"), guid(2)),
        ];
        let complete = vec![(guid(1), Presence::Busy), (guid(2), Presence::Available)];

        assert!(matches!(
            complete_teams_presence(asked.clone(), Ok(complete.clone())),
            Ok(found)
                if found == [
                    (String::from("first@example.test"), Presence::Busy),
                    (String::from("second@example.test"), Presence::Available)
                ]
        ));
        assert!(complete_teams_presence(asked.clone(), Ok(Vec::new())).is_err());
        assert!(complete_teams_presence(asked.clone(), Ok(complete[..1].to_vec())).is_err());
        assert!(complete_teams_presence(asked, Err(())).is_err());
    }

    #[test]
    fn participant_photo_id_uses_one_exact_directory_email_match() {
        let id = guid(1);
        let other_id = guid(2);
        let response = alloc::format!(
            r#"{{"value":[{{"id":"{id}","mail":"person@example.test","userPrincipalName":"person@tenant.example"}}]}}"#
        );
        assert!(matches!(
            verified_photo_id(response.as_bytes(), "PERSON@example.test"),
            Ok(Some(found)) if found == id
        ));
        assert!(matches!(
            verified_photo_id(br#"{"value":[]}"#, "person@example.test"),
            Ok(None)
        ));
        let ambiguous = alloc::format!(
            r#"{{"value":[{{"id":"{id}","mail":"person@example.test"}},{{"id":"{other_id}","mail":"person@example.test"}}]}}"#
        );
        assert!(verified_photo_id(ambiguous.as_bytes(), "person@example.test").is_err());
    }

    #[test]
    fn calendar_presence_fallback_uses_graph_get_per_resolved_user() {
        let id = alloc::format!("00000000-0000-4000-8000-{:012}", 1);
        let calls = core::cell::Cell::new(0);
        let request = |path: &str, body: Option<&[u8]>| {
            calls.set(calls.get() + 1);
            assert_eq!(path, alloc::format!("/v1.0/users/{id}/presence"));
            assert!(body.is_none());
            Ok(
                alloc::format!(r#"{{"id":"{id}","availability":"Busy","activity":"InAMeeting"}}"#)
                    .into_bytes(),
            )
        };

        let result = people_get_confirmed(&request, core::slice::from_ref(&id), &|| true, &|| {});

        assert_eq!(calls.get(), 1);
        assert!(matches!(
            result,
            Ok(found) if found == [(id, Presence::Busy)]
        ));
    }
}
