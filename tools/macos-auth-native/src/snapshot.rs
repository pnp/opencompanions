use crate::{Failure, native};
use companion::{
    auth::Owner,
    json::push_string,
    people::Person,
    text::neutralize,
    token::{AccessToken, MAX_TOKEN_BYTES, Secret},
    url::{AllowedUrl, Contact},
};
use std::{
    fs::File,
    io::{Read, Write},
    os::{fd::AsFd, unix::fs::FileTypeExt},
};

pub const MAGIC: &[u8; 8] = b"OCPS01\r\n";
const MAX_BYTES: usize = 262_144;
pub const MAX_PEOPLE: usize = 25;

pub fn begin() -> Result<(), Failure> {
    begin_input(false).map(|_| ())
}

pub fn begin_input(with_body: bool) -> Result<Secret, Failure> {
    begin_with_options(false, with_body).map(|(_, body)| body)
}

fn read_supplied_token<R: Read>(reader: &mut R) -> Result<(AccessToken, u64), Failure> {
    let mut length = [0; 4];
    reader
        .read_exact(&mut length)
        .map_err(|_| Failure::new("snapshot_request", 0))?;
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 || length > MAX_TOKEN_BYTES {
        return Err(Failure::new("supplied_token_format", 0));
    }
    let mut raw = Secret(vec![0; length]);
    reader
        .read_exact(&mut raw)
        .map_err(|_| Failure::new("snapshot_request", 0))?;
    let mut expires = [0; 8];
    reader
        .read_exact(&mut expires)
        .map_err(|_| Failure::new("snapshot_request", 0))?;
    let token = AccessToken::new(std::mem::take(&mut raw.0))
        .map_err(|_| Failure::new("supplied_token_format", 0))?;
    Ok((token, u64::from_le_bytes(expires)))
}

pub fn begin_with_options(
    with_token: bool,
    with_body: bool,
) -> Result<(Option<(AccessToken, u64)>, Secret), Failure> {
    let input = File::from(
        std::io::stdin()
            .as_fd()
            .try_clone_to_owned()
            .map_err(|_| Failure::new("snapshot_pipe", 0))?,
    );
    let output = File::from(
        std::io::stdout()
            .as_fd()
            .try_clone_to_owned()
            .map_err(|_| Failure::new("snapshot_pipe", 0))?,
    );
    if !input
        .metadata()
        .map_err(|_| Failure::new("snapshot_pipe", 0))?
        .file_type()
        .is_fifo()
        || !output
            .metadata()
            .map_err(|_| Failure::new("snapshot_pipe", 0))?
            .file_type()
            .is_fifo()
    {
        return Err(Failure::new("snapshot_requires_private_pipes", 0));
    }
    let mut magic = [0; 8];
    std::io::stdin()
        .read_exact(&mut magic)
        .map_err(|_| Failure::new("snapshot_request", 0))?;
    if &magic != MAGIC {
        return Err(Failure::new("snapshot_request", 0));
    }
    let supplied = if with_token {
        Some(read_supplied_token(&mut std::io::stdin())?)
    } else {
        None
    };
    let mut body = Secret(Vec::new());
    if with_body {
        let mut length = [0; 4];
        std::io::stdin()
            .read_exact(&mut length)
            .map_err(|_| Failure::new("snapshot_request", 0))?;
        let length = u32::from_le_bytes(length) as usize;
        if length == 0 || length > 4096 {
            return Err(Failure::new("snapshot_request", 0));
        }
        body.0.resize(length, 0);
        std::io::stdin()
            .read_exact(&mut body)
            .map_err(|_| Failure::new("snapshot_request", 0))?;
    }
    std::thread::Builder::new()
        .name("host-lifetime".into())
        .spawn(|| {
            let mut byte = [0];
            let _ = std::io::stdin().read(&mut byte);
            // EOF or a cancellation byte means the parent no longer owns this request.
            native::terminate(2);
        })
        .map_err(|_| Failure::new("snapshot_lifetime", 0))?;
    Ok((supplied, body))
}

pub fn field(output: &mut String, name: &str, value: &str) {
    output.push(',');
    push_string(output, name);
    output.push(':');
    push_string(output, &neutralize(value));
}

pub fn person(output: &mut String, person: &Person) {
    output.push_str("{\"id\":");
    push_string(output, &person.id);
    field(output, "name", person.display_name());
    field(output, "title", &person.title);
    field(output, "department", &person.department);
    field(output, "office", &person.office);
    field(output, "email", &person.email);
    for (name, action) in [("chatURL", Contact::Chat), ("mailURL", Contact::Mail)] {
        if let Some(url) = AllowedUrl::contact(action, &person.email) {
            field(output, name, url.as_str());
        }
    }
    output.push('}');
}

pub fn encode(owner: Owner, refreshed: u64, people: &[Person]) -> Result<Secret, Failure> {
    if people.len() > MAX_PEOPLE {
        return Err(Failure::new("snapshot_limit", 0));
    }
    let mut output = String::from("{\"version\":1,\"tenant\":");
    push_string(&mut output, owner.tenant());
    field(&mut output, "owner", owner.object());
    output.push_str(",\"refreshed\":");
    output.push_str(&refreshed.to_string());
    output.push_str(",\"people\":[");
    for (index, person) in people.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        self::person(&mut output, person);
    }
    output.push_str("]}");
    let secret = Secret(output.into_bytes());
    if secret.len() > MAX_BYTES {
        return Err(Failure::new("snapshot_limit", 0));
    }
    Ok(secret)
}

