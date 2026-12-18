use alloc::{string::String, vec, vec::Vec};
use core::fmt::Write as _;
use core::sync::atomic::{AtomicI32, Ordering};
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::{DateTime, TypedEventHandler},
    UI::Notifications::{
        NotificationSetting, ToastFailedEventArgs, ToastNotification, ToastNotificationManager,
    },
    Win32::{
        Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, HANDLE},
        Storage::{
            EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_AppUserModel_ToastActivatorCLSID},
            FileSystem::{
                CreateFileW, DeleteFileW, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
                FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
                FILE_SHARE_WRITE, GetFileAttributesW, GetFinalPathNameByHandleW,
                INVALID_FILE_ATTRIBUTES, MOVE_FILE_FLAGS, MOVEFILE_REPLACE_EXISTING, MoveFileExW,
                OPEN_EXISTING,
            },
        },
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile, STGM_READ,
                StructuredStorage::{InitPropVariantFromCLSID, PROPVARIANT},
            },
            Registry::{
                HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE,
                REG_CREATED_NEW_KEY, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ, RRF_RT_REG_SZ,
                RegCloseKey, RegCreateKeyExW, RegGetValueW, RegOpenKeyExW, RegQueryInfoKeyW,
                RegRenameKey, RegSetValueExW,
            },
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        },
        UI::Shell::{
            ASSOCF_IS_PROTOCOL, ASSOCSTR_COMMAND, AssocQueryStringW, FOLDERID_Programs,
            IShellLinkW, KF_FLAG_DEFAULT,
            PropertiesSystem::{IPropertyStore, PSCoerceToCanonicalValue},
            SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHGetKnownFolderPath, ShellLink,
        },
    },
    core::{BSTR, GUID, HSTRING, Interface, PCWSTR, PWSTR, Result, w},
};

use super::{AuthResult, Failure, Stage, invalid};
use crate::notification::{
    NotifyAsk,
    registration::{
        OWNER, ShortcutAction, URI, command, owned_command, publish_registration, shortcut_action,
        valid_target, xml,
    },
};

const AUMID: &str = "PnP.OpenCompanion.Ask";
const TAG: &str = "session";
const GROUP: &str = "ask";
// Stub only: protocol activation needs no registered or resident COM server.
const CLSID_ASK_TOAST: GUID = GUID::from_u128(0x67019382_16b6_4c39_a69a_f663ed57d509);
const PROTOCOL_KEY: &str = "Software\\Classes\\opencompanion-ask";
static TOAST_FAILURE: AtomicI32 = AtomicI32::new(0);

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: Paired with this thread's successful RoInitialize.
        unsafe { RoUninitialize() };
    }
}

struct File(HANDLE);
impl Drop for File {
    fn drop(&mut self) {
        // SAFETY: Uniquely owned handle from successful CreateFileW.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: Uniquely owned registry handle, never a predefined root.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

fn text(value: &[u16]) -> Result<String> {
    let length = value
        .iter()
        .position(|unit| *unit == 0)
        .ok_or_else(invalid)?;
    String::from_utf16(&value[..length]).map_err(|_| invalid())
}

fn canonical_file(path: &str) -> Result<String> {
    let path = wide(path);
    // SAFETY: Terminated path and no borrowed security/template handles.
    let file = File(unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )?
    });
    let mut buffer = vec![0; 32_768];
    // SAFETY: Live file handle and writable output buffer.
    let length = unsafe { GetFinalPathNameByHandleW(file.0, &mut buffer, FILE_NAME_NORMALIZED) };
    if length == 0 || length as usize >= buffer.len() {
        return Err(invalid());
    }
    let path = text(&buffer)?;
    let path = path.strip_prefix("\\\\?\\").ok_or_else(invalid)?;
    Ok(String::from(path))
}

