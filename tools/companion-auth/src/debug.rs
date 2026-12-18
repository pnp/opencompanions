use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Read, Write};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_sys::Win32::UI::Shell::IsUserAnAdmin;

const FLAGS: [&str; 8] = [
    "AzureAdJoined",
    "EnterpriseJoined",
    "DomainJoined",
    "WorkplaceJoined",
    "WamDefaultSet",
    "AzureAdPrt",
    "EnterprisePrt",
    "DeviceAuthStatus",
];
const STAGES: [&str; 8] = [
    "configuration",
    "wam-provider",
    "wam-acquire",
    "wam-response",
    "graph-transport",
    "graph-http",
    "identity-validation",
    "session-lifecycle",
];
const STEPS: [&str; 43] = [
    "options",
    "client-selected",
    "activation",
    "header-validation",
    "complete",
    "request",
    "response",
    "silent-request",
    "response-status",
    "interactive-request",
    "sso-permission",
    "interaction-required",
    "provider-error",
    "user-cancelled",
    "response-count",
    "expiry-property",
    "expiry-format",
    "expiry-validity",
    "account-properties",
    "account-continuity",
    "account-provider-continuity",
    "token-read",
    "token-size",
    "token-encoding",
    "token-format",
    "tenant-property",
    "identity-property",
    "broker-identity",
    "identity-expiry",
    "owner-format",
    "owner-continuity",
    "header",
    "clear-environment",
    "clock",
    "output",
    "child-launch",
    "child-wait",
    "first-send",
    "renewal-send",
    "renewal-header",
    "lease-accept",
    "lease-lapsed",
    "panic",
];

#[derive(Default)]
struct Probe {
    exit: Option<i32>,
    elapsed_ms: u128,
    timeout: bool,
    os_error: Option<i32>,
    stdout: String,
    stderr: String,
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn job() -> io::Result<OwnedHandle> {
    // SAFETY: Null security/name create a new unnamed, non-inheritable job.
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The successful creation transferred one uniquely owned handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
    // SAFETY: Live job and correctly sized initialized limit buffer.
    if unsafe {
        SetInformationJobObject(
            handle.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                .expect("job structure size"),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(handle)
}

fn capture(command: &mut Command, limit: Duration) -> Probe {
    let started = Instant::now();
    let mut probe = Probe::default();
    let result = (|| -> io::Result<()> {
        let job = job()?;
        let mut child = Running(
            command
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?,
        );
        // SAFETY: Both handles are live and owned throughout assignment.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.0.as_raw_handle()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let read = |pipe: Box<dyn Read + Send>| {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                pipe.take(32_768).read_to_end(&mut bytes).map(|_| bytes)
            })
        };
        let stdout = read(Box::new(child.0.stdout.take().expect("piped stdout")));
        let stderr = read(Box::new(child.0.stderr.take().expect("piped stderr")));
        loop {
            if let Some(status) = child.0.try_wait()? {
                probe.exit = status.code();
                break;
            }
            if started.elapsed() >= limit {
                probe.timeout = true;
                child.0.kill()?;
                probe.exit = child.0.wait()?.code();
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        probe.stdout = String::from_utf8_lossy(
            &stdout
                .join()
                .map_err(|_| io::Error::other("stdout reader"))??,
        )
        .into_owned();
        probe.stderr = String::from_utf8_lossy(
            &stderr
                .join()
                .map_err(|_| io::Error::other("stderr reader"))??,
        )
        .into_owned();
        drop(child);
        drop(job);
        Ok(())
    })();
    if let Err(error) = result {
        probe.os_error = error.raw_os_error().or(Some(-1));
    }
    probe.elapsed_ms = started.elapsed().as_millis();
    probe
}

fn join_value(key: &str, value: &str) -> Option<String> {
    if key == "DeviceAuthStatus" {
        return match value.split(['.', ' ']).next()? {
            "SUCCESS" => Some("SUCCESS".into()),
            "FAILED" => Some("FAILED".into()),
            _ => None,
        };
    }
    match value {
        "YES" | "NO" | "NOT SET" => Some(value.into()),
        _ => {
            let code = value.strip_prefix("ERROR (0x")?.strip_suffix(')')?;
            (code.len() == 8 && code.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .then(|| format!("ERROR (0x{})", code.to_ascii_uppercase()))
        }
    }
}

fn join_fields(text: &str) -> [Option<String>; 8] {
    std::array::from_fn(|index| {
        let mut values = text.lines().filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == FLAGS[index]).then_some(value.trim())
        });
        let value = join_value(FLAGS[index], values.next()?)?;
        values.next().is_none().then_some(value)
    })
}

fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.split_ascii_whitespace()
        .find_map(|part| part.strip_prefix(key)?.strip_prefix('='))
        .map(|value| value.trim_end_matches('.'))
}

fn quoted(value: Option<&str>) -> String {
    value.map_or_else(|| "null".into(), |value| format!("\"{value}\""))
}

fn number(value: Option<impl std::fmt::Display>) -> String {
    value.map_or_else(|| "null".into(), |value| value.to_string())
}

fn checkpoints(text: &str) -> String {
    text.lines()
        .filter(|line| line.starts_with("Native auth checkpoint: "))
        .filter_map(|line| {
            let stage = field(line, "stage").filter(|value| STAGES.contains(value))?;
            let step = field(line, "step").filter(|value| STEPS.contains(value))?;
            let elapsed = field(line, "elapsed_ms")?.parse::<u64>().ok()?;
            (elapsed <= 180_000).then(|| {
                format!("{{\"stage\":\"{stage}\",\"step\":\"{step}\",\"elapsed_ms\":{elapsed}}}")
            })
        })
        .take(32)
        .collect::<Vec<_>>()
        .join(",")
}

fn auth_json(probe: &Probe) -> (String, bool) {
    let success = !probe.timeout
        && probe.os_error.is_none()
        && probe.exit == Some(0)
        && probe.stdout.trim() == "{\"native_auth\":\"ok\",\"identity_verified\":true}";
    let recognized = probe
        .stdout
        .starts_with("Native authentication failed: stage=");
    let stage = field(&probe.stdout, "stage").filter(|stage| STAGES.contains(stage));
    let hresult = field(&probe.stdout, "hresult").filter(|value| {
        value.len() == 10
            && value.starts_with("0x")
            && value[2..].bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    let step = field(&probe.stdout, "step").filter(|step| STEPS.contains(step));
    let http = field(&probe.stdout, "http_status")
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|value| (100..=599).contains(value));
    let retry =
        field(&probe.stdout, "retry_after_seconds").and_then(|value| value.parse::<u64>().ok());
    let service = field(&probe.stdout, "service_code").filter(|code| {
        [
            "TooManyRequests",
            "throttledRequest",
            "activityLimitReached",
            "ApplicationThrottled",
            "UnknownError",
            "InvalidAuthenticationToken",
            "Authorization_RequestDenied",
            "ErrorAccessDenied",
            "AccessDenied",
        ]
        .contains(code)
    });
    let throttle = field(&probe.stdout, "throttle_reason").filter(|reason| {
        [
            "CPULimitExceeded",
            "WriteLimitExceeded",
            "ResourceUnitLimitExceeded",
        ]
        .contains(reason)
    });
    let outcome = if probe.timeout {
        "collector-timeout"
    } else if probe.os_error.is_some() {
        "collector-error"
    } else if success {
        "ok"
    } else if recognized && stage.is_some() && hresult.is_some() && probe.exit != Some(0) {
        "failed"
    } else {
        "unrecognized-output"
    };
    let retries: Vec<_> = probe
        .stderr
        .lines()
        .filter(|line| line.starts_with("Native auth retry: stage=graph-http "))
        .filter_map(|line| {
            let status = field(line, "http_status")?.parse::<u16>().ok()?;
            let seconds = field(line, "wait_seconds")?.parse::<u8>().ok()?;
            (matches!(status, 429 | 503) && (1..=30).contains(&seconds))
                .then(|| format!("{{\"http_status\":{status},\"wait_seconds\":{seconds}}}"))
        })
        .take(2)
        .collect();
    (
        format!(
            "{{\"outcome\":\"{outcome}\",\"elapsed_ms\":{},\"exit_code\":{},\
             \"collector_win32_error\":{},\"stage\":{},\"hresult\":{},\"step\":{},\
             \"http_status\":{},\"retry_after_seconds\":{},\"service_code\":{},\
             \"throttle_reason\":{},\"checkpoints\":[{}],\"retries\":[{}]}}",
            probe.elapsed_ms,
            number(probe.exit),
            number(probe.os_error),
            quoted(stage),
            quoted(hresult),
            quoted(step),
            number(http),
            number(retry),
            quoted(service),
            quoted(throttle),
            checkpoints(&probe.stderr),
            retries.join(","),
        ),
        success,
    )
}

fn save_report(
    exe: &Path,
    requested: Option<PathBuf>,
    text: &str,
    timestamp: u64,
) -> io::Result<PathBuf> {
    let name = format!("people_debug-{timestamp}-{}.json", std::process::id());
    let paths = requested.map_or_else(
        || vec![exe.with_file_name(&name), std::env::temp_dir().join(&name)],
        |path| vec![path],
    );
    let mut error = io::Error::other("report destination");
    for path in paths {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(text.as_bytes())?;
                file.sync_all()?;
                return Ok(path);
            }
            Err(failure) => error = failure,
        }
    }
    Err(error)
}

