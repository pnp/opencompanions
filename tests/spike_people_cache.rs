#![allow(unsafe_code)]
//! Spike: how long does opening a synthetic 500-person `people.bin` take?
//! Measures file read + DPAPI decrypt + streaming parse of the displayed
//! fields. Synthetic data only. Run with
//! `cargo test --release --test spike_people_cache -- --ignored --nocapture`.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use companion::json::{self, Reader};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

const PEOPLE: usize = 500;

fn synthetic_people() -> String {
    let mut text = String::from(r#"{"cachedAt":"2030-01-01T08:00:00","offset":500,"value":["#);
    for index in 0..PEOPLE {
        if index > 0 {
            text.push(',');
        }
        let _ = write!(
            text,
            r#"{{"displayName":"Avery Example {index}","givenName":"Avery","surname":"Example {index}","emailAddresses":[{{"address":"avery.example{index}@contoso.example"}}],"userPrincipalName":"avery.example{index}@contoso.example","jobTitle":"Synthetic role {index}","department":"Department {}","officeLocation":"Building {}","phones":[{{"type":"business","number":"+1 555 01{:02}"}}],"imAddress":"sip:avery.example{index}@contoso.example"}}"#,
            index % 17,
            index % 9,
            index % 100
        );
    }
    text.push_str("]}");
    text
}

fn transform(input: &[u8], protect: bool) -> Vec<u8> {
    let blob = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(input.len()).unwrap(),
        pbData: input.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: core::ptr::null_mut(),
    };
    // SAFETY: Both blobs are valid; DPAPI allocates the output with LocalAlloc.
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &raw const blob,
                core::ptr::null(),
                core::ptr::null(),
                core::ptr::null(),
                core::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut output,
            )
        } else {
            CryptUnprotectData(
                &raw const blob,
                core::ptr::null_mut(),
                core::ptr::null(),
                core::ptr::null(),
                core::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut output,
            )
        }
    };
    assert_ne!(ok, 0);
    // SAFETY: DPAPI returned `cbData` readable bytes, freed right after copying.
    unsafe {
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        bytes
    }
}

#[derive(Default)]
struct Person {
    name: String,
    given: String,
    surname: String,
    email: String,
    principal: String,
    title: String,
    department: String,
    office: String,
    phone: String,
    im: String,
}

fn first_member(reader: &mut Reader<'_>, member: &str) -> Result<String, json::Error> {
    let mut value = String::new();
    reader.begin_array()?;
    while reader.item()? {
        reader.begin_object()?;
        while let Some(name) = reader.member()? {
            if name == member && value.is_empty() {
                value = reader.string()?;
            } else {
                reader.skip()?;
            }
        }
    }
    Ok(value)
}

fn parse(input: &[u8]) -> Result<Vec<Person>, json::Error> {
    let mut reader = Reader::new(input)?;
    let mut people = Vec::new();
    reader.begin_object()?;
    while let Some(name) = reader.member()? {
        if name != "value" {
            reader.skip()?;
            continue;
        }
        reader.begin_array()?;
        while reader.item()? {
            let mut person = Person::default();
            reader.begin_object()?;
            while let Some(name) = reader.member()? {
                let field = match name.as_str() {
                    "displayName" => &mut person.name,
                    "givenName" => &mut person.given,
                    "surname" => &mut person.surname,
                    "userPrincipalName" => &mut person.principal,
                    "jobTitle" => &mut person.title,
                    "department" => &mut person.department,
                    "officeLocation" => &mut person.office,
                    "imAddress" => &mut person.im,
                    "emailAddresses" => {
                        person.email = first_member(&mut reader, "address")?;
                        continue;
                    }
                    "phones" => {
                        person.phone = first_member(&mut reader, "number")?;
                        continue;
                    }
                    _ => {
                        reader.skip()?;
                        continue;
                    }
                };
                *field = reader.string()?;
            }
            people.push(person);
        }
    }
    reader.finish()?;
    Ok(people)
}

#[test]
#[ignore = "spike: prints timings"]
fn open_a_synthetic_500_person_cache() {
    let plain = synthetic_people();
    let path = std::env::temp_dir().join(format!("opencompanion-spike-{}.bin", std::process::id()));
    std::fs::write(&path, transform(plain.as_bytes(), true)).unwrap();
    let encrypted = std::fs::metadata(&path).unwrap().len();
    let mut phases = [Vec::new(), Vec::new(), Vec::new()];
    for _ in 0..50 {
        let start = Instant::now();
        let bytes = std::fs::read(&path).unwrap();
        let read = start.elapsed();
        let decrypted = transform(&bytes, false);
        let decrypt = start.elapsed().saturating_sub(read);
        let people = parse(&decrypted).unwrap();
        let total = start.elapsed();
        assert_eq!(people.len(), PEOPLE);
        assert!(
            people
                .iter()
                .all(|person| !person.email.is_empty() && !person.phone.is_empty())
        );
        phases[0].push(read);
        phases[1].push(decrypt);
        phases[2].push(total);
    }
    std::fs::remove_file(&path).unwrap();
    for size in [64_usize, 4 * 1024, 64 * 1024, 1024 * 1024] {
        let protected = transform(&vec![b'x'; size], true);
        let mut times: Vec<Duration> = (0..20)
            .map(|_| {
                let start = Instant::now();
                transform(&protected, false);
                start.elapsed()
            })
            .collect();
        times.sort();
        println!(
            "DPAPI decrypt {size} B: median {:?}",
            times[times.len() / 2]
        );
    }
    let median = |values: &mut Vec<Duration>| {
        values.sort();
        values[values.len() / 2]
    };
    println!(
        "people.bin: {PEOPLE} people, {} B plaintext, {encrypted} B encrypted; median of 50: read {:?}, decrypt {:?}, read+decrypt+parse {:?}",
        plain.len(),
        median(&mut phases[0]),
        median(&mut phases[1]),
        median(&mut phases[2]),
    );
}