fn installed_ask() -> Result<String> {
    let mut buffer = vec![0; 32_768];
    // SAFETY: Null selects this executable; buffer has the stated capacity.
    let length = unsafe {
        windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW(
            core::ptr::null_mut(),
            buffer.as_mut_ptr(),
            32_768,
        )
    };
    if length == 0 || length as usize >= buffer.len() {
        return Err(invalid());
    }
    let helper = canonical_file(&text(&buffer)?)?;
    let folder = helper.rsplit_once('\\').ok_or_else(invalid)?;
    if !folder.1.eq_ignore_ascii_case("companion-auth.exe") {
        return Err(invalid());
    }
    let (parent, auth) = folder.0.rsplit_once('\\').ok_or_else(invalid)?;
    if !auth.eq_ignore_ascii_case("auth") {
        return Err(invalid());
    }
    let mut expected = String::from(parent);
    expected.push_str("\\ask.exe");
    let target = canonical_file(&expected)?;
    if !target.eq_ignore_ascii_case(&expected) || !valid_target(&target) {
        return Err(invalid());
    }
    Ok(target)
}

fn open(root: HKEY, path: &str) -> Result<Option<Key>> {
    open_access(root, path, KEY_READ)
}

fn open_access(root: HKEY, path: &str, access: REG_SAM_FLAGS) -> Result<Option<Key>> {
    let path = wide(path);
    let mut key = HKEY::default();
    // SAFETY: Terminated key name and writable handle output.
    let status = unsafe { RegOpenKeyExW(root, PCWSTR(path.as_ptr()), None, access, &raw mut key) };
    if status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    status.ok()?;
    Ok(Some(Key(key)))
}

fn read(key: &Key, path: &str, name: &str) -> Result<String> {
    let path = wide(path);
    let name = wide(name);
    let mut buffer = vec![0_u16; 32_768];
    let mut bytes = u32::try_from(buffer.len() * 2).map_err(|_| invalid())?;
    // SAFETY: Terminated names; byte count matches the initialized writable buffer.
    unsafe {
        RegGetValueW(
            key.0,
            PCWSTR(path.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&raw mut bytes),
        )
        .ok()?;
    }
    if bytes == 0 || bytes % 2 != 0 || bytes as usize > buffer.len() * 2 {
        return Err(invalid());
    }
    buffer.truncate(bytes as usize / 2);
    let value = text(&buffer)?;
    if value.encode_utf16().count() + 1 != buffer.len() {
        return Err(invalid());
    }
    Ok(value)
}