pub fn encode_accounts(accounts: &[native::DiscoveredAccount]) -> Result<Secret, Failure> {
    if accounts.len() > native::MAX_ACCOUNTS {
        return Err(Failure::new("snapshot_limit", 0));
    }
    let mut output = String::from("{\"version\":1,\"accounts\":[");
    for (index, account) in accounts.iter().enumerate() {
        if index != 0 {
            output.push(',');
        }
        output.push_str("{\"username\":");
        push_string(&mut output, &neutralize(&account.username));
        field(&mut output, "displayName", &account.display_name);
        field(&mut output, "tenant", &account.tenant);
        output.push('}');
    }
    output.push_str("]}");
    let secret = Secret(output.into_bytes());
    if secret.len() > MAX_BYTES {
        return Err(Failure::new("snapshot_limit", 0));
    }
    Ok(secret)
}

pub fn send_accounts(accounts: &[native::DiscoveredAccount]) -> Result<(), Failure> {
    let body = encode_accounts(accounts)?;
    send_body(&body)
}

pub fn send(owner: Owner, refreshed: u64, people: &[Person]) -> Result<(), Failure> {
    let body = encode(owner, refreshed, people)?;
    send_body(&body)
}

pub fn send_body(body: &[u8]) -> Result<(), Failure> {
    send_bounded_body(body, MAX_BYTES)
}

pub fn send_bounded_body(body: &[u8], maximum: usize) -> Result<(), Failure> {
    if body.len() > maximum {
        return Err(Failure::new("snapshot_limit", 0));
    }
    let length = u32::try_from(body.len()).map_err(|_| Failure::new("snapshot_limit", 0))?;
    let mut output = std::io::stdout().lock();
    output
        .write_all(MAGIC)
        .and_then(|()| output.write_all(&length.to_le_bytes()))
        .and_then(|()| output.write_all(body))
        .and_then(|()| output.flush())
        .map_err(|_| Failure::new("snapshot_pipe", 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owner() -> Owner {
        Owner::new(
            "00000000-0000-4000-8000-000000000001",
            "00000000-0000-4000-8000-000000000002",
        )
        .unwrap()
    }

    #[test]
    fn snapshot_escapes_text_and_omits_actions_for_invalid_addresses() {
        let person = Person {
            id: "fixture".into(),
            name: "Example \"Person\"".into(),
            email: "bad@example.invalid&redirect=other".into(),
            ..Person::default()
        };
        let encoded = encode(owner(), 1, &[person]).unwrap();
        let text = std::str::from_utf8(&encoded).unwrap();
        assert!(text.contains("Example \\\"Person\\\""));
        assert!(!text.contains("chatURL"));
        assert!(!text.contains("mailURL"));
    }

    #[test]
    fn snapshot_bounds_the_number_of_people() {
        assert!(encode(owner(), 1, &vec![Person::default(); MAX_PEOPLE + 1]).is_err());
    }

    #[test]
    fn accounts_encoding_escapes_and_bounds_count() {
        let account = native::DiscoveredAccount {
            username: "user@example.invalid".into(),
            display_name: "Example \"User\"".into(),
            tenant: "00000000-0000-4000-8000-000000000001".into(),
        };
        let encoded = encode_accounts(std::slice::from_ref(&account)).unwrap();
        let text = std::str::from_utf8(&encoded).unwrap();
        assert!(text.contains("Example \\\"User\\\""));
        assert!(text.contains("\"username\":\"user@example.invalid\""));
        assert!(encode_accounts(&vec![account; native::MAX_ACCOUNTS + 1]).is_err());
    }

    #[test]
    fn supplied_token_frame_rejects_malformed_and_oversized_inputs() {
        let mut valid = Vec::new();
        let tok = b"eyJhbGciOiJub25lIn0.e30.sig";
        valid.extend_from_slice(&u32::try_from(tok.len()).unwrap().to_le_bytes());
        valid.extend_from_slice(tok);
        valid.extend_from_slice(&12345_u64.to_le_bytes());
        let (parsed, exp) = read_supplied_token(&mut valid.as_slice()).unwrap();
        assert_eq!(parsed.bytes(), tok);
        assert_eq!(exp, 12345);

        // Zero length
        assert!(read_supplied_token(&mut 0_u32.to_le_bytes().as_slice()).is_err());
        // Oversized length
        let huge = u32::try_from(MAX_TOKEN_BYTES + 1).unwrap().to_le_bytes();
        assert!(read_supplied_token(&mut huge.as_slice()).is_err());
        // Truncated token body
        assert!(read_supplied_token(&mut &valid[..10]).is_err());
        // Truncated expiry
        assert!(read_supplied_token(&mut &valid[..valid.len() - 4]).is_err());
        // Invalid characters in token
        let mut bad = Vec::new();
        bad.extend_from_slice(&5_u32.to_le_bytes());
        bad.extend_from_slice(b"a b\r\n");
        bad.extend_from_slice(&9999_u64.to_le_bytes());
        assert!(read_supplied_token(&mut bad.as_slice()).is_err());
    }
}