fn collect(clean: bool, output: Option<PathBuf>) -> io::Result<bool> {
    if output.as_ref().is_some_and(|path| path.exists()) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "report exists",
        ));
    }
    let exe = std::env::current_exe()?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| io::Error::other("system clock"))?
        .as_secs();
    println!("Collecting safe Windows join/SSO flags. No account settings will change.");
    let mut system = [0_u16; 512];
    // SAFETY: Writable UTF-16 buffer and its exact capacity; no environment path is trusted.
    let length = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), 512) };
    if length == 0 || length >= 512 {
        return Err(io::Error::last_os_error());
    }
    let system =
        OsString::from_wide(&system[..usize::try_from(length).expect("system path length")]);
    let join = capture(
        Command::new(Path::new(&system).join("dsregcmd.exe")).arg("/status"),
        Duration::from_secs(15),
    );
    let mut fields = String::new();
    for (index, value) in join_fields(&join.stdout).iter().enumerate() {
        if index != 0 {
            fields.push(',');
        }
        let _ = write!(fields, "\"{}\":{}", FLAGS[index], quoted(value.as_deref()));
    }
    println!("Checking the same native WAM/Graph path as the apps. Please allow up to 3 minutes.");
    let override_present =
        std::env::var_os("OPENCOMPANION_AUTH_CLIENT_ID").is_some_and(|value| !value.is_empty());
    let mut auth = Command::new(&exe);
    auth.args(["--check", "people"]);
    if clean {
        for (key, _) in std::env::vars_os() {
            if key
                .to_str()
                .is_some_and(|key| key.to_ascii_uppercase().starts_with("OPENCOMPANION_"))
            {
                auth.env_remove(key);
            }
        }
    }
    if clean || !override_present {
        auth.env(
            "OPENCOMPANION_AUTH_CLIENT_ID",
            companion_auth::windows::DEFAULT_CLIENT_ID,
        );
    }
    let auth = capture(&mut auth, Duration::from_secs(165));
    let (auth, success) = auth_json(&auth);
    let revision = option_env!("PEOPLE_DEBUG_REVISION")
        .filter(|value| value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .unwrap_or("development");
    // SAFETY: Shell32 tests enabled administrator membership in this process token.
    let elevated = unsafe { IsUserAnAdmin() } != 0;
    let report = format!(
        "{{\n\"schema\":2,\"tool\":\"people_debug\",\"build_revision\":\"{revision}\",\
         \"timestamp_unix_seconds\":{timestamp},\"binary_bytes\":{},\"binary_arch\":\"x86_64\",\
         \"elevated\":{elevated},\"process_client_override_present\":{override_present},\
         \"ignored_auth_overrides\":{clean},\"join_exit_code\":{},\"join_elapsed_ms\":{},\
         \"join_timeout\":{},\"join_win32_error\":{},\"join_state\":{{{fields}}},\
         \"auth\":{auth}\n}}\n",
        fs::metadata(&exe)?.len(),
        number(join.exit),
        join.elapsed_ms,
        join.timeout,
        number(join.os_error),
    );
    let destination = save_report(&exe, output, &report, timestamp)?;
    println!("Authentication: {}.", if success { "OK" } else { "FAILED" });
    println!("Report saved: {}", destination.display());
    println!("Review and share this JSON file. Do not send full dsregcmd output.");
    Ok(success)
}