fn create(root: HKEY, path: &str, must_be_new: bool) -> Result<Key> {
    let path = wide(path);
    let mut key = HKEY::default();
    let mut disposition = REG_CREATED_NEW_KEY;
    // SAFETY: Terminated names and writable outputs; current-user descendants only.
    unsafe {
        RegCreateKeyExW(
            root,
            PCWSTR(path.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE,
            None,
            &raw mut key,
            Some(&raw mut disposition),
        )
        .ok()?;
    }
    let key = Key(key);
    if must_be_new && disposition != REG_CREATED_NEW_KEY {
        return Err(invalid());
    }
    Ok(key)
}

fn write(key: &Key, name: &str, value: &str) -> Result<()> {
    let name = wide(name);
    let value = wide(value);
    // SAFETY: The UTF-16 allocation is readable as bytes for its full initialized length.
    let bytes =
        unsafe { core::slice::from_raw_parts(value.as_ptr().cast::<u8>(), value.len() * 2) };
    // SAFETY: Live owned key and terminated value name; byte slice lives through the call.
    unsafe { RegSetValueExW(key.0, PCWSTR(name.as_ptr()), None, REG_SZ, Some(bytes)).ok() }
}

fn shape(key: &Key, subkeys: u32, values: u32) -> Result<()> {
    let mut actual_subkeys = 0;
    let mut actual_values = 0;
    // SAFETY: Live key and writable count outputs. No names or values are copied.
    unsafe {
        RegQueryInfoKeyW(
            key.0,
            None,
            None,
            None,
            Some(&raw mut actual_subkeys),
            None,
            None,
            Some(&raw mut actual_values),
            None,
            None,
            None,
            None,
        )
        .ok()?;
    }
    if actual_subkeys != subkeys || actual_values != values {
        return Err(invalid());
    }
    Ok(())
}

fn protocol_shape(key: &Key) -> Result<()> {
    shape(key, 1, 3)?;
    for (path, subkeys, values) in [
        ("shell", 1, 0),
        ("shell\\open", 1, 0),
        ("shell\\open\\command", 0, 1),
    ] {
        let child = open(key.0, path)?.ok_or_else(invalid)?;
        shape(&child, subkeys, values)?;
    }
    Ok(())
}

fn validate_protocol() -> Result<bool> {
    if let Some(key) = open(HKEY_CURRENT_USER, PROTOCOL_KEY)? {
        protocol_shape(&key)?;
        let owner = read(&key, "", "OpenCompanionOwner")?;
        let previous = read(&key, "shell\\open\\command", "")?;
        if !owned_command(&owner, &previous)
            || read(&key, "", "")? != "URL:OpenCompanion Ask"
            || !read(&key, "", "URL Protocol")?.is_empty()
        {
            return Err(invalid());
        }
        return Ok(true);
    }
    // Do not shadow a foreign machine registration with a current-user override.
    if open(HKEY_CLASSES_ROOT, "opencompanion-ask")?.is_some() {
        return Err(invalid());
    }
    Ok(false)
}

fn register_protocol(target: &str, existed: bool) -> Result<()> {
    let command = command(target).ok_or_else(invalid)?;
    if existed {
        let key = open_access(HKEY_CURRENT_USER, PROTOCOL_KEY, KEY_READ | KEY_WRITE)?
            .ok_or_else(invalid)?;
        protocol_shape(&key)?;
        let owner = read(&key, "", "OpenCompanionOwner")?;
        if !owned_command(&owner, &read(&key, "shell\\open\\command", "")?)
            || read(&key, "", "")? != "URL:OpenCompanion Ask"
            || !read(&key, "", "URL Protocol")?.is_empty()
        {
            return Err(invalid());
        }
        let command_key = open_access(key.0, "shell\\open\\command", KEY_READ | KEY_WRITE)?
            .ok_or_else(invalid)?;
        // A single value replacement preserves a complete owned registration on interruption.
        write(&command_key, "", &command)?;
    } else {
        let classes = open_access(HKEY_CURRENT_USER, "Software\\Classes", KEY_READ | KEY_WRITE)?
            .ok_or_else(invalid)?;
        // SAFETY: Process-local identifiers have no input pointers.
        let (pid, tick) = unsafe {
            (
                windows_sys::Win32::System::Threading::GetCurrentProcessId(),
                windows_sys::Win32::System::SystemInformation::GetTickCount64(),
            )
        };
        let mut staging = String::from("opencompanion-ask-staging-");
        write!(&mut staging, "{pid}-{tick}").map_err(|_| invalid())?;
        let name = wide(&staging);
        let _published = publish_registration(
            || create(classes.0, &staging, true),
            |key| {
                write(key, "OpenCompanionOwner", OWNER)?;
                write(key, "", "URL:OpenCompanion Ask")?;
                write(key, "URL Protocol", "")?;
                let command_key = create(key.0, "shell\\open\\command", true)?;
                write(&command_key, "", &command)?;
                protocol_shape(key)
            },
            |_| {
                // Never shadow a foreign registration that appeared during preparation.
                if open(HKEY_CLASSES_ROOT, "opencompanion-ask")?.is_some() {
                    return Err(invalid());
                }
                // SAFETY: Rename only this attempt's newly created, initialized staging key.
                // RegRenameKey fails if the destination exists; no canonical key is replaced.
                unsafe {
                    RegRenameKey(classes.0, PCWSTR(name.as_ptr()), w!("opencompanion-ask")).ok()
                }
            },
        )?;
    }
    // SAFETY: Tell Shell to reload associations. This does not launch a handler.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    let mut buffer = vec![0; 32_768];
    let mut length = u32::try_from(buffer.len()).map_err(|_| invalid())?;
    // SAFETY: Fixed association/verb and a writable buffer with matching length.
    unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_COMMAND,
            w!("opencompanion-ask"),
            w!("open"),
            Some(PWSTR(buffer.as_mut_ptr())),
            &raw mut length,
        )
        .ok()?;
    }
    if text(&buffer)? != command {
        return Err(invalid());
    }
    Ok(())
}

