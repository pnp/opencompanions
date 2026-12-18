# Windows Files Work IQ Ask preview

This preview extends the existing native Rust Files app. It does not add a
browser, Python UI or another application. Its window and taskbar identity
use the Development namespace. Its visible header says Preview.
Production Files can remain open.

## Build and start

Use the current MSVC `dumpbin.exe` on PATH. An older installed decoder can
reject valid ARM64 unwind data.

Run this command from the repository root:

```powershell
.\scripts\build-native-auth.ps1 -FilesSmartPreview -Architecture x64,arm64
```

The build uses the normal `target\<triple>\release` location. The native
helper is beside the app at `auth\companion-auth.exe`. Distribution copies
are in `dist\files-smart-preview-win-x64` and
`dist\files-smart-preview-win-arm64`.

Open `files.exe` from the folder for your machine. Keep the `auth` folder
with it. Use x64 on an Intel or AMD PC. Use ARM64 on a Windows ARM PC.
The preview does not replace release assets.

## Search

1. Open More options.
2. Turn on **Enable Work IQ Ask**.
3. Type a question such as "Which document was shared last week?"
4. Press Enter or select Ask.

Work IQ Ask may not be available in your tenant. Submitted questions may incur
charges using Copilot Credits. Enabling the setting does not verify access;
no automatic availability probe runs.

Work IQ Ask is off by default. The app saves the setting for this Windows
user. File names and ordinary keywords still use Graph. Questions use the
Mac search rules. Short requests and requests ending in a known file
extension stay on Graph. Typing a question does not submit it to Work IQ.
Graph searches use a 400 ms typing delay.

The app hides Graph filters while a question uses Work IQ. It keeps their
values for normal search. Type, activity and People filters do not constrain
Work IQ results.

Both normal Files and Work IQ rows have one copy-link button, not an
ellipsis menu. Select a row to use the saved browser or desktop preference.
Normal Files retain details, location and sharing through right-click or
the keyboard context menu. Work IQ retains its native context commands for
keyboard access, including Copy link.
The header settings menu stays available.

Each result keeps its original title and source URL. Its second line shows
the source host and an AI candidate marker. No Graph ID, date or modifier
is invented. Open the source to check the answer. Browser and copy-link
actions use validated SharePoint URLs. Desktop opening requires a validated
Office link. Work IQ results do not offer Graph sharing or file details.

## Account, cache and errors

The app uses a separate native Work IQ credential. The helper must verify
the same tenant and user as the current Files credential before the app
sends a question. The primary Graph token is not used for Work IQ.

The app stores up to six exact questions in an encrypted, account-bound
cache. Results remain fresh for 48 hours. Selection does not reset their age.
Fresh results, including empty results, do not trigger another submission.
The saved setting and cache can restore results after a process restart.
Clear Work IQ cache removes only this source's cached queries.

Work IQ can incur tenant charges. Errors do not trigger a retry or a Graph
fallback. Stop cancels locally. The service may already have processed the
question. An account or query change discards late results.

This is a test preview, not a stable release. Cross-compiling ARM64 does
not verify ARM64 runtime behavior. Automated fixtures do not replace
screen-reader, keyboard, DPI and high-contrast acceptance on your machine.