pub(super) fn run(arguments: &[OsString]) -> i32 {
    let mut headless = false;
    let mut clean = false;
    let mut output = None;
    let mut args = arguments.iter();
    while let Some(argument) = args.next() {
        match argument.to_str() {
            Some("--headless") => headless = true,
            Some("--ignore-auth-overrides") => clean = true,
            Some("--output") if output.is_none() => {
                let Some(path) = args.next() else {
                    eprintln!("--output requires a new report path.");
                    return 2;
                };
                output = Some(PathBuf::from(path));
            }
            _ => {
                eprintln!(
                    "Usage: people_debug.exe [--headless] [--ignore-auth-overrides] [--output NEW_FILE]"
                );
                return 2;
            }
        }
    }
    println!("Companions startup diagnostics. One executable; no PowerShell or .NET required.");
    println!("Run as your normal Windows user, not as administrator.");
    let code = match collect(clean, output) {
        Ok(true) => 0,
        Ok(false) => 2,
        Err(error) => {
            eprintln!(
                "Diagnostic collection could not finish ({:?}, system code {}).",
                error.kind(),
                number(error.raw_os_error())
            );
            3
        }
    };
    if !headless && io::stdin().is_terminal() {
        println!("Press Enter to close.");
        let _ = io::stdin().read_line(&mut String::new());
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_output_never_exports_identifiers_or_unknown_values() {
        let text = "AzureAdJoined : NO\nWorkplaceJoined : YES\nWamDefaultSet : ERROR (0x80070520)\nTenantName : PRIVATE_VALUE\nUserEmail : PRIVATE_VALUE\n";
        let fields = join_fields(text);
        assert_eq!(fields[0].as_deref(), Some("NO"));
        assert_eq!(fields[3].as_deref(), Some("YES"));
        assert_eq!(fields[4].as_deref(), Some("ERROR (0x80070520)"));
        assert!(!format!("{fields:?}").contains("PRIVATE_VALUE"));
        assert!(join_fields("AzureAdJoined : YES\nAzureAdJoined : NO")[0].is_none());
        assert!(join_fields("AzureAdJoined : PRIVATE_VALUE")[0].is_none());
        assert_eq!(
            join_fields("DeviceAuthStatus : FAILED. PRIVATE_VALUE")[7].as_deref(),
            Some("FAILED")
        );
    }

    #[test]
    fn auth_failure_exports_only_allowlisted_metadata() {
        let mut probe = Probe {
            exit: Some(2),
            stdout: "Native authentication failed: stage=graph-http hresult=0x801901AD http_status=429 retry_after_seconds=21 service_code=TooManyRequests throttle_reason=PRIVATE_VALUE. PRIVATE_VALUE".into(),
            stderr: "Native auth retry: stage=graph-http http_status=429 wait_seconds=5\nPRIVATE_VALUE".into(),
            ..Probe::default()
        };
        let (json, success) = auth_json(&probe);
        assert!(!success);
        assert!(json.contains("\"stage\":\"graph-http\""));
        assert!(json.contains("\"retry_after_seconds\":21"));
        assert!(json.contains("\"service_code\":\"TooManyRequests\""));
        assert!(!json.contains("PRIVATE_VALUE"));
        assert!(companion::json::Reader::new(json.as_bytes()).is_ok());
        probe.stdout = "PRIVATE_VALUE".into();
        assert!(auth_json(&probe).0.contains("unrecognized-output"));
    }

    #[test]
    fn checkpoints_preserve_only_known_steps_and_bounded_timing() {
        let text = "Native auth checkpoint: stage=wam-acquire step=silent-request elapsed_ms=12\n\
                    Native auth checkpoint: stage=PRIVATE_VALUE step=options elapsed_ms=1\n\
                    Native auth checkpoint: stage=graph-http step=response elapsed_ms=999999\n";
        let json = checkpoints(text);
        assert!(json.contains("\"elapsed_ms\":12"));
        assert!(!json.contains("PRIVATE_VALUE"));
        assert!(!json.contains("999999"));
    }

    #[test]
    fn timeout_or_spawn_error_never_becomes_success() {
        let mut probe = Probe {
            exit: Some(0),
            stdout: "{\"native_auth\":\"ok\",\"identity_verified\":true}\n".into(),
            ..Probe::default()
        };
        assert!(auth_json(&probe).1);
        probe.timeout = true;
        assert!(!auth_json(&probe).1);
        probe.timeout = false;
        probe.os_error = Some(5);
        assert!(!auth_json(&probe).1);
    }

    #[test]
    fn child_deadline_terminates_only_the_owned_test_process() {
        let exe = std::env::current_exe().unwrap();
        let probe = capture(
            Command::new(exe).args(["--ignored", "--exact", "debug::tests::sleep_endpoint"]),
            Duration::from_millis(150),
        );
        assert!(probe.timeout);
        assert!(probe.os_error.is_none());
        assert!(probe.elapsed_ms < 10_000);
    }

    #[test]
    #[ignore = "subprocess endpoint for bounded capture"]
    fn sleep_endpoint() {
        thread::sleep(Duration::from_secs(30));
    }
}