fn shortcut_path() -> Result<String> {
    // SAFETY: Fixed per-user known folder; returned allocation belongs to CoTaskMemFree.
    let raw = unsafe { SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None)? };
    let folder = (|| {
        let mut length = 0;
        // SAFETY: A successful lookup returns a terminated UTF-16 allocation.
        // Reject paths beyond the Windows extended-path limit.
        while length < 32_768 && unsafe { *raw.0.add(length) } != 0 {
            length += 1;
        }
        if length == 32_768 {
            return Err(invalid());
        }
        // SAFETY: The preceding bounded scan established this readable range.
        String::from_utf16(unsafe { core::slice::from_raw_parts(raw.0, length) })
            .map_err(|_| invalid())
    })();
    // SAFETY: Free exactly the allocation returned by SHGetKnownFolderPath.
    unsafe { CoTaskMemFree(Some(raw.0.cast())) };
    let mut path = folder?;
    path.push_str("\\OpenCompanion Ask Notifications.lnk");
    Ok(path)
}

fn load_shortcut(path: &str) -> Result<Option<String>> {
    let path = wide(path);
    // SAFETY: Terminated path; this only queries metadata and does not follow a shortcut.
    let attributes = unsafe { GetFileAttributesW(PCWSTR(path.as_ptr())) };
    if attributes == INVALID_FILE_ATTRIBUTES {
        let error = windows::core::Error::from_thread();
        if error.code() == windows::core::HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0)
            || error.code() == windows::core::HRESULT::from_win32(ERROR_PATH_NOT_FOUND.0)
        {
            return Ok(None);
        }
        return Err(error);
    }
    if attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(invalid());
    }
    // SAFETY: System in-process ShellLink class, initialized apartment.
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    let persist: IPersistFile = link.cast()?;
    // SAFETY: Terminated path; Load opens read-only and does not resolve or activate the link.
    unsafe { persist.Load(PCWSTR(path.as_ptr()), STGM_READ)? };
    let mut target = vec![0; 32_768];
    let mut description = [0; 128];
    let mut args = [0; 128];
    let properties: IPropertyStore = link.cast()?;
    // SAFETY: COM methods receive writable sized buffers and valid property keys.
    unsafe {
        link.GetPath(&mut target, core::ptr::null_mut(), 4)?;
        link.GetDescription(&mut description)?;
        link.GetArguments(&mut args)?;
        let id = properties.GetValue(&PKEY_AppUserModel_ID)?;
        let clsid = properties.GetValue(&PKEY_AppUserModel_ToastActivatorCLSID)?;
        let expected = InitPropVariantFromCLSID(&CLSID_ASK_TOAST)?;
        if text(&description)? != OWNER
            || !valid_target(&text(&target)?)
            || text(&args)? != URI
            || !BSTR::try_from(&id)?
                .iter()
                .copied()
                .eq(AUMID.encode_utf16())
            || clsid != expected
        {
            return Err(invalid());
        }
    }
    Ok(Some(text(&target)?))
}

fn save_shortcut(path: &str, target: &str, previous: Option<&str>) -> Result<()> {
    let action = shortcut_action(previous, target);
    if action == ShortcutAction::Keep {
        return Ok(());
    }
    let new = action == ShortcutAction::Create;
    // Never reuse the read-only validation object for writes or relocation.
    // SAFETY: System in-process ShellLink class, initialized apartment.
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    let target = wide(target);
    let description = wide(OWNER);
    let args = wide(URI);
    // Reserve a staging file so a failed save does not damage an existing shortcut.
    // SAFETY: Process-local identifiers have no input pointers.
    let (pid, tick) = unsafe {
        (
            windows_sys::Win32::System::Threading::GetCurrentProcessId(),
            windows_sys::Win32::System::SystemInformation::GetTickCount64(),
        )
    };
    let mut staging_path = String::from(path);
    write!(&mut staging_path, ".{pid}.{tick}.lnk").map_err(|_| invalid())?;
    let staging = wide(&staging_path);
    let path = wide(path);
    let properties: IPropertyStore = link.cast()?;
    let persist: IPersistFile = link.cast()?;
    // SAFETY: All input strings are terminated; property variants own their contents.
    unsafe {
        link.SetPath(PCWSTR(target.as_ptr()))?;
        link.SetArguments(PCWSTR(args.as_ptr()))?;
        link.SetDescription(PCWSTR(description.as_ptr()))?;
        let mut id = PROPVARIANT::from(AUMID);
        PSCoerceToCanonicalValue(&PKEY_AppUserModel_ID, &raw mut id)?;
        let clsid = InitPropVariantFromCLSID(&CLSID_ASK_TOAST)?;
        properties.SetValue(&PKEY_AppUserModel_ID, &raw const id)?;
        properties.SetValue(&PKEY_AppUserModel_ToastActivatorCLSID, &raw const clsid)?;
        properties.Commit()?;
        let reservation = CreateFileW(
            PCWSTR(staging.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            windows::Win32::Storage::FileSystem::CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )?;
        CloseHandle(reservation)?;
        let saved = persist.Save(PCWSTR(staging.as_ptr()), true).and_then(|()| {
            MoveFileExW(
                PCWSTR(staging.as_ptr()),
                PCWSTR(path.as_ptr()),
                if new {
                    MOVE_FILE_FLAGS(0)
                } else {
                    MOVEFILE_REPLACE_EXISTING
                },
            )
        });
        if let Err(error) = saved {
            let _ = DeleteFileW(PCWSTR(staging.as_ptr()));
            return Err(error);
        }
    }
    Ok(())
}

fn at<T>(step: &'static str, result: Result<T>) -> AuthResult<T> {
    result.map_err(|error| Failure::at(Stage::Notification, error).step(step))
}

fn verify_setting(result: Result<NotificationSetting>, before_show: bool) -> Result<()> {
    match result {
        Ok(NotificationSetting::Enabled) => Ok(()),
        // The per-app settings profile may not exist until the first unpackaged toast.
        // Only preflight allows that state. Post-Show verification must report Enabled.
        Err(error) if before_show && error.code() == windows::core::HRESULT::from_win32(1168) => {
            Ok(())
        }
        Ok(_) => Err(windows::core::Error::from_hresult(
            windows::core::HRESULT::from_win32(5),
        )),
        Err(error) => Err(error),
    }
}

pub(super) fn run(command: NotifyAsk) -> AuthResult<()> {
    // SAFETY: This command owns the helper main thread and initializes WinRT before use.
    at("runtime-initialize", unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)
    })?;
    let _apartment = Apartment;
    if command == NotifyAsk::Clear {
        let history = at("history", ToastNotificationManager::History())?;
        return at(
            "clear",
            history.RemoveGroupedTagWithId(
                &HSTRING::from(TAG),
                &HSTRING::from(GROUP),
                &HSTRING::from(AUMID),
            ),
        );
    }
    let target = at("target-validation", installed_ask())?;
    let existed = at("protocol-ownership", validate_protocol())?;
    let shortcut = at("shortcut-location", shortcut_path())?;
    let previous = at("shortcut-ownership", load_shortcut(&shortcut))?;
    at("protocol-install", register_protocol(&target, existed))?;
    at(
        "shortcut-install",
        save_shortcut(&shortcut, &target, previous.as_deref()),
    )?;
    let notifier = at(
        "notifier-create",
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID)),
    )?;
    at(
        "settings-before-show",
        verify_setting(notifier.Setting(), true),
    )?;
    let document = at("document-create", XmlDocument::new())?;
    let markup = at("document-selection", xml(command).ok_or_else(invalid))?;
    at("document-load", document.LoadXml(&HSTRING::from(markup)))?;
    let toast = at(
        "toast-create",
        ToastNotification::CreateToastNotification(&document),
    )?;
    at("tag", toast.SetTag(&HSTRING::from(TAG)))?;
    at("group", toast.SetGroup(&HSTRING::from(GROUP)))?;
    let mut now = windows_sys::Win32::Foundation::FILETIME::default();
    // SAFETY: Writable FILETIME output.
    unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&raw mut now) };
    let ticks = (u64::from(now.dwHighDateTime) << 32) | u64::from(now.dwLowDateTime);
    let expiry = at(
        "expiry-time",
        ticks
            .checked_add(36_000_000_000)
            .and_then(|ticks| i64::try_from(ticks).ok())
            .ok_or_else(invalid),
    )?;
    let expiry = at(
        "expiry-value",
        windows::Foundation::PropertyValue::CreateDateTime(DateTime {
            UniversalTime: expiry,
        }),
    )?;
    let expiry = at(
        "expiry-reference",
        expiry.cast::<windows::Foundation::IReference<DateTime>>(),
    )?;
    at("expiry-set", toast.SetExpirationTime(&expiry))?;
    TOAST_FAILURE.store(0, Ordering::Relaxed);
    let token = at(
        "failure-handler-add",
        toast.Failed(
            &TypedEventHandler::<ToastNotification, ToastFailedEventArgs>::new(|_, args| {
                let code = args
                    .as_ref()
                    .and_then(|args| args.ErrorCode().ok())
                    .filter(|code| code.is_err())
                    .map_or(windows::core::HRESULT::from_win32(13).0, |code| code.0);
                TOAST_FAILURE.store(code, Ordering::Release);
                Ok(())
            }),
        ),
    )?;
    let shown = notifier.Show(&toast);
    // A short bounded observation catches immediate asynchronous platform rejection.
    // It does not certify display, retention, or later user activation.
    if shown.is_ok() {
        // SAFETY: Finite wait on this dedicated helper process, never the Ask UI thread.
        unsafe { windows_sys::Win32::System::Threading::Sleep(300) };
    }
    let removed = toast.RemoveFailed(token);
    at("show", shown)?;
    at("failure-handler-remove", removed)?;
    let failure = TOAST_FAILURE.load(Ordering::Acquire);
    if failure != 0 {
        return at(
            "failure-event",
            Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                failure,
            ))),
        );
    }
    at(
        "settings-after-show",
        verify_setting(notifier.Setting(), false),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::{Error, HRESULT};

    #[test]
    fn first_toast_settings_must_initialize_before_success() {
        let missing = || Err(Error::from_hresult(HRESULT::from_win32(1168)));
        assert!(verify_setting(missing(), true).is_ok());
        assert_eq!(
            verify_setting(missing(), false).unwrap_err().code(),
            HRESULT::from_win32(1168)
        );
        assert!(verify_setting(Ok(NotificationSetting::Enabled), false).is_ok());
    }

    #[test]
    fn disabled_settings_and_other_errors_never_allow_delivery() {
        for before in [true, false] {
            for setting in [
                NotificationSetting::DisabledForApplication,
                NotificationSetting::DisabledForUser,
                NotificationSetting::DisabledByGroupPolicy,
                NotificationSetting::DisabledByManifest,
            ] {
                assert!(verify_setting(Ok(setting), before).is_err());
            }
            let denied = Error::from_hresult(HRESULT::from_win32(5));
            assert_eq!(
                verify_setting(Err(denied), before).unwrap_err().code(),
                HRESULT::from_win32(5)
            );
        }
    }
}
